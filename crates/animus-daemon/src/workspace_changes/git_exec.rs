use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::AsyncReadExt;
use tokio::process::{Child, ChildStdout, Command};

pub(super) const GIT_INSPECT_TIMEOUT: Duration = Duration::from_secs(3);
pub(super) const MAX_GIT_STDOUT_BYTES: usize = 2 * 1024 * 1024;

pub(super) const GIT_HARDENED_PREFIX_ARGS: &[&str] = &[
    "--no-optional-locks",
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "protocol.ext.allow=never",
    "-c",
    "diff.external=",
    "-c",
    "core.quotepath=false",
];

async fn terminate_child(child: &mut Child) -> Option<String> {
    let _ = child.kill().await;
    let _ = child.wait().await;
    None
}

async fn read_bounded_stdout(mut stdout: ChildStdout, max_bytes: usize) -> Option<Vec<u8>> {
    let mut collected = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = stdout.read(&mut buf).await.ok()?;
        if n == 0 {
            return Some(collected);
        }
        let chunk = buf.get(..n)?;
        if collected.len().saturating_add(chunk.len()) > max_bytes {
            return None;
        }
        collected.extend_from_slice(chunk);
    }
}

pub(super) async fn run_git_readonly(cwd: &Path, args: &[&str]) -> Option<String> {
    run_git_readonly_with_limit(cwd, args, MAX_GIT_STDOUT_BYTES).await
}

pub(super) async fn run_git_readonly_with_limit(
    cwd: &Path,
    args: &[&str],
    max_stdout_bytes: usize,
) -> Option<String> {
    let mut child = Command::new("git")
        .args(GIT_HARDENED_PREFIX_ARGS)
        .args(args)
        .current_dir(cwd)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()?;
    let Some(stdout) = child.stdout.take() else {
        return terminate_child(&mut child).await;
    };

    let outcome = tokio::time::timeout(GIT_INSPECT_TIMEOUT, async {
        let bytes = read_bounded_stdout(stdout, max_stdout_bytes).await?;
        let status = child.wait().await.ok()?;
        status
            .success()
            .then(|| String::from_utf8_lossy(&bytes).into_owned())
    })
    .await;

    match outcome {
        Ok(Some(text)) => Some(text),
        _ => terminate_child(&mut child).await,
    }
}
