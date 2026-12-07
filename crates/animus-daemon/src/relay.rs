use std::sync::{atomic::Ordering, Arc};
use std::time::Duration;

use animus_protocol::a2a::{
    error_codes, A2aStructuredError, HarnessHealth, RelayEnvelope, RelayFrame, StreamResponse,
    A2A_WIRE_VERSION,
};
use animus_protocol::ANIMUS_VERSION;
use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use tokio::sync::{broadcast, mpsc, watch, OwnedSemaphorePermit, Semaphore};
use tokio_tungstenite::tungstenite::{
    client::IntoClientRequest, http::HeaderValue, Error as WsError, Message as WsMessage,
};
use url::Url;

use crate::a2a::{
    a2a_error, build_agent_card, dispatch_a2a_operation, is_stream_closing_event,
    A2aDispatchOutcome,
};
use crate::error::DaemonError;
use crate::state::DaemonState;

pub const MAX_RELAY_FRAME_BYTES: usize = 256 * 1024;
pub const DEFAULT_RELAY_HEARTBEAT_MS: u64 = 25_000;
pub const MAX_RECONNECT_BACKOFF_MS: u64 = 30_000;
pub const CLOSE_CODE_SUPERSEDED_EPOCH: u16 = 4001;
pub const MAX_CONCURRENT_RELAY_STREAMS: usize = 64;
pub const MAX_RELAY_OUTBOUND_QUEUE: usize = 512;
const RELAY_CANCEL_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone)]
pub struct RelayConnectorConfig {
    pub relay_url: String,
    pub harness_id: String,
    pub cf_access_client_id: Option<String>,
    pub cf_access_client_secret: Option<String>,
    pub handshake_timeout_ms: u64,
    pub initial_backoff_ms: u64,
    pub max_backoff_ms: u64,
    pub heartbeat_override_ms: Option<u64>,
}

impl RelayConnectorConfig {
    pub fn from_state(state: &DaemonState) -> Self {
        let cfg = state.current_config();
        Self {
            relay_url: cfg.a2a.relay_url,
            harness_id: state.harness_id.clone(),
            cf_access_client_id: std::env::var("ANIMUS_CF_ACCESS_CLIENT_ID").ok(),
            cf_access_client_secret: std::env::var("ANIMUS_CF_ACCESS_CLIENT_SECRET").ok(),
            handshake_timeout_ms: 10_000,
            initial_backoff_ms: cfg.a2a.reconnect_backoff_ms.max(100),
            max_backoff_ms: MAX_RECONNECT_BACKOFF_MS,
            heartbeat_override_ms: None,
        }
    }
}

pub fn compute_reconnect_backoff_ms(
    base_ms: u64,
    attempt: u32,
    max_ms: u64,
    jitter_ms: u64,
) -> u64 {
    let factor = 1u64.checked_shl(attempt.min(16)).unwrap_or(u64::MAX);
    base_ms
        .saturating_mul(factor)
        .min(max_ms)
        .saturating_add(jitter_ms % 1000)
}

pub struct RelayConnector {
    state: Arc<DaemonState>,
    config: RelayConnectorConfig,
}

impl RelayConnector {
    pub fn new(state: Arc<DaemonState>, config: RelayConnectorConfig) -> Self {
        Self { state, config }
    }

