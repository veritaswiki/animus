use std::sync::Arc;
use std::time::Instant;

use animus_core::context::{JournalAuthor, JournalEntryKind};
use animus_protocol::security::truncate_utf8_bytes;
use animus_protocol::{
    AcpProviderKind, AttributionVerdict, GoalRunResult, GoalTurnLog, LearningEdge,
};
use chrono::Utc;
use tokio::sync::watch;

use crate::acp_session::{execute_external_provider_turn_with_options, execute_live_acp_turn};
use crate::context_inject::inject_prompt_for_session;
use crate::error::DaemonError;
use crate::openai_compat::OpenAiCompatTurnOptions;
use crate::state::{DaemonState, SessionMessage};

use super::elapsed_ms;
use super::verify::{run_verify_command, VerifyCommandOutcome};

pub(super) async fn cancel_active_provider_turn(state: &Arc<DaemonState>, session_id: &str) {
    let _ = state.cancel_active_external_process(session_id).await;
    if let Some(binding) = state.acp_bindings.read().await.get(session_id).cloned() {
        if binding.client.is_alive() {
            let _ = binding.client.session_cancel(&binding.acp_session_id).await;
        }
    }
}

pub(super) async fn wait_for_cancel(rx: &mut watch::Receiver<bool>) {
    while !*rx.borrow() && rx.changed().await.is_ok() {}
}

fn turn_log(turn: u32, stop_reason: String, summary: String, started: Instant) -> GoalTurnLog {
    GoalTurnLog {
        turn,
        stop_reason,
        response_summary: summary,
        verification_exit_code: None,
        verification_passed: false,
        verification_tail: None,
        duration_ms: elapsed_ms(started),
    }
}

