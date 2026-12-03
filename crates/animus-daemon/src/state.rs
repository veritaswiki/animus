use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use std::sync::Arc;

use animus_acp::AcpWarmPool;
use animus_core::context::{
    perform_context_rollover, JournalAuthor, JournalEntry, JournalEntryKind, OutOfBandTraceStore,
    RolloverHandoff, WorkingContext,
};
use animus_core::evolution::{EvolutionEngine, ProposalRecord, ProposalStatus};
use animus_core::fs_util::{
    canonical_or_lexical, ensure_private_dir, sanitize_identifier, write_private_bytes,
};
use animus_core::gene_store::GeneStore;
use animus_core::profile::list_config_backups;
use animus_core::CoreRuntime;
use animus_protocol::security::{sha256_hex, truncate_utf8_bytes};
use animus_protocol::{
    ApprovalChallenge, ApprovalLane, Channel, ChannelSpec, ContextMeter, DaemonStreamEvent,
    GenUiMode, HubApprovalAttestation, ProfileConfig, RolloverReason, StreamResponse, Task,
    TaskPushNotificationConfig, TaskState, UiArtifactKind, UiArtifactRef,
};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, RwLock};

use crate::crypto::{
    decode_verifying_key_b64url, random_b64url, verify_hub_approval_attestation, DeviceIdentity,
};
use crate::error::DaemonError;

/// Hard upper bounds preventing unbounded memory growth in 7x24h daemon processes.
pub const MAX_IN_MEMORY_SESSIONS: usize = 256;
pub const MAX_MESSAGES_PER_SESSION: usize = 500;
pub const MAX_IN_MEMORY_APPROVALS: usize = 512;
pub const MAX_CONSUMED_NONCES: usize = 4096;
pub const MAX_IN_MEMORY_A2A_TASKS: usize = 512;
pub const MAX_OPS_AUDIT_ENTRIES: usize = 500;
pub const MAX_MCP_SESSIONS: usize = 256;
pub const MCP_SESSION_TTL_SECS: i64 = 3600;

/// Bounded FIFO anti-replay nonce store preventing unbounded memory growth in long-lived daemons.
#[derive(Debug)]
pub struct BoundedNonceSet {
    set: HashSet<String>,
    order: VecDeque<String>,
    max_entries: usize,
}

impl BoundedNonceSet {
    pub fn new(max_entries: usize) -> Self {
        Self {
            set: HashSet::new(),
            order: VecDeque::new(),
            max_entries: max_entries.max(1),
        }
    }

    pub fn contains(&self, nonce: &str) -> bool {
        self.set.contains(nonce)
    }

    pub fn insert(&mut self, nonce: String) -> bool {
        if !self.set.insert(nonce.clone()) {
            return false;
        }
        self.order.push_back(nonce);
        while self.order.len() > self.max_entries {
            if let Some(oldest) = self.order.pop_front() {
                self.set.remove(&oldest);
            }
        }
        true
    }

    pub fn len(&self) -> usize {
        self.set.len()
    }

    pub fn is_empty(&self) -> bool {
        self.set.is_empty()
    }
}

/// Outcome of a persistent context rollover backed by [`CoreRuntime`].
#[derive(Debug, Clone)]
pub struct DaemonRolloverOutcome {
    pub old_session_id: String,
    pub new_session: SessionState,
    pub handoff_summary: String,
    pub handoff: RolloverHandoff,
}

/// Resolves the effective HTTP bind address for `spec` and `config`.
///
/// Respects `config.daemon.bind_addr` whenever the config's declared channel matches `spec.channel`
/// and is non-empty, otherwise falls back to `spec.http_bind_addr`.
pub fn resolve_effective_bind_addr(spec: &ChannelSpec, config: &ProfileConfig) -> String {
    let configured = config.daemon.bind_addr.trim();
    if config.channel.mode == spec.channel && !configured.is_empty() {
        configured.to_string()
    } else {
        spec.http_bind_addr.clone()
    }
}

