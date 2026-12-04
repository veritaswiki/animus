//! Persistent multi-turn ACP session binding, live millisecond SSE streaming,
//! and real non-Antigravity headless CLI subprocess execution with `SCRUB_ENV`.

use std::collections::BTreeMap;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use animus_acp::{
    resolve_provider_binary, AcpClient, AcpContentBlock, AcpError, AcpProviderRegistry,
    AcpSessionUpdate, SessionNewRequest,
};
use animus_protocol::security::scrub_env;
use animus_protocol::{AcpProviderKind, DaemonStreamEvent, DEFAULT_LOW_CACHE_HIT_THRESHOLD};
use tokio::process::Command;
use tokio::sync::{broadcast, oneshot, Mutex as AsyncMutex};

use crate::error::DaemonError;
use crate::state::{DaemonState, TurnStreamTracker};

/// Default timeout for non-Antigravity headless CLI subprocess execution.
const EXTERNAL_PROVIDER_TIMEOUT: Duration = Duration::from_secs(300);

/// Persistent live binding between an Animus `session_id` and an active [`AcpClient`] + `acp_session_id`.
///
/// Reused across Turn 1, Turn 2, Turn 3... to preserve full multi-turn conversation memory,
/// and closed cleanly on session rollover, deletion, cancel, or daemon shutdown.
pub struct SessionAcpBinding {
    pub client: Arc<AcpClient>,
    pub acp_session_id: String,
    pub cwd: String,
    pub provider: AcpProviderKind,
    /// Serializes concurrent prompts on the same ACP session while allowing out-of-band `session/cancel`.
    pub turn_lock: Arc<AsyncMutex<()>>,
}

/// Completed live ACP turn summary returned by [`execute_live_acp_turn`].
#[derive(Debug, Clone)]
pub struct LiveAcpTurnOutcome {
    pub acp_session_id: String,
    pub stop_reason: String,
    pub response_text: String,
}

/// Acquires an existing live [`SessionAcpBinding`] for `session_id`, or allocates a fresh
/// [`AcpClient`] from `state.acp_pool`, initializes `session/new`, and caches the binding.
pub async fn get_or_create_session_binding(
    state: &Arc<DaemonState>,
    session_id: &str,
    cwd: &str,
) -> Result<Arc<SessionAcpBinding>, DaemonError> {
    if let Some(existing) = state.acp_bindings.read().await.get(session_id).cloned() {
        if existing.client.is_alive() {
            return Ok(existing);
        }
        // Underlying transport died; prune stale binding before rebuilding.
        state.close_session_acp_binding(session_id).await;
    }

    let pool = state.acp_pool.as_ref().ok_or_else(|| {
        DaemonError::ServiceUnavailable("Antigravity ACP warm pool is not configured".to_string())
    })?;

    let client = Arc::new(pool.acquire().await?);
    let mcp_url = format!("http://{}/mcp", state.bind_addr);
    let acp_sess = client
        .session_new(&SessionNewRequest::new(cwd, mcp_url))
        .await?;

    let binding = Arc::new(SessionAcpBinding {
        client,
        acp_session_id: acp_sess.session_id.clone(),
        cwd: cwd.to_string(),
        provider: AcpProviderKind::Antigravity,
        turn_lock: Arc::new(AsyncMutex::new(())),
    });

    {
        let mut bindings = state.acp_bindings.write().await;
        bindings.insert(session_id.to_string(), Arc::clone(&binding));
    }
    {
        let mut reverse = state.acp_to_animus_session.write().await;
        reverse.insert(acp_sess.session_id.clone(), session_id.to_string());
    }
    {
        let mut sessions = state.sessions.write().await;
        if let Some(sess) = sessions.get_mut(session_id) {
            sess.acp_session_id = Some(acp_sess.session_id);
        }
    }

    Ok(binding)
}

