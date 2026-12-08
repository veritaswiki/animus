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

use crate::acp_session::{execute_external_provider_turn_with_options, execute_live_acp_turn};
use crate::error::DaemonError;
use crate::openai_compat::OpenAiCompatTurnOptions;
use crate::state::{DaemonState, SessionMessage};

pub const MAX_GOAL_TURNS: u32 = 50;
const VERIFY_COMMAND_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_VERIFY_TAIL_BYTES: usize = 4096;
const MAX_VERIFY_CAPTURE_BYTES: usize = 256 * 1024;
const VERIFY_PIPE_DRAIN_TIMEOUT: Duration = Duration::from_secs(2);

struct GoalCleanupGuard {
    state: Arc<DaemonState>,
    session_id: String,
    restore_policy: Option<Option<AcpPermissionPolicy>>,
    active: bool,
}

impl GoalCleanupGuard {
    fn new(state: Arc<DaemonState>, session_id: String) -> Self {
        Self {
            state,
            session_id,
            restore_policy: None,
            active: true,
        }
    }

    fn set_restore_policy(&mut self, prev_policy: Option<AcpPermissionPolicy>) {
        self.restore_policy = Some(prev_policy);
    }

    async fn cleanup(mut self) {
        self.state
            .active_goal_cancels
            .write()
            .await
            .remove(&self.session_id);
        if let Some(prev) = self.restore_policy.take() {
            let _ = self
                .state
                .replace_session_permission_policy(&self.session_id, prev)
                .await;
        }
        self.active = false;
    }
}

impl Drop for GoalCleanupGuard {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        self.active = false;

        let mut needs_cancel_cleanup = true;
        if let Ok(mut cancels) = self.state.active_goal_cancels.try_write() {
            cancels.remove(&self.session_id);
            needs_cancel_cleanup = false;
        }

        let pending_policy = self.restore_policy.take().and_then(|prev| {
            let Ok(mut policies) = self.state.session_permission_policies.try_write() else {
                return Some(prev);
            };
            match prev {
                Some(p) => {
                    policies.insert(self.session_id.clone(), p);
                }
                None => {
                    policies.remove(&self.session_id);
                }
            }
            None
        });

        if needs_cancel_cleanup || pending_policy.is_some() {
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                let state = Arc::clone(&self.state);
                let session_id = self.session_id.clone();
                handle.spawn(async move {
                    if needs_cancel_cleanup {
                        state.active_goal_cancels.write().await.remove(&session_id);
                    }
                    if let Some(prev_policy) = pending_policy {
                        let _ = state
                            .replace_session_permission_policy(&session_id, prev_policy)
                            .await;
                    }
                });
            }
        }
    }
}

struct VerifyReaderGuard {
    stdout_abort: Option<tokio::task::AbortHandle>,
    stderr_abort: Option<tokio::task::AbortHandle>,
}