/// Message record kept in daemon session history (NEVER contains raw Tier 2 HTML).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionMessage {
    pub turn: u32,
    pub role: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_ref: Option<UiArtifactRef>,
    pub timestamp: DateTime<Utc>,
}

/// Live per-session state tracked by `animus-daemon`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionState {
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acp_session_id: Option<String>,
    pub channel: Channel,
    pub cwd: String,
    pub genui_mode: GenUiMode,
    pub turn: u32,
    pub ui_emitted: bool,
    pub meter: ContextMeter,
    #[serde(default)]
    pub consecutive_low_cache_turns: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rolled_over_from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff_summary: Option<String>,
    pub messages: Vec<SessionMessage>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Persisted artifact entry on disk inside channel-isolated `<profile_dir>/artifacts/`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredArtifactMeta {
    pub ui_artifact_id: String,
    pub summary: String,
    pub kind: UiArtifactKind,
    pub content_type: String,
    pub content_sha256: String,
    pub filename: String,
    pub created_at: DateTime<Utc>,
}

/// Channel-isolated out-of-band artifact store.
///
/// Guarantees Tier 2 HTML widgets are written to disk under `<profile_dir>/artifacts/`
/// and ONLY [`UiArtifactRef`] is returned to the model trajectory.
#[derive(Debug, Clone)]
pub struct ArtifactStore {
    root_dir: PathBuf,
}

impl ArtifactStore {
    pub fn new(profile_dir: &Path) -> Result<Self, DaemonError> {
        let root_dir = profile_dir.join("artifacts");
        ensure_private_dir(&root_dir)?;
        Ok(Self { root_dir })
    }

    pub fn root_dir(&self) -> &Path {
        &self.root_dir
    }

    /// Persists a raw Tier 2 HTML widget atomically (`0600`) and returns a trajectory-safe [`UiArtifactRef`].
    pub fn put_html(&self, html: &str, summary: &str) -> Result<UiArtifactRef, DaemonError> {
        let id = format!("ui-{}", uuid::Uuid::new_v4().simple());
        let hash = sha256_hex(html.as_bytes());
        let filename = format!("{id}.html");
        write_private_bytes(&self.root_dir.join(&filename), html.as_bytes())?;

        let meta = StoredArtifactMeta {
            ui_artifact_id: id.clone(),
            summary: summary.to_string(),
            kind: UiArtifactKind::HtmlWidget,
            content_type: "text/html; charset=utf-8".to_string(),
            content_sha256: hash.clone(),
            filename,
            created_at: Utc::now(),
        };
        write_private_bytes(
            &self.root_dir.join(format!("{id}.meta.json")),
            &serde_json::to_vec_pretty(&meta)?,
        )?;

        Ok(UiArtifactRef {
            ui_artifact_id: id,
            summary: summary.to_string(),
            kind: Some(UiArtifactKind::HtmlWidget),
            content_sha256: Some(hash),
        })
    }

    /// Persists a structured JSON UI payload (`CardSchema` or `UiTemplate`) atomically (`0600`).
    pub fn put_json(
        &self,
        kind: UiArtifactKind,
        payload: &serde_json::Value,
        summary: &str,
    ) -> Result<UiArtifactRef, DaemonError> {
        let id = format!("ui-{}", uuid::Uuid::new_v4().simple());
        let bytes = serde_json::to_vec_pretty(payload)?;
        let hash = sha256_hex(&bytes);
        let filename = format!("{id}.json");
        write_private_bytes(&self.root_dir.join(&filename), &bytes)?;

        let meta = StoredArtifactMeta {
            ui_artifact_id: id.clone(),
            summary: summary.to_string(),
            kind,
            content_type: "application/json; charset=utf-8".to_string(),
            content_sha256: hash.clone(),
            filename,
            created_at: Utc::now(),
        };
        write_private_bytes(
            &self.root_dir.join(format!("{id}.meta.json")),
            &serde_json::to_vec_pretty(&meta)?,
        )?;

        Ok(UiArtifactRef {
            ui_artifact_id: id,
            summary: summary.to_string(),
            kind: Some(kind),
            content_sha256: Some(hash),
        })
    }