/// Executes a single live ACP `session/prompt` turn on the persistent [`SessionAcpBinding`] for
/// `session_id`, forwarding every `session/update` (`AgentThoughtChunk`, `ToolCall`,
/// `ToolCallUpdate`, `AgentMessageChunk`, `UsageUpdate`) in real time to `/api/v1/events` SSE
/// **while the turn is still running**.
pub async fn execute_live_acp_turn(
    state: &Arc<DaemonState>,
    session_id: &str,
    turn: u32,
    cwd: &str,
    prompt_text: &str,
) -> Result<LiveAcpTurnOutcome, DaemonError> {
    let binding = get_or_create_session_binding(state, session_id, cwd).await?;
    let _turn_guard = binding.turn_lock.lock().await;

    // Subscribe to live updates BEFORE dispatching `session/prompt` so zero chunks are missed
    // and every event hits SSE subscribers in milliseconds.
    let mut live_rx = binding.client.subscribe_updates();
    let (stop_tx, mut stop_rx) = oneshot::channel::<()>();

    let state_cl = Arc::clone(state);
    let session_id_cl = session_id.to_string();
    let acp_session_id_cl = binding.acp_session_id.clone();

    let forward_handle = tokio::spawn(async move {
        let mut tracker = TurnStreamTracker::new(&session_id_cl, turn);
        let mut response_text = String::new();
        loop {
            tokio::select! {
                biased;
                ev = live_rx.recv() => {
                    match ev {
                        Ok(ev) if ev.session_id == acp_session_id_cl => {
                            apply_acp_update(
                                &state_cl,
                                &session_id_cl,
                                turn,
                                &mut tracker,
                                &mut response_text,
                                ev.update,
                            )
                            .await;
                        }
                        Ok(_) => {}
                        Err(broadcast::error::RecvError::Lagged(skipped)) => {
                            tracing::warn!(
                                session_id = %session_id_cl,
                                skipped,
                                "ACP live update subscriber lagged"
                            );
                        }
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
                _ = &mut stop_rx => {
                    while let Ok(ev) = live_rx.try_recv() {
                        if ev.session_id == acp_session_id_cl {
                            apply_acp_update(
                                &state_cl,
                                &session_id_cl,
                                turn,
                                &mut tracker,
                                &mut response_text,
                                ev.update,
                            )
                            .await;
                        }
                    }
                    break;
                }
            }
        }
        tracker.finish(&state_cl);
        response_text
    });

    let prompt_res = binding
        .client
        .session_prompt(
            &binding.acp_session_id,
            vec![AcpContentBlock::text(prompt_text)],
        )
        .await;

    let _ = stop_tx.send(());
    let response_text = match forward_handle.await {
        Ok(text) => text,
        Err(err) => {
            tracing::warn!(session_id = %session_id, error = %err, "ACP live forwarder join failed");
            String::new()
        }
    };

    match prompt_res {
        Ok(outcome) => Ok(LiveAcpTurnOutcome {
            acp_session_id: binding.acp_session_id.clone(),
            stop_reason: outcome.result.stop_reason,
            response_text,
        }),
        Err(err) => {
            if matches!(err, AcpError::Closed | AcpError::Transport(_))
                || !binding.client.is_alive()
            {
                drop(_turn_guard);
                state.close_session_acp_binding(session_id).await;
            }
            Err(DaemonError::Acp(err))
        }
    }
}

/// Applies a single parsed [`AcpSessionUpdate`] immediately onto `TurnStreamTracker`,
/// `DaemonState` context meter, and `/api/v1/events` SSE broadcast.
async fn apply_acp_update(
    state: &Arc<DaemonState>,
    session_id: &str,
    turn: u32,
    stream_tracker: &mut TurnStreamTracker,
    response_text: &mut String,
    update: AcpSessionUpdate,
) {
    match update {
        AcpSessionUpdate::AgentThoughtChunk { text } => {
            stream_tracker.on_thinking_chunk(state, None, text);
        }
        AcpSessionUpdate::AgentMessageChunk { text } => {
            stream_tracker.flush_thinking_summary(state);
            response_text.push_str(&text);
            state.emit_event(DaemonStreamEvent::TextDelta {
                session_id: session_id.to_string(),
                turn,
                delta: text,
            });
        }
        AcpSessionUpdate::ToolCall {
            tool_call_id,
            name,
            title,
            status,
            raw_input,
        } => {
            stream_tracker.on_tool_call_started(
                state,
                tool_call_id,
                name,
                title,
                status,
                raw_input.as_ref(),
            );
        }
        AcpSessionUpdate::ToolCallUpdate {
            tool_call_id,
            status,
            raw_output,
            diff,
            ..
        } => {
            stream_tracker.on_tool_call_updated(
                state,
                &tool_call_id,
                status.as_deref(),
                raw_output.as_ref(),
                diff.as_ref(),
            );
        }
        AcpSessionUpdate::UsageUpdate {
            input_tokens,
            output_tokens,
            cache_read_tokens,
            size,
            ..
        } => {
            let mut sessions = state.sessions.write().await;
            if let Some(sess) = sessions.get_mut(session_id) {
                sess.meter.turn = turn;
                sess.meter.input_tokens = input_tokens;
                sess.meter.output_tokens = sess.meter.output_tokens.saturating_add(output_tokens);
                sess.meter.cache_read_tokens = cache_read_tokens;
                if size > 0 {
                    sess.meter.context_window_tokens = size;
                }
                if sess.meter.input_tokens > 0
                    && sess.meter.cache_hit_ratio() < DEFAULT_LOW_CACHE_HIT_THRESHOLD
                {
                    sess.consecutive_low_cache_turns =
                        sess.consecutive_low_cache_turns.saturating_add(1);
                } else {
                    sess.consecutive_low_cache_turns = 0;
                }
                sess.meter.rollover_recommended = sess
                    .meter
                    .evaluate_rollover(
                        state.current_config().memory.rollover_fallback_tokens,
                        sess.consecutive_low_cache_turns,
                    )
                    .is_some();
                state.emit_event(DaemonStreamEvent::ContextMeterUpdated {
                    meter: sess.meter.clone(),
                });
            }
        }
        _ => {}
    }
}

/// Executes a real headless CLI subprocess for non-Antigravity ACP providers (`claude-code`,
/// `codex`, `pi`, `opencode`, `custom`) under `SCRUB_ENV`.
///
/// Returns `503 ServiceUnavailable` if the provider binary is not installed locally (no fake echo!).
pub async fn execute_external_provider_prompt(
    state: &Arc<DaemonState>,
    session_id: &str,
    turn: u32,
    cwd: &str,
    provider: AcpProviderKind,
    prompt_text: &str,
) -> Result<String, DaemonError> {
    let cfg = state.current_config();
    let registry = AcpProviderRegistry::from_config(&cfg.acp)?;
    let spec = registry.get_by_kind(provider).ok_or_else(|| {
        DaemonError::ServiceUnavailable(format!(
            "ACP provider '{provider}' is not registered on this host"
        ))
    })?;

    let Some(binary_path) = resolve_provider_binary(&spec.binary) else {
        return Err(DaemonError::ServiceUnavailable(format!(
            "ACP provider '{}' executable '{}' is not installed on PATH",
            spec.id, spec.binary
        )));
    };

    let args: Vec<String> = match provider {
        AcpProviderKind::ClaudeCode => vec![
            "-p".to_string(),
            prompt_text.to_string(),
            "--output-format".to_string(),
            "text".to_string(),
        ],
        AcpProviderKind::Codex => vec!["exec".to_string(), prompt_text.to_string()],
        AcpProviderKind::Pi => vec!["-p".to_string(), prompt_text.to_string()],
        AcpProviderKind::OpenCode => vec!["run".to_string(), prompt_text.to_string()],
        AcpProviderKind::Custom => {
            let mut a = spec.base_args.clone();
            a.push(prompt_text.to_string());
            a
        }
        AcpProviderKind::Antigravity => {
            return Err(DaemonError::Internal(
                "Antigravity provider must execute via AcpWarmPool".to_string(),
            ));
        }
    };

    let mut overrides = BTreeMap::new();
    overrides.insert(
        animus_protocol::ENV_ANIMUS_CHANNEL.to_string(),
        state.spec.channel.as_str().to_string(),
    );
    overrides.insert(
        animus_acp::ENV_ANIMUS_ACP_PROVIDER.to_string(),
        provider.as_str().to_string(),
    );
    let env_map = scrub_env(std::env::vars(), &[] as &[&str], &overrides);

    let mut cmd = Command::new(&binary_path);
    cmd.args(&args)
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
        DaemonError::ServiceUnavailable(format!(
            "failed to spawn provider '{}' executable '{}': {err}",
            spec.id, spec.binary
        ))
    })?;

    let output = tokio::time::timeout(EXTERNAL_PROVIDER_TIMEOUT, child.wait_with_output())
        .await
        .map_err(|_| {
            DaemonError::ServiceUnavailable(format!(
                "provider '{}' timed out after {}s",
                spec.id,
                EXTERNAL_PROVIDER_TIMEOUT.as_secs()
            ))
        })?
        .map_err(|err| {
            DaemonError::Internal(format!("provider '{}' wait failed: {err}", spec.id))
        })?;

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();

    if !output.status.success() {
        return Err(DaemonError::Internal(format!(
            "provider '{}' exited with code {:?}: {}",
            spec.id,
            output.status.code(),
            if stderr.is_empty() { &stdout } else { &stderr }
        )));
    }

    let reply = if stdout.is_empty() { stderr } else { stdout };
    if !reply.is_empty() {
        state.emit_event(DaemonStreamEvent::TextDelta {
            session_id: session_id.to_string(),
            turn,
            delta: reply.clone(),
        });
    }
    Ok(reply)
}
