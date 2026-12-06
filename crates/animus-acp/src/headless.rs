use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
#[cfg(any(test, feature = "test-support"))]
use std::sync::Mutex as StdMutex; // ASYNC-SYNC-OK: test-support mock only, lock dropped before await
use std::time::Duration;

use async_trait::async_trait;
use serde::de::{DeserializeOwned, Deserializer};
use serde::{Deserialize, Serialize};
use tokio::process::Command;

use crate::config::{assert_no_agent_flag, scrub_environment};
use crate::error::AcpError;
use crate::wire::{deserialize_object, extract_or_default};

/// Request specification for offline zero-API structured evaluation, causal attribution,
/// or patch generation via `agy -p --output-format json --json-schema <schema>`.
#[derive(Debug, Clone)]
pub struct HeadlessEvalRequest {
    /// Prompt passed to `agy -p`.
    pub prompt: String,
    /// JSON Schema value constraining the final structured output.
    pub json_schema: serde_json::Value,
    /// Optional model name (e.g. account Gemini model).
    pub model: Option<String>,
    /// Optional reasoning effort (`low`, `medium`, `high`, `xhigh`, `max`).
    pub effort: Option<String>,
    /// Optional working directory (e.g. isolated shadow-replay worktree).
    pub working_dir: Option<PathBuf>,
    /// Optional extra directories exposed via `--add-dir`.
    pub additional_dirs: Vec<PathBuf>,
    /// Optional extra arguments (hard-validated against `--agent`).
    pub extra_args: Vec<String>,
    /// Run inside OS sandbox (`--sandbox`).
    pub sandbox: bool,
    /// Execution timeout in seconds (0 = default runner timeout).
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
            timeout_secs: 120,
        }
    }
}

/// Raw execution output returned by a [`CommandExecutor`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// Injectable process execution backend for [`HeadlessEvalRunner`].
#[async_trait]
pub trait CommandExecutor: Send + Sync {
    async fn execute(
        &self,
        binary: &str,
        args: &[String],
        env: &BTreeMap<String, String>,
        working_dir: Option<&PathBuf>,
        timeout: Duration,
    ) -> Result<CommandOutput, AcpError>;
}

/// Production [`CommandExecutor`] invoking `tokio::process::Command` with scrubbed environment.
#[derive(Debug, Default, Clone, Copy)]
pub struct TokioCommandExecutor;

#[async_trait]
impl CommandExecutor for TokioCommandExecutor {
    async fn execute(
        &self,
        binary: &str,
        args: &[String],
        env: &BTreeMap<String, String>,
        working_dir: Option<&PathBuf>,
        timeout: Duration,
    ) -> Result<CommandOutput, AcpError> {
        assert_no_agent_flag(args)?;

        let mut cmd = Command::new(binary);
        cmd.args(args)
            .env_clear()
            .envs(env)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        if let Some(dir) = working_dir {
            cmd.current_dir(dir);
        }

        let child = cmd.spawn().map_err(|err| {
            AcpError::Transport(format!("failed to spawn headless '{binary}': {err}"))
        })?;

        let output = tokio::time::timeout(timeout, child.wait_with_output())
            .await
            .map_err(|_| AcpError::Timeout {
                operation: format!("{binary} -p"),
                timeout_ms: timeout.as_millis() as u64,
            })?
            .map_err(|err| AcpError::Transport(format!("headless wait error: {err}")))?;

        Ok(CommandOutput {
            exit_code: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }
}

/// Usage metadata parsed from `agy -p --output-format json`.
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

/// Structured result parsed from [`HeadlessEvalRunner::run_structured`].
#[derive(Debug, Clone, PartialEq)]
pub struct HeadlessEvalResult<T> {
    pub structured_output: T,
    pub usage: HeadlessUsage,
    pub raw_json: serde_json::Value,
}

/// Zero-API structured evaluator / causal attribution / patch generator wrapping
/// `agy -p --output-format json --json-schema <schema>` with `SCRUB_ENV` and anti-`--agent` guards.
pub struct HeadlessEvalRunner {
    binary: String,
    env_allowlist: Vec<String>,
    extra_env: BTreeMap<String, String>,
    executor: Arc<dyn CommandExecutor>,
}

impl HeadlessEvalRunner {
    /// Creates a production runner targeting `binary` (usually `"agy"`).
    pub fn new(binary: impl Into<String>) -> Self {
        Self::with_executor(binary, Arc::new(TokioCommandExecutor))
    }

    /// Creates a runner with a custom [`CommandExecutor`] for deterministic testing.
    pub fn with_executor(binary: impl Into<String>, executor: Arc<dyn CommandExecutor>) -> Self {
        Self {
            binary: binary.into(),
            env_allowlist: Vec::new(),
            extra_env: BTreeMap::new(),
            executor,
        }
    }

    /// Adds an explicit non-sensitive environment override for child processes.
    pub fn with_env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.extra_env.insert(key.into(), value.into());
        self
    }

    /// Builds verified CLI arguments for `agy -p --output-format json --json-schema <schema>`,
    /// enforcing the hard `--agent` prohibition.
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

        let schema_str = serde_json::to_string(&req.json_schema)?;
        let mut args = vec![
            "-p".to_string(),
            req.prompt.clone(),
            "--output-format".to_string(),
            "json".to_string(),
            "--json-schema".to_string(),
            schema_str,
        ];

        if let Some(model) = &req.model {
            args.push("--model".to_string());
            args.push(model.clone());
        }
        if let Some(effort) = &req.effort {
            args.push("--effort".to_string());
            args.push(effort.clone());
        }
        if req.sandbox {
            args.push("--sandbox".to_string());
        }
        if req.timeout_secs > 0 {
            args.push("--print-timeout".to_string());
            args.push(format!("{}s", req.timeout_secs));
        }
        for dir in &req.additional_dirs {
            args.push("--add-dir".to_string());
            args.push(dir.display().to_string());
        }
        args.extend(req.extra_args.iter().cloned());

        assert_no_agent_flag(&args)?;
        Ok(args)
    }

