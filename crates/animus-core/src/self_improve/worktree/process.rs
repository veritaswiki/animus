use std::collections::VecDeque;
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;
use tokio::task::JoinHandle;

use crate::error::CoreError;

pub(in crate::self_improve) const MAX_SUBPROCESS_CAPTURE_BYTES: usize = 256 * 1024;
pub(super) const GIT_OP_TIMEOUT: Duration = Duration::from_secs(60);
pub(super) const GIT_CLEANUP_TIMEOUT: Duration = Duration::from_secs(15);
pub(super) const SAFE_GIT_CONFIG_ARGS: [&str; 10] = [
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "protocol.ext.allow=never",
    "-c",
    "diff.external=",
    "-c",
    "commit.gpgsign=false",
];

#[allow(dead_code)]
pub(in crate::self_improve) struct BoundedCommandOutput {
    pub(in crate::self_improve) status: ExitStatus,
    pub(in crate::self_improve) stdout: Vec<u8>,
    pub(in crate::self_improve) stderr: Vec<u8>,
    pub(in crate::self_improve) stdout_truncated: bool,
    pub(in crate::self_improve) stderr_truncated: bool,
}

pub(super) struct AbortGuard(pub(super) [tokio::task::AbortHandle; 2]);

impl Drop for AbortGuard {
    fn drop(&mut self) {
        for handle in &self.0 {
            handle.abort();
        }
    }
}

pub(in crate::self_improve) async fn read_bounded_tail<R: AsyncRead + Unpin>(
    mut reader: R,
    max_bytes: usize,
) -> std::io::Result<(Vec<u8>, bool)> {
    let mut ring = VecDeque::with_capacity(max_bytes.min(8192));
    let mut buf = [0u8; 8192];
    let mut truncated = false;
    loop {
        let n = reader.read(&mut buf).await?;
        let Some(chunk) = buf.get(..n).filter(|c| !c.is_empty()) else {
            break;
        };
        if max_bytes == 0 {
            truncated = true;
            continue;
        }
        if chunk.len() >= max_bytes {
            truncated |= !ring.is_empty() || chunk.len() > max_bytes;
            ring.clear();
            if let Some(tail) = chunk.get(chunk.len() - max_bytes..) {
                ring.extend(tail);
            }
        } else {
            let overflow = ring
                .len()
                .saturating_add(chunk.len())
                .saturating_sub(max_bytes);
            if overflow > 0 {
                ring.drain(..overflow);
                truncated = true;
            }
            ring.extend(chunk);
        }
    }
    Ok((ring.into_iter().collect(), truncated))
}

pub(super) async fn read_capped_exact<R: AsyncRead + Unpin>(
    mut reader: R,
    max_bytes: usize,
) -> Result<Vec<u8>, CoreError> {
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = reader.read(&mut buf).await?;
        let Some(chunk) = buf.get(..n).filter(|c| !c.is_empty()) else {
            break;
        };
        if out.len().saturating_add(chunk.len()) > max_bytes {
            return Err(CoreError::MemoryError(format!(
                "git diff output exceeded maximum allowed size of {max_bytes} bytes"
            )));
        }
        out.extend_from_slice(chunk);
    }
    Ok(out)
}

pub(super) fn spawn_bounded_tail_reader<R: AsyncRead + Unpin + Send + 'static>(
    pipe: Option<R>,
    max_bytes: usize,
) -> JoinHandle<std::io::Result<(Vec<u8>, bool)>> {
    tokio::spawn(async move {
        match pipe {
            Some(pipe) => read_bounded_tail(pipe, max_bytes).await,
            None => Ok((Vec::new(), false)),
        }
    })
}

pub(in crate::self_improve) async fn run_command_bounded(
    cmd: &mut Command,
    timeout: Duration,
    max_bytes_per_stream: usize,
) -> std::io::Result<BoundedCommandOutput> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = cmd.spawn()?;
    let stdout_task = spawn_bounded_tail_reader(child.stdout.take(), max_bytes_per_stream);
    let stderr_task = spawn_bounded_tail_reader(child.stderr.take(), max_bytes_per_stream);
    let abort_guard = AbortGuard([stdout_task.abort_handle(), stderr_task.abort_handle()]);

    let wait_fut = async {
        let (status_res, out_res, err_res) = tokio::join!(child.wait(), stdout_task, stderr_task);
        let status = status_res?;
        let (stdout, stdout_truncated) = out_res
            .map_err(|err| std::io::Error::other(format!("stdout reader task failed: {err}")))??;
        let (stderr, stderr_truncated) = err_res
            .map_err(|err| std::io::Error::other(format!("stderr reader task failed: {err}")))??;
        Ok::<BoundedCommandOutput, std::io::Error>(BoundedCommandOutput {
            status,
            stdout,
            stderr,
            stdout_truncated,
            stderr_truncated,
        })
    };

    match tokio::time::timeout(timeout, wait_fut).await {
        Ok(res) => res,
        Err(_) => {
            drop(abort_guard);
            let _ = child.kill().await;
            Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                format!("subprocess timed out after {}s", timeout.as_secs()),
            ))
        }
    }
}

pub(super) fn hardened_git_command() -> Command {
    let mut cmd = Command::new("git");
    cmd.args(SAFE_GIT_CONFIG_ARGS)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::null())
        .kill_on_drop(true);
    cmd
}
