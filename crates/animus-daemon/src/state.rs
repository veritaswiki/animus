use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use std::sync::Arc;

use animus_acp::AcpWarmPool;
use animus_core::fs_util::{ensure_private_dir, write_private_bytes};
use animus_core::profile::list_config_backups;
use animus_protocol::security::{sha256_hex, truncate_utf8_bytes};
use animus_protocol::{
    ApprovalChallenge, ApprovalLane, Channel, ChannelSpec, ContextMeter, DaemonStreamEvent,
    GenUiMode, HubApprovalAttestation, ProfileConfig, StreamResponse, Task,
    TaskPushNotificationConfig, UiArtifactKind, UiArtifactRef,
};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, RwLock};

use crate::crypto::{
    decode_verifying_key_b64url, random_b64url, verify_hub_approval_attestation, DeviceIdentity,
};
use crate::error::DaemonError;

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
pub struct DaemonState {
    pub spec: ChannelSpec,
    pub config: ProfileConfig,
    pub harness_id: String,
    pub started_at: DateTime<Utc>,
    pub identity: DeviceIdentity,
    pub artifacts: ArtifactStore,
    pub sessions: RwLock<HashMap<String, SessionState>>,
    pub approvals: RwLock<HashMap<String, ApprovalRecord>>,
    pub consumed_nonces: RwLock<HashSet<String>>,
    pub a2a_tasks: RwLock<HashMap<String, StoredA2aTask>>,
    pub event_tx: broadcast::Sender<DaemonStreamEvent>,
    pub relay_status: RwLock<RelayRuntimeStatus>,
    pub relay_epoch: AtomicU64,
    pub acp_pool: Option<Arc<AcpWarmPool>>,
    pub ops_audit: RwLock<Vec<OpsAuditEntry>>,
    pub mcp_sessions: RwLock<HashMap<String, DateTime<Utc>>>,
}

impl DaemonState {
    /// Initializes an isolated [`DaemonState`] anchored at `spec.profile_dir`.
    pub fn new(
        spec: ChannelSpec,
        config: ProfileConfig,
        acp_pool: Option<Arc<AcpWarmPool>>,
    ) -> Result<Arc<Self>, DaemonError> {
        config.validate()?;
        ensure_private_dir(&spec.profile_dir)?;
        ensure_private_dir(&spec.run_dir)?;
        ensure_private_dir(&spec.backups_dir)?;

        let identity = DeviceIdentity::load_or_generate(&spec.profile_dir, spec.channel)?;
        let artifacts = ArtifactStore::new(&spec.profile_dir)?;
        let (event_tx, _) = broadcast::channel(1024);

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
            spec,
            config,
            harness_id,
            started_at: Utc::now(),
            identity,
            artifacts,
            sessions: RwLock::new(HashMap::new()),
            approvals: RwLock::new(HashMap::new()),
            consumed_nonces: RwLock::new(HashSet::new()),
            a2a_tasks: RwLock::new(HashMap::new()),
            event_tx,
            relay_status: RwLock::new(relay_status),
            relay_epoch: AtomicU64::new(0),
            acp_pool,
            ops_audit: RwLock::new(Vec::new()),
            mcp_sessions: RwLock::new(HashMap::new()),
        }))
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

        self.sessions
            .write()
            .await
            .insert(id.clone(), state.clone());
        self.emit_event(DaemonStreamEvent::SessionStarted {
            session_id: id,
            channel: self.spec.channel,
            genui_mode: mode,
        });
        state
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
        self.approvals
            .write()
            .await
            .insert(approval_id, record.clone());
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

        // All integrity and cryptographic checks passed — consume the one-time nonce atomically.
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
        record.decided_by = approver.or_else(|| Some("local-operator".to_string()));
        record.decided_at = Some(Utc::now());
        record.reason = reason;
        Ok(record.clone())
    }

    /// Lists valid `config-*.toml` rollback backups under `spec.backups_dir`.
    pub fn rollback_backups(&self) -> Vec<String> {
        list_config_backups(&self.spec)
    }
}
