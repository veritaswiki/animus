//! `animus goal` CLI subcommand driving autonomous multi-turn ACP execution loops
//! via `POST /api/v1/sessions/{id}/goal`.

use std::path::PathBuf;
use std::time::Duration;

use animus_protocol::{
    AcpPermissionPolicy, AcpProviderKind, ChannelSpec, GoalRunRequest, GoalRunResult,
    DEFAULT_GOAL_MAX_TURNS,
};
use anyhow::{bail, Context, Result};
use clap::Args;
use serde::Deserialize;

use crate::cmd::daemon_client::DaemonControlClient;

/// Long-running HTTP/UDS request ceiling for multi-turn autonomous goal loops (30 min).
const GOAL_REQUEST_TIMEOUT: Duration = Duration::from_secs(1800);

#[derive(Debug, Args)]
pub struct GoalArgs {
    /// Natural-language engineering goal or task description.
    pub goal: String,

    /// Workspace directory where the agent executes and runs verification commands.
    #[arg(long)]
    pub cwd: Option<PathBuf>,

    /// Verification shell command run after each turn (goal completes when exit code is 0).
    #[arg(long)]
    pub verify: Option<String>,

    /// Maximum autonomous turns before halting (default 6).
    #[arg(long, default_value_t = DEFAULT_GOAL_MAX_TURNS)]
    pub max_turns: u32,

    /// ACP permission policy (`approval-required`, `auto-accept-edits`, or `full-access`).
    #[arg(long)]
    pub permission_policy: Option<String>,

    #[arg(long)]
    pub provider: Option<String>,

    #[arg(long)]
    pub model_tier: Option<String>,

    #[arg(long)]
    pub model: Option<String>,

    #[arg(long)]
    pub reasoning_effort: Option<String>,

    #[arg(long)]
    pub session: Option<String>,
}

#[derive(Debug, Deserialize)]
struct CreatedSessionResp {
    session_id: String,
}

pub async fn run(spec: &ChannelSpec, args: GoalArgs, json: bool) -> Result<()> {
    let permission_policy = match args.permission_policy.as_deref() {
        Some(raw) => Some(
            AcpPermissionPolicy::parse(raw)
                .map_err(|err| anyhow::anyhow!("invalid --permission-policy: {err}"))?,
        ),
        None => None,
    };
    let provider = match args.provider.as_deref() {
        Some(raw) => Some(
            AcpProviderKind::parse(raw)
                .map_err(|err| anyhow::anyhow!("invalid --provider: {err}"))?,
        ),
        None => None,
    };

    let cwd_str = match args.cwd {
        Some(path) => Some(path.display().to_string()),
        None => std::env::current_dir()
            .ok()
            .map(|p| p.display().to_string()),
    };

    let client = DaemonControlClient::from_spec(spec)?;

    let session_id = match args.session {
        Some(existing) if !existing.trim().is_empty() => existing.trim().to_string(),
        _ => {
            let create_body = serde_json::json!({
                "cwd": cwd_str,
            });
            let created: CreatedSessionResp = client
                .post_json("/api/v1/sessions", &create_body)
                .await
                .context("failed to create daemon session for `animus goal`")?;
            created.session_id
        }
    };

    let req = GoalRunRequest {
        goal: args.goal,
        cwd: cwd_str,
        verify_command: args.verify,
        max_turns: args.max_turns,
        permission_policy,
        provider,
        model_tier: args.model_tier,
        model: args.model,
        reasoning_effort: args.reasoning_effort,
    };

    let path = format!("/api/v1/sessions/{session_id}/goal");
    let result: GoalRunResult = client
        .post_json_with_timeout(&path, &req, GOAL_REQUEST_TIMEOUT)
        .await?;

    if json {
        println!("{}", serde_json::to_string_pretty(&result)?);
    } else {
        println!(
            "Goal {} [{}] (session={}, turns={}, verified={}, duration={}ms)",
            result.goal_id,
            result.status,
            result.session_id,
            result.turns_executed,
            result.verification_passed,
            result.duration_ms
        );
        for log in &result.turn_logs {
            let verify_note = match log.verification_exit_code {
                Some(code) => format!("verify_exit={code}"),
                None => format!("verified={}", log.verification_passed),
            };
            println!(
                "  turn {}: stop={} {} ({}ms) - {}",
                log.turn, log.stop_reason, verify_note, log.duration_ms, log.response_summary
            );
        }
        println!("Summary: {}", result.final_summary);
    }

    if result.status != "completed" {
        bail!(
            "autonomous goal '{}' ended with status '{}' after {} turn(s)",
            result.goal_id,
            result.status,
            result.turns_executed
        );
    }
    Ok(())
}