    /// Loads stored artifact metadata and raw bytes by `ui_artifact_id` (path-traversal safe).
    pub fn get(&self, id: &str) -> Result<(StoredArtifactMeta, Vec<u8>), DaemonError> {
        if id.is_empty()
            || !id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err(DaemonError::BadRequest(format!(
                "invalid artifact id '{id}'"
            )));
        }
        let meta_path = self.root_dir.join(format!("{id}.meta.json"));
        if !meta_path.exists() {
            return Err(DaemonError::NotFound(format!("artifact '{id}' not found")));
        }
        let meta: StoredArtifactMeta = serde_json::from_slice(&fs::read(meta_path)?)?;
        let data = fs::read(self.root_dir.join(&meta.filename))?;
        Ok((meta, data))
    }
}

/// Approval decision lifecycle state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalStatus {
    Pending,
    Approved,
    Rejected,
    Expired,
}

/// Stored Guarded / Closed approval record with `diffSha256` & one-time `nonce`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApprovalRecord {
    pub challenge: ApprovalChallenge,
    pub status: ApprovalStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Stored A2A v1.0.1 task with live streaming channel & replay buffer.
pub struct StoredA2aTask {
    pub task: Task,
    pub events: Vec<StreamResponse>,
    pub push_configs: HashMap<String, TaskPushNotificationConfig>,
    pub stream_tx: broadcast::Sender<StreamResponse>,
    pub updated_at: DateTime<Utc>,
}

/// Current status of the Cloudflare Outbound Relay WebSocket connector.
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

/// Operational audit log entry for `/api/v1/ops/action`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsAuditEntry {
    pub timestamp: DateTime<Utc>,
    pub channel: Channel,
    pub op: String,
    pub accepted: bool,
    pub detail: String,
}

/// Shared state for all `animus-daemon` HTTP, UDS, MCP, A2A, and Relay handlers.
///
/// Mounts [`CoreRuntime`] and its persistent engines (`OutOfBandTraceStore`, `EvolutionEngine`,
/// `GeneStore`) as the single domain authority while bounding all in-memory caches.
pub struct DaemonState {
    pub core: CoreRuntime,
    pub spec: ChannelSpec,
    pub config: ProfileConfig,
    pub bind_addr: String,
    pub harness_id: String,
    pub started_at: DateTime<Utc>,
    pub identity: DeviceIdentity,
    pub artifacts: ArtifactStore,
    pub trace_store: OutOfBandTraceStore,
    pub evolution: EvolutionEngine,
    pub gene_store: GeneStore,
    pub sessions: RwLock<HashMap<String, SessionState>>,
    pub approvals: RwLock<HashMap<String, ApprovalRecord>>,
    pub consumed_nonces: RwLock<BoundedNonceSet>,
    pub a2a_tasks: RwLock<HashMap<String, StoredA2aTask>>,
    pub event_tx: broadcast::Sender<DaemonStreamEvent>,
    pub relay_status: RwLock<RelayRuntimeStatus>,
    pub relay_epoch: AtomicU64,
    pub acp_pool: Option<Arc<AcpWarmPool>>,
    pub ops_audit: RwLock<VecDeque<OpsAuditEntry>>,
    pub mcp_sessions: RwLock<HashMap<String, DateTime<Utc>>>,
}

impl DaemonState {
    /// Initializes an isolated [`DaemonState`] anchored at `spec.profile_dir` via [`CoreRuntime`].
    pub fn new(
        spec: ChannelSpec,
        config: ProfileConfig,
        acp_pool: Option<Arc<AcpWarmPool>>,
    ) -> Result<Arc<Self>, DaemonError> {
        let core = CoreRuntime::from_parts(spec, config)?;
        Self::from_runtime(core, acp_pool, None)
    }

