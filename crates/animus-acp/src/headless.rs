mod executor;
#[cfg(any(test, feature = "test-support"))]
mod mock;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde::de::{DeserializeOwned, Deserializer};
use serde::{Deserialize, Serialize};

use crate::config::{assert_no_agent_flag, scrub_environment};
use crate::error::AcpError;
use crate::wire::{deserialize_object, extract_or_default};

pub use executor::{
    CommandExecutor, CommandOutput, TokioCommandExecutor, MAX_HEADLESS_OUTPUT_BYTES,
};
#[cfg(any(test, feature = "test-support"))]
pub use mock::{MockCommandExecutor, RecordedInvocation};

const DEFAULT_HEADLESS_TIMEOUT_SECS: u64 = 120;

#[derive(Debug, Clone)]
pub struct HeadlessEvalRequest {
    pub prompt: String,
    pub json_schema: serde_json::Value,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub working_dir: Option<PathBuf>,
    pub additional_dirs: Vec<PathBuf>,
    pub extra_args: Vec<String>,
    pub sandbox: bool,
    pub timeout_secs: u64,
}

impl HeadlessEvalRequest {
    pub fn new(prompt: impl Into<String>, json_schema: serde_json::Value) -> Self {
        Self {
            prompt: prompt.into(),
            json_schema,
            model: None,
            effort: None,
            working_dir: None,
            additional_dirs: Vec::new(),
            extra_args: Vec::new(),
            sandbox: true,
            timeout_secs: DEFAULT_HEADLESS_TIMEOUT_SECS,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct HeadlessUsage {
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub cache_read_tokens: u64,
    #[serde(default)]
    pub output_tokens: u64,
}

impl<'de> Deserialize<'de> for HeadlessUsage {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let map = deserialize_object(deserializer)?;
        Ok(Self {
            input_tokens: extract_or_default(&map, &["input_tokens", "inputTokens"])?,
            cache_read_tokens: extract_or_default(&map, &["cache_read_tokens", "cacheReadTokens"])?,
            output_tokens: extract_or_default(&map, &["output_tokens", "outputTokens"])?,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct HeadlessEvalResult<T> {
    pub structured_output: T,
    pub usage: HeadlessUsage,
    pub raw_json: serde_json::Value,
}

pub struct HeadlessEvalRunner {
    binary: String,
    env_allowlist: Vec<String>,
    extra_env: BTreeMap<String, String>,
    executor: Arc<dyn CommandExecutor>,
}

impl HeadlessEvalRunner {
    pub fn new(binary: impl Into<String>) -> Self {
        Self::with_executor(binary, Arc::new(TokioCommandExecutor))
    }

    pub fn with_executor(binary: impl Into<String>, executor: Arc<dyn CommandExecutor>) -> Self {
        Self {
            binary: binary.into(),
            env_allowlist: Vec::new(),
            extra_env: BTreeMap::new(),
            executor,
        }
    }

    pub fn with_env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.extra_env.insert(key.into(), value.into());
        self
    }

    pub fn build_args(&self, req: &HeadlessEvalRequest) -> Result<Vec<String>, AcpError> {
        if self.binary.trim().is_empty() {
            return Err(AcpError::InvalidConfig(
                "headless evaluator binary cannot be empty".to_string(),
            ));
        }
        if req.prompt.trim().is_empty() {
            return Err(AcpError::InvalidConfig(
                "headless evaluation prompt cannot be empty".to_string(),
            ));
        }

        assert_no_agent_flag(&req.extra_args)?;

        let mut args = vec![
            "-p".to_string(),
            req.prompt.clone(),
            "--output-format".to_string(),
            "json".to_string(),
            "--json-schema".to_string(),
            serde_json::to_string(&req.json_schema)?,
        ];

        if let Some(model) = &req.model {
            args.extend(["--model".to_string(), model.clone()]);
        }
        if let Some(effort) = &req.effort {
            args.extend(["--effort".to_string(), effort.clone()]);
        }
        if req.sandbox {
            args.push("--sandbox".to_string());
        }
        if req.timeout_secs > 0 {
            args.extend([
                "--print-timeout".to_string(),
                format!("{}s", req.timeout_secs),
            ]);
        }
        for dir in &req.additional_dirs {
            args.extend(["--add-dir".to_string(), dir.display().to_string()]);
        }
        args.extend(req.extra_args.iter().cloned());

        assert_no_agent_flag(&args)?;
        Ok(args)
    }

    pub fn build_scrubbed_env(&self) -> BTreeMap<String, String> {
        scrub_environment(std::env::vars(), &self.env_allowlist, &self.extra_env)
    }

    pub async fn run_structured<T: DeserializeOwned>(
        &self,
        req: &HeadlessEvalRequest,
    ) -> Result<HeadlessEvalResult<T>, AcpError> {
        let args = self.build_args(req)?;
        let env = self.build_scrubbed_env();
        let timeout_secs = if req.timeout_secs == 0 {
            DEFAULT_HEADLESS_TIMEOUT_SECS
        } else {
            req.timeout_secs
        };

        let output = self
            .executor
            .execute(
                &self.binary,
                &args,
                &env,
                req.working_dir.as_ref(),
                Duration::from_secs(timeout_secs),
            )
            .await?;

        if output.exit_code != Some(0) {
            return Err(AcpError::HeadlessFailed {
                exit_code: output.exit_code,
                stderr: output.stderr,
            });
        }

        parse_structured_output(&output.stdout)
    }
}

fn parse_structured_output<T: DeserializeOwned>(
    stdout: &str,
) -> Result<HeadlessEvalResult<T>, AcpError> {
    let raw_json: serde_json::Value = serde_json::from_str(stdout.trim())?;
    let usage = raw_json
        .get("usage")
        .and_then(|u| serde_json::from_value::<HeadlessUsage>(u.clone()).ok())
        .unwrap_or_default();

    let payload_value = if let Some(structured) = raw_json
        .get("structured_output")
        .filter(|v| !v.is_null())
        .or_else(|| raw_json.get("structuredOutput").filter(|v| !v.is_null()))
    {
        structured.clone()
    } else if let Some(result_field) = raw_json.get("result") {
        match result_field.as_str() {
            Some(s) => serde_json::from_str(s)?,
            None => result_field.clone(),
        }
    } else {
        raw_json.clone()
    };

    let structured_output: T = serde_json::from_value(payload_value)?;
    Ok(HeadlessEvalResult {
        structured_output,
        usage,
        raw_json,
    })
}
