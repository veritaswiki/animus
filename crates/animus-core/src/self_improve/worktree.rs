use std::collections::VecDeque;
use std::path::{Component, Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;

use crate::error::CoreError;
use crate::fs_util::ensure_private_dir;

pub(super) const MAX_WORKTREE_DIFF_BYTES: usize = 2 * 1024 * 1024;
pub(super) const MAX_SUBPROCESS_CAPTURE_BYTES: usize = 256 * 1024;
const MAX_DIFF_STDERR_BYTES: usize = 64 * 1024;
const GIT_OP_TIMEOUT: Duration = Duration::from_secs(60);
const GIT_CLEANUP_TIMEOUT: Duration = Duration::from_secs(15);
const SAFE_GIT_CONFIG_ARGS: [&str; 8] = [
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "protocol.ext.allow=never",
    "-c",
    "diff.external=",
];

pub(super) struct BoundedCommandOutput {
    pub(super) status: ExitStatus,
    pub(super) stdout: Vec<u8>,
    pub(super) stderr: Vec<u8>,
    #[allow(dead_code)]
    pub(super) stdout_truncated: bool,
    #[allow(dead_code)]
    pub(super) stderr_truncated: bool,
}

struct AbortGuard(Vec<tokio::task::AbortHandle>);

impl Drop for AbortGuard {
    fn drop(&mut self) {
        for handle in &self.0 {
            handle.abort();
        }
    }
}

pub(super) async fn read_bounded_tail<R: AsyncRead + Unpin>(
    mut reader: R,
    max_bytes: usize,
) -> std::io::Result<(Vec<u8>, bool)> {
    let mut ring = VecDeque::with_capacity(max_bytes.min(8192));
    let mut buf = [0u8; 8192];
    let mut truncated = false;
    loop {
        let n = reader.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        let Some(chunk) = buf.get(..n) else {
            break;
        };
        if max_bytes == 0 {
            truncated = true;
            continue;
        }
        if chunk.len() >= max_bytes {
            ring.clear();
            let start = chunk.len() - max_bytes;
            if let Some(tail) = chunk.get(start..) {
                ring.extend(tail.iter().copied());
            }
            truncated = true;
        } else {
            let overflow = ring
                .len()
                .saturating_add(chunk.len())
                .saturating_sub(max_bytes);
            if overflow > 0 {
                ring.drain(..overflow);
                truncated = true;
            }
            ring.extend(chunk.iter().copied());
        }
    }
    Ok((ring.into_iter().collect(), truncated))
}

pub(super) async fn run_command_bounded(
    cmd: &mut Command,
    timeout: Duration,
    max_bytes_per_stream: usize,
) -> std::io::Result<BoundedCommandOutput> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = cmd.spawn()?;
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let stdout_task = tokio::spawn(async move {
        match stdout_pipe {
            Some(pipe) => read_bounded_tail(pipe, max_bytes_per_stream).await,
            None => Ok((Vec::new(), false)),
        }
    });
    let stderr_task = tokio::spawn(async move {
        match stderr_pipe {
            Some(pipe) => read_bounded_tail(pipe, max_bytes_per_stream).await,
            None => Ok((Vec::new(), false)),
        }
    });

    let abort_guard = AbortGuard(vec![stdout_task.abort_handle(), stderr_task.abort_handle()]);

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

pub(super) struct IsolatedWorktree {
    pub(super) repo_root: Option<PathBuf>,
    pub(super) path: PathBuf,
    pub(super) is_git_worktree: bool,
}

pub(super) fn validate_worktree_segment(segment: &str) -> Result<(), CoreError> {
    if segment.is_empty()
        || segment == "."
        || segment == ".."
        || segment.starts_with('-')
        || segment.contains('/')
        || segment.contains('\\')
        || segment.contains('\0')
    {
        return Err(CoreError::MemoryError(format!(
            "invalid isolated worktree segment '{segment}'"
        )));
    }
    let mut components = Path::new(segment).components();
    if !matches!(
        (components.next(), components.next()),
        (Some(Component::Normal(_)), None)
    ) {
        return Err(CoreError::MemoryError(format!(
            "isolated worktree segment '{segment}' must be a single relative path component"
        )));
    }
    Ok(())
}

pub(super) fn validate_git_ref_name(name: &str, label: &str) -> Result<(), CoreError> {
    if name.is_empty()
        || name.starts_with('-')
        || name.contains('\0')
        || name.contains("..")
        || name.chars().any(char::is_whitespace)
    {
        return Err(CoreError::MemoryError(format!("invalid {label} '{name}'")));
    }
    Ok(())
}

fn hardened_git_command() -> Command {
    let mut cmd = Command::new("git");
    cmd.args(SAFE_GIT_CONFIG_ARGS)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    cmd
}

async fn read_capped_exact<R: AsyncRead + Unpin>(
    mut reader: R,
    max_bytes: usize,
) -> Result<Vec<u8>, CoreError> {
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = reader.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        let Some(chunk) = buf.get(..n) else {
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

impl IsolatedWorktree {
    pub(super) async fn cleanup(&self) {
        if self.is_git_worktree {
            if let Some(ref repo) = self.repo_root {
                let mut cmd = hardened_git_command();
                cmd.arg("-C")
                    .arg(repo)
                    .args(["worktree", "remove", "--force", "--"])
                    .arg(&self.path)
                    .stdout(Stdio::null())
                    .stderr(Stdio::null());
                let _ = tokio::time::timeout(GIT_CLEANUP_TIMEOUT, cmd.status()).await;
            }
        }
        if self.path.exists() {
            let _ = tokio::fs::remove_dir_all(&self.path).await;
        }
    }
}

pub(super) async fn prepare_isolated_worktree(
    workspace_root: Option<&Path>,
    worktrees_root: &Path,
    safe_run: &str,
    branch: &str,
) -> Result<IsolatedWorktree, CoreError> {
    validate_worktree_segment(safe_run)?;
    validate_git_ref_name(branch, "worktree branch")?;

    ensure_private_dir(worktrees_root)?;
    let wt_path = worktrees_root.join(safe_run);
    if wt_path.exists() {
        tokio::fs::remove_dir_all(&wt_path).await?;
    }

    if let Some(repo) = workspace_root {
        if repo.join(".git").exists() {
            let mut cmd = hardened_git_command();
            cmd.arg("-C")
                .arg(repo)
                .args(["worktree", "add", "-b", branch, "--"])
                .arg(&wt_path)
                .arg("HEAD");
            let status =
                run_command_bounded(&mut cmd, GIT_OP_TIMEOUT, MAX_SUBPROCESS_CAPTURE_BYTES)
                    .await
                    .map_err(|err| {
                        CoreError::MemoryError(format!(
                            "failed to create isolated git worktree '{}': {err}",
                            wt_path.display()
                        ))
                    })?;
            if !status.status.success() {
                return Err(CoreError::MemoryError(format!(
                    "failed to create isolated git worktree '{}': {}",
                    wt_path.display(),
                    String::from_utf8_lossy(&status.stderr).trim()
                )));
            }
            return Ok(IsolatedWorktree {
                repo_root: Some(repo.to_path_buf()),
                path: wt_path,
                is_git_worktree: true,
            });
        }
    }

    ensure_private_dir(&wt_path)?;
    Ok(IsolatedWorktree {
        repo_root: workspace_root.map(Path::to_path_buf),
        path: wt_path,
        is_git_worktree: false,
    })
}

pub(super) async fn collect_worktree_diff(
    worktree: &IsolatedWorktree,
    executor_diff: &str,
) -> Result<String, CoreError> {
    collect_worktree_diff_with_cap(worktree, executor_diff, MAX_WORKTREE_DIFF_BYTES).await
}

pub(super) async fn collect_worktree_diff_with_cap(
    worktree: &IsolatedWorktree,
    executor_diff: &str,
    max_diff_bytes: usize,
) -> Result<String, CoreError> {
    if worktree.is_git_worktree {
        let mut add_cmd = hardened_git_command();
        add_cmd.args(["add", "-A"]).current_dir(&worktree.path);
        let add_out =
            run_command_bounded(&mut add_cmd, GIT_OP_TIMEOUT, MAX_SUBPROCESS_CAPTURE_BYTES)
                .await
                .map_err(|err| CoreError::MemoryError(format!("git add -A failed: {err}")))?;
        if !add_out.status.success() {
            return Err(CoreError::MemoryError(format!(
                "git add -A failed: {}",
                String::from_utf8_lossy(&add_out.stderr).trim()
            )));
        }

        let mut diff_cmd = hardened_git_command();
        diff_cmd
            .args(["diff", "--cached", "--no-ext-diff"])
            .current_dir(&worktree.path)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = diff_cmd.spawn()?;
        let stdout_pipe = child.stdout.take();
        let stderr_pipe = child.stderr.take();

        let stdout_task = tokio::spawn(async move {
            match stdout_pipe {
                Some(pipe) => read_capped_exact(pipe, max_diff_bytes).await,
                None => Ok(Vec::new()),
            }
        });
        let stderr_task = tokio::spawn(async move {
            match stderr_pipe {
                Some(pipe) => read_bounded_tail(pipe, MAX_DIFF_STDERR_BYTES).await,
                None => Ok((Vec::new(), false)),
            }
        });
        let abort_guard = AbortGuard(vec![stdout_task.abort_handle(), stderr_task.abort_handle()]);

        let diff_fut = async {
            let out_res = stdout_task.await.map_err(|err| {
                CoreError::MemoryError(format!("git diff stdout reader failed: {err}"))
            })?;
            let stdout = match out_res {
                Ok(bytes) => bytes,
                Err(err) => {
                    let _ = child.kill().await;
                    return Err(err);
                }
            };
            let (status_res, err_res) = tokio::join!(child.wait(), stderr_task);
            let status = status_res?;
            let (stderr, _) = err_res.map_err(|err| {
                CoreError::MemoryError(format!("git diff stderr reader failed: {err}"))
            })??;
            if !status.success() {
                return Err(CoreError::MemoryError(format!(
                    "git diff --cached failed: {}",
                    String::from_utf8_lossy(&stderr).trim()
                )));
            }
            Ok::<Vec<u8>, CoreError>(stdout)
        };

        let diff_bytes = match tokio::time::timeout(GIT_OP_TIMEOUT, diff_fut).await {
            Ok(res) => res?,
            Err(_) => {
                drop(abort_guard);
                let _ = child.kill().await;
                return Err(CoreError::MemoryError(format!(
                    "git diff --cached timed out after {}s",
                    GIT_OP_TIMEOUT.as_secs()
                )));
            }
        };

        let git_diff = String::from_utf8_lossy(&diff_bytes).to_string();
        if !git_diff.trim().is_empty() {
            return Ok(git_diff);
        }
    }
    Ok(executor_diff.to_string())
}

pub(super) async fn commit_worktree_changes(
    worktree_path: &Path,
    message: &str,
) -> Result<(), CoreError> {
    if message.contains('\0') {
        return Err(CoreError::MemoryError(
            "commit message contains NUL byte".to_string(),
        ));
    }
    let mut cmd = hardened_git_command();
    cmd.args([
        "-c",
        "user.name=Animus Self-Improve",
        "-c",
        "user.email=evolve@example.com",
        "commit",
        "-m",
        message,
    ])
    .current_dir(worktree_path);

    let output = run_command_bounded(&mut cmd, GIT_OP_TIMEOUT, MAX_SUBPROCESS_CAPTURE_BYTES)
        .await
        .map_err(|err| CoreError::MemoryError(format!("git commit failed: {err}")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = if stderr.trim().is_empty() {
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        } else {
            stderr.trim().to_string()
        };
        return Err(CoreError::MemoryError(format!(
            "git commit failed: {detail}"
        )));
    }
    Ok(())
}
