mod process;
#[cfg(test)]
mod tests;

use std::path::{Component, Path, PathBuf};
use std::process::Stdio;

use tokio::process::Command;

use crate::error::CoreError;
use crate::fs_util::ensure_private_dir;

use process::{
    hardened_git_command, read_capped_exact, spawn_bounded_tail_reader, AbortGuard,
    GIT_CLEANUP_TIMEOUT, GIT_OP_TIMEOUT,
};

pub(super) use process::{run_command_bounded, MAX_SUBPROCESS_CAPTURE_BYTES};

pub(super) const MAX_WORKTREE_DIFF_BYTES: usize = 2 * 1024 * 1024;
const MAX_DIFF_STDERR_BYTES: usize = 64 * 1024;

pub(super) struct IsolatedWorktree {
    pub(super) repo_root: Option<PathBuf>,
    pub(super) path: PathBuf,
    pub(super) is_git_worktree: bool,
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

pub(super) fn validate_worktree_segment(segment: &str) -> Result<(), CoreError> {
    let mut components = Path::new(segment).components();
    let single_normal = matches!(
        (components.next(), components.next()),
        (Some(Component::Normal(_)), None)
    );
    if !single_normal
        || matches!(segment, "." | ".." | ".git")
        || segment.starts_with('-')
        || segment.contains(['/', '\\'])
        || segment.chars().any(char::is_control)
    {
        return Err(CoreError::MemoryError(format!(
            "invalid isolated worktree segment '{segment}'"
        )));
    }
    Ok(())
}

pub(super) fn validate_git_ref_name(name: &str, label: &str) -> Result<(), CoreError> {
    if name.is_empty()
        || name == "@"
        || name.starts_with(['-', '/', '.'])
        || name.ends_with(['/', '.'])
        || name.ends_with(".lock")
        || name.contains("..")
        || name.contains("//")
        || name.contains("/.")
        || name.contains("@{")
        || name.chars().any(|c| {
            c.is_control()
                || c.is_whitespace()
                || matches!(c, '~' | '^' | ':' | '?' | '*' | '[' | '\\')
        })
    {
        return Err(CoreError::MemoryError(format!("invalid {label} '{name}'")));
    }
    Ok(())
}

async fn run_git_checked(cmd: &mut Command, context: &str) -> Result<(), CoreError> {
    let output = run_command_bounded(cmd, GIT_OP_TIMEOUT, MAX_SUBPROCESS_CAPTURE_BYTES)
        .await
        .map_err(|err| CoreError::MemoryError(format!("{context}: {err}")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = if stderr.trim().is_empty() {
            String::from_utf8_lossy(&output.stdout)
        } else {
            stderr
        };
        return Err(CoreError::MemoryError(format!(
            "{context}: {}",
            detail.trim()
        )));
    }
    Ok(())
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

    let is_git_worktree = if let Some(repo) = workspace_root.filter(|r| r.join(".git").exists()) {
        let mut cmd = hardened_git_command();
        cmd.arg("-C")
            .arg(repo)
            .args(["worktree", "add", "-b", branch, "--"])
            .arg(&wt_path)
            .arg("HEAD");
        let context = format!(
            "failed to create isolated git worktree '{}'",
            wt_path.display()
        );
        run_git_checked(&mut cmd, &context).await?;
        true
    } else {
        ensure_private_dir(&wt_path)?;
        false
    };
    Ok(IsolatedWorktree {
        repo_root: workspace_root.map(Path::to_path_buf),
        path: wt_path,
        is_git_worktree,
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
        run_git_checked(&mut add_cmd, "git add -A failed").await?;

        let mut diff_cmd = hardened_git_command();
        diff_cmd
            .args(["diff", "--cached", "--no-ext-diff"])
            .current_dir(&worktree.path)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = diff_cmd.spawn()?;
        let stdout_pipe = child.stdout.take();
        let stdout_task = tokio::spawn(async move {
            match stdout_pipe {
                Some(pipe) => read_capped_exact(pipe, max_diff_bytes).await,
                None => Ok(Vec::new()),
            }
        });
        let stderr_task = spawn_bounded_tail_reader(child.stderr.take(), MAX_DIFF_STDERR_BYTES);
        let abort_guard = AbortGuard([stdout_task.abort_handle(), stderr_task.abort_handle()]);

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
    if executor_diff.len() > max_diff_bytes {
        return Err(CoreError::MemoryError(format!(
            "executor diff exceeded maximum allowed size of {max_diff_bytes} bytes"
        )));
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

    run_git_checked(&mut cmd, "git commit failed").await
}
