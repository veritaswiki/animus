use std::collections::{BTreeMap, VecDeque};
use std::process::Stdio;
use std::time::Duration;

use animus_protocol::security::scrub_env;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;
use tokio::sync::watch;

use super::runner::wait_for_cancel;
use crate::error::DaemonError;

pub(super) const VERIFY_COMMAND_TIMEOUT: Duration = Duration::from_secs(120);
pub(super) const MAX_VERIFY_TAIL_BYTES: usize = 4096;
const MAX_VERIFY_CAPTURE_BYTES: usize = 256 * 1024;
const VERIFY_PIPE_DRAIN_TIMEOUT: Duration = Duration::from_secs(2);

pub(super) struct VerifyCommandOutput {
    pub(super) exit_code: Option<i32>,
    pub(super) tail: String,
}

pub(super) enum VerifyCommandOutcome {
    Completed(VerifyCommandOutput),
    Cancelled,
}

struct VerifyReaderGuard([Option<tokio::task::AbortHandle>; 2]);

impl VerifyReaderGuard {
    fn abort_all(&mut self) {
        for slot in &mut self.0 {
            if let Some(h) = slot.take() {
                h.abort();
            }
        }
    }
}

impl Drop for VerifyReaderGuard {
    fn drop(&mut self) {
        self.abort_all();
    }
}

fn spawn_bounded_tail_reader<R: AsyncRead + Unpin + Send + 'static>(
    mut reader: R,
    max_bytes: usize,
) -> tokio::task::JoinHandle<Vec<u8>> {
    tokio::spawn(async move {
        let mut buf = [0u8; 8192];
        let mut ring: VecDeque<u8> = VecDeque::with_capacity(max_bytes.min(16_384));
        while let Ok(n) = reader.read(&mut buf).await {
            let Some(chunk) = buf.get(..n).filter(|c| !c.is_empty()) else {
                break;
            };
            if chunk.len() >= max_bytes {
                ring.clear();
                if let Some(tail) = chunk.get(chunk.len().saturating_sub(max_bytes)..) {
                    ring.extend(tail.iter().copied());
                }
            } else {
                let excess = ring
                    .len()
                    .saturating_add(chunk.len())
                    .saturating_sub(max_bytes);
                if excess > 0 {
                    ring.drain(..excess);
                }
                ring.extend(chunk.iter().copied());
            }
        }
        ring.into_iter().collect()
    })
}

pub(super) async fn run_verify_command(
    cmd_str: &str,
    cwd: &str,
    cancel_rx: &mut watch::Receiver<bool>,
) -> Result<VerifyCommandOutcome, DaemonError> {
    if *cancel_rx.borrow() {
        return Ok(VerifyCommandOutcome::Cancelled);
    }
    let env_map = scrub_env(std::env::vars(), &[] as &[&str], &BTreeMap::new());
    let mut cmd = Command::new("sh");
    cmd.arg("-c")
        .arg(cmd_str)
        .env_clear()
        .envs(env_map)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let trimmed = cwd.trim();
    if !trimmed.is_empty() && tokio::fs::metadata(trimmed).await.is_ok_and(|m| m.is_dir()) {
        cmd.current_dir(trimmed);
    }

    let mut child = cmd.spawn().map_err(|e| {
        DaemonError::Internal(format!("failed to spawn verify command '{cmd_str}': {e}"))
    })?;
    let stdout_h = child
        .stdout
        .take()
        .map(|p| spawn_bounded_tail_reader(p, MAX_VERIFY_CAPTURE_BYTES));
    let stderr_h = child
        .stderr
        .take()
        .map(|p| spawn_bounded_tail_reader(p, MAX_VERIFY_CAPTURE_BYTES));
    let mut guard = VerifyReaderGuard([
        stdout_h.as_ref().map(tokio::task::JoinHandle::abort_handle),
        stderr_h.as_ref().map(tokio::task::JoinHandle::abort_handle),
    ]);

    let wait_status = tokio::select! {
        biased;
        _ = wait_for_cancel(cancel_rx) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            guard.abort_all();
            return Ok(VerifyCommandOutcome::Cancelled);
        }
        _ = tokio::time::sleep(VERIFY_COMMAND_TIMEOUT) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            guard.abort_all();
            return Err(DaemonError::Internal(format!(
                "verify command timed out after {}s",
                VERIFY_COMMAND_TIMEOUT.as_secs()
            )));
        }
        res = child.wait() => res.map_err(|e| {
            guard.abort_all();
            DaemonError::Internal(format!("verify command wait failed: {e}"))
        })?,
    };

    let out_b = drain_verify_pipe(stdout_h, &mut guard.0[0]).await;
    let err_b = drain_verify_pipe(stderr_h, &mut guard.0[1]).await;
    let (so, se) = (
        String::from_utf8_lossy(&out_b),
        String::from_utf8_lossy(&err_b),
    );
    let combined = match (so.trim(), se.trim()) {
        ("", "") => String::new(),
        (a, "") => a.to_string(),
        ("", b) => b.to_string(),
        (a, b) => format!("{a}\n{b}"),
    };
    Ok(VerifyCommandOutcome::Completed(VerifyCommandOutput {
        exit_code: wait_status.code(),
        tail: tail_utf8_bytes(&combined, MAX_VERIFY_TAIL_BYTES),
    }))
}

async fn drain_verify_pipe(
    handle: Option<tokio::task::JoinHandle<Vec<u8>>>,
    abort_slot: &mut Option<tokio::task::AbortHandle>,
) -> Vec<u8> {
    let bytes = match handle {
        Some(h) => match tokio::time::timeout(VERIFY_PIPE_DRAIN_TIMEOUT, h).await {
            Ok(Ok(data)) => data,
            _ => {
                if let Some(a) = abort_slot.take() {
                    a.abort();
                }
                Vec::new()
            }
        },
        None => Vec::new(),
    };
    *abort_slot = None;
    bytes
}

pub(super) fn tail_utf8_bytes(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_string();
    }
    let mut start = text.len().saturating_sub(max_bytes);
    while start < text.len() && !text.is_char_boundary(start) {
        start += 1;
    }
    text.get(start..).unwrap_or("").to_string()
}
