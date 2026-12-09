use std::collections::{BTreeMap, VecDeque};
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
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;
use tokio::sync::watch;
use uuid::Uuid;

use crate::acp_session::{
    execute_external_provider_turn_with_options, execute_live_acp_turn,
    get_or_create_session_binding_with_lifecycle, reap_ephemeral_session,
    sweep_acp_session_bindings, AgentLifecycle, SessionLifecyclePolicy,
};
use crate::context_inject::inject_prompt_for_session;
use crate::error::DaemonError;
use crate::openai_compat::OpenAiCompatTurnOptions;
use crate::state::{DaemonState, SessionMessage};

pub const MAX_GOAL_TURNS: u32 = 50;
pub const MAX_CONCURRENT_ACTIVE_GOALS: usize = 8;
const VERIFY_COMMAND_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_VERIFY_TAIL_BYTES: usize = 4096;
const MAX_VERIFY_CAPTURE_BYTES: usize = 256 * 1024;
const VERIFY_PIPE_DRAIN_TIMEOUT: Duration = Duration::from_secs(2);

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

async fn finish_goal_cleanup(
    state: Arc<DaemonState>,
    sid: String,
    clear_cancel: bool,
    restore_policy: Option<Option<AcpPermissionPolicy>>,
    reap_ephemeral: bool,
) {
    if clear_cancel {
        state.active_goal_cancels.write().await.remove(&sid);
    }
    if let Some(prev) = restore_policy {
        let _ = state.replace_session_permission_policy(&sid, prev).await;
    }
    if reap_ephemeral {
        reap_ephemeral_session(&state, &sid).await;
    }
}

struct GoalCleanupGuard {
    state: Arc<DaemonState>,
    session_id: String,
    restore_policy: Option<Option<AcpPermissionPolicy>>,
    reap_ephemeral: bool,
    active: bool,
}

impl GoalCleanupGuard {
    fn new(state: Arc<DaemonState>, session_id: String) -> Self {
        Self {
            state,
            session_id,
            restore_policy: None,
            reap_ephemeral: false,
            active: true,
        }
    }

    async fn cleanup(mut self) {
        self.active = false;
        finish_goal_cleanup(
            Arc::clone(&self.state),
            self.session_id.clone(),
            true,
            self.restore_policy.take(),
            self.reap_ephemeral,
        )
        .await;
    }
}

impl Drop for GoalCleanupGuard {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        self.active = false;
        let clear_cancel = self
            .state
            .active_goal_cancels
            .try_write()
            .map(|mut c| c.remove(&self.session_id))
            .is_err();
        let pending_policy = self.restore_policy.take().and_then(|prev| {
            let Ok(mut policies) = self.state.session_permission_policies.try_write() else {
                return Some(prev);
            };
            if let Some(p) = prev {
                policies.insert(self.session_id.clone(), p);
            } else {
                policies.remove(&self.session_id);
            }
            None
        });
        if clear_cancel || pending_policy.is_some() || self.reap_ephemeral {
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(finish_goal_cleanup(
                    Arc::clone(&self.state),
                    self.session_id.clone(),
                    clear_cancel,
                    pending_policy,
                    self.reap_ephemeral,
                ));
            }
        }
    }
}

struct VerifyReaderGuard([Option<tokio::task::AbortHandle>; 2]);

impl VerifyReaderGuard {
    fn abort_all(&mut self) {
        for slot in &mut self.0 {
            if let Some(h) = slot.take() {
                h.abort();
            }
        }
    }
}

impl Drop for VerifyReaderGuard {
    fn drop(&mut self) {
        self.abort_all();
    }
}

pub async fn post_session_goal(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Json(req): Json<GoalRunRequest>,
) -> Result<Json<GoalRunResult>, DaemonError> {
    Ok(Json(execute_autonomous_goal(&state, &id, req).await?))
}

