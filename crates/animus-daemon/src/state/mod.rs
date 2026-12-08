mod approvals;
mod artifacts;
mod session_store;
mod sessions;
mod stream;

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock as StdRwLock};

use animus_acp::AcpWarmPool;
use animus_core::context::OutOfBandTraceStore;
use animus_core::evolution::EvolutionEngine;
use animus_core::fs_util::{ensure_private_dir, write_private_file};
use animus_core::gene_store::GeneStore;
use animus_core::profile::list_config_backups;
use animus_core::resilience::{AdaptiveLimiter, AuditHashChain, LatencyHistogram};
use animus_core::self_improve::SelfImproveOrchestrator;
use animus_core::CoreRuntime;
use animus_protocol::config::StaticPeerConfig;
use animus_protocol::security::sha256_hex;
use animus_protocol::{
    AcpPermissionPolicy, Channel, ChannelSpec, DaemonStreamEvent, MeshHostSummary,
    MeshTransportKind, ProfileConfig, RedactionPipeline, StreamResponse, Task,
    TaskPushNotificationConfig, TaskState, ANIMUS_VERSION,
};
use chrono::{DateTime, Duration, Utc};
use futures_util::FutureExt;
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, oneshot, watch, Mutex as AsyncMutex, RwLock};

use crate::acp_permissions::{build_daemon_permission_handler, DEFAULT_ACP_PERMISSION_WAIT_SECS};
use crate::acp_session::SessionAcpBinding;
use crate::crypto::DeviceIdentity;
use crate::error::DaemonError;
use crate::mesh::MeshRegistry;
use crate::noema::NoemaFieldSupervisor;
use crate::security_mw::is_local_auth_required_env;

pub use approvals::{ApprovalDecisionInput, ApprovalRecord, ApprovalStatus, BoundedNonceSet};
pub use artifacts::{ArtifactStore, StoredArtifactMeta};
pub use session_store::{SessionStore, MAX_PERSISTED_SESSIONS, MAX_SESSION_FILE_BYTES};
pub use sessions::{DaemonRolloverOutcome, SessionMessage, SessionState};
pub use stream::{
    build_tool_group_label, classify_tool_category, normalize_tool_status, summarize_thinking_text,
    TurnStreamTracker, MAX_THINKING_SUMMARY_BYTES,
};

pub const MAX_IN_MEMORY_SESSIONS: usize = 256;
pub const MAX_MESSAGES_PER_SESSION: usize = 500;
pub const MAX_IN_MEMORY_APPROVALS: usize = 512;
pub const MAX_CONSUMED_NONCES: usize = 4096;
pub const MAX_IN_MEMORY_A2A_TASKS: usize = 512;
pub const MAX_OPS_AUDIT_ENTRIES: usize = 500;
pub const MAX_MCP_SESSIONS: usize = 256;
pub const MCP_SESSION_TTL_SECS: i64 = 3600;

pub fn resolve_effective_bind_addr(spec: &ChannelSpec, config: &ProfileConfig) -> String {
    let configured = config.daemon.bind_addr.trim();
    if config.channel.mode == spec.channel && !configured.is_empty() {
        configured.to_string()
    } else {
        spec.http_bind_addr.clone()
    }
}

fn sanitize_harness_label(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_sep = false;
    for ch in raw.trim().chars() {
        if out.len() >= 48 {
            break;
        }
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_sep = false;
        } else if matches!(ch, '-' | '_' | '.') {
            if !out.is_empty() && !prev_sep {
                out.push('-');
                prev_sep = true;
            }
        } else if !out.is_empty() && !prev_sep {
            out.push('-');
            prev_sep = true;
        }
    }
    out.trim_matches('-').to_string()
}

