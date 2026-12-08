use std::collections::BTreeMap;
use std::future::Future;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
#[cfg(any(test, feature = "test-support"))]
use std::sync::Mutex as StdMutex; // ASYNC-SYNC-OK: test-support mock only, lock dropped before await
use std::task::Poll;
use std::time::Duration;

use async_trait::async_trait;
use serde::de::{DeserializeOwned, Deserializer};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;

use crate::config::{assert_no_agent_flag, scrub_environment};
use crate::error::AcpError;
use crate::wire::{deserialize_object, extract_or_default};

pub const MAX_HEADLESS_OUTPUT_BYTES: usize = 8 * 1024 * 1024;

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
            timeout_secs: 120,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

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

async fn read_bounded_stream<R: AsyncRead + Unpin>(
    stream: Option<R>,
    stream_name: &'static str,
    max_bytes: usize,
) -> Result<Vec<u8>, AcpError> {
    let Some(reader) = stream else {
        return Ok(Vec::new());
    };
    let limit = (max_bytes as u64).saturating_add(1);
    let mut limited = reader.take(limit);
    let mut buf = Vec::new();
    limited
        .read_to_end(&mut buf)
        .await
        .map_err(|err| AcpError::Transport(format!("headless {stream_name} read error: {err}")))?;
    if buf.len() > max_bytes {
        return Err(AcpError::Transport(format!(
            "headless {stream_name} exceeded {max_bytes} byte limit"
        )));
    }
    Ok(buf)
}

async fn try_join2<F1, F2, T1, T2, E>(f1: F1, f2: F2) -> Result<(T1, T2), E>
where
    F1: Future<Output = Result<T1, E>>,
    F2: Future<Output = Result<T2, E>>,
{
    let mut f1 = std::pin::pin!(f1);
    let mut f2 = std::pin::pin!(f2);
    let mut r1: Option<T1> = None;
    let mut r2: Option<T2> = None;

    std::future::poll_fn(|cx| {
        if r1.is_none() {
            if let Poll::Ready(res) = f1.as_mut().poll(cx) {
                match res {
                    Ok(val) => r1 = Some(val),
                    Err(err) => return Poll::Ready(Err(err)),
                }
            }
        }
        if r2.is_none() {
            if let Poll::Ready(res) = f2.as_mut().poll(cx) {
                match res {
                    Ok(val) => r2 = Some(val),
                    Err(err) => return Poll::Ready(Err(err)),
                }
            }
        }
        if r1.is_some() && r2.is_some() {
            if let (Some(v1), Some(v2)) = (r1.take(), r2.take()) {
                return Poll::Ready(Ok((v1, v2)));
            }
        }
        Poll::Pending
    })
    .await
}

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

        let mut child = cmd.spawn().map_err(|err| {
            AcpError::Transport(format!("failed to spawn headless '{binary}': {err}"))
        })?;

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        let run_fut = async {
            let (stdout_bytes, stderr_bytes) = try_join2(
                read_bounded_stream(stdout, "stdout", MAX_HEADLESS_OUTPUT_BYTES),
                read_bounded_stream(stderr, "stderr", MAX_HEADLESS_OUTPUT_BYTES),
            )
            .await?;
            let status = child
                .wait()
                .await
                .map_err(|err| AcpError::Transport(format!("headless wait error: {err}")))?;
            Ok::<_, AcpError>((status, stdout_bytes, stderr_bytes))
        };

        match tokio::time::timeout(timeout, run_fut).await {
            Ok(Ok((status, stdout_bytes, stderr_bytes))) => Ok(CommandOutput {
                exit_code: status.code(),
                stdout: String::from_utf8_lossy(&stdout_bytes).into_owned(),
                stderr: String::from_utf8_lossy(&stderr_bytes).into_owned(),
            }),
            Ok(Err(err)) => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                Err(err)
            }
            Err(_) => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                Err(AcpError::Timeout {
                    operation: format!("{binary} -p"),
                    timeout_ms: timeout.as_millis() as u64,
                })
            }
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

    pub fn build_scrubbed_env(&self) -> BTreeMap<String, String> {
        scrub_environment(std::env::vars(), &self.env_allowlist, &self.extra_env)
    }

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

#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Clone)]
pub struct RecordedInvocation {
    pub binary: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub working_dir: Option<PathBuf>,
}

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

#[cfg(test)]
mod tests {
    use super::*;

    fn test_env() -> BTreeMap<String, String> {
        let mut env = BTreeMap::new();
        if let Some(path) = std::env::var_os("PATH") {
            env.insert("PATH".to_string(), path.to_string_lossy().into_owned());
        }
        env
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn tokio_command_executor_returns_normal_json_output_unchanged() {
        let exec = TokioCommandExecutor;
        let args = vec![
            "-c".to_string(),
            "printf '%s' '{\"verdict\":\"ok\",\"count\":3}'".to_string(),
        ];
        let output = exec
            .execute("/bin/sh", &args, &test_env(), None, Duration::from_secs(5))
            .await
            .expect("normal command should succeed");
        assert_eq!(output.exit_code, Some(0));
        let parsed: serde_json::Value =
            serde_json::from_str(&output.stdout).expect("stdout must be valid json");
        assert_eq!(parsed["verdict"], "ok");
        assert_eq!(parsed["count"], 3);
        assert!(output.stderr.is_empty());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn tokio_command_executor_rejects_oversized_stdout_and_stderr() {
        let exec = TokioCommandExecutor;
        let env = test_env();

        let stdout_args = vec![
            "-c".to_string(),
            "dd if=/dev/zero bs=65536 count=144 2>/dev/null".to_string(),
        ];
        let stdout_err = exec
            .execute("/bin/sh", &stdout_args, &env, None, Duration::from_secs(10))
            .await
            .expect_err("oversized stdout must be rejected");
        assert!(matches!(
            stdout_err,
            AcpError::Transport(ref msg) if msg.contains("stdout")
        ));

        let stderr_args = vec![
            "-c".to_string(),
            "dd if=/dev/zero bs=65536 count=144 1>&2 2>/dev/null".to_string(),
        ];
        let stderr_err = exec
            .execute("/bin/sh", &stderr_args, &env, None, Duration::from_secs(10))
            .await
            .expect_err("oversized stderr must be rejected");
        assert!(matches!(
            stderr_err,
            AcpError::Transport(ref msg) if msg.contains("stderr")
        ));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn tokio_command_executor_kills_child_on_timeout() {
        let exec = TokioCommandExecutor;
        let args = vec!["-c".to_string(), "sleep 5".to_string()];
        let err = exec
            .execute(
                "/bin/sh",
                &args,
                &test_env(),
                None,
                Duration::from_millis(50),
            )
            .await
            .expect_err("sleeping command must time out");
        assert!(matches!(err, AcpError::Timeout { .. }));
    }
}