pub async fn execute_autonomous_goal(
    state: &Arc<DaemonState>,
    session_id: &str,
    req: GoalRunRequest,
) -> Result<GoalRunResult, DaemonError> {
    execute_autonomous_goal_with_lifecycle(
        state,
        session_id,
        req,
        SessionLifecyclePolicy::resident(),
        MAX_CONCURRENT_ACTIVE_GOALS,
    )
    .await
}

pub async fn execute_autonomous_goal_with_lifecycle(
    state: &Arc<DaemonState>,
    session_id: &str,
    req: GoalRunRequest,
    policy: SessionLifecyclePolicy,
    max_concurrent_goals: usize,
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

    let _ = sweep_acp_session_bindings(state).await;
    let cap = max_concurrent_goals.max(1);
    let (cancel_tx, mut cancel_rx) = watch::channel(false);
    {
        let mut cancels = state.active_goal_cancels.write().await;
        if cancels.contains_key(session_id) {
            return Err(DaemonError::Conflict(format!(
                "an autonomous goal is already running on session '{session_id}'"
            )));
        }
        if cancels.len() >= cap {
            return Err(DaemonError::ServiceUnavailable(format!(
                "active autonomous goal concurrency limit reached ({cap})"
            )));
        }
        cancels.insert(session_id.to_string(), cancel_tx);
    }
    let mut cleanup_guard = GoalCleanupGuard::new(Arc::clone(state), session_id.to_string());

    let session_lookup = {
        let mut sessions = state.sessions.write().await;
        sessions.get_mut(session_id).map(|sess| {
            if let Some(t) = req.cwd.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                sess.cwd = t.to_string();
            }
            if let Some(p) = req.provider {
                sess.provider = p;
            }
            sess.updated_at = Utc::now();
            (sess.cwd.clone(), sess.provider)
        })
    };
    let Some((cwd, provider)) = session_lookup else {
        cleanup_guard.cleanup().await;
        return Err(DaemonError::NotFound(format!(
            "session '{session_id}' not found"
        )));
    };

    let existing_eph = state
        .acp_bindings
        .read()
        .await
        .get(session_id)
        .is_some_and(|b| b.lifecycle == AgentLifecycle::Ephemeral);
    if policy.lifecycle == AgentLifecycle::Ephemeral || existing_eph {
        cleanup_guard.reap_ephemeral = true;
        if provider == AcpProviderKind::Antigravity && state.acp_pool.is_some() {
            if let Err(err) =
                get_or_create_session_binding_with_lifecycle(state, session_id, &cwd, policy).await
            {
                cleanup_guard.cleanup().await;
                return Err(err);
            }
        }
    }

    let max_turns = policy
        .max_turns
        .map_or(req.max_turns, |c| req.max_turns.min(c.max(1)));
    let goal_id = format!("goal-{}", Uuid::new_v4().simple());
    let started = Instant::now();
    let verify_cmd = req
        .verify_command
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    if let Some(p) = req.permission_policy {
        let prev = state
            .replace_session_permission_policy(session_id, Some(p))
            .await;
        cleanup_guard.restore_policy = Some(prev);
    }
    let opts = OpenAiCompatTurnOptions {
        model_tier: req.model_tier,
        model: req.model,
        reasoning_effort: req.reasoning_effort,
        permission_policy: req.permission_policy,
    };

    let outcome = run_goal_turns(
        state,
        session_id,
        &goal_id,
        goal_text,
        &cwd,
        provider,
        verify_cmd.as_deref(),
        max_turns,
        &opts,
        &mut cancel_rx,
    )
    .await;
    cleanup_guard.cleanup().await;

    let mut result = outcome?;
    result.duration_ms = elapsed_ms(started);
    if result.status == "completed" {
        record_goal_causal_memory(state, goal_text, verify_cmd.as_deref(), &result).await;
    }
    Ok(result)
}

async fn cancel_active_provider_turn(state: &Arc<DaemonState>, session_id: &str) {
    let _ = state.cancel_active_external_process(session_id).await;
    if let Some(binding) = state.acp_bindings.read().await.get(session_id).cloned() {
        if binding.client.is_alive() {
            let _ = binding.client.session_cancel(&binding.acp_session_id).await;
        }
    }
}

