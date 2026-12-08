use std::collections::HashMap;
use std::path::Path as FsPath;
use std::sync::Arc;
use std::time::Duration;

use animus_acp::{discover_local_agents, inspect_gemini_auth_state};
use animus_protocol::daemon_api::{
    MeshAgentsResponse, MeshHostsResponse, MeshSessionControlRequest,
};
use animus_protocol::{
    AcpConfig, AcpProviderKind, MeshAgentDescriptor, MeshAgentStatus, MeshControlAction,
    MeshDispatchRequest, MeshDispatchResponse, MeshHostSummary, MeshTransportKind, ANIMUS_VERSION,
};
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::Json;
use chrono::Utc;
use tokio::sync::{mpsc, oneshot, RwLock};
use tokio_tungstenite::tungstenite::Message as WsMessage;

use crate::error::DaemonError;
use crate::relay::MAX_RELAY_FRAME_BYTES;
use crate::security_mw::HEADER_TRACEPARENT;
use crate::state::DaemonState;

pub use crate::mesh_dispatch::{dispatch_local_mesh, dispatch_mesh_request};
pub use crate::mesh_transport::try_handle_relay_mesh_frame;

pub const MAX_MESH_REMOTE_HOSTS: usize = 256;
pub const MAX_PENDING_RELAY: usize = 512;
pub const RELAY_DISPATCH_TIMEOUT_SECS: u64 = 30;
const MAX_TRACEPARENT_BYTES: usize = 256;

type PendingRelayMap = Arc<RwLock<HashMap<String, oneshot::Sender<MeshDispatchResponse>>>>;

struct PendingRelayGuard {
    pending: PendingRelayMap,
    dispatch_id: Option<String>,
}

impl PendingRelayGuard {
    fn new(pending: PendingRelayMap, dispatch_id: String) -> Self {
        Self {
            pending,
            dispatch_id: Some(dispatch_id),
        }
    }

    fn disarm(&mut self) {
        self.dispatch_id = None;
    }
}

impl Drop for PendingRelayGuard {
    fn drop(&mut self) {
        let Some(dispatch_id) = self.dispatch_id.take() else {
            return;
        };
        if let Ok(mut pending) = self.pending.try_write() {
            pending.remove(&dispatch_id);
            return;
        }
        let pending = Arc::clone(&self.pending);
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                pending.write().await.remove(&dispatch_id);
            });
        }
    }
}

pub struct MeshRegistry {
    local_host_id: String,
    hostname: String,
    local_agents: RwLock<Vec<MeshAgentDescriptor>>,
    remote_hosts: RwLock<HashMap<String, MeshHostSummary>>,
    relay_outbound: RwLock<Option<mpsc::UnboundedSender<WsMessage>>>,
    pending_relay: PendingRelayMap,
}

