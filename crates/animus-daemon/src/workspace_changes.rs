//! Read-only Git workspace changes inspection endpoint (`GET /api/v1/workspace/changes`).
//!
//! Runs bounded, read-only `git` commands (`rev-parse`, `status --porcelain`, `diff --numstat`)
//! with `Stdio::null()` stdin and a 3-second timeout, returning a structured camelCase summary
//! or gracefully reporting `isGitRepo: false` outside a Git worktree.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Query, State};
use axum::Json;
use serde::{Deserialize, Serialize};
use tokio::process::Command;

use crate::state::DaemonState;

/// Hard wall-clock timeout per read-only `git` command.
const GIT_INSPECT_TIMEOUT: Duration = Duration::from_secs(3);

/// Maximum changed file records returned in a single workspace snapshot.
const MAX_REPORTED_FILES: usize = 500;

/// Optional query parameters for `GET /api/v1/workspace/changes`.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceChangesQuery {
    #[serde(default, alias = "session_id")]
    pub session_id: Option<String>,
    #[serde(default)]
    pub cwd: Option<String>,
}

/// Single file change entry returned inside [`WorkspaceChangesResponse`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFileChange {
    pub path: String,
    /// Normalized single-character status: `"M"` | `"A"` | `"D"` | `"?"`.
    pub status: String,
    pub additions: u32,
    pub deletions: u32,
}

/// Response body for `GET /api/v1/workspace/changes`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceChangesResponse {
    pub cwd: String,
    pub is_git_repo: bool,
    pub branch: String,
    pub files: Vec<WorkspaceFileChange>,
}

/// `GET /api/v1/workspace/changes` — inspects read-only Git branch and modified files for a session
/// or workspace directory.
pub async fn get_workspace_changes(
    State(state): State<Arc<DaemonState>>,
    Query(query): Query<WorkspaceChangesQuery>,
) -> Json<WorkspaceChangesResponse> {
    let cwd = resolve_target_cwd(&state, &query).await;
    Json(inspect_workspace_changes(&cwd).await)
}

async fn resolve_target_cwd(state: &DaemonState, query: &WorkspaceChangesQuery) -> String {
    if let Some(sid) = query
        .session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some(sess_cwd) = state
            .sessions
            .read()
            .await
            .get(sid)
            .map(|s| s.cwd.trim().to_string())
            .filter(|s| !s.is_empty() && s != ".")
        {
            return sess_cwd;
        }
    }
    if let Some(raw_cwd) = query
        .cwd
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != ".")
    {
        return raw_cwd.to_string();
    }
    std::env::current_dir()
        .ok()
        .filter(|p| p.is_dir())
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| ".".to_string())
}

/// Inspects `cwd` with read-only Git commands and returns a structured [`WorkspaceChangesResponse`].
pub async fn inspect_workspace_changes(cwd: &str) -> WorkspaceChangesResponse {
    let dir = PathBuf::from(cwd);
    if !dir.is_dir() {
        return non_git_response(cwd);
    }

    let is_inside = run_git_readonly(&dir, &["rev-parse", "--is-inside-work-tree"])
        .await
        .is_some_and(|out| out.trim() == "true");
    if !is_inside {
        return non_git_response(cwd);
    }

    let branch = match run_git_readonly(&dir, &["rev-parse", "--abbrev-ref", "HEAD"]).await {
        Some(out) if !out.trim().is_empty() => out.trim().to_string(),
        _ => run_git_readonly(&dir, &["symbolic-ref", "--short", "HEAD"])
            .await
            .map(|s| s.trim().to_string())
            .unwrap_or_default(),
    };

    let status_out = run_git_readonly(
        &dir,
        &["-c", "core.quotepath=false", "status", "--porcelain"],
    )
    .await
    .unwrap_or_default();
    let unstaged_numstat =
        run_git_readonly(&dir, &["-c", "core.quotepath=false", "diff", "--numstat"])
            .await
            .unwrap_or_default();
    let staged_numstat = run_git_readonly(
        &dir,
        &[
            "-c",
            "core.quotepath=false",
            "diff",
            "--cached",
            "--numstat",
        ],
    )
    .await
    .unwrap_or_default();

    let mut stats: BTreeMap<String, (u32, u32)> = BTreeMap::new();
    merge_numstat(&mut stats, &unstaged_numstat);
    merge_numstat(&mut stats, &staged_numstat);

    let mut files_map: BTreeMap<String, WorkspaceFileChange> = BTreeMap::new();
    for line in status_out.lines() {
        if let Some((path, status)) = parse_porcelain_line(line) {
            let (additions, deletions) = stats.get(&path).copied().unwrap_or((0, 0));
            files_map.insert(
                path.clone(),
                WorkspaceFileChange {
                    path,
                    status: status.to_string(),
                    additions,
                    deletions,
                },
            );
            if files_map.len() >= MAX_REPORTED_FILES {
                break;
            }
        }
    }

    WorkspaceChangesResponse {
        cwd: cwd.to_string(),
        is_git_repo: true,
        branch,
        files: files_map.into_values().collect(),
    }
}

