use std::sync::Arc;
use std::time::Duration;

use animus_acp::{AcpClient, AcpSessionUpdate};
use animus_protocol::security::truncate_utf8_bytes;
use animus_protocol::{DaemonStreamEvent, DEFAULT_LOW_CACHE_HIT_THRESHOLD};
use tokio::sync::broadcast::error::{RecvError, TryRecvError};
use tokio::sync::oneshot;
use tokio::task::{AbortHandle, JoinHandle};

use crate::state::{DaemonState, TurnStreamTracker};

pub const MAX_ACP_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_POST_STOP_DRAIN_UPDATES: usize = 1024;
pub const FORWARD_JOIN_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone)]
pub struct LiveAcpTurnOutcome {
    pub acp_session_id: String,
    pub stop_reason: String,
    pub response_text: String,
}

pub(super) struct ForwardAbortGuard(Option<AbortHandle>);

impl ForwardAbortGuard {
    fn disarm(&mut self) {
        self.0 = None;
    }

    fn abort_and_disarm(&mut self) {
        if let Some(handle) = self.0.take() {
            handle.abort();
        }
    }
}

impl Drop for ForwardAbortGuard {
    fn drop(&mut self) {
        self.abort_and_disarm();
    }
}

pub(super) fn append_bounded_utf8(dst: &mut String, chunk: &str, max_bytes: usize) {
    let remaining = max_bytes.saturating_sub(dst.len());
    if remaining > 0 && !chunk.is_empty() {
        dst.push_str(truncate_utf8_bytes(chunk, remaining));
    }
}

pub(super) fn spawn_update_forwarder(
    state: Arc<DaemonState>,
    client: &AcpClient,
    session_id: String,
    acp_session_id: String,
    turn: u32,
) -> (JoinHandle<String>, oneshot::Sender<()>, ForwardAbortGuard) {
    let mut live_rx = client.subscribe_updates();
    let (stop_tx, mut stop_rx) = oneshot::channel::<()>();

    let handle = tokio::spawn(async move {
        let mut tracker = TurnStreamTracker::new(&session_id, turn);
        let mut response_text = String::new();
        loop {
            tokio::select! {
                biased;
                ev = live_rx.recv() => match ev {
                    Ok(ev) if ev.session_id == acp_session_id => {
                        apply_acp_update(&state, &session_id, turn, &mut tracker, &mut response_text, ev.update).await;
                    }
                    Ok(_) => {}
                    Err(RecvError::Lagged(skipped)) => {
                        tracing::warn!(session_id = %session_id, skipped, "ACP live update subscriber lagged");
                    }
                    Err(RecvError::Closed) => break,
                },
                _ = &mut stop_rx => {
                    let mut drained = 0usize;
                    while drained < MAX_POST_STOP_DRAIN_UPDATES {
                        match live_rx.try_recv() {
                            Ok(ev) => {
                                drained += 1;
                                if ev.session_id == acp_session_id {
                                    apply_acp_update(&state, &session_id, turn, &mut tracker, &mut response_text, ev.update).await;
                                }
                            }
                            Err(TryRecvError::Lagged(skipped)) => {
                                tracing::warn!(session_id = %session_id, skipped, "ACP live update subscriber lagged during drain");
                            }
                            Err(TryRecvError::Empty | TryRecvError::Closed) => break,
                        }
                    }
                    break;
                }
            }
        }
        tracker.finish(&state);
        response_text
    });

    let guard = ForwardAbortGuard(Some(handle.abort_handle()));
    (handle, stop_tx, guard)
}

pub(super) async fn join_update_forwarder(
    session_id: &str,
    handle: JoinHandle<String>,
    guard: &mut ForwardAbortGuard,
) -> String {
    match tokio::time::timeout(FORWARD_JOIN_TIMEOUT, handle).await {
        Ok(Ok(text)) => {
            guard.disarm();
            text
        }
        Ok(Err(err)) => {
            guard.disarm();
            tracing::warn!(session_id = %session_id, error = %err, "ACP live forwarder join failed");
            String::new()
        }
        Err(_) => {
            guard.abort_and_disarm();
            tracing::warn!(
                session_id = %session_id,
                timeout_secs = FORWARD_JOIN_TIMEOUT.as_secs(),
                "ACP live forwarder join timed out; aborted"
            );
            String::new()
        }
    }
}

pub(super) async fn apply_acp_update(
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
            let Some(sess) = sessions.get_mut(session_id) else {
                return;
            };
            sess.meter.turn = turn;
            sess.meter.input_tokens = input_tokens;
            sess.meter.output_tokens = sess.meter.output_tokens.saturating_add(output_tokens);
            sess.meter.cache_read_tokens = cache_read_tokens;
            if size > 0 {
                sess.meter.context_window_tokens = size;
            }
            sess.consecutive_low_cache_turns = if sess.meter.input_tokens > 0
                && sess.meter.cache_hit_ratio() < DEFAULT_LOW_CACHE_HIT_THRESHOLD
            {
                sess.consecutive_low_cache_turns.saturating_add(1)
            } else {
                0
            };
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
        _ => {}
    }
}
