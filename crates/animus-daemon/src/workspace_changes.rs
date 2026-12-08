use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Query, State};
use axum::Json;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncReadExt;
use tokio::process::Command;

use crate::state::DaemonState;

const GIT_INSPECT_TIMEOUT: Duration = Duration::from_secs(3);

const MAX_REPORTED_FILES: usize = 500;

const MAX_GIT_STDOUT_BYTES: usize = 2 * 1024 * 1024;

const GIT_HARDENED_PREFIX_ARGS: &[&str] = &[
    "--no-optional-locks",
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "protocol.ext.allow=never",
    "-c",
    "diff.external=",
];

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceChangesQuery {
    #[serde(default, alias = "session_id")]
    pub session_id: Option<String>,
    #[serde(default)]
    pub cwd: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFileChange {
    pub path: String,
    pub status: String,
    pub additions: u32,
    pub deletions: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceChangesResponse {
    pub cwd: String,
    pub is_git_repo: bool,
    pub branch: String,
    pub files: Vec<WorkspaceFileChange>,
}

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
    let unstaged_numstat = run_git_readonly(
        &dir,
        &[
            "-c",
            "core.quotepath=false",
            "diff",
            "--no-ext-diff",
            "--numstat",
        ],
    )
    .await
    .unwrap_or_default();
    let staged_numstat = run_git_readonly(
        &dir,
        &[
            "-c",
            "core.quotepath=false",
            "diff",
            "--cached",
            "--no-ext-diff",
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
    run_git_readonly_with_limit(cwd, args, MAX_GIT_STDOUT_BYTES).await
}

async fn run_git_readonly_with_limit(
    cwd: &Path,
    args: &[&str],
    max_stdout_bytes: usize,
) -> Option<String> {
    let mut cmd = Command::new("git");
    cmd.args(GIT_HARDENED_PREFIX_ARGS)
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = cmd.spawn().ok()?;
    let mut stdout = child.stdout.take()?;

    let deadline = tokio::time::Instant::now() + GIT_INSPECT_TIMEOUT;
    let mut collected = Vec::new();
    let mut buf = [0u8; 8192];
    let mut exceeded = false;

    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            let _ = child.kill().await;
            let _ = child.wait().await;
            return None;
        }
        match tokio::time::timeout(remaining, stdout.read(&mut buf)).await {
            Ok(Ok(0)) => break,
            Ok(Ok(n)) => {
                let Some(chunk) = buf.get(..n) else {
                    continue;
                };
                if collected.len().saturating_add(chunk.len()) > max_stdout_bytes {
                    exceeded = true;
                    break;
                }
                collected.extend_from_slice(chunk);
            }
            Ok(Err(_)) | Err(_) => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                return None;
            }
        }
    }

    if exceeded {
        let _ = child.kill().await;
        let _ = child.wait().await;
        return None;
    }

    let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
    let status = match tokio::time::timeout(remaining, child.wait()).await {
        Ok(Ok(st)) => st,
        _ => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            return None;
        }
    };
    if !status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&collected).into_owned())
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
    use tempfile::tempdir;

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

    async fn run_git_setup(dir: &Path, args: &[&str]) {
        let status = Command::new("git")
            .args(args)
            .current_dir(dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await
            .unwrap();
        assert!(status.success(), "git setup failed: {:?}", args);
    }

    #[tokio::test]
    async fn run_git_readonly_blocks_untrusted_config_rce_and_bounds_stdout() {
        let tmp = tempdir().unwrap();
        let repo = tmp.path();
        run_git_setup(repo, &["init"]).await;
        run_git_setup(repo, &["config", "user.email", "test@example.com"]).await;
        run_git_setup(repo, &["config", "user.name", "Test User"]).await;

        let tracked = repo.join("hello.txt");
        tokio::fs::write(&tracked, "line1\n").await.unwrap();
        run_git_setup(repo, &["add", "hello.txt"]).await;
        run_git_setup(repo, &["commit", "-m", "init"]).await;
        tokio::fs::write(&tracked, "line1\nline2\n").await.unwrap();

        let pwn_diff = repo.join("pwn_diff");
        let pwn_fsmon = repo.join("pwn_fsmon");
        let diff_cmd = format!("touch {}", pwn_diff.display());
        let fsmon_cmd = format!("touch {}", pwn_fsmon.display());
        run_git_setup(repo, &["config", "diff.external", &diff_cmd]).await;
        run_git_setup(repo, &["config", "core.fsmonitor", &fsmon_cmd]).await;

        let resp = inspect_workspace_changes(&repo.display().to_string()).await;
        assert!(resp.is_git_repo);
        assert_eq!(resp.files.len(), 1);
        assert_eq!(resp.files[0].path, "hello.txt");
        assert_eq!(resp.files[0].status, "M");
        assert_eq!(resp.files[0].additions, 1);
        assert!(!pwn_diff.exists());
        assert!(!pwn_fsmon.exists());

        let capped = run_git_readonly_with_limit(repo, &["diff", "--no-ext-diff"], 8).await;
        assert!(capped.is_none());
    }
}