pub fn build_collision_resistant_harness_id(
    agent_name: &str,
    channel: Channel,
    identity: &DeviceIdentity,
) -> String {
    let label = [
        agent_name.to_string(),
        std::env::var("HOSTNAME").unwrap_or_default(),
        std::env::var("COMPUTERNAME").unwrap_or_default(),
    ]
    .into_iter()
    .map(|candidate| sanitize_harness_label(&candidate))
    .find(|cleaned| !cleaned.is_empty())
    .unwrap_or_else(|| "animus-harness".to_string());
    let fp = sha256_hex(&identity.verifying_key().to_bytes());
    let short_fp = fp.get(..8).unwrap_or(fp.as_str());
    format!("{label}-{}-{short_fp}", channel.as_str())
}

fn static_peer_to_host_summary(peer: &StaticPeerConfig, channel: Channel) -> MeshHostSummary {
    let peer_id = peer.id.trim().to_string();
    let endpoint = peer.endpoint.trim().trim_end_matches('/').to_string();
    MeshHostSummary {
        host_id: peer_id.clone(),
        hostname: peer_id,
        os: "unknown".to_string(),
        arch: "unknown".to_string(),
        channel,
        version: ANIMUS_VERSION.to_string(),
        online: true,
        transport: MeshTransportKind::DirectA2a,
        endpoint_url: Some(endpoint),
        last_seen_at: Utc::now().to_rfc3339(),
        agents: Vec::new(),
        active_session_count: 0,
    }
}

fn sync_static_peers_now(
    mesh: &MeshRegistry,
    channel: Channel,
    previous: &[StaticPeerConfig],
    next: &[StaticPeerConfig],
) {
    let next_ids: HashSet<&str> = next.iter().map(|p| p.id.trim()).collect();
    for old_peer in previous {
        let old_id = old_peer.id.trim();
        if !old_id.is_empty() && !next_ids.contains(old_id) {
            let _ = mesh.remove_remote_host(old_id).now_or_never();
        }
    }
    for peer in next {
        let summary = static_peer_to_host_summary(peer, channel);
        let _ = mesh.upsert_remote_host(summary).now_or_never();
    }
}

