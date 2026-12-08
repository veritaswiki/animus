//! Autonomous multi-turn goal execution loop (`POST /api/v1/sessions/{id}/goal`).
//!
//! Drives a persistent ACP session across `1..=max_turns` iterations:
//! 1. Dispatches the goal + verification criteria with real-time SSE streaming.
//! 2. Executes optional `verify_command` inside `cwd` under `SCRUB_ENV`.
//! 3. If verification passes (`exit == 0`), finishes with `status: "completed"` and records
//!    an `AttributionVerdict::Attributed` causal memory edge in Layer 2 `CausalGraphStore`.
//! 4. If verification fails and turns remain, feeds the real failure exit code & output tail back
//!    into the SAME persistent ACP session until verified, cancelled, or `max_turns_reached`.

use std::collections::BTreeMap;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use animus_core::context::{JournalAuthor, JournalEntryKind};
use animus_protocol::security::{scrub_env, truncate_utf8_bytes};
use animus_protocol::{
    AcpPermissionPolicy, AcpProviderKind, AttributionVerdict, GoalRunRequest, GoalRunResult,
    GoalTurnLog, LearningEdge,
};
use axum::extract::{Path, State};
use axum::Json;
use chrono::Utc;
use tokio::process::Command;
use tokio::sync::watch;
use uuid::Uuid;

use crate::acp_session::{execute_external_provider_turn_with_options, execute_live_acp_turn};
use crate::error::DaemonError;
use crate::openai_compat::OpenAiCompatTurnOptions;
use crate::state::{DaemonState, SessionMessage};

/// Maximum allowed autonomous turns per goal request (hard safety breaker).
pub const MAX_GOAL_TURNS: u32 = 50;

/// Maximum wall-clock timeout for a single `verify_command` invocation.
const VERIFY_COMMAND_TIMEOUT: Duration = Duration::from_secs(120);

/// Maximum UTF-8 byte length kept for captured verification stdout/stderr tails.
const MAX_VERIFY_TAIL_BYTES: usize = 4096;

/// `POST /api/v1/sessions/{id}/goal` — executes a real multi-turn autonomous goal loop.
pub async fn post_session_goal(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Json(req): Json<GoalRunRequest>,
) -> Result<Json<GoalRunResult>, DaemonError> {
    let result = execute_autonomous_goal(&state, &id, req).await?;
    Ok(Json(result))
}

/// Executes an autonomous multi-turn goal loop bound to an existing Animus `session_id`.
pub async fn execute_autonomous_goal(
    state: &Arc<DaemonState>,
    session_id: &str,
    req: GoalRunRequest,
) -> Result<GoalRunResult, DaemonError> {
    let goal_text = req.goal.trim();
    if goal_text.is_empty() {
        return Err(DaemonError::BadRequest("goal cannot be empty".to_string()));
    }
    if req.max_turns == 0 || req.max_turns > MAX_GOAL_TURNS {
        return Err(DaemonError::BadRequest(format!(
            "maxTurns must be between 1 and {MAX_GOAL_TURNS}, got {}",
            req.max_turns
        )));
    }

    let (cwd, provider) = {
        let mut sessions = state.sessions.write().await;
        let sess = sessions
            .get_mut(session_id)
            .ok_or_else(|| DaemonError::NotFound(format!("session '{session_id}' not found")))?;
        if let Some(ref custom_cwd) = req.cwd {
            let trimmed = custom_cwd.trim();
            if !trimmed.is_empty() {
                sess.cwd = trimmed.to_string();
            }
        }
        if let Some(p) = req.provider {
            sess.provider = p;
        }
        sess.updated_at = Utc::now();
        (sess.cwd.clone(), sess.provider)
    };

    let goal_id = format!("goal-{}", Uuid::new_v4().simple());
    let started = Instant::now();
    let verify_cmd = req
        .verify_command
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    // Apply optional per-run permission policy override and restore on exit.
    let prev_policy: Option<AcpPermissionPolicy> = if let Some(policy) = req.permission_policy {
        state
            .replace_session_permission_policy(session_id, Some(policy))
            .await
    } else {
        None
    };

    let (cancel_tx, mut cancel_rx) = watch::channel(false);
    {
        let mut cancels = state.active_goal_cancels.write().await;
        cancels.insert(session_id.to_string(), cancel_tx);
    }

    let openai_options = OpenAiCompatTurnOptions {
        model_tier: req.model_tier.clone(),
        model: req.model.clone(),
        reasoning_effort: req.reasoning_effort.clone(),
        permission_policy: req.permission_policy,
    };

    let loop_outcome = run_goal_turns(
        state,
        session_id,
        &goal_id,
        goal_text,
        &cwd,
        provider,
        verify_cmd.as_deref(),
        req.max_turns,
        &openai_options,
        &mut cancel_rx,
    )
    .await;

    // Cleanup cancel handle & restore permission policy regardless of outcome.
    {
        let mut cancels = state.active_goal_cancels.write().await;
        cancels.remove(session_id);
    }
    if req.permission_policy.is_some() {
        let _ = state
            .replace_session_permission_policy(session_id, prev_policy)
            .await;
    }

    let mut result = loop_outcome?;
    result.duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);

    if result.status == "completed" {
        record_goal_causal_memory(state, goal_text, verify_cmd.as_deref(), &result).await;
    }

    Ok(result)
}

