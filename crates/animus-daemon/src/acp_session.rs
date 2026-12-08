use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use animus_acp::{AcpClient, AcpContentBlock, AcpError, AcpSessionUpdate, SessionNewRequest};
use animus_protocol::{AcpProviderKind, DaemonStreamEvent, DEFAULT_LOW_CACHE_HIT_THRESHOLD};
use tokio::sync::{broadcast, oneshot, Mutex as AsyncMutex};

pub use crate::acp_external::{
    execute_external_provider_prompt, execute_external_provider_turn,
    execute_external_provider_turn_with_options, execute_session_prompt_turn,
    execute_session_prompt_turn_with_options, ExternalTurnOutcome,
};
use crate::error::DaemonError;
use crate::state::{DaemonState, TurnStreamTracker};

pub const MAX_ACP_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_POST_STOP_DRAIN_UPDATES: usize = 1024;
pub const FORWARD_JOIN_TIMEOUT: Duration = Duration::from_secs(5);
pub const DEFAULT_EPHEMERAL_TTL_SECS: u64 = 300;
pub const MAX_EPHEMERAL_TTL_SECS: u64 = 86_400;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AgentLifecycle {
    #[default]
    Resident,
    Ephemeral,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionLifecyclePolicy {
    pub lifecycle: AgentLifecycle,
    pub ttl_secs: Option<u64>,
    pub max_turns: Option<u32>,
}

impl Default for SessionLifecyclePolicy {
    fn default() -> Self {
        Self::resident()
    }
}

impl SessionLifecyclePolicy {
    pub const fn resident() -> Self {
        Self {
            lifecycle: AgentLifecycle::Resident,
            ttl_secs: None,
            max_turns: None,
        }
    }

    pub fn ephemeral(ttl_secs: u64, max_turns: Option<u32>) -> Self {
        Self {
            lifecycle: AgentLifecycle::Ephemeral,
            ttl_secs: Some(ttl_secs.min(MAX_EPHEMERAL_TTL_SECS)),
            max_turns: max_turns.map(|m| m.max(1)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionReapReason {
    ExpiredTtl,
    MaxTurnsReached,
    TerminalState,
    TransportClosed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReapedSessionRecord {
    pub session_id: String,
    pub acp_session_id: String,
    pub lifecycle: AgentLifecycle,
    pub reason: SessionReapReason,
}

pub struct SessionAcpBinding {
    pub client: Arc<AcpClient>,
    pub acp_session_id: String,
    pub cwd: String,
    pub provider: AcpProviderKind,
    pub turn_lock: Arc<AsyncMutex<()>>,
    pub lifecycle: AgentLifecycle,
    pub ttl_secs: Option<u64>,
    pub max_turns: Option<u32>,
    pub created_at: Instant,
    last_active_ms: AtomicU64,
    turns_executed: AtomicU32,
    terminal: AtomicBool,
}

impl SessionAcpBinding {
    pub fn touch_activity(&self, now: Instant) {
        let elapsed_ms = u64::try_from(now.saturating_duration_since(self.created_at).as_millis())
            .unwrap_or(u64::MAX);
        self.last_active_ms.store(elapsed_ms, Ordering::Release);
    }

    pub fn record_turn_completed(&self, now: Instant) -> u32 {
        self.touch_activity(now);
        self.turns_executed
            .fetch_add(1, Ordering::AcqRel)
            .saturating_add(1)
    }

    pub fn turns_executed(&self) -> u32 {
        self.turns_executed.load(Ordering::Acquire)
    }

    pub fn mark_terminal(&self) {
        self.terminal.store(true, Ordering::Release);
    }

    pub fn is_terminal(&self) -> bool {
        self.terminal.load(Ordering::Acquire)
    }

    pub fn evaluate_reap_reason(&self, now: Instant) -> Option<SessionReapReason> {
        if !self.client.is_alive() {
            return Some(SessionReapReason::TransportClosed);
        }
        if self.lifecycle == AgentLifecycle::Resident {
            return None;
        }
        if self.terminal.load(Ordering::Acquire) {
            return Some(SessionReapReason::TerminalState);
        }
        if let Some(max_turns) = self.max_turns {
            if self.turns_executed.load(Ordering::Acquire) >= max_turns {
                return Some(SessionReapReason::MaxTurnsReached);
            }
        }
        if let Some(ttl_secs) = self.ttl_secs {
            let offset_ms = self.last_active_ms.load(Ordering::Acquire);
            let last_active = self
                .created_at
                .checked_add(Duration::from_millis(offset_ms))
                .unwrap_or(self.created_at);
            if now.saturating_duration_since(last_active) >= Duration::from_secs(ttl_secs) {
                return Some(SessionReapReason::ExpiredTtl);
            }
        }
        None
    }
}

#[derive(Debug, Clone)]
pub struct LiveAcpTurnOutcome {
    pub acp_session_id: String,
    pub stop_reason: String,
    pub response_text: String,
}

fn append_bounded_utf8(dst: &mut String, chunk: &str, max_bytes: usize) {
    let remaining = max_bytes.saturating_sub(dst.len());
    if remaining == 0 || chunk.is_empty() {
        return;
    }
    if chunk.len() <= remaining {
        dst.push_str(chunk);
        return;
    }
    let mut end = 0usize;
    for (idx, ch) in chunk.char_indices() {
        let next_end = idx + ch.len_utf8();
        if next_end > remaining {
            break;
        }
        end = next_end;
    }
    if let Some(prefix) = chunk.get(..end) {
        dst.push_str(prefix);
    }
}

pub async fn get_or_create_session_binding(
    state: &Arc<DaemonState>,
    session_id: &str,
    cwd: &str,
) -> Result<Arc<SessionAcpBinding>, DaemonError> {
    get_or_create_session_binding_with_lifecycle(
        state,
        session_id,
        cwd,
        SessionLifecyclePolicy::resident(),
    )
    .await
}

pub async fn get_or_create_session_binding_with_lifecycle(
    state: &Arc<DaemonState>,
    session_id: &str,
    cwd: &str,
    policy: SessionLifecyclePolicy,
) -> Result<Arc<SessionAcpBinding>, DaemonError> {
    let now = Instant::now();
    if let Some(existing) = state.acp_bindings.read().await.get(session_id).cloned() {
        if existing.evaluate_reap_reason(now).is_none() {
            existing.touch_activity(now);
            return Ok(existing);
        }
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
        lifecycle: policy.lifecycle,
        ttl_secs: policy.ttl_secs,
        max_turns: policy.max_turns,
        created_at: Instant::now(),
        last_active_ms: AtomicU64::new(0),
        turns_executed: AtomicU32::new(0),
        terminal: AtomicBool::new(false),
    });

    let existing_winner = {
        let mut bindings = state.acp_bindings.write().await;
        bindings.retain(|_, b| b.client.is_alive());
        if let Some(existing) = bindings.get(session_id) {
            Some(Arc::clone(existing))
        } else {
            bindings.insert(session_id.to_string(), Arc::clone(&binding));
            None
        }
    };
    if let Some(winner) = existing_winner {
        let _ = binding.client.close().await;
        return Ok(winner);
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

pub async fn mark_session_binding_terminal(state: &Arc<DaemonState>, session_id: &str) -> bool {
    if let Some(binding) = state.acp_bindings.read().await.get(session_id) {
        binding.mark_terminal();
        true
    } else {
        false
    }
}

pub async fn reap_ephemeral_session(state: &Arc<DaemonState>, session_id: &str) {
    let _ = mark_session_binding_terminal(state, session_id).await;
    state.close_session_acp_binding(session_id).await;
    state.sessions.write().await.remove(session_id);
    state
        .session_permission_policies
        .write()
        .await
        .remove(session_id);
}

pub async fn sweep_acp_session_bindings(state: &Arc<DaemonState>) -> Vec<ReapedSessionRecord> {
    sweep_acp_session_bindings_at(state, Instant::now()).await
}

pub async fn sweep_acp_session_bindings_at(
    state: &Arc<DaemonState>,
    now: Instant,
) -> Vec<ReapedSessionRecord> {
    let mut candidates: Vec<ReapedSessionRecord> = {
        let bindings = state.acp_bindings.read().await;
        bindings
            .iter()
            .filter_map(|(session_id, binding)| {
                binding
                    .evaluate_reap_reason(now)
                    .map(|reason| ReapedSessionRecord {
                        session_id: session_id.clone(),
                        acp_session_id: binding.acp_session_id.clone(),
                        lifecycle: binding.lifecycle,
                        reason,
                    })
            })
            .collect()
    };
    candidates.sort_by(|a, b| a.session_id.cmp(&b.session_id));

    for rec in &candidates {
        state.close_session_acp_binding(&rec.session_id).await;
        let mut sessions = state.sessions.write().await;
        if let Some(sess) = sessions.get_mut(&rec.session_id) {
            if sess.acp_session_id.as_deref() == Some(rec.acp_session_id.as_str()) {
                sess.acp_session_id = None;
            }
        }
    }

    candidates
}

pub async fn execute_live_acp_turn(
    state: &Arc<DaemonState>,
    session_id: &str,
    turn: u32,
    cwd: &str,
    prompt_text: &str,
) -> Result<LiveAcpTurnOutcome, DaemonError> {
    let binding = get_or_create_session_binding(state, session_id, cwd).await?;
    let _turn_guard = binding.turn_lock.lock().await;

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
                    let mut drained = 0usize;
                    while drained < MAX_POST_STOP_DRAIN_UPDATES {
                        let Ok(ev) = live_rx.try_recv() else {
                            break;
                        };
                        drained += 1;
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

    struct ForwardAbortGuard {
        abort_handle: tokio::task::AbortHandle,
        disarmed: bool,
    }
    impl Drop for ForwardAbortGuard {
        fn drop(&mut self) {
            if !self.disarmed {
                self.abort_handle.abort();
            }
        }
    }

    let mut forward_guard = ForwardAbortGuard {
        abort_handle: forward_handle.abort_handle(),
        disarmed: false,
    };

    let prompt_res = binding
        .client
        .session_prompt(
            &binding.acp_session_id,
            vec![AcpContentBlock::text(prompt_text)],
        )
        .await;

    let _ = stop_tx.send(());
    let response_text = match tokio::time::timeout(FORWARD_JOIN_TIMEOUT, forward_handle).await {
        Ok(Ok(text)) => {
            forward_guard.disarmed = true;
            text
        }
        Ok(Err(err)) => {
            forward_guard.disarmed = true;
            tracing::warn!(
                session_id = %session_id,
                error = %err,
                "ACP live forwarder join failed"
            );
            String::new()
        }
        Err(_) => {
            forward_guard.abort_handle.abort();
            forward_guard.disarmed = true;
            tracing::warn!(
                session_id = %session_id,
                timeout_secs = FORWARD_JOIN_TIMEOUT.as_secs(),
                "ACP live forwarder join timed out; aborted"
            );
            String::new()
        }
    };

    match prompt_res {
        Ok(outcome) => {
            let now = Instant::now();
            binding.record_turn_completed(now);
            let should_reap = binding.lifecycle == AgentLifecycle::Ephemeral
                && (outcome.result.stop_reason.eq_ignore_ascii_case("cancelled")
                    || binding.evaluate_reap_reason(now).is_some());
            if should_reap {
                binding.mark_terminal();
                drop(_turn_guard);
                state.close_session_acp_binding(session_id).await;
            }
            Ok(LiveAcpTurnOutcome {
                acp_session_id: binding.acp_session_id.clone(),
                stop_reason: outcome.result.stop_reason,
                response_text,
            })
        }
        Err(err) => {
            if matches!(err, AcpError::Closed | AcpError::Transport(_))
                || !binding.client.is_alive()
                || binding.lifecycle == AgentLifecycle::Ephemeral
            {
                if binding.lifecycle == AgentLifecycle::Ephemeral {
                    binding.mark_terminal();
                }
                drop(_turn_guard);
                state.close_session_acp_binding(session_id).await;
            }
            Err(DaemonError::Acp(err))
        }
    }
}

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
            append_bounded_utf8(response_text, &text, MAX_ACP_RESPONSE_BYTES);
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

#[cfg(test)]
mod tests {
    use animus_acp::{AcpProcessConfig, AcpWarmPool, MockTransportFactory};
    use animus_protocol::{Channel, ChannelSpec, ProfileConfig};

    use super::*;

    #[test]
    fn append_bounded_utf8_enforces_ascii_cap_and_idempotency() {
        let mut buf = String::new();
        append_bounded_utf8(&mut buf, "hello", 8);
        assert_eq!(buf, "hello");

        append_bounded_utf8(&mut buf, " world!", 8);
        assert_eq!(buf, "hello wo");
        assert_eq!(buf.len(), 8);

        append_bounded_utf8(&mut buf, "extra", 8);
        assert_eq!(buf, "hello wo");
        assert_eq!(buf.len(), 8);

        let mut already_over = String::from("0123456789");
        append_bounded_utf8(&mut already_over, "abc", 4);
        assert_eq!(already_over, "0123456789");
    }

    #[test]
    fn append_bounded_utf8_truncates_on_multibyte_char_boundaries() {
        let mut zh = String::new();
        append_bounded_utf8(&mut zh, "你好世界", 5);
        assert_eq!(zh, "你");
        assert_eq!(zh.len(), 3);

        append_bounded_utf8(&mut zh, "好", 5);
        assert_eq!(zh, "你");
        assert_eq!(zh.len(), 3);

        append_bounded_utf8(&mut zh, "ab", 5);
        assert_eq!(zh, "你ab");
        assert_eq!(zh.len(), 5);

        let mut emoji = String::new();
        append_bounded_utf8(&mut emoji, "a🚀b", 4);
        assert_eq!(emoji, "a");

        let mut emoji_exact = String::new();
        append_bounded_utf8(&mut emoji_exact, "a🚀b", 5);
        assert_eq!(emoji_exact, "a🚀");
        assert_eq!(emoji_exact.len(), 5);

        append_bounded_utf8(&mut emoji_exact, "✨", 5);
        assert_eq!(emoji_exact, "a🚀");
    }

    #[tokio::test]
    async fn apply_acp_update_accumulates_bounded_text_and_meters_usage() {
        let Ok(dir) = tempfile::tempdir() else {
            panic!("failed to create tempdir");
        };
        let spec = ChannelSpec::from_profile_dir(Channel::Dev, dir.path().join(".animus-dev"));
        let Ok(state) = DaemonState::new(spec, ProfileConfig::default(), None) else {
            panic!("failed to initialize daemon state");
        };
        let session_id = "sess-acp-update-test";
        let _ = state.ensure_session(session_id).await;
        let mut event_rx = state.event_tx.subscribe();

        let mut tracker = TurnStreamTracker::new(session_id, 1);
        let mut response_text = String::new();

        apply_acp_update(
            &state,
            session_id,
            1,
            &mut tracker,
            &mut response_text,
            AcpSessionUpdate::AgentMessageChunk {
                text: "hello ".to_string(),
            },
        )
        .await;
        apply_acp_update(
            &state,
            session_id,
            1,
            &mut tracker,
            &mut response_text,
            AcpSessionUpdate::AgentMessageChunk {
                text: "世界🚀".to_string(),
            },
        )
        .await;
        assert_eq!(response_text, "hello 世界🚀");

        let mut text_deltas = Vec::new();
        while let Ok(ev) = event_rx.try_recv() {
            if let DaemonStreamEvent::TextDelta { delta, .. } = ev {
                text_deltas.push(delta);
            }
        }
        assert_eq!(
            text_deltas,
            vec!["hello ".to_string(), "世界🚀".to_string()]
        );

        response_text = "a".repeat(MAX_ACP_RESPONSE_BYTES - 2);
        apply_acp_update(
            &state,
            session_id,
            1,
            &mut tracker,
            &mut response_text,
            AcpSessionUpdate::AgentMessageChunk {
                text: "你好".to_string(),
            },
        )
        .await;
        assert_eq!(response_text.len(), MAX_ACP_RESPONSE_BYTES - 2);

        apply_acp_update(
            &state,
            session_id,
            1,
            &mut tracker,
            &mut response_text,
            AcpSessionUpdate::AgentMessageChunk {
                text: "xyz".to_string(),
            },
        )
        .await;
        assert_eq!(response_text.len(), MAX_ACP_RESPONSE_BYTES);
        assert!(response_text.ends_with("xy"));

        apply_acp_update(
            &state,
            session_id,
            1,
            &mut tracker,
            &mut response_text,
            AcpSessionUpdate::UsageUpdate {
                used: 0,
                size: 128_000,
                input_tokens: 1_000,
                output_tokens: 250,
                cache_read_tokens: 100,
                cost: None,
            },
        )
        .await;

        {
            let sessions = state.sessions.read().await;
            let Some(sess) = sessions.get(session_id) else {
                panic!("session missing after usage update");
            };
            assert_eq!(sess.meter.turn, 1);
            assert_eq!(sess.meter.input_tokens, 1_000);
            assert_eq!(sess.meter.output_tokens, 250);
            assert_eq!(sess.meter.cache_read_tokens, 100);
            assert_eq!(sess.meter.context_window_tokens, 128_000);
            assert_eq!(sess.consecutive_low_cache_turns, 1);
        }

        let mut saw_meter_event = false;
        while let Ok(ev) = event_rx.try_recv() {
            if let DaemonStreamEvent::ContextMeterUpdated { meter } = ev {
                assert_eq!(meter.input_tokens, 1_000);
                assert_eq!(meter.output_tokens, 250);
                saw_meter_event = true;
            }
        }
        assert!(saw_meter_event);

        apply_acp_update(
            &state,
            session_id,
            2,
            &mut tracker,
            &mut response_text,
            AcpSessionUpdate::UsageUpdate {
                used: 0,
                size: 0,
                input_tokens: 1_000,
                output_tokens: 50,
                cache_read_tokens: 900,
                cost: None,
            },
        )
        .await;

        let sessions = state.sessions.read().await;
        let Some(sess) = sessions.get(session_id) else {
            panic!("session missing after second usage update");
        };
        assert_eq!(sess.meter.turn, 2);
        assert_eq!(sess.meter.output_tokens, 300);
        assert_eq!(sess.meter.context_window_tokens, 128_000);
        assert_eq!(sess.consecutive_low_cache_turns, 0);
    }

    #[tokio::test]
    async fn lifecycle_sweep_reaps_ephemeral_ttl_max_turns_and_terminal_while_keeping_resident() {
        let dir = tempfile::tempdir().unwrap();
        let spec = ChannelSpec::from_profile_dir(Channel::Dev, dir.path().join(".animus-dev"));
        let cfg = ProfileConfig::default();
        let acp_cfg = AcpProcessConfig::from_channel_spec(&spec, &cfg.acp).unwrap();
        let pool = Arc::new(
            AcpWarmPool::with_factory(acp_cfg, Arc::new(MockTransportFactory::new())).unwrap(),
        );
        let state = DaemonState::new(spec, cfg, Some(pool)).unwrap();

        let _ = state.ensure_session("sess-resident").await;
        let _ = state.ensure_session("sess-eph-ttl").await;
        let _ = state.ensure_session("sess-eph-turns").await;
        let _ = state.ensure_session("sess-eph-term").await;

        let res_b = get_or_create_session_binding_with_lifecycle(
            &state,
            "sess-resident",
            "/tmp",
            SessionLifecyclePolicy::resident(),
        )
        .await
        .unwrap();
        let ttl_b = get_or_create_session_binding_with_lifecycle(
            &state,
            "sess-eph-ttl",
            "/tmp",
            SessionLifecyclePolicy::ephemeral(60, Some(5)),
        )
        .await
        .unwrap();
        let turns_b = get_or_create_session_binding_with_lifecycle(
            &state,
            "sess-eph-turns",
            "/tmp",
            SessionLifecyclePolicy::ephemeral(300, Some(2)),
        )
        .await
        .unwrap();
        let _term_b = get_or_create_session_binding_with_lifecycle(
            &state,
            "sess-eph-term",
            "/tmp",
            SessionLifecyclePolicy::ephemeral(300, Some(5)),
        )
        .await
        .unwrap();

        let base = Instant::now();
        assert!(sweep_acp_session_bindings_at(&state, base).await.is_empty());

        assert!(mark_session_binding_terminal(&state, "sess-eph-term").await);
        turns_b.record_turn_completed(base);
        turns_b.record_turn_completed(base);
        let first = sweep_acp_session_bindings_at(&state, base + Duration::from_secs(10)).await;
        assert_eq!(first.len(), 2);
        assert_eq!(first[0].session_id, "sess-eph-term");
        assert_eq!(first[0].reason, SessionReapReason::TerminalState);
        assert_eq!(first[1].session_id, "sess-eph-turns");
        assert_eq!(first[1].reason, SessionReapReason::MaxTurnsReached);

        let second = sweep_acp_session_bindings_at(&state, base + Duration::from_secs(65)).await;
        assert_eq!(second.len(), 1);
        assert_eq!(second[0].session_id, "sess-eph-ttl");
        assert_eq!(second[0].reason, SessionReapReason::ExpiredTtl);
        assert!(!ttl_b.client.is_alive());

        let third = sweep_acp_session_bindings_at(&state, base + Duration::from_secs(86_400)).await;
        assert!(third.is_empty());
        assert!(res_b.client.is_alive());
        assert!(state
            .acp_bindings
            .read()
            .await
            .contains_key("sess-resident"));
    }
}