    /// Computes the scrubbed environment (`SCRUB_ENV`) passed to `agy -p`.
    pub fn build_scrubbed_env(&self) -> BTreeMap<String, String> {
        scrub_environment(std::env::vars(), &self.env_allowlist, &self.extra_env)
    }

    /// Executes `agy -p --output-format json --json-schema <schema>` and deserializes
    /// the constrained structured output into `T`.
    pub async fn run_structured<T: DeserializeOwned>(
        &self,
        req: &HeadlessEvalRequest,
    ) -> Result<HeadlessEvalResult<T>, AcpError> {
        let args = self.build_args(req)?;
        let env = self.build_scrubbed_env();
        let timeout = Duration::from_secs(if req.timeout_secs == 0 {
            120
        } else {
            req.timeout_secs
        });

        let output = self
            .executor
            .execute(&self.binary, &args, &env, req.working_dir.as_ref(), timeout)
            .await?;

        if output.exit_code != Some(0) {
            return Err(AcpError::HeadlessFailed {
                exit_code: output.exit_code,
                stderr: output.stderr,
            });
        }

        let raw_json: serde_json::Value = serde_json::from_str(output.stdout.trim())?;
        let usage = raw_json
            .get("usage")
            .and_then(|u| serde_json::from_value::<HeadlessUsage>(u.clone()).ok())
            .unwrap_or_default();

        // Support both wrapper (`{ "structured_output": ... }` / `{ "result": ... }`) and direct JSON.
        let payload_value = if let Some(structured) = raw_json
            .get("structured_output")
            .or_else(|| raw_json.get("structuredOutput"))
        {
            structured.clone()
        } else if let Some(result_field) = raw_json.get("result") {
            if let Some(s) = result_field.as_str() {
                serde_json::from_str(s)?
            } else {
                result_field.clone()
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
}

/// Recorded invocation captured by [`MockCommandExecutor`].
#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Clone)]
pub struct RecordedInvocation {
    pub binary: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub working_dir: Option<PathBuf>,
}

/// Deterministic mock [`CommandExecutor`] for testing [`HeadlessEvalRunner`].
#[cfg(any(test, feature = "test-support"))]
pub struct MockCommandExecutor {
    next_output: StdMutex<CommandOutput>,
    invocations: StdMutex<Vec<RecordedInvocation>>,
}

#[cfg(any(test, feature = "test-support"))]
impl MockCommandExecutor {
    pub fn with_stdout(stdout: impl Into<String>) -> Self {
        Self {
            next_output: StdMutex::new(CommandOutput {
                exit_code: Some(0),
                stdout: stdout.into(),
                stderr: String::new(),
            }),
            invocations: StdMutex::new(Vec::new()),
        }
    }

    pub fn with_failure(exit_code: i32, stderr: impl Into<String>) -> Self {
        Self {
            next_output: StdMutex::new(CommandOutput {
                exit_code: Some(exit_code),
                stdout: String::new(),
                stderr: stderr.into(),
            }),
            invocations: StdMutex::new(Vec::new()),
        }
    }

    pub fn invocations(&self) -> Vec<RecordedInvocation> {
        self.invocations
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

#[cfg(any(test, feature = "test-support"))]
#[async_trait]
impl CommandExecutor for MockCommandExecutor {
    async fn execute(
        &self,
        binary: &str,
        args: &[String],
        env: &BTreeMap<String, String>,
        working_dir: Option<&PathBuf>,
        _timeout: Duration,
    ) -> Result<CommandOutput, AcpError> {
        assert_no_agent_flag(args)?;
        self.invocations
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(RecordedInvocation {
                binary: binary.to_string(),
                args: args.to_vec(),
                env: env.clone(),
                working_dir: working_dir.cloned(),
            });
        Ok(self
            .next_output
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone())
    }
}
