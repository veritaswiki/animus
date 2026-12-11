mod git_exec;
mod parser;
#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::{Query, State};
use axum::Json;
use serde::{Deserialize, Serialize};

use crate::state::DaemonState;

use self::git_exec::run_git_readonly;
use self::parser::{build_workspace_changes, MAX_REPORTED_FILES};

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

    let (branch, status_out, unstaged_numstat, staged_numstat) = tokio::join!(
        detect_branch(&dir),
        run_git_readonly(&dir, &["status", "--porcelain"]),
        run_git_readonly(&dir, &["diff", "--no-ext-diff", "--numstat"]),
        run_git_readonly(&dir, &["diff", "--cached", "--no-ext-diff", "--numstat"]),
    );

    let files = build_workspace_changes(
        status_out.as_deref().unwrap_or(""),
        unstaged_numstat.as_deref().unwrap_or(""),
        staged_numstat.as_deref().unwrap_or(""),
        MAX_REPORTED_FILES,
    );

    WorkspaceChangesResponse {
        cwd: cwd.to_string(),
        is_git_repo: true,
        branch,
        files,
    }
}

async fn detect_branch(dir: &PathBuf) -> String {
    match run_git_readonly(dir, &["rev-parse", "--abbrev-ref", "HEAD"]).await {
        Some(out) if !out.trim().is_empty() => out.trim().to_string(),
        _ => run_git_readonly(dir, &["symbolic-ref", "--short", "HEAD"])
            .await
            .map(|s| s.trim().to_string())
            .unwrap_or_default(),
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