pub struct StoredA2aTask {
    pub task: Task,
    pub events: Vec<StreamResponse>,
    pub push_configs: HashMap<String, TaskPushNotificationConfig>,
    pub stream_tx: broadcast::Sender<StreamResponse>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayRuntimeStatus {
    pub enabled: bool,
    pub connected: bool,
    pub relay_url: String,
    pub harness_id: String,
    pub active_epoch: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hub_key_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hub_pub_key_b64: Option<String>,
    pub reconnect_attempts: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_connected_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsAuditEntry {
    pub timestamp: DateTime<Utc>,
    pub channel: Channel,
    pub op: String,
    pub accepted: bool,
    pub detail: String,
}

#[derive(Debug, Clone)]
pub struct CachedAgentCard {
    pub body: axum::body::Bytes,
    pub etag: String,
}

pub const MAX_AGENT_CARD_CACHE_ENTRIES: usize = 32;

pub struct DaemonState {
    pub core: CoreRuntime,
    pub spec: ChannelSpec,
    pub config: ProfileConfig,
    pub live_config: StdRwLock<ProfileConfig>,
    pub hot_reload_generation: AtomicU64,
    pub bind_addr: String,
    pub harness_id: String,
    pub started_at: DateTime<Utc>,
    pub identity: DeviceIdentity,
    pub artifacts: ArtifactStore,
    pub trace_store: OutOfBandTraceStore,
    pub evolution: EvolutionEngine,
    pub gene_store: GeneStore,
    pub mesh: MeshRegistry,
    pub noema: NoemaFieldSupervisor,
    pub memory_store_lock: AsyncMutex<()>,
    pub memory_router: Arc<animus_core::memory::MemoryRouter>,
    pub self_improve_store_lock: AsyncMutex<()>,
    pub preferences_store_lock: AsyncMutex<()>,
    self_improve_override: StdRwLock<Option<Arc<SelfImproveOrchestrator>>>,
    pub local_auth_token: String,
    pub local_auth_token_path: PathBuf,
    pub local_auth_required: AtomicBool,
    pub session_store: SessionStore,
    pub sessions: RwLock<HashMap<String, SessionState>>,
    pub approvals: RwLock<HashMap<String, ApprovalRecord>>,
    pub approval_waiters: RwLock<HashMap<String, Vec<oneshot::Sender<ApprovalStatus>>>>,
    pub consumed_nonces: RwLock<BoundedNonceSet>,
    pub a2a_tasks: RwLock<HashMap<String, StoredA2aTask>>,
    pub event_tx: broadcast::Sender<DaemonStreamEvent>,
    pub relay_status: RwLock<RelayRuntimeStatus>,
    pub relay_epoch: AtomicU64,
    pub acp_pool: Option<Arc<AcpWarmPool>>,
    pub acp_bindings: RwLock<HashMap<String, Arc<SessionAcpBinding>>>,
    pub acp_to_animus_session: RwLock<HashMap<String, String>>,
    pub session_permission_policies: RwLock<HashMap<String, AcpPermissionPolicy>>,
    pub active_goal_cancels: RwLock<HashMap<String, watch::Sender<bool>>>,
    pub active_external_cancels: RwLock<HashMap<String, watch::Sender<bool>>>,
    pub acp_permission_wait_timeout_ms: AtomicU64,
    pub ops_audit: RwLock<VecDeque<OpsAuditEntry>>,
    pub ops_audit_chain: std::sync::Mutex<AuditHashChain>, // ASYNC-SYNC-OK: short lock, no .await
    pub adaptive_limiter: Arc<AdaptiveLimiter>,
    pub latency_histogram: Arc<LatencyHistogram>,
    pub mcp_sessions: RwLock<HashMap<String, DateTime<Utc>>>,
    pub agent_card_cache: RwLock<HashMap<(String, bool), CachedAgentCard>>,
}

impl DaemonState {
    pub fn new(
        spec: ChannelSpec,
        config: ProfileConfig,
        acp_pool: Option<Arc<AcpWarmPool>>,
    ) -> Result<Arc<Self>, DaemonError> {
        let core = CoreRuntime::from_parts(spec, config)?;
        Self::from_runtime(core, acp_pool, None)
    }

    pub fn from_runtime(
        core: CoreRuntime,
        acp_pool: Option<Arc<AcpWarmPool>>,
        bind_addr_override: Option<String>,
    ) -> Result<Arc<Self>, DaemonError> {
        core.config.validate()?;
        ensure_private_dir(&core.spec.profile_dir)?;
        ensure_private_dir(&core.spec.run_dir)?;
        ensure_private_dir(&core.spec.backups_dir)?;

        let identity = DeviceIdentity::load_or_generate(&core.spec.profile_dir, core.spec.channel)?;
        let artifacts = ArtifactStore::new(&core.spec.profile_dir)?;
        let session_store = SessionStore::new(&core.spec.profile_dir)?;
        let restored_sessions = session_store.load_all_sync();
        let trace_store = core.open_trace_store(None)?;
        let evolution = core.open_evolution_engine()?;
        let gene_store = core.open_gene_store()?;
        let (event_tx, _) = broadcast::channel(1024);

        let bind_addr = bind_addr_override
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| resolve_effective_bind_addr(&core.spec, &core.config));

        let spec = core.spec.clone();
        let config = core.config.clone();
        let harness_id =
            build_collision_resistant_harness_id(&config.a2a.agent_name, spec.channel, &identity);
        let has_mock_pool = acp_pool.as_ref().is_some_and(|p| !p.uses_real_stdio());
        let mesh = MeshRegistry::new(
            harness_id.clone(),
            &config.acp,
            &spec.gemini_dir,
            has_mock_pool,
        );
        sync_static_peers_now(&mesh, spec.channel, &[], &config.peers);
        let noema = NoemaFieldSupervisor::new(&core, harness_id.clone(), bind_addr.clone())?;
        let local_auth_token = generate_per_boot_bearer_token()?;
        let local_auth_token_path = spec.run_dir.join("daemon.token");
        write_private_file(&local_auth_token_path, &format!("{local_auth_token}\n"))?;
        let local_auth_required = is_local_auth_required_env();
        let relay_status = RelayRuntimeStatus {
            enabled: config.a2a.enabled,
            connected: false,
            relay_url: config.a2a.relay_url.clone(),
            harness_id: harness_id.clone(),
            active_epoch: 0,
            hub_key_id: None,
            hub_pub_key_b64: None,
            reconnect_attempts: 0,
            last_connected_at: None,
            last_error: None,
        };

        let memory_router = Arc::new(core.open_memory_router(None).unwrap_or_else(|_| {
            animus_core::memory::MemoryRouter::fallback_only(Arc::new(
                animus_core::memory::SessionFrameProvider::default(),
            ))
        }));
        let state = Arc::new(Self {
            core,
            spec,
            live_config: StdRwLock::new(config.clone()),
            config,
            hot_reload_generation: AtomicU64::new(0),
            bind_addr,
            harness_id,
            started_at: Utc::now(),
            identity,
            artifacts,
            trace_store,
            evolution,
            gene_store,
            mesh,
            noema,
            memory_store_lock: AsyncMutex::new(()),
            memory_router,
            self_improve_store_lock: AsyncMutex::new(()),
            preferences_store_lock: AsyncMutex::new(()),
            self_improve_override: StdRwLock::new(None),
            local_auth_token,
            local_auth_token_path,
            local_auth_required: AtomicBool::new(local_auth_required),
            session_store,
            sessions: RwLock::new(restored_sessions),
            approvals: RwLock::new(HashMap::new()),
            approval_waiters: RwLock::new(HashMap::new()),
            consumed_nonces: RwLock::new(BoundedNonceSet::new(MAX_CONSUMED_NONCES)),
            a2a_tasks: RwLock::new(HashMap::new()),
            event_tx,
            relay_status: RwLock::new(relay_status),
            relay_epoch: AtomicU64::new(0),
            acp_pool,
            acp_bindings: RwLock::new(HashMap::new()),
            acp_to_animus_session: RwLock::new(HashMap::new()),
            session_permission_policies: RwLock::new(HashMap::new()),
            active_goal_cancels: RwLock::new(HashMap::new()),
            active_external_cancels: RwLock::new(HashMap::new()),
            acp_permission_wait_timeout_ms: AtomicU64::new(DEFAULT_ACP_PERMISSION_WAIT_SECS * 1000),
            ops_audit: RwLock::new(VecDeque::new()),
            ops_audit_chain: std::sync::Mutex::new(AuditHashChain::new()), // ASYNC-SYNC-OK: sync
            adaptive_limiter: AdaptiveLimiter::with_defaults(),
            latency_histogram: Arc::new(LatencyHistogram::new()),
            mcp_sessions: RwLock::new(HashMap::new()),
            agent_card_cache: RwLock::new(HashMap::new()),
        });

        if let Some(pool) = &state.acp_pool {
            pool.set_permission_handler(Some(build_daemon_permission_handler(Arc::downgrade(
                &state,
            ))));
        }

        Ok(state)
    }

    pub fn current_config(&self) -> ProfileConfig {
        self.live_config
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn live_core_runtime(&self) -> CoreRuntime {
        CoreRuntime {
            spec: self.spec.clone(),
            config: self.current_config(),
        }
    }

    pub fn self_improve_orchestrator(&self) -> Arc<SelfImproveOrchestrator> {
        if let Some(custom) = self
            .self_improve_override
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            return custom;
        }
        Arc::new(self.live_core_runtime().open_self_improve_orchestrator())
    }

    pub fn set_self_improve_orchestrator(
        &self,
        orchestrator: Option<Arc<SelfImproveOrchestrator>>,
    ) {
        *self
            .self_improve_override
            .write()
            .unwrap_or_else(|e| e.into_inner()) = orchestrator;
    }

    pub fn replace_live_config(&self, next: ProfileConfig) {
        let next_peers = next.peers.clone();
        let prev_peers = {
            let mut guard = self.live_config.write().unwrap_or_else(|e| e.into_inner());
            let prev = guard.peers.clone();
            *guard = next;
            prev
        };
        sync_static_peers_now(&self.mesh, self.spec.channel, &prev_peers, &next_peers);
    }

    pub fn hot_reload_generation(&self) -> u64 {
        self.hot_reload_generation.load(Ordering::SeqCst)
    }

    pub fn is_local_auth_required(&self) -> bool {
        self.local_auth_required.load(Ordering::SeqCst)
    }

    pub fn set_local_auth_required(&self, required: bool) {
        self.local_auth_required.store(required, Ordering::SeqCst);
    }

    pub fn current_revert_rate(&self) -> f64 {
        match self.evolution.revert_telemetry_report(20) {
            Ok(report) => report.revert_rate,
            Err(err) => {
                tracing::warn!(error = %err, "failed to read evolution revert telemetry");
                0.0
            }
        }
    }

    pub async fn insert_a2a_task(&self, task_id: String, stored: StoredA2aTask) {
        let mut tasks = self.a2a_tasks.write().await;
        tasks.insert(task_id.clone(), stored);
        while tasks.len() > MAX_IN_MEMORY_A2A_TASKS {
            let evict_key = tasks
                .iter()
                .filter(|(k, _)| k.as_str() != task_id.as_str())
                .min_by_key(|(_, v)| {
                    let is_active = !matches!(
                        v.task.status.state,
                        TaskState::Completed
                            | TaskState::Failed
                            | TaskState::Canceled
                            | TaskState::Rejected
                    );
                    (is_active, v.updated_at)
                })
                .map(|(k, _)| k.clone());
            match evict_key {
                Some(key) => {
                    tasks.remove(&key);
                }
                None => break,
            }
        }
    }

    pub async fn record_ops_audit(&self, mut entry: OpsAuditEntry) {
        let (redacted_detail, _) = RedactionPipeline::redact_text(&entry.detail);
        entry.detail = redacted_detail;
        let audit_path = self.spec.profile_dir.join("audit").join("ops-audit.jsonl");
        let ts_rfc3339 = entry.timestamp.to_rfc3339();
        let chained = {
            let digest = self
                .ops_audit_chain
                .lock()
                .map(|mut chain| chain.append(&ts_rfc3339, &entry.op, &entry.detail))
                .unwrap_or_else(|_| {
                    let mut fallback = AuditHashChain::new();
                    fallback.append(&ts_rfc3339, &entry.op, &entry.detail)
                });
            let record = serde_json::json!({
                "seq": digest.seq,
                "hashAlg": "sha-384",
                "prevHash": digest.prev_hash_hex,
                "entryHash": digest.entry_hash_hex,
                "entry": &entry,
            });
            let mut audit = self.ops_audit.write().await;
            audit.push_back(entry);
            while audit.len() > MAX_OPS_AUDIT_ENTRIES {
                audit.pop_front();
            }
            record
        };
        let _ = tokio::task::spawn_blocking(move || {
            if let Some(parent) = audit_path.parent() {
                let _ = ensure_private_dir(parent);
            }
            let _ = animus_core::fs_util::append_jsonl_private(&audit_path, &chained);
        })
        .await;
    }

    pub async fn register_mcp_session(&self, sid: String) {
        let now = Utc::now();
        let cutoff = now - Duration::seconds(MCP_SESSION_TTL_SECS);
        let mut sessions = self.mcp_sessions.write().await;
        sessions.retain(|_, ts| *ts >= cutoff);
        sessions.insert(sid.clone(), now);
        while sessions.len() > MAX_MCP_SESSIONS {
            let evict_key = sessions
                .iter()
                .filter(|(k, _)| k.as_str() != sid.as_str())
                .min_by_key(|(_, ts)| **ts)
                .map(|(k, _)| k.clone());
            match evict_key {
                Some(key) => {
                    sessions.remove(&key);
                }
                None => break,
            }
        }
    }

    pub fn emit_event(&self, event: DaemonStreamEvent) {
        let _ = self.event_tx.send(event);
    }

    pub fn rollback_backups(&self) -> Vec<String> {
        list_config_backups(&self.spec)
    }

    pub async fn replace_session_permission_policy(
        &self,
        session_id: &str,
        policy: Option<AcpPermissionPolicy>,
    ) -> Option<AcpPermissionPolicy> {
        let mut guard = self.session_permission_policies.write().await;
        match policy {
            Some(p) => guard.insert(session_id.to_string(), p),
            None => guard.remove(session_id),
        }
    }

    pub async fn resolve_session_permission_policy(
        &self,
        session_id: Option<&str>,
    ) -> AcpPermissionPolicy {
        if let Some(sid) = session_id {
            if let Some(policy) = self
                .session_permission_policies
                .read()
                .await
                .get(sid)
                .copied()
            {
                return policy;
            }
        }
        self.current_config().acp.permission_policy
    }

    pub fn acp_permission_wait_timeout(&self) -> std::time::Duration {
        std::time::Duration::from_millis(
            self.acp_permission_wait_timeout_ms
                .load(Ordering::SeqCst)
                .max(100),
        )
    }

    pub fn set_acp_permission_wait_timeout(&self, timeout: std::time::Duration) {
        let ms = u64::try_from(timeout.as_millis())
            .unwrap_or(u64::MAX)
            .max(100);
        self.acp_permission_wait_timeout_ms
            .store(ms, Ordering::SeqCst);
    }

    pub fn has_mock_acp_pool(&self) -> bool {
        self.acp_pool.as_ref().is_some_and(|p| !p.uses_real_stdio())
    }

    pub async fn cancel_active_goal(&self, session_id: &str) -> bool {
        let maybe_tx = self
            .active_goal_cancels
            .read()
            .await
            .get(session_id)
            .cloned();
        if let Some(tx) = maybe_tx {
            let _ = tx.send(true);
            true
        } else {
            false
        }
    }

    pub async fn cancel_active_external_process(&self, session_id: &str) -> bool {
        let maybe_tx = self
            .active_external_cancels
            .read()
            .await
            .get(session_id)
            .cloned();
        if let Some(tx) = maybe_tx {
            let _ = tx.send(true);
            true
        } else {
            false
        }
    }

    pub async fn close_session_acp_binding(&self, session_id: &str) {
        let removed = self.acp_bindings.write().await.remove(session_id);
        if let Some(binding) = removed {
            self.acp_to_animus_session
                .write()
                .await
                .remove(&binding.acp_session_id);
            let _ = binding.client.close().await;
        }
    }

    pub async fn shutdown_all_acp_bindings(&self) {
        let cancels: Vec<watch::Sender<bool>> = self
            .active_goal_cancels
            .write()
            .await
            .drain()
            .map(|(_, tx)| tx)
            .collect();
        for tx in cancels {
            let _ = tx.send(true);
        }

        let ext_cancels: Vec<watch::Sender<bool>> = self
            .active_external_cancels
            .write()
            .await
            .drain()
            .map(|(_, tx)| tx)
            .collect();
        for tx in ext_cancels {
            let _ = tx.send(true);
        }

        let bindings: Vec<Arc<SessionAcpBinding>> = self
            .acp_bindings
            .write()
            .await
            .drain()
            .map(|(_, b)| b)
            .collect();
        self.acp_to_animus_session.write().await.clear();
        for binding in bindings {
            let _ = binding.client.close().await;
        }
    }
}

pub fn generate_per_boot_bearer_token() -> Result<String, DaemonError> {
    let mut raw = [0u8; 32];
    getrandom::getrandom(&mut raw)
        .map_err(|e| DaemonError::Crypto(format!("failed to generate per-boot token: {e}")))?;
    let mut hex = String::with_capacity(64);
    for byte in raw {
        let _ = write!(&mut hex, "{byte:02x}");
    }
    Ok(hex)
}

#[cfg(test)]
mod tests {
    use animus_core::profile::init_profile;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine as _;
    use tempfile::tempdir;

