use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use async_trait::async_trait;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;

use crate::config::assert_no_agent_flag;
use crate::error::AcpError;

pub const MAX_HEADLESS_OUTPUT_BYTES: usize = 8 * 1024 * 1024;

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

pub(super) async fn read_bounded_stream<R: AsyncRead + Unpin>(
    stream: Option<R>,
    stream_name: &'static str,
    max_bytes: usize,
) -> Result<Vec<u8>, AcpError> {
    let Some(reader) = stream else {
        return Ok(Vec::new());
    };
    let limit = (max_bytes as u64).saturating_add(1);
    let mut buf = Vec::new();
    reader
        .take(limit)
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
            let (stdout_bytes, stderr_bytes) = tokio::try_join!(
                read_bounded_stream(stdout, "stdout", MAX_HEADLESS_OUTPUT_BYTES),
                read_bounded_stream(stderr, "stderr", MAX_HEADLESS_OUTPUT_BYTES),
            )?;
            let status = child
                .wait()
                .await
                .map_err(|err| AcpError::Transport(format!("headless wait error: {err}")))?;
            Ok::<_, AcpError>((status, stdout_bytes, stderr_bytes))
        };

        let outcome = match tokio::time::timeout(timeout, run_fut).await {
            Ok(inner) => inner,
            Err(_) => Err(AcpError::Timeout {
                operation: format!("{binary} -p"),
                timeout_ms: u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX),
            }),
        };

        match outcome {
            Ok((status, stdout_bytes, stderr_bytes)) => Ok(CommandOutput {
                exit_code: status.code(),
                stdout: String::from_utf8_lossy(&stdout_bytes).into_owned(),
                stderr: String::from_utf8_lossy(&stderr_bytes).into_owned(),
            }),
            Err(err) => {
                let _ = child.kill().await;
                let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
                Err(err)
            }
        }
    }
}
