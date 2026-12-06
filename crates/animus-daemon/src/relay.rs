//! Cloudflare Workers / Durable Objects Outbound Relay Connector
//! (`https://animus.wiki/bindings/relay-ws/v1`, `wss://app.animus.wiki/relay/v1/connect`).
//!
//! Zero public inbound ports exposed:
//! - Outbound `tokio-tungstenite` WebSocket connection (TLS 1.3 via rustls + optional proxy detection)
//! - Per-channel isolated `0600` Ed25519 device keypair handshake signature
//! - JWS-signed A2A v1.0.1 `AgentCard` registration
//! - Raw text `"ping"` / `"pong"` Cloudflare DO WebSocket Hibernation keepalive (zero DO wakeup)
//! - Epoch Fencing (`active_epoch` monotonicity + close code `4001` handling)
//! - Full `RelayFrame::A2aRequest` -> `A2aResponse` / ordered `A2aStreamEvent` + `A2aStreamEnd` bridge
//! - Exponential backoff reconnection with jitter and clean cancellation

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use animus_protocol::a2a::{
    error_codes, HarnessHealth, RelayEnvelope, RelayFrame, A2A_WIRE_VERSION,
};
use animus_protocol::ANIMUS_VERSION;
use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use url::Url;

use crate::a2a::{
    a2a_error, build_agent_card, dispatch_a2a_operation, is_stream_closing_event,
    A2aDispatchOutcome,
};
use crate::error::DaemonError;
use crate::state::DaemonState;

/// Hard cap on a single outbound Relay WebSocket business frame (`256 KiB` per spec §3.3.4).
pub const MAX_RELAY_FRAME_BYTES: usize = 256 * 1024;

/// Default Cloudflare DO WebSocket Hibernation raw-text `"ping"` interval (`25s`).
pub const DEFAULT_RELAY_HEARTBEAT_MS: u64 = 25_000;

/// Maximum exponential reconnect backoff (`30s` per spec §3.4).
pub const MAX_RECONNECT_BACKOFF_MS: u64 = 30_000;

/// WebSocket close code sent by `HarnessSessionDO` when a newer epoch supersedes this connection.
pub const CLOSE_CODE_SUPERSEDED_EPOCH: u16 = 4001;

/// Configuration for [`RelayConnector`].
#[derive(Debug, Clone)]
pub struct RelayConnectorConfig {
    pub relay_url: String,
    pub harness_id: String,
    pub cf_access_client_id: Option<String>,
    pub cf_access_client_secret: Option<String>,
    pub handshake_timeout_ms: u64,
    pub initial_backoff_ms: u64,
    pub max_backoff_ms: u64,
    /// Optional override for heartbeat interval (used in tests to verify `"ping"`/`"pong"` fast).
    pub heartbeat_override_ms: Option<u64>,
}

impl RelayConnectorConfig {
    /// Builds a connector configuration from [`DaemonState`], loading optional Cloudflare Access
    /// Service Token headers from environment variables (never hardcoded in repo).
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

/// Computes bounded exponential backoff with deterministic jitter `0..1000ms`:
/// `min(base_ms * 2^attempt, max_ms) + jitter_ms`.
pub fn compute_reconnect_backoff_ms(
    base_ms: u64,
    attempt: u32,
    max_ms: u64,
    jitter_ms: u64,
) -> u64 {
    let shift = attempt.min(16);
    let factor = 1u64.checked_shl(shift).unwrap_or(u64::MAX);
    let exp = base_ms.saturating_mul(factor).min(max_ms);
    exp.saturating_add(jitter_ms % 1000)
}

/// Outbound WebSocket connector bridging a NAT-private `animus-daemon` to `app.animus.wiki`.
pub struct RelayConnector {
    state: Arc<DaemonState>,
    config: RelayConnectorConfig,
}

impl RelayConnector {
    pub fn new(state: Arc<DaemonState>, config: RelayConnectorConfig) -> Self {
        Self { state, config }
    }