async fn wait_for_cancel(rx: &mut watch::Receiver<bool>) {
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
async fn run_goal_turns(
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

fn build_turn_prompt(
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

struct VerifyCommandOutput {
    exit_code: Option<i32>,
    tail: String,
}

enum VerifyCommandOutcome {
    Completed(VerifyCommandOutput),
    Cancelled,
}

fn spawn_bounded_tail_reader<R: AsyncRead + Unpin + Send + 'static>(
    mut reader: R,
    max_bytes: usize,
) -> tokio::task::JoinHandle<Vec<u8>> {
    tokio::spawn(async move {
        let mut buf = [0u8; 8192];
        let mut ring: VecDeque<u8> = VecDeque::with_capacity(max_bytes.min(16_384));
        while let Ok(n) = reader.read(&mut buf).await {
            let Some(chunk) = buf.get(..n).filter(|c| !c.is_empty()) else {
                break;
            };
            if chunk.len() >= max_bytes {
                ring.clear();
                if let Some(tail) = chunk.get(chunk.len().saturating_sub(max_bytes)..) {
                    ring.extend(tail.iter().copied());
                }
            } else {
                let excess = ring
                    .len()
                    .saturating_add(chunk.len())
                    .saturating_sub(max_bytes);
                if excess > 0 {
                    ring.drain(..excess);
                }
                ring.extend(chunk.iter().copied());
            }
        }
        ring.into_iter().collect()
    })
}

async fn run_verify_command(
    cmd_str: &str,
    cwd: &str,
    cancel_rx: &mut watch::Receiver<bool>,
) -> Result<VerifyCommandOutcome, DaemonError> {
    if *cancel_rx.borrow() {
        return Ok(VerifyCommandOutcome::Cancelled);
    }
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
    let trimmed = cwd.trim();
    if !trimmed.is_empty() && std::path::Path::new(trimmed).is_dir() {
        cmd.current_dir(trimmed);
    }

    let mut child = cmd.spawn().map_err(|e| {
        DaemonError::Internal(format!("failed to spawn verify command '{cmd_str}': {e}"))
    })?;
    let stdout_h = child
        .stdout
        .take()
        .map(|p| spawn_bounded_tail_reader(p, MAX_VERIFY_CAPTURE_BYTES));
    let stderr_h = child
        .stderr
        .take()
        .map(|p| spawn_bounded_tail_reader(p, MAX_VERIFY_CAPTURE_BYTES));
    let mut guard = VerifyReaderGuard([
        stdout_h.as_ref().map(tokio::task::JoinHandle::abort_handle),
        stderr_h.as_ref().map(tokio::task::JoinHandle::abort_handle),
    ]);

    let wait_status = tokio::select! {
        biased;
        _ = wait_for_cancel(cancel_rx) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            guard.abort_all();
            return Ok(VerifyCommandOutcome::Cancelled);
        }
        _ = tokio::time::sleep(VERIFY_COMMAND_TIMEOUT) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            guard.abort_all();
            return Err(DaemonError::Internal(format!(
                "verify command timed out after {}s",
                VERIFY_COMMAND_TIMEOUT.as_secs()
            )));
        }
        res = child.wait() => res.map_err(|e| {
            guard.abort_all();
            DaemonError::Internal(format!("verify command wait failed: {e}"))
        })?,
    };

    let out_b = drain_verify_pipe(stdout_h, &mut guard.0[0]).await;
    let err_b = drain_verify_pipe(stderr_h, &mut guard.0[1]).await;
    let (so, se) = (
        String::from_utf8_lossy(&out_b),
        String::from_utf8_lossy(&err_b),
    );
    let combined = match (so.trim(), se.trim()) {
        ("", "") => String::new(),
        (a, "") => a.to_string(),
        ("", b) => b.to_string(),
        (a, b) => format!("{a}\n{b}"),
    };
    Ok(VerifyCommandOutcome::Completed(VerifyCommandOutput {
        exit_code: wait_status.code(),
        tail: tail_utf8_bytes(&combined, MAX_VERIFY_TAIL_BYTES),
    }))
}