    use super::*;

    fn sample_peer(id: &str, endpoint: &str, key_byte: u8) -> StaticPeerConfig {
        StaticPeerConfig {
            id: id.to_string(),
            endpoint: endpoint.to_string(),
            pubkey_b64: URL_SAFE_NO_PAD.encode([key_byte; 32]),
            capabilities: vec!["mesh".to_string(), "noema".to_string()],
        }
    }

    #[test]
    fn different_ed25519_identities_produce_distinct_harness_ids_with_default_config() {
        let dir_a = tempdir().unwrap();
        let spec_a = Channel::Stable.spec(dir_a.path());
        init_profile(&spec_a, true).unwrap();
        let state_a = DaemonState::new(spec_a.clone(), ProfileConfig::default(), None).unwrap();

        let dir_b = tempdir().unwrap();
        let spec_b = Channel::Stable.spec(dir_b.path());
        init_profile(&spec_b, true).unwrap();
        let state_b = DaemonState::new(spec_b, ProfileConfig::default(), None).unwrap();

        assert_ne!(state_a.harness_id, "animus-harness-stable");
        assert_ne!(state_b.harness_id, "animus-harness-stable");
        assert_ne!(state_a.harness_id, state_b.harness_id);
        assert!(state_a.harness_id.starts_with("animus-harness-stable-"));
        assert!(state_b.harness_id.starts_with("animus-harness-stable-"));

        let state_a_reloaded = DaemonState::new(spec_a, ProfileConfig::default(), None).unwrap();
        assert_eq!(state_a.harness_id, state_a_reloaded.harness_id);
    }