    /// Runs the persistent reconnect loop until `shutdown_rx` signals `true`.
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
                    tracing::warn!(
                        harness_id = %self.config.harness_id,
                        "relay connection superseded by newer epoch (close 4001); backing off before retry"
                    );
                    attempt = attempt.saturating_add(1);
                }
                Ok(DisconnectReason::RemoteClosed) => {
                    attempt = 0;
                }
                Err(err) => {
                    tracing::warn!(
                        harness_id = %self.config.harness_id,
                        attempt,
                        error = %err,
                        "outbound relay connection error; scheduling exponential backoff reconnect"
                    );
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

    /// Establishes a single outbound WebSocket connection, completes Ed25519 challenge-response
    /// authentication, enforces epoch fencing, and relays A2A v1.0.1 requests until closed.
    pub async fn connect_and_serve_once(
        &self,
        shutdown_rx: &mut watch::Receiver<bool>,
    ) -> Result<DisconnectReason, DaemonError> {
        validate_relay_url(&self.config.relay_url)?;
        let mut ws_req = self
            .config
            .relay_url
            .as_str()
            .into_client_request()
            .map_err(|e| DaemonError::BadRequest(format!("invalid relay URL: {e}")))?;

        let headers = ws_req.headers_mut();
        headers.insert(
            "X-Animus-Harness-Id",
            HeaderValue::from_str(&self.config.harness_id)
                .map_err(|e| DaemonError::BadRequest(e.to_string()))?,
        );
        headers.insert(
            "X-Animus-Channel",
            HeaderValue::from_static(self.state.spec.channel.as_str()),
        );
        if let (Some(id), Some(secret)) = (
            &self.config.cf_access_client_id,
            &self.config.cf_access_client_secret,
        ) {
            if let (Ok(id_hdr), Ok(sec_hdr)) =
                (HeaderValue::from_str(id), HeaderValue::from_str(secret))
            {
                headers.insert("CF-Access-Client-Id", id_hdr);
                headers.insert("CF-Access-Client-Secret", sec_hdr);
            }
        }

        let handshake_timeout = Duration::from_millis(self.config.handshake_timeout_ms);
        let (ws_stream, _http_resp) =
            tokio::time::timeout(handshake_timeout, tokio_tungstenite::connect_async(ws_req))
                .await
                .map_err(|_| {
                    DaemonError::Internal("relay websocket connect timed out".to_string())
                })?
                .map_err(|e| {
                    DaemonError::Internal(format!("relay websocket connect failed: {e}"))
                })?;

        let (mut ws_sink, mut ws_source) = ws_stream.split();

        // Step 1: Receive `auth.challenge` within handshake timeout.
        let challenge_msg = tokio::time::timeout(handshake_timeout, ws_source.next())
            .await
            .map_err(|_| DaemonError::Internal("relay auth.challenge timed out".to_string()))?
            .ok_or_else(|| DaemonError::Internal("relay closed before auth.challenge".to_string()))?
            .map_err(|e| DaemonError::Internal(format!("relay read error: {e}")))?;

        let challenge_text = match challenge_msg {
            WsMessage::Text(t) => t.to_string(),
            other => {
                return Err(DaemonError::BadRequest(format!(
                    "expected text auth.challenge frame, got {other:?}"
                )));
            }
        };
        if challenge_text.len() > MAX_RELAY_FRAME_BYTES {
            return Err(DaemonError::BadRequest(format!(
                "relay auth.challenge frame exceeded {} byte cap (got {} bytes)",
                MAX_RELAY_FRAME_BYTES,
                challenge_text.len()
            )));
        }
        let challenge_env: RelayEnvelope = serde_json::from_str(&challenge_text)?;
        let (nonce, hub_origin) = match challenge_env.frame {
            RelayFrame::AuthChallenge {
                nonce, hub_origin, ..
            } => (nonce, hub_origin),
            other => {
                return Err(DaemonError::BadRequest(format!(
                    "expected auth.challenge frame, got {other:?}"
                )));
            }
        };

        // Step 2: Sign domain-separated challenge + JWS-signed AgentCard and send `auth.verify`.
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

        let local_agents = self.state.mesh.local_agents_snapshot(&self.state).await;
        let noema_snapshot = self.state.noema.topology_snapshot().await;
        let verify_env = RelayEnvelope::v1(RelayFrame::AuthVerify {
            harness_id: self.config.harness_id.clone(),
            channel: self.state.spec.channel,
            key_id: self.state.identity.key_id().to_string(),
            ts,
            sig,
            agent_card: Box::new(card.clone()),
        });
        send_relay_envelope_with_metadata(
            &mut ws_sink,
            &verify_env,
            &local_agents,
            Some(&noema_snapshot),
        )
        .await?;

        // Step 3: Receive `auth.ok` and apply Epoch Fencing.
        let ok_msg = tokio::time::timeout(handshake_timeout, ws_source.next())
            .await
            .map_err(|_| DaemonError::Internal("relay auth.ok timed out".to_string()))?
            .ok_or_else(|| DaemonError::Internal("relay closed before auth.ok".to_string()))?
            .map_err(|e| DaemonError::Internal(format!("relay read error: {e}")))?;

        let ok_text = match ok_msg {
            WsMessage::Text(t) => t.to_string(),
            other => {
                return Err(DaemonError::BadRequest(format!(
                    "expected text auth.ok frame, got {other:?}"
                )));
            }
        };
        if ok_text.len() > MAX_RELAY_FRAME_BYTES {
            return Err(DaemonError::BadRequest(format!(
                "relay auth.ok frame exceeded {} byte cap (got {} bytes)",
                MAX_RELAY_FRAME_BYTES,
                ok_text.len()
            )));
        }
        let ok_env: RelayEnvelope = serde_json::from_str(&ok_text)?;
        let (epoch, hub_key_id, hub_pub_key_b64, heartbeat_ms) = match ok_env.frame {
            RelayFrame::AuthOk {
                epoch,
                hub_key_id,
                hub_pub_key_b64,
                heartbeat_ms,
                ..
            } => (epoch, hub_key_id, hub_pub_key_b64, heartbeat_ms),
            other => {
                return Err(DaemonError::SecurityViolation(format!(
                    "expected auth.ok frame, got {other:?}"
                )));
            }
        };

        // Epoch Fencing: reject non-monotonic epochs when a previous epoch was already established.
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

        // Send initial CardUpdate with health snapshot.
        let health = HarnessHealth {
            acp_pool_ready: match &self.state.acp_pool {
                Some(pool) => pool.ready_count().await > 0,
                None => true,
            },
            active_tasks: self.state.a2a_tasks.read().await.len() as u32,
            revert_rate: Some(self.state.current_revert_rate()),
            daemon_version: ANIMUS_VERSION.to_string(),
        };
        let latest_agents = self.state.mesh.local_agents_snapshot(&self.state).await;
        let latest_noema = self.state.noema.topology_snapshot().await;
        let _ = send_relay_envelope_with_metadata(
            &mut ws_sink,
            &RelayEnvelope::v1(RelayFrame::CardUpdate {
                agent_card: Box::new(card),
                health,
            }),
            &latest_agents,
            Some(&latest_noema),
        )
        .await;
        let noema_update = crate::noema::build_noema_update_frame(&self.state).await;
        if let Ok(text) = serde_json::to_string(&noema_update) {
            if text.len() <= MAX_RELAY_FRAME_BYTES {
                let _ = ws_sink.send(WsMessage::Text(text.into())).await;
            }
        }

        let default_hb = if heartbeat_ms == 0 {
            DEFAULT_RELAY_HEARTBEAT_MS
        } else {
            heartbeat_ms
        };
        let effective_hb = self.config.heartbeat_override_ms.unwrap_or(default_hb);
        let mut heartbeat = tokio::time::interval(Duration::from_millis(effective_hb));
        // Skip the immediate first tick so first ping fires after one interval.
        heartbeat.tick().await;

        // Channel allowing async A2A/Mesh worker tasks to write responses back onto the single WS sink.
        let (outbound_tx, mut outbound_rx) = mpsc::unbounded_channel::<WsMessage>();
        self.state
            .mesh
            .attach_relay_sender(outbound_tx.clone())
            .await;
        self.state
            .noema
            .attach_relay_sender(outbound_tx.clone())
            .await;

        let mut last_inbound_at = tokio::time::Instant::now();
        let pong_watchdog_limit = Duration::from_millis(effective_hb.saturating_mul(3).max(1_500));

        let disconnect_reason = loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() {
                        let _ = ws_sink.send(WsMessage::Close(None)).await;
                        break Ok(DisconnectReason::Shutdown);
                    }
                }
                _ = heartbeat.tick() => {
                    if last_inbound_at.elapsed() > pong_watchdog_limit {
                        tracing::warn!(
                            elapsed_ms = last_inbound_at.elapsed().as_millis() as u64,
                            "relay pong watchdog expired; reconnecting half-open socket"
                        );
                        break Ok(DisconnectReason::RemoteClosed);
                    }
                    // Cloudflare DO WebSocket Hibernation raw text `"ping"` -> `"pong"` (zero DO wakeup).
                    if ws_sink.send(WsMessage::Text("ping".into())).await.is_err() {
                        break Ok(DisconnectReason::RemoteClosed);
                    }
                }
                Some(msg) = outbound_rx.recv() => {
                    if ws_sink.send(msg).await.is_err() {
                        break Ok(DisconnectReason::RemoteClosed);
                    }
                }
                incoming = ws_source.next() => {
                    match incoming {
                        Some(Ok(WsMessage::Text(text))) => {
                            last_inbound_at = tokio::time::Instant::now();
                            let s = text.as_str();
                            if s == "pong" {
                                continue;
                            }
                            if s == "ping" {
                                let _ = outbound_tx.send(WsMessage::Text("pong".into()));
                                continue;
                            }
                            match serde_json::from_str::<serde_json::Value>(s) {
                                Ok(val) => {
                                    if crate::mesh::try_handle_relay_mesh_frame(
                                        &self.state,
                                        &val,
                                        &outbound_tx,
                                    )
                                    .await
                                    {
                                        continue;
                                    }
                                    if crate::noema::try_handle_relay_noema_frame(
                                        &self.state,
                                        &val,
                                        &outbound_tx,
                                    )
                                    .await
                                    {
                                        continue;
                                    }
                                    match serde_json::from_value::<RelayEnvelope>(val) {
                                        Ok(env) => {
                                            self.handle_inbound_frame(env.frame, &public_base, outbound_tx.clone()).await;
                                        }
                                        Err(err) => {
                                            tracing::warn!(error = %err, "ignoring malformed RelayEnvelope text frame");
                                        }
                                    }
                                }
                                Err(err) => {
                                    tracing::warn!(error = %err, "ignoring malformed JSON relay text frame");
                                }
                            }
                        }
                        Some(Ok(WsMessage::Close(frame))) => {
                            let superseded = frame
                                .as_ref()
                                .is_some_and(|c| u16::from(c.code) == CLOSE_CODE_SUPERSEDED_EPOCH);
                            if superseded {
                                break Ok(DisconnectReason::SupersededEpoch);
                            }
                            break Ok(DisconnectReason::RemoteClosed);
                        }
                        Some(Ok(WsMessage::Ping(payload))) => {
                            let _ = outbound_tx.send(WsMessage::Pong(payload));
                        }
                        Some(Ok(_)) => {}
                        Some(Err(err)) => {
                            break Err(DaemonError::Internal(format!("relay stream read error: {err}")));
                        }
                        None => break Ok(DisconnectReason::RemoteClosed),
                    }
                }
            }
        };

        self.state.mesh.detach_relay_sender().await;
        self.state.noema.detach_relay_sender().await;
        disconnect_reason
    }

    async fn handle_inbound_frame(
        &self,
        frame: RelayFrame,
        public_base: &str,
        outbound_tx: mpsc::UnboundedSender<WsMessage>,
    ) {
        match frame {
            RelayFrame::A2aRequest {
                stream_id,
                a2a_version,
                a2a_extensions,
                method,
                params,
                streaming,
                ..
            } => {
                let state = Arc::clone(&self.state);
                let base = public_base.to_string();
                tokio::spawn(async move {
                    let outcome = dispatch_a2a_operation(
                        &state,
                        &base,
                        &method,
                        params,
                        Some(&a2a_version),
                        &a2a_extensions,
                    )
                    .await;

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
                            enqueue_relay_envelope(&outbound_tx, &env);
                        }
                        Ok(A2aDispatchOutcome::Stream {
                            initial_events,
                            live_rx,
                            activated_extensions,
                        }) => {
                            let mut seq: u64 = 0;
                            let mut ended = false;
                            for ev in initial_events {
                                seq += 1;
                                if is_stream_closing_event(&ev) {
                                    ended = true;
                                }
                                let env = RelayEnvelope::v1(RelayFrame::A2aStreamEvent {
                                    stream_id: stream_id.clone(),
                                    seq,
                                    activated_extensions: if seq == 1 {
                                        activated_extensions.clone()
                                    } else {
                                        Vec::new()
                                    },
                                    payload: Box::new(ev),
                                });
                                enqueue_relay_envelope(&outbound_tx, &env);
                            }

                            if !ended && streaming {
                                if let Some(mut rx) = live_rx {
                                    while let Ok(ev) = rx.recv().await {
                                        seq += 1;
                                        let closing = is_stream_closing_event(&ev);
                                        let env = RelayEnvelope::v1(RelayFrame::A2aStreamEvent {
                                            stream_id: stream_id.clone(),
                                            seq,
                                            activated_extensions: Vec::new(),
                                            payload: Box::new(ev),
                                        });
                                        enqueue_relay_envelope(&outbound_tx, &env);
                                        if closing {
                                            break;
                                        }
                                    }
                                }
                            }

                            let end_env = RelayEnvelope::v1(RelayFrame::A2aStreamEnd {
                                stream_id,
                                final_seq: seq,
                                error: None,
                            });
                            enqueue_relay_envelope(&outbound_tx, &end_env);
                        }
                        Err(err) => {
                            if streaming {
                                let end_env = RelayEnvelope::v1(RelayFrame::A2aStreamEnd {
                                    stream_id,
                                    final_seq: 0,
                                    error: Some(err),
                                });
                                enqueue_relay_envelope(&outbound_tx, &end_env);
                            } else {
                                let resp_env = RelayEnvelope::v1(RelayFrame::A2aResponse {
                                    stream_id,
                                    activated_extensions: Vec::new(),
                                    result: None,
                                    error: Some(err),
                                });
                                enqueue_relay_envelope(&outbound_tx, &resp_env);
                            }
                        }
                    }
                });
            }
            RelayFrame::A2aCancel {
                task_id: Some(tid), ..
            } => {
                let _ = dispatch_a2a_operation(
                    &self.state,
                    public_base,
                    animus_protocol::a2a::methods::CANCEL_TASK,
                    serde_json::json!({ "id": tid }),
                    Some(A2A_WIRE_VERSION),
                    &[],
                )
                .await;
            }
            _ => {}
        }
    }
}