    pub async fn run_until_shutdown(self, mut shutdown_rx: watch::Receiver<bool>) {
        let mut attempt: u32 = 0;

        loop {
            if *shutdown_rx.borrow() {
                break;
            }

            let session_res = self.connect_and_serve_once(&mut shutdown_rx).await;
            {
                let mut st = self.state.relay_status.write().await;
                st.connected = false;
                if let Err(ref err) = session_res {
                    st.last_error = Some(err.to_string());
                }
            }

            match session_res {
                Ok(DisconnectReason::Shutdown) => break,
                Ok(DisconnectReason::SupersededEpoch) => {
                    tracing::warn!(harness_id = %self.config.harness_id, "relay superseded (close 4001); backing off");
                    attempt = attempt.saturating_add(1);
                }
                Ok(DisconnectReason::RemoteClosed) => attempt = 0,
                Err(err) => {
                    tracing::warn!(harness_id = %self.config.harness_id, attempt, error = %err, "relay error; scheduling reconnect");
                    attempt = attempt.saturating_add(1);
                }
            }

            {
                let mut st = self.state.relay_status.write().await;
                st.reconnect_attempts = st.reconnect_attempts.saturating_add(1);
            }

            let jitter = random_jitter_ms();
            let delay_ms = compute_reconnect_backoff_ms(
                self.config.initial_backoff_ms,
                attempt,
                self.config.max_backoff_ms,
                jitter,
            );

            tokio::select! {
                _ = tokio::time::sleep(Duration::from_millis(delay_ms)) => {}
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                }
            }
        }
    }

    pub async fn connect_and_serve_once(
        &self,
        shutdown_rx: &mut watch::Receiver<bool>,
    ) -> Result<DisconnectReason, DaemonError> {
        let (cfg, state) = (&self.config, &self.state);
        validate_relay_url(&cfg.relay_url)?;
        let mut ws_req = cfg
            .relay_url
            .as_str()
            .into_client_request()
            .map_err(|e| DaemonError::BadRequest(format!("invalid relay URL: {e}")))?;
        let headers = ws_req.headers_mut();
        headers.insert(
            "X-Animus-Harness-Id",
            HeaderValue::from_str(&cfg.harness_id)
                .map_err(|e| DaemonError::BadRequest(e.to_string()))?,
        );
        headers.insert(
            "X-Animus-Channel",
            HeaderValue::from_static(state.spec.channel.as_str()),
        );
        if let (Some(id), Some(sec)) = (&cfg.cf_access_client_id, &cfg.cf_access_client_secret) {
            if let (Ok(id_h), Ok(sec_h)) = (HeaderValue::from_str(id), HeaderValue::from_str(sec)) {
                headers.insert("CF-Access-Client-Id", id_h);
                headers.insert("CF-Access-Client-Secret", sec_h);
            }
        }
        let handshake_timeout = Duration::from_millis(cfg.handshake_timeout_ms);
        let (ws_stream, _) =
            tokio::time::timeout(handshake_timeout, tokio_tungstenite::connect_async(ws_req))
                .await
                .map_err(|_| DaemonError::Internal("relay websocket connect timed out".into()))?
                .map_err(|e| {
                    DaemonError::Internal(format!("relay websocket connect failed: {e}"))
                })?;
        let (mut ws_sink, mut ws_source) = ws_stream.split();

        let challenge_env =
            recv_handshake_envelope(&mut ws_source, handshake_timeout, "auth.challenge").await?;
        let RelayFrame::AuthChallenge {
            nonce, hub_origin, ..
        } = challenge_env.frame
        else {
            return Err(DaemonError::BadRequest(format!(
                "expected auth.challenge frame, got {:?}",
                challenge_env.frame
            )));
        };

        let ts = Utc::now().timestamp_millis();
        let sig = self.state.identity.sign_relay_challenge(
            &hub_origin,
            &self.config.harness_id,
            self.state.spec.channel,
            &nonce,
            ts,
        );
        let public_base = format!(
            "{}/a2a/{}",
            hub_origin.trim_end_matches('/'),
            self.config.harness_id
        );
        let card = build_agent_card(&self.state, &public_base, false)
            .map_err(|e| DaemonError::Internal(e.message))?;

        let verify_env = RelayEnvelope::v1(RelayFrame::AuthVerify {
            harness_id: self.config.harness_id.clone(),
            channel: self.state.spec.channel,
            key_id: self.state.identity.key_id().to_string(),
            ts,
            sig,
            agent_card: Box::new(card.clone()),
        });
        send_relay_envelope_with_metadata(&self.state, &mut ws_sink, &verify_env).await?;

        let ok_env = recv_handshake_envelope(&mut ws_source, handshake_timeout, "auth.ok").await?;
        let RelayFrame::AuthOk {
            epoch,
            hub_key_id,
            hub_pub_key_b64,
            heartbeat_ms,
            ..
        } = ok_env.frame
        else {
            return Err(DaemonError::SecurityViolation(format!(
                "expected auth.ok frame, got {:?}",
                ok_env.frame
            )));
        };

        let prev_epoch = self.state.relay_epoch.load(Ordering::SeqCst);
        if prev_epoch > 0 && epoch < prev_epoch {
            return Err(DaemonError::SecurityViolation(format!(
                "stale relay epoch {epoch} rejected (current active epoch {prev_epoch})"
            )));
        }
        self.state.relay_epoch.store(epoch, Ordering::SeqCst);

        {
            let mut st = self.state.relay_status.write().await;
            st.connected = true;
            st.active_epoch = epoch;
            st.hub_key_id = Some(hub_key_id);
            st.hub_pub_key_b64 = Some(hub_pub_key_b64);
            st.last_connected_at = Some(Utc::now());
            st.last_error = None;
        }

        let health = HarnessHealth {
            acp_pool_ready: match &self.state.acp_pool {
                Some(pool) => pool.ready_count().await > 0,
                None => true,
            },
            active_tasks: self.state.a2a_tasks.read().await.len() as u32,
            revert_rate: Some(self.state.current_revert_rate()),
            daemon_version: ANIMUS_VERSION.to_string(),
        };
        let card_env = RelayEnvelope::v1(RelayFrame::CardUpdate {
            agent_card: Box::new(card),
            health,
        });
        let _ = send_relay_envelope_with_metadata(&self.state, &mut ws_sink, &card_env).await;
        let noema_update = crate::noema::build_noema_update_frame(&self.state).await;
        if let Ok(text) = serde_json::to_string(&noema_update) {
            if text.len() <= MAX_RELAY_FRAME_BYTES {
                let _ = ws_sink.send(WsMessage::Text(text.into())).await;
            }
        }

        let default_hb = if heartbeat_ms != 0 {
            heartbeat_ms
        } else {
            DEFAULT_RELAY_HEARTBEAT_MS
        };
        let effective_hb = cfg.heartbeat_override_ms.unwrap_or(default_hb);
        let mut heartbeat = tokio::time::interval(Duration::from_millis(effective_hb));
        heartbeat.tick().await;
        let (bridge_tx, mut bridge_rx) = mpsc::unbounded_channel::<WsMessage>();
        let (a2a_outbound_tx, mut a2a_outbound_rx) = mpsc::channel(MAX_RELAY_OUTBOUND_QUEUE);
        let (conn_cancel_tx, conn_cancel_rx) = watch::channel(false);
        let request_semaphore = Arc::new(Semaphore::new(MAX_CONCURRENT_RELAY_STREAMS));
        let cancel_semaphore = Arc::new(Semaphore::new(MAX_CONCURRENT_RELAY_STREAMS));
        state.mesh.attach_relay_sender(bridge_tx.clone()).await;
        state.noema.attach_relay_sender(bridge_tx.clone()).await;
        let mut last_inbound_at = tokio::time::Instant::now();
        let pong_watchdog_limit = Duration::from_millis(effective_hb.saturating_mul(3).max(1_500));
        let disconnect_reason = loop {
            tokio::select! {
                _ = shutdown_rx.changed() => if *shutdown_rx.borrow() {
                    let _ = ws_sink.send(WsMessage::Close(None)).await;
                    break Ok(DisconnectReason::Shutdown);
                },
                _ = heartbeat.tick() => {
                    if last_inbound_at.elapsed() > pong_watchdog_limit {
                        tracing::warn!(elapsed_ms = last_inbound_at.elapsed().as_millis() as u64, "relay pong watchdog expired; reconnecting");
                        break Ok(DisconnectReason::RemoteClosed);
                    }
                    if ws_sink.send(WsMessage::Text("ping".into())).await.is_err() {
                        break Ok(DisconnectReason::RemoteClosed);
                    }
                }
                Some(msg) = bridge_rx.recv() => if ws_sink.send(msg).await.is_err() {
                    break Ok(DisconnectReason::RemoteClosed);
                },
                Some(msg) = a2a_outbound_rx.recv() => if ws_sink.send(msg).await.is_err() {
                    break Ok(DisconnectReason::RemoteClosed);
                },
                incoming = ws_source.next() => match incoming {
                    Some(Ok(WsMessage::Text(text))) => {
                        last_inbound_at = tokio::time::Instant::now();
                        let s = text.as_str();
                        if s == "pong" { continue; }
                        if s == "ping" { let _ = bridge_tx.send(WsMessage::Text("pong".into())); continue; }
                        match serde_json::from_str::<serde_json::Value>(s) {
                            Ok(val) => {
                                if crate::mesh::try_handle_relay_mesh_frame(state, &val, &bridge_tx).await
                                    || crate::noema::try_handle_relay_noema_frame(state, &val, &bridge_tx).await
                                {
                                    continue;
                                }
                                match serde_json::from_value::<RelayEnvelope>(val) {
                                    Ok(env) => self.handle_inbound_frame(
                                        env.frame, &public_base, a2a_outbound_tx.clone(),
                                        conn_cancel_rx.clone(), Arc::clone(&request_semaphore), Arc::clone(&cancel_semaphore),
                                    ),
                                    Err(err) => tracing::warn!(error = %err, "ignoring malformed RelayEnvelope text frame"),
                                }
                            }
                            Err(err) => tracing::warn!(error = %err, "ignoring malformed JSON relay text frame"),
                        }
                    }
                    Some(Ok(WsMessage::Close(frame))) => break Ok(if frame.as_ref().is_some_and(|c| u16::from(c.code) == CLOSE_CODE_SUPERSEDED_EPOCH) {
                        DisconnectReason::SupersededEpoch
                    } else {
                        DisconnectReason::RemoteClosed
                    }),
                    Some(Ok(WsMessage::Ping(payload))) => { let _ = bridge_tx.send(WsMessage::Pong(payload)); }
                    Some(Ok(_)) => {}
                    Some(Err(err)) => break Err(DaemonError::Internal(format!("relay stream read error: {err}"))),
                    None => break Ok(DisconnectReason::RemoteClosed),
                }
            }
        };
        let _ = conn_cancel_tx.send(true);
        state.mesh.detach_relay_sender().await;
        state.noema.detach_relay_sender().await;
        disconnect_reason
    }

    pub(crate) fn handle_inbound_frame(
        &self,
        frame: RelayFrame,
        public_base: &str,
        a2a_outbound_tx: mpsc::Sender<WsMessage>,
        conn_cancel_rx: watch::Receiver<bool>,
        request_semaphore: Arc<Semaphore>,
        cancel_semaphore: Arc<Semaphore>,
    ) {
        match frame {
            RelayFrame::A2aRequest {
                ref stream_id,
                streaming,
                ..
            } => {
                let Ok(permit) = request_semaphore.try_acquire_owned() else {
                    let msg = format!(
                        "concurrent relay request limit ({MAX_CONCURRENT_RELAY_STREAMS}) reached"
                    );
                    let err = a2a_error(
                        error_codes::INTERNAL_ERROR,
                        429,
                        "RESOURCE_EXHAUSTED",
                        &msg,
                        "RESOURCE_EXHAUSTED",
                        "animus.wiki",
                    );
                    enqueue_a2a_error(&a2a_outbound_tx, stream_id.clone(), streaming, err);
                    return;
                };
                tokio::spawn(run_a2a_request_worker(
                    permit,
                    Arc::clone(&self.state),
                    public_base.to_string(),
                    frame,
                    a2a_outbound_tx,
                    conn_cancel_rx,
                ));
            }
            RelayFrame::A2aCancel {
                task_id: Some(tid), ..
            } => {
                let Ok(permit) = cancel_semaphore.try_acquire_owned() else {
                    tracing::warn!(task_id = %tid, "relay A2aCancel dropped: concurrent cancel limit reached");
                    return;
                };
                let state = Arc::clone(&self.state);
                let base = public_base.to_string();
                tokio::spawn(async move {
                    let _permit = permit;
                    let mut cancel_rx = conn_cancel_rx;
                    if *cancel_rx.borrow() {
                        return;
                    }
                    let cancel_fut = dispatch_a2a_operation(
                        &state,
                        &base,
                        animus_protocol::a2a::methods::CANCEL_TASK,
                        serde_json::json!({ "id": tid }),
                        Some(A2A_WIRE_VERSION),
                        &[],
                    );
                    tokio::select! {
                        biased;
                        _ = cancel_rx.changed() => {}
                        res = tokio::time::timeout(RELAY_CANCEL_TIMEOUT, cancel_fut) => {
                            if res.is_err() {
                                tracing::warn!("relay A2aCancel timed out");
                            }
                        }
                    }
                });
            }
            _ => {}
        }
    }
}