impl VerifyReaderGuard {
    fn abort_all(&mut self) {
        if let Some(handle) = self.stdout_abort.take() {
            handle.abort();
        }
        if let Some(handle) = self.stderr_abort.take() {
            handle.abort();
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
    let result = execute_autonomous_goal(&state, &id, req).await?;
    Ok(Json(result))
}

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

    let (cancel_tx, mut cancel_rx) = watch::channel(false);
    {
        let mut cancels = state.active_goal_cancels.write().await;
        if cancels.contains_key(session_id) {
            return Err(DaemonError::Conflict(format!(
                "an autonomous goal is already running on session '{session_id}'"
            )));
        }
        cancels.insert(session_id.to_string(), cancel_tx);
    }
    let mut cleanup_guard = GoalCleanupGuard::new(Arc::clone(state), session_id.to_string());

    let session_lookup = {
        let mut sessions = state.sessions.write().await;
        sessions.get_mut(session_id).map(|sess| {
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
        })
    };
    let Some((cwd, provider)) = session_lookup else {
        cleanup_guard.cleanup().await;
        return Err(DaemonError::NotFound(format!(
            "session '{session_id}' not found"
        )));
    };

    let goal_id = format!("goal-{}", Uuid::new_v4().simple());
    let started = Instant::now();
    let verify_cmd = req
        .verify_command
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    if let Some(policy) = req.permission_policy {
        let prev_policy = state
            .replace_session_permission_policy(session_id, Some(policy))
            .await;
        cleanup_guard.set_restore_policy(prev_policy);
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

    cleanup_guard.cleanup().await;

    let mut result = loop_outcome?;
    result.duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);

    if result.status == "completed" {
        record_goal_causal_memory(state, goal_text, verify_cmd.as_deref(), &result).await;
    }

    Ok(result)
}

async fn cancel_active_provider_turn(state: &Arc<DaemonState>, session_id: &str) {
    let _ = state.cancel_active_external_process(session_id).await;
    let maybe_binding = state.acp_bindings.read().await.get(session_id).cloned();
    if let Some(binding) = maybe_binding {
        if binding.client.is_alive() {
            let _ = binding.client.session_cancel(&binding.acp_session_id).await;
        }
    }
}

async fn wait_for_cancel(cancel_rx: &mut watch::Receiver<bool>) {
    if *cancel_rx.borrow() {
        return;
    }
    while cancel_rx.changed().await.is_ok() {
        if *cancel_rx.borrow() {
            return;
        }
    }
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
            biased;
            _ = wait_for_cancel(cancel_rx) => None,
            res = execute_goal_provider_turn(state, session_id, session_turn, cwd, provider, &prompt, openai_options) => Some(res),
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
            let vout = match run_verify_command(cmd, cwd, cancel_rx).await? {
                VerifyCommandOutcome::Completed(out) => out,
                VerifyCommandOutcome::Cancelled => {
                    turn_logs.push(GoalTurnLog {
                        turn: iter_idx,
                        stop_reason,
                        response_summary,
                        verification_exit_code: None,
                        verification_passed: false,
                        verification_tail: None,
                        duration_ms: u64::try_from(turn_started.elapsed().as_millis())
                            .unwrap_or(u64::MAX),
                    });
                    status = "cancelled".to_string();
                    final_summary = "Goal execution cancelled during verification".to_string();
                    break;
                }
            };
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

struct VerifyCommandOutput {
    exit_code: Option<i32>,
    tail: String,
}

enum VerifyCommandOutcome {
    Completed(VerifyCommandOutput),
    Cancelled,
}

fn spawn_bounded_tail_reader<R>(mut reader: R, max_bytes: usize) -> tokio::task::JoinHandle<Vec<u8>>
where
    R: AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut buf = [0u8; 8192];
        let mut ring: VecDeque<u8> = VecDeque::with_capacity(max_bytes.min(16_384));
        while let Ok(n) = reader.read(&mut buf).await {
            if n == 0 {
                break;
            }
            let Some(chunk) = buf.get(..n) else {
                continue;
            };
            if chunk.len() >= max_bytes {
                ring.clear();
                let start = chunk.len().saturating_sub(max_bytes);
                if let Some(tail) = chunk.get(start..) {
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
    let trimmed_cwd = cwd.trim();
    if !trimmed_cwd.is_empty() && std::path::Path::new(trimmed_cwd).is_dir() {
        cmd.current_dir(trimmed_cwd);
    }

    let mut child = cmd.spawn().map_err(|err| {
        DaemonError::Internal(format!("failed to spawn verify command '{cmd_str}': {err}"))
    })?;

    let stdout_handle = child
        .stdout
        .take()
        .map(|pipe| spawn_bounded_tail_reader(pipe, MAX_VERIFY_CAPTURE_BYTES));
    let stderr_handle = child
        .stderr
        .take()
        .map(|pipe| spawn_bounded_tail_reader(pipe, MAX_VERIFY_CAPTURE_BYTES));

    let mut reader_guard = VerifyReaderGuard {
        stdout_abort: stdout_handle
            .as_ref()
            .map(tokio::task::JoinHandle::abort_handle),
        stderr_abort: stderr_handle
            .as_ref()
            .map(tokio::task::JoinHandle::abort_handle),
    };

    let wait_status = tokio::select! {
        biased;
        _ = wait_for_cancel(cancel_rx) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            reader_guard.abort_all();
            return Ok(VerifyCommandOutcome::Cancelled);
        }
        _ = tokio::time::sleep(VERIFY_COMMAND_TIMEOUT) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            reader_guard.abort_all();
            return Err(DaemonError::Internal(format!(
                "verify command timed out after {}s",
                VERIFY_COMMAND_TIMEOUT.as_secs()
            )));
        }
        res = child.wait() => {
            res.map_err(|err| {
                reader_guard.abort_all();
                DaemonError::Internal(format!("verify command wait failed: {err}"))
            })?
        }
    };

    let stdout_bytes = drain_verify_pipe(stdout_handle, &mut reader_guard.stdout_abort).await;
    let stderr_bytes = drain_verify_pipe(stderr_handle, &mut reader_guard.stderr_abort).await;

    let stdout = String::from_utf8_lossy(&stdout_bytes);
    let stderr = String::from_utf8_lossy(&stderr_bytes);
    let combined = match (stdout.trim().is_empty(), stderr.trim().is_empty()) {
        (false, false) => format!("{}\n{}", stdout.trim(), stderr.trim()),
        (false, true) => stdout.trim().to_string(),
        (true, false) => stderr.trim().to_string(),
        (true, true) => String::new(),
    };
    let tail = tail_utf8_bytes(&combined, MAX_VERIFY_TAIL_BYTES);
    Ok(VerifyCommandOutcome::Completed(VerifyCommandOutput {
        exit_code: wait_status.code(),
        tail,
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
                if let Some(abort) = abort_slot.take() {
                    abort.abort();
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