    /// Constructs a [`DaemonState`] directly from a validated [`CoreRuntime`], mounting its
    /// persistent trace, evolution, and CAS gene engines and respecting `config.daemon.bind_addr`.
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
        let harness_id = format!("{}-{}", config.a2a.agent_name, spec.channel.as_str());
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

        Ok(Arc::new(Self {
            core,
            spec,
            config,
            bind_addr,
            harness_id,
            started_at: Utc::now(),
            identity,
            artifacts,
            trace_store,
            evolution,
            gene_store,
            sessions: RwLock::new(HashMap::new()),
            approvals: RwLock::new(HashMap::new()),
            consumed_nonces: RwLock::new(BoundedNonceSet::new(MAX_CONSUMED_NONCES)),
            a2a_tasks: RwLock::new(HashMap::new()),
            event_tx,
            relay_status: RwLock::new(relay_status),
            relay_epoch: AtomicU64::new(0),
            acp_pool,
            ops_audit: RwLock::new(VecDeque::new()),
            mcp_sessions: RwLock::new(HashMap::new()),
        }))
    }

    /// Computes the rolling revert rate (`0.0..=1.0`) from the persistent [`EvolutionEngine`].
    pub fn current_revert_rate(&self) -> f64 {
        match self.evolution.revert_telemetry_report(20) {
            Ok(report) => report.revert_rate,
            Err(err) => {
                tracing::warn!(error = %err, "failed to read evolution revert telemetry");
                0.0
            }
        }
    }

    /// Appends a message to `sess.messages`, evicting oldest entries beyond [`MAX_MESSAGES_PER_SESSION`].
    pub fn push_session_message(sess: &mut SessionState, msg: SessionMessage) {
        sess.messages.push(msg);
        if sess.messages.len() > MAX_MESSAGES_PER_SESSION {
            let excess = sess.messages.len() - MAX_MESSAGES_PER_SESSION;
            sess.messages.drain(0..excess);
        }
    }

    /// Best-effort append to the channel-isolated append-only `journal.jsonl` for `session_id`.
    pub fn append_journal_entry(
        &self,
        session_id: &str,
        turn: u32,
        author: JournalAuthor,
        kind: JournalEntryKind,
        summary: String,
        artifact_refs: Vec<UiArtifactRef>,
    ) {
        let now = Utc::now();
        let entry = JournalEntry {
            entry_id: format!("jr-{}", uuid::Uuid::new_v4().simple()),
            session_id: session_id.to_string(),
            turn,
            author,
            kind,
            summary,
            artifact_refs,
            timestamp: now,
        };
        if let Err(err) = self
            .trace_store
            .journal_for(session_id)
            .and_then(|journal| journal.append(&entry))
        {
            tracing::warn!(
                session_id = %session_id,
                error = %err,
                "failed to append human journal entry"
            );
        }
    }

    /// Inserts or updates a stored A2A task while enforcing [`MAX_IN_MEMORY_A2A_TASKS`].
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

    /// Appends an operational audit entry while enforcing [`MAX_OPS_AUDIT_ENTRIES`].
    pub async fn record_ops_audit(&self, entry: OpsAuditEntry) {
        let mut audit = self.ops_audit.write().await;
        audit.push_back(entry);
        while audit.len() > MAX_OPS_AUDIT_ENTRIES {
            audit.pop_front();
        }
    }

    /// Registers an MCP session ID, pruning expired sessions and enforcing [`MAX_MCP_SESSIONS`].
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

    /// Broadcasts a real-time [`DaemonStreamEvent`] to all connected SSE subscribers.
    pub fn emit_event(&self, event: DaemonStreamEvent) {
        let _ = self.event_tx.send(event);
    }

    /// Creates and registers a new session, emitting [`DaemonStreamEvent::SessionStarted`].
    pub async fn create_session(
        &self,
        session_id: Option<String>,
        genui_mode: Option<GenUiMode>,
        cwd: Option<String>,
        rolled_over_from: Option<String>,
        handoff_summary: Option<String>,
    ) -> SessionState {
        let id = session_id.unwrap_or_else(|| format!("sess-{}", uuid::Uuid::new_v4().simple()));
        let mode = genui_mode.unwrap_or(self.config.genui.mode);
        let now = Utc::now();
        let meter = ContextMeter {
            session_id: id.clone(),
            turn: 0,
            input_tokens: 0,
            output_tokens: 0,
            cache_read_tokens: 0,
            context_window_tokens: 1_000_000,
            rollover_recommended: false,
        };
        let state = SessionState {
            session_id: id.clone(),
            acp_session_id: None,
            channel: self.spec.channel,
            cwd: cwd.unwrap_or_else(|| ".".to_string()),
            genui_mode: mode,
            turn: 0,
            ui_emitted: false,
            meter,
            consecutive_low_cache_turns: 0,
            rolled_over_from,
            handoff_summary,
            messages: Vec::new(),
            created_at: now,
            updated_at: now,
        };

        {
            let mut sessions = self.sessions.write().await;
            sessions.insert(id.clone(), state.clone());
            while sessions.len() > MAX_IN_MEMORY_SESSIONS {
                let evict_key = sessions
                    .iter()
                    .filter(|(k, _)| k.as_str() != id.as_str())
                    .min_by_key(|(_, s)| s.updated_at)
                    .map(|(k, _)| k.clone());
                match evict_key {
                    Some(key) => {
                        sessions.remove(&key);
                    }
                    None => break,
                }
            }
        }
        self.emit_event(DaemonStreamEvent::SessionStarted {
            session_id: id,
            channel: self.spec.channel,
            genui_mode: mode,
        });
        state
    }

    /// Executes a persistent `context_rollover` via [`CoreRuntime`]:
    /// writes `<workspace>/.animus/working_context.md`, appends a rollover record to the
    /// channel-isolated append-only `journal.jsonl`, registers a fresh session, and broadcasts
    /// [`DaemonStreamEvent::SessionRollover`].
    pub async fn rollover_session(
        &self,
        session_id: &str,
        handoff_summary: Option<String>,
        reason: RolloverReason,
        create_if_missing: bool,
    ) -> Result<DaemonRolloverOutcome, DaemonError> {
        let old = match self.sessions.read().await.get(session_id).cloned() {
            Some(sess) => sess,
            None if create_if_missing => self.ensure_session(session_id).await,
            None => {
                return Err(DaemonError::NotFound(format!(
                    "session '{session_id}' not found"
                )));
            }
        };

        let summary = handoff_summary
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("Rolled over from {} at turn {}", old.session_id, old.turn));

        let new_session_id = format!("sess-{}", uuid::Uuid::new_v4().simple());
        let workspace_dir = self.resolve_rollover_workspace(&old);

        let isolated_traces = self.core.open_trace_store(Some(&workspace_dir))?;
        let journal = isolated_traces.journal_for(&old.session_id)?;
        let verified_facts: Vec<String> = old
            .messages
            .iter()
            .rev()
            .take(5)
            .rev()
            .map(|m| {
                format!(
                    "[turn {} {}] {}",
                    m.turn,
                    m.role,
                    truncate_utf8_bytes(m.text.trim(), 160)
                )
            })
            .collect();
        let active_artifacts: Vec<String> = old
            .messages
            .iter()
            .filter_map(|m| m.artifact_ref.as_ref().map(|a| a.ui_artifact_id.clone()))
            .collect();
        let working_ctx = WorkingContext {
            session_id: old.session_id.clone(),
            goal: summary.clone(),
            verified_facts,
            active_decisions: vec![format!(
                "channel={} genui_mode={:?}",
                self.spec.channel, old.genui_mode
            )],
            open_questions: Vec::new(),
            next_steps: vec![format!("Continue cleanly in session {new_session_id}")],
            active_artifacts,
            updated_at: Utc::now(),
        };

        let handoff = perform_context_rollover(
            &workspace_dir,
            &journal,
            working_ctx,
            new_session_id.clone(),
            reason,
            old.meter.clone(),
        )?;

        let new_session = self
            .create_session(
                Some(new_session_id),
                Some(old.genui_mode),
                Some(old.cwd),
                Some(old.session_id.clone()),
                Some(summary.clone()),
            )
            .await;

        self.emit_event(DaemonStreamEvent::SessionRollover {
            old_session_id: old.session_id.clone(),
            new_session_id: new_session.session_id.clone(),
            handoff_summary: summary.clone(),
        });

        Ok(DaemonRolloverOutcome {
            old_session_id: old.session_id,
            new_session,
            handoff_summary: summary,
            handoff,
        })
    }

    fn resolve_rollover_workspace(&self, sess: &SessionState) -> PathBuf {
        let candidate = PathBuf::from(sess.cwd.trim());
        if candidate.is_absolute() {
            let norm_traces = canonical_or_lexical(&self.spec.traces_dir);
            let norm_cand = canonical_or_lexical(&candidate);
            if norm_traces != norm_cand && !norm_traces.starts_with(&norm_cand) {
                return candidate;
            }
        }
        self.spec
            .profile_dir
            .join("workspaces")
            .join(sanitize_identifier(&sess.session_id, "default"))
    }

    /// Ensures a session exists for `session_id`, creating one lazily if absent.
    pub async fn ensure_session(&self, session_id: &str) -> SessionState {
        if let Some(existing) = self.sessions.read().await.get(session_id).cloned() {
            return existing;
        }
        self.create_session(Some(session_id.to_string()), None, None, None, None)
            .await
    }

    /// Marks `ui_emitted = true` on the targeted session (or the most recently updated session if None).
    pub async fn mark_ui_emitted(&self, session_id: Option<&str>) -> Option<(String, u32)> {
        let mut sessions = self.sessions.write().await;
        let target_key = if let Some(id) = session_id {
            if sessions.contains_key(id) {
                Some(id.to_string())
            } else {
                None
            }
        } else {
            sessions
                .iter()
                .max_by_key(|(_, s)| s.updated_at)
                .map(|(k, _)| k.clone())
        };

        if let Some(key) = target_key {
            if let Some(sess) = sessions.get_mut(&key) {
                sess.ui_emitted = true;
                sess.updated_at = Utc::now();
                return Some((sess.session_id.clone(), sess.turn));
            }
        }
        None
    }

    /// Registers a new Guarded / Closed approval challenge bound to `diff_sha256` & random `nonce`.
    pub async fn create_approval(
        &self,
        task_id: String,
        lane: ApprovalLane,
        action: String,
        summary: String,
        diff_content: &str,
        ttl_secs: i64,
    ) -> Result<ApprovalRecord, DaemonError> {
        let approval_id = format!("apr-{}", uuid::Uuid::new_v4().simple());
        let diff_sha256 = sha256_hex(diff_content.as_bytes());
        let nonce = random_b64url(32)?;
        let preview = if diff_content.len() > 2048 {
            Some(format!("{}...", truncate_utf8_bytes(diff_content, 2048)))
        } else {
            Some(diff_content.to_string())
        };
        let challenge = ApprovalChallenge {
            approval_id: approval_id.clone(),
            task_id,
            lane,
            channel: self.spec.channel,
            action,
            summary,
            diff_sha256,
            diff_preview: preview,
            expires_at: Utc::now() + Duration::seconds(ttl_secs.clamp(30, 3600)),
            nonce,
        };
        let record = ApprovalRecord {
            challenge,
            status: ApprovalStatus::Pending,
            decided_by: None,
            decided_at: None,
            reason: None,
        };
        {
            let mut approvals = self.approvals.write().await;
            approvals.insert(approval_id.clone(), record.clone());
            while approvals.len() > MAX_IN_MEMORY_APPROVALS {
                let evict_key = approvals
                    .iter()
                    .filter(|(k, _)| k.as_str() != approval_id.as_str())
                    .min_by_key(|(_, a)| {
                        let is_pending = a.status == ApprovalStatus::Pending;
                        let ts = a.decided_at.unwrap_or(a.challenge.expires_at);
                        (is_pending, ts)
                    })
                    .map(|(k, _)| k.clone());
                match evict_key {
                    Some(key) => {
                        approvals.remove(&key);
                    }
                    None => break,
                }
            }
        }
        Ok(record)
    }
}