async fn run_a2a_request_worker(
    _permit: OwnedSemaphorePermit,
    state: Arc<DaemonState>,
    base: String,
    frame: RelayFrame,
    a2a_outbound_tx: mpsc::Sender<WsMessage>,
    mut cancel_rx: watch::Receiver<bool>,
) {
    let RelayFrame::A2aRequest {
        stream_id,
        a2a_version,
        a2a_extensions,
        method,
        params,
        streaming,
        ..
    } = frame
    else {
        return;
    };
    if *cancel_rx.borrow() {
        return;
    }
    let outcome = tokio::select! {
        biased;
        _ = cancel_rx.changed() => return,
        res = dispatch_a2a_operation(&state, &base, &method, params, Some(&a2a_version), &a2a_extensions) => res,
    };
    match outcome {
        Ok(A2aDispatchOutcome::Unary {
            result,
            activated_extensions,
        }) => {
            let env = RelayEnvelope::v1(RelayFrame::A2aResponse {
                stream_id,
                activated_extensions,
                result: Some(result),
                error: None,
            });
            let _ = enqueue_relay_envelope(&a2a_outbound_tx, &env);
        }
        Ok(A2aDispatchOutcome::Stream {
            initial_events,
            live_rx,
            activated_extensions,
        }) => {
            let mut seq: u64 = 0;
            let mut ended = false;
            for ev in initial_events {
                if *cancel_rx.borrow() {
                    return;
                }
                seq += 1;
                ended |= is_stream_closing_event(&ev);
                let exts = if seq == 1 {
                    activated_extensions.clone()
                } else {
                    Vec::new()
                };
                enqueue_stream_event(&a2a_outbound_tx, &stream_id, seq, exts, ev);
            }
            if !ended && streaming {
                if let Some(rx) = live_rx {
                    if forward_live_stream_events(
                        &stream_id,
                        &mut seq,
                        rx,
                        &a2a_outbound_tx,
                        &mut cancel_rx,
                    )
                    .await
                    {
                        return;
                    }
                }
            }
            if *cancel_rx.borrow() {
                return;
            }
            let _ = enqueue_relay_envelope(
                &a2a_outbound_tx,
                &RelayEnvelope::v1(RelayFrame::A2aStreamEnd {
                    stream_id,
                    final_seq: seq,
                    error: None,
                }),
            );
        }
        Err(err) => enqueue_a2a_error(&a2a_outbound_tx, stream_id, streaming, err),
    }
}