fn non_git_response(cwd: &str) -> WorkspaceChangesResponse {
    WorkspaceChangesResponse {
        cwd: cwd.to_string(),
        is_git_repo: false,
        branch: String::new(),
        files: Vec::new(),
    }
}

async fn run_git_readonly(cwd: &Path, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new("git");
    cmd.arg("--no-optional-locks")
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let child = cmd.spawn().ok()?;
    let output = tokio::time::timeout(GIT_INSPECT_TIMEOUT, child.wait_with_output())
        .await
        .ok()?
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn parse_porcelain_line(line: &str) -> Option<(String, &'static str)> {
    if line.len() < 4 || !line.is_char_boundary(3) {
        return None;
    }
    let xy = line.get(..2)?;
    let raw_path = line.get(3..)?.trim();
    if raw_path.is_empty() {
        return None;
    }
    let path_str = if (xy.contains('R') || xy.contains('C')) && raw_path.contains(" -> ") {
        raw_path.rsplit(" -> ").next().unwrap_or(raw_path).trim()
    } else {
        raw_path
    };
    let clean_path = path_str.trim_matches('"').to_string();
    if clean_path.is_empty() {
        return None;
    }
    let status = if xy == "??" {
        "?"
    } else if xy.contains('D') {
        "D"
    } else if xy.contains('A') {
        "A"
    } else {
        "M"
    };
    Some((clean_path, status))
}

fn merge_numstat(stats: &mut BTreeMap<String, (u32, u32)>, raw: &str) {
    for line in raw.lines() {
        let mut parts = line.splitn(3, '\t');
        let Some(add_raw) = parts.next() else {
            continue;
        };
        let Some(del_raw) = parts.next() else {
            continue;
        };
        let Some(path_raw) = parts.next() else {
            continue;
        };
        let path = path_raw.trim().trim_matches('"').to_string();
        if path.is_empty() {
            continue;
        }
        let adds = add_raw.trim().parse::<u32>().unwrap_or(0);
        let dels = del_raw.trim().parse::<u32>().unwrap_or(0);
        let entry = stats.entry(path).or_insert((0, 0));
        entry.0 = entry.0.saturating_add(adds);
        entry.1 = entry.1.saturating_add(dels);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_porcelain_statuses_and_numstat_entries() {
        assert_eq!(
            parse_porcelain_line(" M src/main.rs"),
            Some(("src/main.rs".to_string(), "M"))
        );
        assert_eq!(
            parse_porcelain_line("A  src/new.rs"),
            Some(("src/new.rs".to_string(), "A"))
        );
        assert_eq!(
            parse_porcelain_line(" D src/old.rs"),
            Some(("src/old.rs".to_string(), "D"))
        );
        assert_eq!(
            parse_porcelain_line("?? notes.md"),
            Some(("notes.md".to_string(), "?"))
        );
        assert_eq!(
            parse_porcelain_line("R  old.rs -> new.rs"),
            Some(("new.rs".to_string(), "M"))
        );

        let mut stats = BTreeMap::new();
        merge_numstat(&mut stats, "12\t3\tsrc/main.rs\n-\t-\tlogo.png\n");
        merge_numstat(&mut stats, "4\t1\tsrc/main.rs\n");
        assert_eq!(stats.get("src/main.rs"), Some(&(16, 4)));
        assert_eq!(stats.get("logo.png"), Some(&(0, 0)));
    }
}