/// Reason a single Relay WebSocket session ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisconnectReason {
    Shutdown,
    SupersededEpoch,
    RemoteClosed,
}

async fn send_relay_envelope_with_metadata<S>(
    sink: &mut S,
    env: &RelayEnvelope,
    agents: &[animus_protocol::MeshAgentDescriptor],
    noema: Option<&animus_protocol::NoemaTopologyResponse>,
) -> Result<(), DaemonError>
where
    S: futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    let mut val = serde_json::to_value(env)?;
    if let Some(obj) = val.as_object_mut() {
        obj.insert("agents".to_string(), serde_json::to_value(agents)?);
        if let Some(topo) = noema {
            obj.insert("noema".to_string(), serde_json::to_value(topo)?);
        }
    }
    let text = serde_json::to_string(&val)?;
    if text.len() > MAX_RELAY_FRAME_BYTES {
        return Err(DaemonError::BadRequest(format!(
            "relay frame exceeds {} byte cap (got {} bytes)",
            MAX_RELAY_FRAME_BYTES,
            text.len()
        )));
    }
    sink.send(WsMessage::Text(text.into()))
        .await
        .map_err(|e| DaemonError::Internal(format!("relay websocket send failed: {e}")))
}

fn enqueue_relay_envelope(tx: &mpsc::UnboundedSender<WsMessage>, env: &RelayEnvelope) {
    match serde_json::to_string(env) {
        Ok(text) if text.len() <= MAX_RELAY_FRAME_BYTES => {
            let _ = tx.send(WsMessage::Text(text.into()));
        }
        Ok(oversized) => {
            let err = a2a_error(
                error_codes::INVALID_AGENT_RESPONSE,
                500,
                "INTERNAL",
                &format!(
                    "outbound relay frame exceeded {} byte cap (got {} bytes)",
                    MAX_RELAY_FRAME_BYTES,
                    oversized.len()
                ),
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
                    let _ = tx.send(WsMessage::Text(fallback_text.into()));
                }
            }
        }
        Err(_) => {}
    }
}