/// Structured decision input for [`DaemonState::decide_approval`].
pub struct ApprovalDecisionInput<'a> {
    pub decision: &'a str,
    pub diff_sha256: &'a str,
    pub nonce: Option<&'a str>,
    pub approver: Option<String>,
    pub reason: Option<String>,
    pub attestation: Option<&'a HubApprovalAttestation>,
    /// When `true` (remote relay/A2A mode), an Ed25519-verified [`HubApprovalAttestation`] is mandatory.
    pub require_attestation: bool,
}

impl DaemonState {
    /// Validates and records an approval decision, enforcing `diffSha256`, expiry, fail-closed
    /// Hub Ed25519 attestation verification, and verify-before-consume nonce anti-replay.
    pub async fn decide_approval(
        &self,
        approval_id: &str,
        input: ApprovalDecisionInput<'_>,
    ) -> Result<ApprovalRecord, DaemonError> {
        let ApprovalDecisionInput {
            decision,
            diff_sha256: provided_diff_sha256,
            nonce: provided_nonce,
            approver,
            reason,
            attestation,
            require_attestation,
        } = input;
        let normalized_decision = match decision.trim().to_ascii_lowercase().as_str() {
            "approve" | "approved" => "approve",
            "reject" | "rejected" => "reject",
            other => {
                return Err(DaemonError::BadRequest(format!(
                    "invalid approval decision '{other}'; expected 'approve' or 'reject'"
                )));
            }
        };

        let mut approvals = self.approvals.write().await;
        let record = approvals
            .get_mut(approval_id)
            .ok_or_else(|| DaemonError::NotFound(format!("approval '{approval_id}' not found")))?;

        if record.status != ApprovalStatus::Pending {
            return Err(DaemonError::Conflict(format!(
                "approval '{approval_id}' is already {:?}",
                record.status
            )));
        }

        if Utc::now() > record.challenge.expires_at {
            record.status = ApprovalStatus::Expired;
            return Err(DaemonError::Gone(format!(
                "approval '{approval_id}' expired at {}",
                record.challenge.expires_at
            )));
        }

        if !record
            .challenge
            .diff_sha256
            .eq_ignore_ascii_case(provided_diff_sha256.trim())
        {
            return Err(DaemonError::Conflict(format!(
                "diffSha256 mismatch for approval '{approval_id}': expected {}, got {}",
                record.challenge.diff_sha256, provided_diff_sha256
            )));
        }

        if let Some(nonce) = provided_nonce {
            if nonce != record.challenge.nonce {
                return Err(DaemonError::Conflict(format!(
                    "nonce mismatch for approval '{approval_id}'"
                )));
            }
        }

        // Read-only anti-replay check BEFORE cryptographic verification so a forged request
        // can NEVER burn a valid one-time nonce.
        if self
            .consumed_nonces
            .read()
            .await
            .contains(&record.challenge.nonce)
        {
            return Err(DaemonError::Conflict(format!(
                "approval nonce already consumed for '{approval_id}'"
            )));
        }

        if require_attestation && attestation.is_none() {
            return Err(DaemonError::SecurityViolation(
                "remote approval decision requires a signed Hub approval attestation".to_string(),
            ));
        }

        // If a Hub cryptographic attestation is attached, verify fields, alg, expiry, and Ed25519
        // signature fail-closed BEFORE mutating consumed_nonces or approval status.
        if let Some(att) = attestation {
            let att_decision_norm = match att.payload.decision.trim().to_ascii_lowercase().as_str()
            {
                "approve" | "approved" => "approve",
                "reject" | "rejected" => "reject",
                _ => "",
            };
            if att.alg != "EdDSA"
                || att.payload.approval_id != approval_id
                || att.payload.task_id != record.challenge.task_id
                || !att
                    .payload
                    .diff_sha256
                    .eq_ignore_ascii_case(&record.challenge.diff_sha256)
                || att.payload.nonce != record.challenge.nonce
                || att_decision_norm != normalized_decision
            {
                return Err(DaemonError::SecurityViolation(
                    "Hub approval attestation fields or alg do not match challenge".to_string(),
                ));
            }
            let pinned_hub_key = self
                .relay_status
                .read()
                .await
                .hub_pub_key_b64
                .clone()
                .filter(|k| !k.trim().is_empty())
                .ok_or_else(|| {
                    DaemonError::SecurityViolation(
                        "cannot verify Hub approval attestation: no pinned hub public key configured (fail-closed)"
                            .to_string(),
                    )
                })?;
            let vk = decode_verifying_key_b64url(&pinned_hub_key)?;
            if !verify_hub_approval_attestation(att, &vk)? {
                return Err(DaemonError::SecurityViolation(
                    "Hub approval attestation signature verification failed".to_string(),
                ));
            }
        }

        // Synchronize with any matching pending proposal persisted in CoreRuntime's EvolutionEngine
        // BEFORE consuming the nonce so causal attribution / Closed-lane rejections fail cleanly.
        let resolved_approver = approver.unwrap_or_else(|| "local-operator".to_string());
        if let Some(matched_proposal) = self.find_matching_pending_proposal(&record.challenge) {
            let prop_id = matched_proposal.proposal.proposal_id;
            if normalized_decision == "approve" {
                self.evolution.approve_proposal(
                    &prop_id,
                    Some(&record.challenge.diff_sha256),
                    resolved_approver.clone(),
                    reason.clone(),
                )?;
            } else {
                self.evolution.reject_proposal(
                    &prop_id,
                    resolved_approver.clone(),
                    reason
                        .clone()
                        .unwrap_or_else(|| "rejected via daemon approval".to_string()),
                )?;
            }
            tracing::info!(
                approval_id = %approval_id,
                proposal_id = %prop_id,
                decision = %normalized_decision,
                "synchronized approval decision with EvolutionEngine"
            );
        }

        // All integrity, cryptographic, and evolution governance checks passed — consume the
        // one-time nonce atomically.
        {
            let mut nonces = self.consumed_nonces.write().await;
            if !nonces.insert(record.challenge.nonce.clone()) {
                return Err(DaemonError::Conflict(format!(
                    "approval nonce already consumed for '{approval_id}'"
                )));
            }
        }

        record.status = if normalized_decision == "approve" {
            ApprovalStatus::Approved
        } else {
            ApprovalStatus::Rejected
        };
        record.decided_by = Some(resolved_approver);
        record.decided_at = Some(Utc::now());
        record.reason = reason;
        Ok(record.clone())
    }

    fn find_matching_pending_proposal(
        &self,
        challenge: &ApprovalChallenge,
    ) -> Option<ProposalRecord> {
        if let Ok(prop) = self.evolution.get_proposal(&challenge.task_id) {
            if prop.status == ProposalStatus::Pending {
                return Some(prop);
            }
        }
        if challenge.action.starts_with("evolution.") {
            if let Ok(pending) = self.evolution.list_proposals(Some(ProposalStatus::Pending)) {
                return pending
                    .into_iter()
                    .find(|p| p.diff_sha256.eq_ignore_ascii_case(&challenge.diff_sha256));
            }
        }
        None
    }

    /// Lists valid `config-*.toml` rollback backups under `spec.backups_dir`.
    pub fn rollback_backups(&self) -> Vec<String> {
        list_config_backups(&self.spec)
    }
}