pub(crate) async fn forward_live_stream_events(
    stream_id: &str,
    seq: &mut u64,
    mut rx: broadcast::Receiver<StreamResponse>,
    outbound_tx: &mpsc::Sender<WsMessage>,
    conn_cancel_rx: &mut watch::Receiver<bool>,
) -> bool {
    loop {
        if *conn_cancel_rx.borrow() {
            return true;
        }
        tokio::select! {
            biased;
            changed = conn_cancel_rx.changed() => {
                if changed.is_err() || *conn_cancel_rx.borrow() {
                    return true;
                }
            }
            recv_res = rx.recv() => match recv_res {
                Ok(ev) => {
                    *seq += 1;
                    let closing = is_stream_closing_event(&ev);
                    enqueue_stream_event(outbound_tx, stream_id, *seq, Vec::new(), ev);
                    if closing {
                        return false;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                    tracing::warn!(stream_id = %stream_id, skipped, "relay A2A stream subscriber lagged; continuing");
                    continue;
                }
                Err(broadcast::error::RecvError::Closed) => return false,
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisconnectReason {
    Shutdown,
    SupersededEpoch,
    RemoteClosed,
}

async fn recv_handshake_envelope<S>(
    ws_source: &mut S,
    timeout: Duration,
    stage: &str,
) -> Result<RelayEnvelope, DaemonError>
where
    S: futures_util::Stream<Item = Result<WsMessage, WsError>> + Unpin,
{
    let msg = tokio::time::timeout(timeout, ws_source.next())
        .await
        .map_err(|_| DaemonError::Internal(format!("relay {stage} timed out")))?
        .ok_or_else(|| DaemonError::Internal(format!("relay closed before {stage}")))?
        .map_err(|e| DaemonError::Internal(format!("relay read error: {e}")))?;
    let WsMessage::Text(t) = msg else {
        return Err(DaemonError::BadRequest(format!(
            "expected text {stage} frame, got {msg:?}"
        )));
    };
    let text = t.to_string();
    if text.len() > MAX_RELAY_FRAME_BYTES {
        let len = text.len();
        return Err(DaemonError::BadRequest(format!(
            "relay {stage} frame exceeded {MAX_RELAY_FRAME_BYTES} byte cap (got {len} bytes)"
        )));
    }
    Ok(serde_json::from_str(&text)?)
}

async fn send_relay_envelope_with_metadata<S>(
    state: &DaemonState,
    sink: &mut S,
    env: &RelayEnvelope,
) -> Result<(), DaemonError>
where
    S: futures_util::Sink<WsMessage, Error = WsError> + Unpin,
{
    let agents = state.mesh.local_agents_snapshot(state).await;
    let noema = state.noema.topology_snapshot().await;
    let mut val = serde_json::to_value(env)?;
    if let Some(obj) = val.as_object_mut() {
        obj.insert("agents".to_string(), serde_json::to_value(&agents)?);
        obj.insert("noema".to_string(), serde_json::to_value(&noema)?);
    }
    let text = serde_json::to_string(&val)?;
    if text.len() > MAX_RELAY_FRAME_BYTES {
        let len = text.len();
        return Err(DaemonError::BadRequest(format!(
            "relay frame exceeds {MAX_RELAY_FRAME_BYTES} byte cap (got {len} bytes)"
        )));
    }
    sink.send(WsMessage::Text(text.into()))
        .await
        .map_err(|e| DaemonError::Internal(format!("relay websocket send failed: {e}")))
}

fn enqueue_stream_event(
    tx: &mpsc::Sender<WsMessage>,
    stream_id: &str,
    seq: u64,
    activated_extensions: Vec<String>,
    payload: StreamResponse,
) {
    let env = RelayEnvelope::v1(RelayFrame::A2aStreamEvent {
        stream_id: stream_id.to_string(),
        seq,
        activated_extensions,
        payload: Box::new(payload),
    });
    let _ = enqueue_relay_envelope(tx, &env);
}

fn enqueue_a2a_error(
    tx: &mpsc::Sender<WsMessage>,
    stream_id: String,
    streaming: bool,
    err: A2aStructuredError,
) {
    let env = if streaming {
        RelayEnvelope::v1(RelayFrame::A2aStreamEnd {
            stream_id,
            final_seq: 0,
            error: Some(err),
        })
    } else {
        RelayEnvelope::v1(RelayFrame::A2aResponse {
            stream_id,
            activated_extensions: Vec::new(),
            result: None,
            error: Some(err),
        })
    };
    let _ = enqueue_relay_envelope(tx, &env);
}

fn enqueue_relay_envelope(tx: &mpsc::Sender<WsMessage>, env: &RelayEnvelope) -> bool {
    match serde_json::to_string(env) {
        Ok(text) if text.len() <= MAX_RELAY_FRAME_BYTES => {
            try_send_bounded(tx, WsMessage::Text(text.into()))
        }
        Ok(oversized) => {
            let len = oversized.len();
            let msg = format!(
                "outbound relay frame exceeded {MAX_RELAY_FRAME_BYTES} byte cap (got {len} bytes)"
            );
            let err = a2a_error(
                error_codes::INVALID_AGENT_RESPONSE,
                500,
                "INTERNAL",
                &msg,
                "FRAME_TOO_LARGE",
                "animus.wiki",
            );
            if let RelayFrame::A2aResponse { stream_id, .. }
            | RelayFrame::A2aStreamEvent { stream_id, .. }
            | RelayFrame::A2aStreamEnd { stream_id, .. } = &env.frame
            {
                let fallback = RelayEnvelope::v1(RelayFrame::A2aStreamEnd {
                    stream_id: stream_id.clone(),
                    final_seq: 0,
                    error: Some(err),
                });
                if let Ok(fallback_text) = serde_json::to_string(&fallback) {
                    return try_send_bounded(tx, WsMessage::Text(fallback_text.into()));
                }
            }
            false
        }
        Err(_) => false,
    }
}

fn try_send_bounded(tx: &mpsc::Sender<WsMessage>, msg: WsMessage) -> bool {
    match tx.try_send(msg) {
        Ok(()) => true,
        Err(mpsc::error::TrySendError::Full(_)) => {
            tracing::warn!(
                queue_cap = MAX_RELAY_OUTBOUND_QUEUE,
                "relay A2A outbound queue full; dropping frame"
            );
            false
        }
        Err(mpsc::error::TrySendError::Closed(_)) => false,
    }
}

fn random_jitter_ms() -> u64 {
    let mut bytes = [0u8; 2];
    getrandom::getrandom(&mut bytes).map_or(250, |_| u16::from_le_bytes(bytes) as u64 % 1000)
}

pub fn validate_relay_url(raw: &str) -> Result<Url, DaemonError> {
    let parsed = Url::parse(raw)
        .map_err(|e| DaemonError::BadRequest(format!("invalid relay URL '{raw}': {e}")))?;
    match parsed.scheme() {
        "wss" => Ok(parsed),
        "ws" if matches!(
            parsed.host_str(),
            Some("127.0.0.1" | "localhost" | "::1" | "[::1]")
        ) =>
        {
            Ok(parsed)
        }
        "ws" => Err(DaemonError::SecurityViolation(format!(
            "insecure ws:// relay URL rejected for non-loopback host '{}'; use wss://",
            parsed.host_str().unwrap_or_default()
        ))),
        other => Err(DaemonError::BadRequest(format!(
            "unsupported relay URL scheme '{other}'; expected wss://"
        ))),
    }
}

#[cfg(test)]
#[path = "relay_test.rs"]
mod relay_test;