async fn drain_verify_pipe(
    handle: Option<tokio::task::JoinHandle<Vec<u8>>>,
    abort_slot: &mut Option<tokio::task::AbortHandle>,
) -> Vec<u8> {
    let bytes = match handle {
        Some(h) => match tokio::time::timeout(VERIFY_PIPE_DRAIN_TIMEOUT, h).await {
            Ok(Ok(data)) => data,
            _ => {
                if let Some(a) = abort_slot.take() {
                    a.abort();
                }
                Vec::new()
            }
        },
        None => Vec::new(),
    };
    *abort_slot = None;
    bytes
}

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

#[cfg(test)]
mod tests {
    use animus_protocol::{Channel, ChannelSpec, ProfileConfig};
    use tempfile::tempdir;

    use super::*;

    async fn test_state_with_custom_provider(
        tmp: &tempfile::TempDir,
        script: &str,
    ) -> Arc<DaemonState> {
        let script_path = tmp.path().join("custom-provider.sh");
        tokio::fs::write(&script_path, format!("#!/bin/sh\n{script}\n"))
            .await
            .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            tokio::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o755))
                .await
                .unwrap();
        }
        let spec = ChannelSpec::from_profile_dir(Channel::Dev, tmp.path().join(".animus-dev"));
        let mut cfg = ProfileConfig::default();
        cfg.acp.custom_providers =
            BTreeMap::from([("custom".to_string(), script_path.display().to_string())]);
        DaemonState::new(spec, cfg, None).unwrap()
    }

    #[tokio::test]
    async fn concurrent_goal_on_same_session_returns_conflict_without_mutating_policy() {
        let tmp = tempdir().unwrap();
        let state = test_state_with_custom_provider(&tmp, "sleep 5").await;
        let sess = state
            .create_session_with_provider(
                Some("sess-goal-conflict".to_string()),
                None,
                Some(tmp.path().display().to_string()),
                None,
                None,
                Some(AcpProviderKind::Custom),
            )
            .await;
        let _ = state
            .replace_session_permission_policy(
                &sess.session_id,
                Some(AcpPermissionPolicy::ApprovalRequired),
            )
            .await;

        let (tx, _rx) = watch::channel(false);
        state
            .active_goal_cancels
            .write()
            .await
            .insert(sess.session_id.clone(), tx);

        let req = GoalRunRequest {
            goal: "run overlapping goal".to_string(),
            verify_command: None,
            max_turns: 1,
            cwd: None,
            provider: Some(AcpProviderKind::Custom),
            model: None,
            model_tier: None,
            reasoning_effort: None,
            permission_policy: Some(AcpPermissionPolicy::FullAccess),
        };
        let err = execute_autonomous_goal(&state, &sess.session_id, req)
            .await
            .unwrap_err();
        assert!(matches!(err, DaemonError::Conflict(_)));
        assert_eq!(
            state
                .resolve_session_permission_policy(Some(&sess.session_id))
                .await,
            AcpPermissionPolicy::ApprovalRequired
        );
    }

    #[tokio::test]
    async fn dropping_goal_future_cleans_cancel_handle_and_restores_policy() {
        let tmp = tempdir().unwrap();
        let state = test_state_with_custom_provider(&tmp, "sleep 10").await;
        let sess = state
            .create_session_with_provider(
                Some("sess-goal-drop".to_string()),
                None,
                Some(tmp.path().display().to_string()),
                None,
                None,
                Some(AcpProviderKind::Custom),
            )
            .await;
        let _ = state
            .replace_session_permission_policy(
                &sess.session_id,
                Some(AcpPermissionPolicy::AutoAcceptEdits),
            )
            .await;

        let req = GoalRunRequest {
            goal: "long running task".to_string(),
            verify_command: None,
            max_turns: 1,
            cwd: None,
            provider: Some(AcpProviderKind::Custom),
            model: None,
            model_tier: None,
            reasoning_effort: None,
            permission_policy: Some(AcpPermissionPolicy::FullAccess),
        };

        let fut = execute_autonomous_goal(&state, &sess.session_id, req);
        let timed = tokio::time::timeout(Duration::from_millis(120), fut).await;
        assert!(timed.is_err());

        tokio::task::yield_now().await;
        assert!(!state
            .active_goal_cancels
            .read()
            .await
            .contains_key(&sess.session_id));
        assert_eq!(
            state
                .resolve_session_permission_policy(Some(&sess.session_id))
                .await,
            AcpPermissionPolicy::AutoAcceptEdits
        );
    }

    #[tokio::test]
    async fn active_concurrency_limit_blocks_excess_goals_and_ephemeral_reaps_on_completion() {
        let tmp = tempdir().unwrap();
        let state = test_state_with_custom_provider(&tmp, "printf 'DONE'").await;
        let sess = state
            .create_session_with_provider(
                Some("sess-eph-goal".to_string()),
                None,
                Some(tmp.path().display().to_string()),
                None,
                None,
                Some(AcpProviderKind::Custom),
            )
            .await;

        let (tx1, _rx1) = watch::channel(false);
        let (tx2, _rx2) = watch::channel(false);
        {
            let mut cancels = state.active_goal_cancels.write().await;
            cancels.insert("other-active-1".to_string(), tx1);
            cancels.insert("other-active-2".to_string(), tx2);
        }

        let req = GoalRunRequest {
            goal: "bounded concurrency test".to_string(),
            verify_command: None,
            max_turns: 1,
            cwd: None,
            provider: Some(AcpProviderKind::Custom),
            model: None,
            model_tier: None,
            reasoning_effort: None,
            permission_policy: None,
        };
        let err = execute_autonomous_goal_with_lifecycle(
            &state,
            &sess.session_id,
            req.clone(),
            SessionLifecyclePolicy::ephemeral(60, Some(1)),
            2,
        )
        .await
        .unwrap_err();
        assert!(matches!(err, DaemonError::ServiceUnavailable(_)));

        state.active_goal_cancels.write().await.clear();
        let result = execute_autonomous_goal_with_lifecycle(
            &state,
            &sess.session_id,
            req,
            SessionLifecyclePolicy::ephemeral(60, Some(1)),
            2,
        )
        .await
        .unwrap();
        assert_eq!(result.status, "completed");
        assert!(!state.sessions.read().await.contains_key(&sess.session_id));
        assert!(!state
            .acp_bindings
            .read()
            .await
            .contains_key(&sess.session_id));
    }

    #[tokio::test]
    async fn cancelling_during_verify_command_exits_immediately() {
        let (tx, mut rx) = watch::channel(false);
        let started = Instant::now();
        let cancel_task = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(80)).await;
            let _ = tx.send(true);
        });

        let outcome = run_verify_command("sleep 30", ".", &mut rx).await.unwrap();
        let _ = cancel_task.await;
        assert!(matches!(outcome, VerifyCommandOutcome::Cancelled));
        assert!(started.elapsed() < Duration::from_secs(3));
    }

    #[tokio::test]
    async fn noisy_verify_command_output_is_bounded_and_preserves_exact_tail() {
        let (_tx, mut rx) = watch::channel(false);
        let cmd = "head -c 1200000 /dev/zero | tr '\\0' 'A'; printf 'TAIL_MARKER_9876543210'";
        let outcome = run_verify_command(cmd, ".", &mut rx).await.unwrap();
        match outcome {
            VerifyCommandOutcome::Completed(out) => {
                assert_eq!(out.exit_code, Some(0));
                assert_eq!(out.tail.len(), MAX_VERIFY_TAIL_BYTES);
                assert!(out.tail.ends_with("TAIL_MARKER_9876543210"));
            }
            VerifyCommandOutcome::Cancelled => panic!("expected completed verification"),
        }
    }
}