#[allow(clippy::too_many_arguments)]
async fn run_goal_turns(
    state: &Arc<DaemonState>,
    session_id: &str,
    goal_id: &str,
    goal_text: &str,
    cwd: &str,
    provider: AcpProviderKind,
    verify_cmd: Option<&str>,
    max_turns: u32,
    openai_options: &OpenAiCompatTurnOptions,
    cancel_rx: &mut watch::Receiver<bool>,
) -> Result<GoalRunResult, DaemonError> {
    let mut turn_logs = Vec::new();
    let mut status = "max_turns_reached".to_string();
    let mut verification_passed = false;
    let mut last_exit_code: Option<i32> = None;
    let mut last_tail: Option<String> = None;
    let mut final_summary = String::new();

    for iter_idx in 1..=max_turns {
        if *cancel_rx.borrow() {
            status = "cancelled".to_string();
            if final_summary.is_empty() {
                final_summary = "Goal execution cancelled before next turn".to_string();
            }
            break;
        }

        let turn_started = Instant::now();
        let prompt = build_turn_prompt(
            goal_text,
            verify_cmd,
            iter_idx,
            max_turns,
            last_exit_code,
            last_tail.as_deref(),
        );

        let session_turn = {
            let mut sessions = state.sessions.write().await;
            let sess = sessions.get_mut(session_id).ok_or_else(|| {
                DaemonError::NotFound(format!("session '{session_id}' not found"))
            })?;
            sess.turn = sess.turn.saturating_add(1);
            sess.ui_emitted = false;
            sess.updated_at = Utc::now();
            DaemonState::push_session_message(
                sess,
                SessionMessage {
                    turn: sess.turn,
                    role: "user".to_string(),
                    text: prompt.clone(),
                    artifact_ref: None,
                    timestamp: Utc::now(),
                },
            );
            sess.turn
        };
        state.append_journal_entry(
            session_id,
            session_turn,
            JournalAuthor::Human,
            JournalEntryKind::Message,
            truncate_utf8_bytes(&prompt, 512).to_string(),
            Vec::new(),
        );

        let exec_res = tokio::select! {
            res = execute_goal_provider_turn(state, session_id, session_turn, cwd, provider, &prompt, openai_options) => Some(res),
            _ = cancel_rx.changed() => None,
        };

        let (stop_reason, response_text) = match exec_res {
            Some(Ok(pair)) => pair,
            Some(Err(err)) => {
                if *cancel_rx.borrow() {
                    status = "cancelled".to_string();
                    final_summary = "Goal execution cancelled during active turn".to_string();
                    break;
                }
                return Err(err);
            }
            None => {
                status = "cancelled".to_string();
                final_summary = "Goal execution cancelled by operator signal".to_string();
                break;
            }
        };

        {
            let mut sessions = state.sessions.write().await;
            if let Some(sess) = sessions.get_mut(session_id) {
                DaemonState::push_session_message(
                    sess,
                    SessionMessage {
                        turn: session_turn,
                        role: "assistant".to_string(),
                        text: response_text.clone(),
                        artifact_ref: None,
                        timestamp: Utc::now(),
                    },
                );
                sess.updated_at = Utc::now();
            }
        }
        state.append_journal_entry(
            session_id,
            session_turn,
            JournalAuthor::Agent,
            JournalEntryKind::Message,
            truncate_utf8_bytes(response_text.trim(), 512).to_string(),
            Vec::new(),
        );

        let response_summary = truncate_utf8_bytes(response_text.trim(), 512).to_string();
        final_summary = if response_summary.is_empty() {
            format!("Completed turn {iter_idx} ({stop_reason})")
        } else {
            response_summary.clone()
        };

        if stop_reason.eq_ignore_ascii_case("cancelled") || *cancel_rx.borrow() {
            turn_logs.push(GoalTurnLog {
                turn: iter_idx,
                stop_reason,
                response_summary,
                verification_exit_code: None,
                verification_passed: false,
                verification_tail: None,
                duration_ms: u64::try_from(turn_started.elapsed().as_millis()).unwrap_or(u64::MAX),
            });
            status = "cancelled".to_string();
            break;
        }

        if let Some(cmd) = verify_cmd {
            let vout = run_verify_command(cmd, cwd).await?;
            let passed = vout.exit_code == Some(0);
            last_exit_code = vout.exit_code;
            last_tail = Some(vout.tail.clone());
            verification_passed = passed;

            turn_logs.push(GoalTurnLog {
                turn: iter_idx,
                stop_reason,
                response_summary,
                verification_exit_code: vout.exit_code,
                verification_passed: passed,
                verification_tail: Some(vout.tail),
                duration_ms: u64::try_from(turn_started.elapsed().as_millis()).unwrap_or(u64::MAX),
            });

            if passed {
                status = "completed".to_string();
                break;
            }
            if iter_idx == max_turns {
                status = "max_turns_reached".to_string();
            }
        } else {
            let converged = stop_reason.is_empty()
                || stop_reason.eq_ignore_ascii_case("end_turn")
                || stop_reason.eq_ignore_ascii_case("stop");
            verification_passed = converged;
            turn_logs.push(GoalTurnLog {
                turn: iter_idx,
                stop_reason,
                response_summary,
                verification_exit_code: None,
                verification_passed: converged,
                verification_tail: None,
                duration_ms: u64::try_from(turn_started.elapsed().as_millis()).unwrap_or(u64::MAX),
            });
            if converged {
                status = "completed".to_string();
                break;
            }
            if iter_idx == max_turns {
                status = "max_turns_reached".to_string();
            }
        }
    }

    let turns_executed = u32::try_from(turn_logs.len()).unwrap_or(u32::MAX);
    Ok(GoalRunResult {
        goal_id: goal_id.to_string(),
        session_id: session_id.to_string(),
        status,
        turns_executed,
        verification_passed,
        verification_exit_code: last_exit_code,
        verification_tail: last_tail,
        final_summary,
        duration_ms: 0,
        turn_logs,
    })
}