fn random_jitter_ms() -> u64 {
    let mut bytes = [0u8; 2];
    if getrandom::getrandom(&mut bytes).is_ok() {
        u16::from_le_bytes(bytes) as u64 % 1000
    } else {
        250
    }
}

/// Validates that a Relay WebSocket URL uses `wss://` (or loopback `ws://127.0.0.1` / `ws://localhost` for tests).
pub fn validate_relay_url(raw: &str) -> Result<Url, DaemonError> {
    let parsed = Url::parse(raw)
        .map_err(|e| DaemonError::BadRequest(format!("invalid relay URL '{raw}': {e}")))?;
    match parsed.scheme() {
        "wss" => Ok(parsed),
        "ws" => {
            let host = parsed.host_str().unwrap_or_default();
            if host == "127.0.0.1" || host == "localhost" || host == "::1" || host == "[::1]" {
                Ok(parsed)
            } else {
                Err(DaemonError::SecurityViolation(format!(
                    "insecure ws:// relay URL rejected for non-loopback host '{host}'; use wss://"
                )))
            }
        }
        other => Err(DaemonError::BadRequest(format!(
            "unsupported relay URL scheme '{other}'; expected wss://"
        ))),
    }
}

#[cfg(test)]
#[path = "relay_test.rs"]
mod relay_test;