impl MeshRegistry {
    pub fn new(
        local_host_id: String,
        acp_cfg: &AcpConfig,
        gemini_dir: &FsPath,
        has_mock_warm_pool: bool,
    ) -> Self {
        let agents =
            discover_agents_for_host(&local_host_id, acp_cfg, gemini_dir, has_mock_warm_pool);
        Self {
            local_host_id,
            hostname: resolve_safe_hostname(),
            local_agents: RwLock::new(agents),
            remote_hosts: RwLock::new(HashMap::new()),
            relay_outbound: RwLock::new(None),
            pending_relay: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    pub fn local_host_id(&self) -> &str {
        &self.local_host_id
    }

    pub async fn refresh_local_agents(
        &self,
        acp_cfg: &AcpConfig,
        gemini_dir: &FsPath,
        has_mock_warm_pool: bool,
    ) -> Vec<MeshAgentDescriptor> {
        let refreshed =
            discover_agents_for_host(&self.local_host_id, acp_cfg, gemini_dir, has_mock_warm_pool);
        *self.local_agents.write().await = refreshed.clone();
        refreshed
    }

    pub async fn first_ready_local_provider(&self) -> Option<AcpProviderKind> {
        self.local_agents
            .read()
            .await
            .iter()
            .find(|a| {
                a.available && matches!(a.status, MeshAgentStatus::Ready | MeshAgentStatus::Busy)
            })
            .map(|a| a.provider)
    }

    pub async fn find_ready_fallback_provider(
        &self,
        preferred: &[AcpProviderKind],
    ) -> Option<AcpProviderKind> {
        let agents = self.local_agents.read().await;
        for kind in preferred {
            if agents.iter().any(|a| {
                a.provider == *kind
                    && a.available
                    && matches!(a.status, MeshAgentStatus::Ready | MeshAgentStatus::Busy)
            }) {
                return Some(*kind);
            }
        }
        None
    }

    pub async fn local_agents_snapshot(&self, state: &DaemonState) -> Vec<MeshAgentDescriptor> {
        let sessions = state.sessions.read().await;
        let mut counts: HashMap<AcpProviderKind, u32> = HashMap::new();
        for sess in sessions.values() {
            let entry = counts.entry(sess.provider).or_insert(0);
            *entry = entry.saturating_add(1);
        }
        drop(sessions);

        let mut agents = self.local_agents.read().await.clone();
        for agent in &mut agents {
            let active = counts.get(&agent.provider).copied().unwrap_or(0);
            agent.active_sessions = active;
            if agent.available
                && matches!(agent.status, MeshAgentStatus::Ready | MeshAgentStatus::Busy)
            {
                agent.status = if active > 0 {
                    MeshAgentStatus::Busy
                } else {
                    MeshAgentStatus::Ready
                };
            }
        }
        agents
    }

    pub async fn local_host_summary(&self, state: &DaemonState) -> MeshHostSummary {
        let agents = self.local_agents_snapshot(state).await;
        let active_session_count = state.sessions.read().await.len() as u32;
        MeshHostSummary {
            host_id: self.local_host_id.clone(),
            hostname: self.hostname.clone(),
            os: std::env::consts::OS.to_string(),
            arch: std::env::consts::ARCH.to_string(),
            channel: state.spec.channel,
            version: ANIMUS_VERSION.to_string(),
            online: true,
            transport: MeshTransportKind::Local,
            endpoint_url: Some(format!("http://{}", state.bind_addr)),
            last_seen_at: Utc::now().to_rfc3339(),
            agents,
            active_session_count,
        }
    }

    pub async fn upsert_remote_host(&self, host: MeshHostSummary) {
        if host.host_id.trim().is_empty() || host.host_id == self.local_host_id {
            return;
        }
        let mut remotes = self.remote_hosts.write().await;
        let inserted_id = host.host_id.clone();
        remotes.insert(inserted_id.clone(), host);
        while remotes.len() > MAX_MESH_REMOTE_HOSTS {
            let evict_key = remotes
                .iter()
                .filter(|(k, _)| k.as_str() != inserted_id.as_str())
                .min_by(|(_, a), (_, b)| {
                    a.online
                        .cmp(&b.online)
                        .then_with(|| a.last_seen_at.cmp(&b.last_seen_at))
                })
                .map(|(k, _)| k.clone());
            match evict_key {
                Some(k) => {
                    remotes.remove(&k);
                }
                None => break,
            }
        }
    }

    pub async fn remove_remote_host(&self, host_id: &str) -> bool {
        self.remote_hosts.write().await.remove(host_id).is_some()
    }

    pub async fn get_remote_host(&self, host_id: &str) -> Option<MeshHostSummary> {
        self.remote_hosts.read().await.get(host_id).cloned()
    }

    pub async fn list_hosts(&self, state: &DaemonState) -> MeshHostsResponse {
        let local = self.local_host_summary(state).await;
        let mut remotes: Vec<MeshHostSummary> =
            self.remote_hosts.read().await.values().cloned().collect();
        remotes.sort_by(|a, b| a.host_id.cmp(&b.host_id));

        let mut hosts = Vec::with_capacity(1 + remotes.len());
        hosts.push(local);
        hosts.extend(remotes);

        let total_agents = hosts.iter().map(|h| h.agents.len()).sum();
        let online_hosts = hosts.iter().filter(|h| h.online).count();

        MeshHostsResponse {
            local_host_id: self.local_host_id.clone(),
            hosts,
            total_agents,
            online_hosts,
        }
    }

    pub async fn list_host_agents(
        &self,
        state: &DaemonState,
        host_id: &str,
    ) -> Option<MeshAgentsResponse> {
        if self.is_local_host(host_id) {
            let agents = self.local_agents_snapshot(state).await;
            return Some(MeshAgentsResponse {
                host_id: self.local_host_id.clone(),
                agents,
            });
        }
        let host = self.remote_hosts.read().await.get(host_id).cloned()?;
        Some(MeshAgentsResponse {
            host_id: host.host_id,
            agents: host.agents,
        })
    }

    pub fn is_local_host(&self, host_id: &str) -> bool {
        let trimmed = host_id.trim();
        trimmed.eq_ignore_ascii_case("local") || trimmed == self.local_host_id
    }

    pub async fn attach_relay_sender(&self, tx: mpsc::UnboundedSender<WsMessage>) {
        *self.relay_outbound.write().await = Some(tx);
    }

    pub async fn detach_relay_sender(&self) {
        *self.relay_outbound.write().await = None;
        self.pending_relay.write().await.clear();
    }

    pub async fn resolve_relay_dispatch(
        &self,
        dispatch_id: &str,
        response: MeshDispatchResponse,
    ) -> bool {
        if let Some(tx) = self.pending_relay.write().await.remove(dispatch_id) {
            return tx.send(response).is_ok();
        }
        false
    }

    pub async fn forward_via_relay(
        &self,
        req: &MeshDispatchRequest,
        dispatch_id: &str,
        frame_type: &str,
        traceparent: Option<&str>,
    ) -> Result<MeshDispatchResponse, DaemonError> {
        let sender = self.relay_outbound.read().await.clone().ok_or_else(|| {
            DaemonError::ServiceUnavailable(format!(
                "relay transport offline; cannot reach remote host '{}'",
                req.target_host_id
            ))
        })?;

        let frame = serde_json::json!({
            "v": 1,
            "type": frame_type,
            "dispatchId": dispatch_id,
            "traceparent": traceparent,
            "request": req,
        });
        let encoded = serde_json::to_string(&frame)?;
        if encoded.len() > MAX_RELAY_FRAME_BYTES {
            return Err(DaemonError::BadRequest(format!(
                "mesh relay frame exceeds {} byte cap",
                MAX_RELAY_FRAME_BYTES
            )));
        }

        let (tx, rx) = oneshot::channel();
        {
            let mut pending = self.pending_relay.write().await;
            if pending.contains_key(dispatch_id) {
                return Err(DaemonError::Conflict(format!(
                    "duplicate in-flight relay dispatch '{dispatch_id}'"
                )));
            }
            if pending.len() >= MAX_PENDING_RELAY {
                return Err(DaemonError::ServiceUnavailable(format!(
                    "relay dispatch waiter capacity ({MAX_PENDING_RELAY}) reached"
                )));
            }
            pending.insert(dispatch_id.to_string(), tx);
        }
        let mut guard =
            PendingRelayGuard::new(Arc::clone(&self.pending_relay), dispatch_id.to_string());

        if sender.send(WsMessage::Text(encoded.into())).is_err() {
            self.pending_relay.write().await.remove(dispatch_id);
            guard.disarm();
            return Err(DaemonError::ServiceUnavailable(
                "outbound relay websocket channel closed".to_string(),
            ));
        }

        match tokio::time::timeout(Duration::from_secs(RELAY_DISPATCH_TIMEOUT_SECS), rx).await {
            Ok(Ok(resp)) => {
                guard.disarm();
                Ok(resp)
            }
            Ok(Err(_)) => {
                guard.disarm();
                Err(DaemonError::ServiceUnavailable(
                    "relay connection dropped before mesh dispatch completed".to_string(),
                ))
            }
            Err(_) => {
                self.pending_relay.write().await.remove(dispatch_id);
                guard.disarm();
                Err(DaemonError::ServiceUnavailable(format!(
                    "timed out waiting for remote mesh host '{}' over relay",
                    req.target_host_id
                )))
            }
        }
    }
}

pub async fn get_mesh_hosts(State(state): State<Arc<DaemonState>>) -> Json<MeshHostsResponse> {
    Json(state.mesh.list_hosts(&state).await)
}

pub async fn get_mesh_host_agents(
    State(state): State<Arc<DaemonState>>,
    Path(host_id): Path<String>,
) -> Result<Json<MeshAgentsResponse>, DaemonError> {
    let resp = state
        .mesh
        .list_host_agents(&state, &host_id)
        .await
        .ok_or_else(|| DaemonError::NotFound(format!("mesh host '{host_id}' not found")))?;
    Ok(Json(resp))
}

pub async fn post_mesh_dispatch(
    State(state): State<Arc<DaemonState>>,
    headers: HeaderMap,
    Json(req): Json<MeshDispatchRequest>,
) -> Result<Json<MeshDispatchResponse>, DaemonError> {
    let traceparent = extract_traceparent(&headers);
    let resp = dispatch_mesh_request(&state, req, traceparent.as_deref(), false).await?;
    Ok(Json(resp))
}

pub async fn post_mesh_session_control(
    State(state): State<Arc<DaemonState>>,
    headers: HeaderMap,
    Path((host_id, session_id, raw_action)): Path<(String, String, String)>,
    body: Option<Json<MeshSessionControlRequest>>,
) -> Result<Json<MeshDispatchResponse>, DaemonError> {
    let action = MeshControlAction::parse(&raw_action)
        .map_err(|e| DaemonError::BadRequest(e.to_string()))?;
    let ctrl = body.map(|Json(v)| v).unwrap_or_default();
    let default_provider = state.current_config().acp.default_provider;
    let req = MeshDispatchRequest {
        target_host_id: host_id,
        target_provider: ctrl.target_provider.unwrap_or(default_provider),
        target_agent_id: ctrl.target_agent_id,
        session_id: Some(session_id),
        action,
        prompt: ctrl.prompt,
        cwd: ctrl.cwd,
        metadata: ctrl.metadata,
    };
    let traceparent = extract_traceparent(&headers);
    let resp = dispatch_mesh_request(&state, req, traceparent.as_deref(), true).await?;
    Ok(Json(resp))
}

fn extract_traceparent(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(&HEADER_TRACEPARENT)?.to_str().ok()?;
    if raw.chars().any(char::is_control) {
        return None;
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_TRACEPARENT_BYTES {
        return None;
    }
    Some(trimmed.to_string())
}

fn discover_agents_for_host(
    host_id: &str,
    acp_cfg: &AcpConfig,
    gemini_dir: &FsPath,
    has_mock_warm_pool: bool,
) -> Vec<MeshAgentDescriptor> {
    let mut agents = discover_local_agents(host_id, acp_cfg);
    if let Some(agy) = agents
        .iter_mut()
        .find(|a| a.provider == AcpProviderKind::Antigravity)
    {
        if has_mock_warm_pool {
            agy.available = true;
            agy.status = MeshAgentStatus::Ready;
            if agy.version == "unavailable" {
                agy.version = ANIMUS_VERSION.to_string();
            }
        } else if agy.available {
            let (logged_in, _) = inspect_gemini_auth_state(gemini_dir);
            if logged_in {
                agy.available = true;
                agy.status = MeshAgentStatus::Ready;
            } else {
                agy.available = false;
                agy.status = MeshAgentStatus::Degraded;
            }
        } else {
            agy.available = false;
            agy.status = MeshAgentStatus::Offline;
        }
    }
    agents
}

fn resolve_safe_hostname() -> String {
    if let Ok(h) = std::env::var("HOSTNAME") {
        let trimmed = h.trim();
        if !trimmed.is_empty() && !trimmed.contains('/') {
            return trimmed.chars().take(64).collect();
        }
    }
    let host_raw = std::fs::read_to_string("/etc/hostname"); // ASYNC-SYNC-OK: startup probe
    if let Ok(raw) = host_raw {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && !trimmed.contains('/') {
            return trimmed.chars().take(64).collect();
        }
    }
    "animus-local".to_string()
}

#[cfg(test)]
mod tests {
    use std::path::Path as FsPath;
    use std::sync::Arc;
    use std::time::Duration;

    use animus_protocol::{AcpConfig, AcpProviderKind, MeshControlAction, MeshDispatchRequest};
    use axum::http::{HeaderMap, HeaderValue};
    use tokio::sync::{mpsc, oneshot};

    use super::{extract_traceparent, MeshRegistry, MAX_PENDING_RELAY, MAX_TRACEPARENT_BYTES};
    use crate::error::DaemonError;
    use crate::security_mw::HEADER_TRACEPARENT;

    fn sample_registry() -> Arc<MeshRegistry> {
        Arc::new(MeshRegistry::new(
            "local-host".to_string(),
            &AcpConfig::default(),
            FsPath::new("/tmp"),
            true,
        ))
    }

    fn sample_request() -> MeshDispatchRequest {
        MeshDispatchRequest {
            target_host_id: "remote-host".to_string(),
            target_provider: AcpProviderKind::Antigravity,
            target_agent_id: None,
            session_id: None,
            action: MeshControlAction::Prompt,
            prompt: Some("ping".to_string()),
            cwd: None,
            metadata: Default::default(),
        }
    }

    #[tokio::test]
    async fn forward_via_relay_rejects_when_pending_capacity_reached() {
        let registry = sample_registry();
        let (ws_tx, _ws_rx) = mpsc::unbounded_channel();
        registry.attach_relay_sender(ws_tx).await;

        let mut receivers = Vec::with_capacity(MAX_PENDING_RELAY);
        {
            let mut pending = registry.pending_relay.write().await;
            for idx in 0..MAX_PENDING_RELAY {
                let (tx, rx) = oneshot::channel();
                pending.insert(format!("inflight-{idx}"), tx);
                receivers.push(rx);
            }
        }

        let err = registry
            .forward_via_relay(
                &sample_request(),
                "overflow-dispatch",
                "mesh.dispatch",
                None,
            )
            .await
            .unwrap_err();
        assert!(matches!(err, DaemonError::ServiceUnavailable(_)));
        assert_eq!(registry.pending_relay.read().await.len(), MAX_PENDING_RELAY);
    }

    #[tokio::test]
    async fn forward_via_relay_rejects_duplicate_dispatch_id() {
        let registry = sample_registry();
        let (ws_tx, _ws_rx) = mpsc::unbounded_channel();
        registry.attach_relay_sender(ws_tx).await;

        let (existing_tx, mut existing_rx) = oneshot::channel();
        registry
            .pending_relay
            .write()
            .await
            .insert("dup-dispatch".to_string(), existing_tx);

        let err = registry
            .forward_via_relay(&sample_request(), "dup-dispatch", "mesh.dispatch", None)
            .await
            .unwrap_err();
        assert!(matches!(err, DaemonError::Conflict(_)));
        assert!(registry
            .pending_relay
            .read()
            .await
            .contains_key("dup-dispatch"));
        assert!(existing_rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn forward_via_relay_cleans_up_pending_entry_on_cancellation() {
        let registry = sample_registry();
        let (ws_tx, mut ws_rx) = mpsc::unbounded_channel();
        registry.attach_relay_sender(ws_tx).await;

        let reg_clone = Arc::clone(&registry);
        let req = sample_request();
        let handle = tokio::spawn(async move {
            reg_clone
                .forward_via_relay(&req, "cancel-dispatch-1", "mesh.dispatch", None)
                .await
        });

        let outbound = tokio::time::timeout(Duration::from_secs(2), ws_rx.recv())
            .await
            .unwrap();
        assert!(outbound.is_some());
        assert!(registry
            .pending_relay
            .read()
            .await
            .contains_key("cancel-dispatch-1"));

        handle.abort();
        let _ = handle.await;

        for _ in 0..20 {
            if !registry
                .pending_relay
                .read()
                .await
                .contains_key("cancel-dispatch-1")
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(!registry
            .pending_relay
            .read()
            .await
            .contains_key("cancel-dispatch-1"));
    }

    #[test]
    fn extract_traceparent_enforces_length_and_control_char_bounds() {
        let mut headers = HeaderMap::new();
        headers.insert(
            HEADER_TRACEPARENT.clone(),
            HeaderValue::from_static("  00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01  "),
        );
        assert_eq!(
            extract_traceparent(&headers).as_deref(),
            Some("00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01")
        );

        let exact = "a".repeat(MAX_TRACEPARENT_BYTES);
        headers.insert(
            HEADER_TRACEPARENT.clone(),
            HeaderValue::from_str(&exact).unwrap(),
        );
        assert_eq!(
            extract_traceparent(&headers).as_deref(),
            Some(exact.as_str())
        );

        let too_long = "a".repeat(MAX_TRACEPARENT_BYTES + 1);
        headers.insert(
            HEADER_TRACEPARENT.clone(),
            HeaderValue::from_str(&too_long).unwrap(),
        );
        assert_eq!(extract_traceparent(&headers), None);

        headers.insert(
            HEADER_TRACEPARENT.clone(),
            HeaderValue::from_bytes(b"00-abc\tdef-01").unwrap(),
        );
        assert_eq!(extract_traceparent(&headers), None);

        headers.insert(HEADER_TRACEPARENT.clone(), HeaderValue::from_static("   "));
        assert_eq!(extract_traceparent(&headers), None);
    }
}