async fn execute_goal_provider_turn(
    state: &Arc<DaemonState>,
    session_id: &str,
    turn: u32,
    cwd: &str,
    provider: AcpProviderKind,
    prompt: &str,
    openai_options: &OpenAiCompatTurnOptions,
) -> Result<(String, String), DaemonError> {
    if provider == AcpProviderKind::Antigravity {
        let outcome = execute_live_acp_turn(state, session_id, turn, cwd, prompt).await?;
        Ok((outcome.stop_reason, outcome.response_text))
    } else {
        let outcome = execute_external_provider_turn_with_options(
            state,
            session_id,
            turn,
            cwd,
            provider,
            prompt,
            openai_options,
        )
        .await?;
        Ok((outcome.stop_reason, outcome.response_text))
    }
}

fn build_turn_prompt(
    goal: &str,
    verify_cmd: Option<&str>,
    iter_idx: u32,
    max_turns: u32,
    prev_exit_code: Option<i32>,
    prev_tail: Option<&str>,
) -> String {
    if iter_idx == 1 {
        match verify_cmd {
            Some(cmd) => format!(
                "Autonomous Goal (turn {iter_idx}/{max_turns}):\n{goal}\n\nVerification command (must exit 0):\n`{cmd}`"
            ),
            None => format!("Autonomous Goal (turn {iter_idx}/{max_turns}):\n{goal}"),
        }
    } else {
        let code_str = prev_exit_code
            .map(|c| c.to_string())
            .unwrap_or_else(|| "unknown".to_string());
        let tail = prev_tail.unwrap_or("(no output captured)");
        let cmd_note = verify_cmd
            .map(|c| format!("Verification command `{c}`"))
            .unwrap_or_else(|| "Verification".to_string());
        format!(
            "Autonomous Goal Retry (turn {iter_idx}/{max_turns}):\n\
             {cmd_note} FAILED with exit code {code_str}.\n\
             Diagnose the root cause from the failure output below and fix it completely:\n\n\
             ```\n{tail}\n```"
        )
    }
}