async fn record_turn_message(
    state: &Arc<DaemonState>,
    session_id: &str,
    turn: u32,
    role: &str,
    author: JournalAuthor,
    text: String,
) {
    let summary = truncate_utf8_bytes(text.trim(), 512).to_string();
    if let Some(sess) = state.sessions.write().await.get_mut(session_id) {
        let now = Utc::now();
        DaemonState::push_session_message(
            sess,
            SessionMessage {
                turn,
                role: role.to_string(),
                text,
                artifact_ref: None,
                timestamp: now,
            },
        );
        sess.updated_at = now;
    }
    state.append_journal_entry(
        session_id,
        turn,
        author,
        JournalEntryKind::Message,
        summary,
        Vec::new(),
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn run_goal_turns(
    state: &Arc<DaemonState>,
    session_id: &str,
    goal_id: &str,
    goal_text: &str,
    cwd: &str,
    provider: AcpProviderKind,
    verify_cmd: Option<&str>,
    max_turns: u32,
    opts: &OpenAiCompatTurnOptions,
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
            sess.turn
        };
        record_turn_message(
            state,
            session_id,
            session_turn,
            "user",
            JournalAuthor::Human,
            prompt.clone(),
        )
        .await;

        let effective_prompt =
            inject_prompt_for_session(state, session_id, cwd, &prompt, Some(goal_text)).await;
        let exec_res = tokio::select! {
            biased;
            _ = wait_for_cancel(cancel_rx) => None,
            res = execute_goal_provider_turn(state, session_id, session_turn, cwd, provider, &effective_prompt, opts) => Some(res),
        };
        let (stop_reason, response_text) = match exec_res {
            Some(Ok(pair)) => pair,
            Some(Err(err)) => {
                if *cancel_rx.borrow() {
                    cancel_active_provider_turn(state, session_id).await;
                    status = "cancelled".to_string();
                    final_summary = "Goal execution cancelled during active turn".to_string();
                    break;
                }
                return Err(err);
            }
            None => {
                cancel_active_provider_turn(state, session_id).await;
                status = "cancelled".to_string();
                final_summary = "Goal execution cancelled by operator signal".to_string();
                break;
            }
        };

        let summary = truncate_utf8_bytes(response_text.trim(), 512).to_string();
        record_turn_message(
            state,
            session_id,
            session_turn,
            "assistant",
            JournalAuthor::Agent,
            response_text,
        )
        .await;
        final_summary = if summary.is_empty() {
            format!("Completed turn {iter_idx} ({stop_reason})")
        } else {
            summary.clone()
        };

        let mut log = turn_log(iter_idx, stop_reason.clone(), summary, turn_started);
        if stop_reason.eq_ignore_ascii_case("cancelled") || *cancel_rx.borrow() {
            turn_logs.push(log);
            status = "cancelled".to_string();
            break;
        }
        if let Some(cmd) = verify_cmd {
            let VerifyCommandOutcome::Completed(vout) =
                run_verify_command(cmd, cwd, cancel_rx).await?
            else {
                turn_logs.push(log);
                status = "cancelled".to_string();
                final_summary = "Goal execution cancelled during verification".to_string();
                break;
            };
            let passed = vout.exit_code == Some(0);
            last_exit_code = vout.exit_code;
            last_tail = Some(vout.tail.clone());
            verification_passed = passed;
            log.verification_exit_code = vout.exit_code;
            log.verification_passed = passed;
            log.verification_tail = Some(vout.tail);
            turn_logs.push(log);
            if passed {
                status = "completed".to_string();
                break;
            }
        } else {
            let converged = stop_reason.is_empty()
                || stop_reason.eq_ignore_ascii_case("end_turn")
                || stop_reason.eq_ignore_ascii_case("stop");
            verification_passed = converged;
            log.verification_passed = converged;
            turn_logs.push(log);
            if converged {
                status = "completed".to_string();
                break;
            }
        }
    }

    Ok(GoalRunResult {
        goal_id: goal_id.to_string(),
        session_id: session_id.to_string(),
        status,
        turns_executed: u32::try_from(turn_logs.len()).unwrap_or(u32::MAX),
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
    opts: &OpenAiCompatTurnOptions,
) -> Result<(String, String), DaemonError> {
    if provider == AcpProviderKind::Antigravity {
        let out = execute_live_acp_turn(state, session_id, turn, cwd, prompt).await?;
        Ok((out.stop_reason, out.response_text))
    } else {
        let out = execute_external_provider_turn_with_options(
            state, session_id, turn, cwd, provider, prompt, opts,
        )
        .await?;
        Ok((out.stop_reason, out.response_text))
    }
}

pub(super) fn build_turn_prompt(
    goal: &str,
    verify_cmd: Option<&str>,
    iter_idx: u32,
    max_turns: u32,
    prev_exit_code: Option<i32>,
    prev_tail: Option<&str>,
) -> String {
    if iter_idx == 1 {
        return match verify_cmd {
            Some(cmd) => format!(
                "Autonomous Goal (turn {iter_idx}/{max_turns}):\n{goal}\n\nVerification command (must exit 0):\n`{cmd}`"
            ),
            None => format!("Autonomous Goal (turn {iter_idx}/{max_turns}):\n{goal}"),
        };
    }
    let code = prev_exit_code.map_or_else(|| "unknown".to_string(), |c| c.to_string());
    let tail = prev_tail.unwrap_or("(no output captured)");
    let note = verify_cmd.map_or_else(
        || "Verification".to_string(),
        |c| format!("Verification command `{c}`"),
    );
    format!(
        "Autonomous Goal Retry (turn {iter_idx}/{max_turns}):\n\
         {note} FAILED with exit code {code}.\n\
         Diagnose the root cause from the failure output below and fix it completely:\n\n\
         ```\n{tail}\n```"
    )
}

pub(super) async fn record_goal_causal_memory(
    state: &Arc<DaemonState>,
    goal: &str,
    verify_cmd: Option<&str>,
    result: &GoalRunResult,
) {
    let symptom = format!("Goal: {}", truncate_utf8_bytes(goal, 180));
    let root_cause = format!(
        "Completed autonomously in {} turn(s) via persistent ACP session",
        result.turns_executed
    );
    let invariant = format!(
        "Verified outcome: {}",
        truncate_utf8_bytes(&result.final_summary, 200)
    );
    let evidence = verify_cmd.map_or_else(
        || "ACP turn converged cleanly".to_string(),
        |c| format!("verify_command `{c}` exited 0"),
    );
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
    if let Err(err) = state.memory_router.assert_learning(&candidate).await {
        tracing::warn!(goal_id = %result.goal_id, error = %err, "failed to record goal learning candidate");
    }
}
