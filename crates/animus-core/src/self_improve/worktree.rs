//! Isolated git worktree (or private scratch directory) lifecycle helpers for self-improvement runs.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::process::Command;

use crate::error::CoreError;
use crate::fs_util::ensure_private_dir;

pub(super) struct IsolatedWorktree {
    pub(super) repo_root: Option<PathBuf>,
    pub(super) path: PathBuf,
    pub(super) is_git_worktree: bool,
}

impl IsolatedWorktree {
    pub(super) async fn cleanup(&self) {
        if self.is_git_worktree {
            if let Some(ref repo) = self.repo_root {
                let _ = Command::new("git")
                    .args([
                        "-C",
                        &repo.display().to_string(),
                        "worktree",
                        "remove",
                        "--force",
                        &self.path.display().to_string(),
                    ])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .await;
            }
        }
        if self.path.exists() {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

pub(super) async fn prepare_isolated_worktree(
    workspace_root: Option<&Path>,
    worktrees_root: &Path,
    safe_run: &str,
    branch: &str,
) -> Result<IsolatedWorktree, CoreError> {
    ensure_private_dir(worktrees_root)?;
    let wt_path = worktrees_root.join(safe_run);
    if wt_path.exists() {
        fs::remove_dir_all(&wt_path)?;
    }

    if let Some(repo) = workspace_root {
        if repo.join(".git").exists() {
            let status = Command::new("git")
                .args([
                    "-C",
                    &repo.display().to_string(),
                    "worktree",
                    "add",
                    "-b",
                    branch,
                    &wt_path.display().to_string(),
                    "HEAD",
                ])
                .stdin(Stdio::null())
                .output()
                .await?;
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
    if worktree.is_git_worktree {
        let _ = Command::new("git")
            .args(["add", "-A"])
            .current_dir(&worktree.path)
            .stdin(Stdio::null())
            .output()
            .await?;
        let diff_out = Command::new("git")
            .args(["diff", "--cached"])
            .current_dir(&worktree.path)
            .stdin(Stdio::null())
            .output()
            .await?;
        let git_diff = String::from_utf8_lossy(&diff_out.stdout).to_string();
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
    let _ = Command::new("git")
        .args([
            "-c",
            "user.name=Animus Self-Improve",
            "-c",
            "user.email=evolve@example.com",
            "commit",
            "-m",
            message,
        ])
        .current_dir(worktree_path)
        .stdin(Stdio::null())
        .output()
        .await?;
    Ok(())
}