/// Output captured from running `verify_command` under `SCRUB_ENV`.
struct VerifyCommandOutput {
    exit_code: Option<i32>,
    tail: String,
}

async fn run_verify_command(cmd_str: &str, cwd: &str) -> Result<VerifyCommandOutput, DaemonError> {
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
    let trimmed_cwd = cwd.trim();
    if !trimmed_cwd.is_empty() && std::path::Path::new(trimmed_cwd).is_dir() {
        cmd.current_dir(trimmed_cwd);
    }

    let child = cmd.spawn().map_err(|err| {
        DaemonError::Internal(format!("failed to spawn verify command '{cmd_str}': {err}"))
    })?;

    let output = tokio::time::timeout(VERIFY_COMMAND_TIMEOUT, child.wait_with_output())
        .await
        .map_err(|_| {
            DaemonError::Internal(format!(
                "verify command timed out after {}s",
                VERIFY_COMMAND_TIMEOUT.as_secs()
            ))
        })?
        .map_err(|err| DaemonError::Internal(format!("verify command wait failed: {err}")))?;

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let combined = match (stdout.trim().is_empty(), stderr.trim().is_empty()) {
        (false, false) => format!("{}\n{}", stdout.trim(), stderr.trim()),
        (false, true) => stdout.trim().to_string(),
        (true, false) => stderr.trim().to_string(),
        (true, true) => String::new(),
    };
    let tail = tail_utf8_bytes(&combined, MAX_VERIFY_TAIL_BYTES);
    Ok(VerifyCommandOutput {
        exit_code: output.status.code(),
        tail,
    })
}

/// Keeps the trailing `max_bytes` of `text` aligned on a valid UTF-8 char boundary.
fn tail_utf8_bytes(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_string();
    }
    let mut start = text.len().saturating_sub(max_bytes);
    while start < text.len() && !text.is_char_boundary(start) {
        start += 1;
    }
    text.get(start..).unwrap_or("").to_string()
}

async fn record_goal_causal_memory(
    state: &Arc<DaemonState>,
    goal: &str,
    verify_cmd: Option<&str>,
    result: &GoalRunResult,
) {
    let router = &state.memory_router;
    let symptom = format!("Goal: {}", truncate_utf8_bytes(goal, 180));
    let root_cause = format!(
        "Completed autonomously in {} turn(s) via persistent ACP session",
        result.turns_executed
    );
    let invariant = format!(
        "Verified outcome: {}",
        truncate_utf8_bytes(&result.final_summary, 200)
    );
    let evidence = verify_cmd
        .map(|c| format!("verify_command `{c}` exited 0"))
        .unwrap_or_else(|| "ACP turn converged cleanly".to_string());
    let candidate = animus_core::memory::MemoryWriteCandidate {
        title: symptom.clone(),
        cue: symptom.clone(),
        lesson: invariant.clone(),
        evidence,
        confidence: 0.78,
        cas_hash: None,
        verdict: AttributionVerdict::Attributed,
        learning_edge: Some(LearningEdge {
            failure_pattern: symptom,
            root_cause,
            splitter_rule_update: invariant,
        }),
        space_id: None,
        tags: vec!["animus".to_string(), "goal-loop".to_string()],
    };
    if let Err(err) = router.assert_learning(&candidate).await {
        tracing::warn!(goal_id = %result.goal_id, error = %err, "failed to record goal learning candidate");
    }
}