    #[tokio::test]
    async fn static_peers_auto_register_and_sync_on_hot_reload() {
        let dir = tempdir().unwrap();
        let spec = Channel::Dev.spec(dir.path());
        init_profile(&spec, true).unwrap();

        let cfg = ProfileConfig {
            peers: vec![
                sample_peer("peer-alpha", "http://192.168.1.10:17421/", 11),
                sample_peer("peer-beta", "http://192.168.1.11:17421", 22),
            ],
            ..Default::default()
        };

        let state = DaemonState::new(spec, cfg.clone(), None).unwrap();

        let alpha = state.mesh.get_remote_host("peer-alpha").await.unwrap();
        assert_eq!(alpha.transport, MeshTransportKind::DirectA2a);
        assert_eq!(
            alpha.endpoint_url.as_deref(),
            Some("http://192.168.1.10:17421")
        );
        assert!(alpha.online);
        assert!(state.mesh.get_remote_host("peer-beta").await.is_some());

        state
            .mesh
            .upsert_remote_host(MeshHostSummary {
                host_id: "relay-ephemeral".to_string(),
                hostname: "relay-ephemeral".to_string(),
                os: "linux".to_string(),
                arch: "x86_64".to_string(),
                channel: Channel::Dev,
                version: ANIMUS_VERSION.to_string(),
                online: true,
                transport: MeshTransportKind::RelayWs,
                endpoint_url: None,
                last_seen_at: Utc::now().to_rfc3339(),
                agents: Vec::new(),
                active_session_count: 0,
            })
            .await;

        let mut updated = cfg;
        updated.peers = vec![
            sample_peer("peer-alpha", "http://192.168.1.99:17421", 11),
            sample_peer("peer-gamma", "http://10.0.0.8:17421", 33),
        ];
        state.replace_live_config(updated);

        assert!(state.mesh.get_remote_host("peer-beta").await.is_none());
        let alpha_updated = state.mesh.get_remote_host("peer-alpha").await.unwrap();
        assert_eq!(
            alpha_updated.endpoint_url.as_deref(),
            Some("http://192.168.1.99:17421")
        );
        let gamma = state.mesh.get_remote_host("peer-gamma").await.unwrap();
        assert_eq!(gamma.transport, MeshTransportKind::DirectA2a);
        assert_eq!(gamma.endpoint_url.as_deref(), Some("http://10.0.0.8:17421"));
        assert!(state
            .mesh
            .get_remote_host("relay-ephemeral")
            .await
            .is_some());
    }
}
