use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use animus_core::fs_util::{ensure_private_dir, write_private_file};
use animus_core::noema::{
    open_checkpoint, seal_checkpoint, HandshakeAcceptConfig, NoemaCognitiveCheckpoint,
    NoemaKeypair, NoemaRatchetSession, NoemaSessionResponder,
};
use animus_core::profile::ensure_outside_repo;
use animus_protocol::{
    Channel, LocusCapabilityMask, LocusLineageCert, LocusRole, NoemaEnvelopeAck, NoemaHandshakeAck,
    NoemaHandshakeInit, NoemaLocusDescriptor, NoemaSealedEnvelope, ANIMUS_ENTITY_SPECIES,
};
use axum::extract::{DefaultBodyLimit, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;
use tokio::process::{Child, Command};
use tokio::sync::{watch, Mutex as AsyncMutex, RwLock};
use tokio::task::JoinHandle;

use crate::error::DaemonError;
use crate::security_mw::MAX_HTTP_BODY_BYTES;

pub const MAX_ACTIVE_NSRP_SESSIONS: usize = 256;
const MAX_LOCUS_ID_SEGMENT_BYTES: usize = 128;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocusHealthSnapshot {
    pub status: String,
    pub locus_id: String,
    pub field_root_id: String,
    pub role: LocusRole,
    pub fencing_epoch: u64,
    pub lineage_depth: u16,
    pub version: String,
    pub cognitive_prefix_hash: String,
    pub ratchet_step: u64,
    pub active_sessions: u32,
    pub healthy: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_checkpoint_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct LocusMutableState {
    pub role: LocusRole,
    pub fencing_epoch: u64,
    pub min_accepted_epoch: u64,
    pub bind_addr: Option<String>,
    pub uds_path: Option<String>,
    pub pid: Option<u32>,
    pub version: String,
    pub cognitive_prefix_hash: String,
    pub ratchet_step: u64,
    pub healthy: bool,
    pub last_heartbeat_at: String,
    pub last_checkpoint: Option<NoemaCognitiveCheckpoint>,
}

pub struct LocusRuntimeInit {
    pub locus_id: String,
    pub field_root_id: String,
    pub host_id: String,
    pub root_ed25519_pk: [u8; 32],
    pub keypair: NoemaKeypair,
    pub lineage_chain: Vec<LocusLineageCert>,
    pub capabilities: LocusCapabilityMask,
    pub parent_locus_id: Option<String>,
    pub lineage_depth: u16,
    pub role: LocusRole,
    pub fencing_epoch: u64,
    pub bind_addr: Option<String>,
    pub uds_path: Option<String>,
    pub pid: Option<u32>,
    pub version: String,
    pub cognitive_prefix_hash: String,
}

pub enum LocusProcessHandle {
    HostPrimary,
    InProcessListener {
        shutdown_tx: watch::Sender<bool>,
        task: JoinHandle<()>,
    },
    OsSubprocess {
        pid: u32,
        child: Box<Child>,
        profile_dir: PathBuf,
    },
}

struct OwnedProcessHandle(Option<LocusProcessHandle>);

impl OwnedProcessHandle {
    fn new(handle: LocusProcessHandle) -> Self {
        Self(Some(handle))
    }

    fn replace(&mut self, next: LocusProcessHandle) -> LocusProcessHandle {
        self.0
            .replace(next)
            .unwrap_or(LocusProcessHandle::HostPrimary)
    }
}

impl Drop for OwnedProcessHandle {
    fn drop(&mut self) {
        if let Some(handle) = self.0.take() {
            match handle {
                LocusProcessHandle::HostPrimary => {}
                LocusProcessHandle::InProcessListener { shutdown_tx, task } => {
                    let _ = shutdown_tx.send(true);
                    task.abort();
                }
                LocusProcessHandle::OsSubprocess { mut child, .. } => {
                    let _ = child.start_kill();
                }
            }
        }
    }
}

pub struct LocusNodeRuntime {
    pub locus_id: String,
    pub field_root_id: String,
    pub host_id: String,
    pub root_ed25519_pk: [u8; 32],
    pub keypair: NoemaKeypair,
    pub lineage_chain: Vec<LocusLineageCert>,
    pub capabilities: LocusCapabilityMask,
    pub parent_locus_id: Option<String>,
    pub lineage_depth: u16,
    pub spawned_at: String,
    pub state: RwLock<LocusMutableState>,
    pub sessions: RwLock<HashMap<String, NoemaRatchetSession>>,
    session_order: AsyncMutex<VecDeque<String>>,
    process: AsyncMutex<OwnedProcessHandle>,
}

impl LocusNodeRuntime {
    pub fn new_primary(init: LocusRuntimeInit) -> Arc<Self> {
        let now = Utc::now().to_rfc3339();
        Arc::new(Self {
            locus_id: init.locus_id,
            field_root_id: init.field_root_id,
            host_id: init.host_id,
            root_ed25519_pk: init.root_ed25519_pk,
            keypair: init.keypair,
            lineage_chain: init.lineage_chain,
            capabilities: init.capabilities,
            parent_locus_id: init.parent_locus_id,
            lineage_depth: init.lineage_depth,
            spawned_at: now.clone(),
            state: RwLock::new(LocusMutableState {
                role: init.role,
                fencing_epoch: init.fencing_epoch,
                min_accepted_epoch: init.fencing_epoch.max(1),
                bind_addr: init.bind_addr,
                uds_path: init.uds_path,
                pid: init.pid,
                version: init.version,
                cognitive_prefix_hash: init.cognitive_prefix_hash,
                ratchet_step: 0,
                healthy: true,
                last_heartbeat_at: now,
                last_checkpoint: None,
            }),
            sessions: RwLock::new(HashMap::new()),
            session_order: AsyncMutex::new(VecDeque::new()),
            process: AsyncMutex::new(OwnedProcessHandle::new(LocusProcessHandle::HostPrimary)),
        })
    }

    pub async fn start_in_process(init: LocusRuntimeInit) -> Result<Arc<Self>, DaemonError> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let local_addr = listener.local_addr()?;

        let mut init = init;
        init.bind_addr = Some(local_addr.to_string());
        init.pid = Some(std::process::id());
        let node = Self::new_primary(init);

        let router = build_locus_router(Arc::clone(&node));
        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
        let locus_id_log = node.locus_id.clone();

        let task = tokio::spawn(async move {
            let server = axum::serve(listener, router).with_graceful_shutdown(async move {
                let _ = shutdown_rx.wait_for(|v| *v).await;
            });
            if let Err(err) = server.await {
                tracing::debug!(
                    locus_id = %locus_id_log,
                    error = %err,
                    "NOEMA locus TCP listener stopped"
                );
            }
        });

        node.process
            .lock()
            .await
            .replace(LocusProcessHandle::InProcessListener { shutdown_tx, task });
        Ok(node)
    }

    pub async fn start_os_subprocess(
        init: LocusRuntimeInit,
        parent_profile_dir: &Path,
        channel: Channel,
    ) -> Result<Arc<Self>, DaemonError> {
        let safe_locus_id = validate_locus_id_segment(&init.locus_id)?;
        let locus_profile = parent_profile_dir
            .join("noema")
            .join("loci")
            .join(safe_locus_id);
        ensure_outside_repo(&locus_profile, None)?;
        ensure_private_dir(&locus_profile)?;
        let run_dir = locus_profile.join("run");
        ensure_private_dir(&run_dir)?;
        let uds_path = run_dir.join("animus-daemon.sock");

        let bind_addr = allocate_free_loopback_addr().await?;
        let child_cfg = format!(
            "[channel]\nmode = \"{}\"\n\n[daemon]\nbind_addr = \"{}\"\n\n[a2a]\nenabled = false\n",
            channel.as_str(),
            bind_addr
        );
        let cfg_path = locus_profile.join("config.toml");
        if !cfg_path.exists() {
            write_private_file(&cfg_path, &child_cfg)?;
        }
        let (exe_path, is_multicall) = resolve_daemon_executable()?;

        let mut cmd = Command::new(&exe_path);
        if is_multicall {
            cmd.arg("daemon");
        }
        cmd.arg("--channel")
            .arg(channel.as_str())
            .arg("--profile-dir")
            .arg(&locus_profile)
            .arg("--bind-addr")
            .arg(bind_addr.to_string())
            .env("ANIMUS_NOEMA_LOCUS_ID", &init.locus_id)
            .env("ANIMUS_NOEMA_FIELD_ROOT_ID", &init.field_root_id)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);

        let child = cmd.spawn().map_err(|err| {
            DaemonError::Internal(format!(
                "failed to spawn OS locus subprocess '{}' ({}): {err}",
                init.locus_id,
                exe_path.display()
            ))
        })?;
        let pid = child.id().ok_or_else(|| {
            DaemonError::Internal(format!(
                "OS locus subprocess '{}' exited immediately before obtaining PID",
                init.locus_id
            ))
        })?;

        let mut init = init;
        init.bind_addr = Some(bind_addr.to_string());
        init.uds_path = Some(uds_path.to_string_lossy().into_owned());
        init.pid = Some(pid);
        let node = Self::new_primary(init);

        node.process
            .lock()
            .await
            .replace(LocusProcessHandle::OsSubprocess {
                pid,
                child: Box::new(child),
                profile_dir: locus_profile,
            });
        Ok(node)
    }

    pub async fn descriptor(&self) -> NoemaLocusDescriptor {
        let st = self.state.read().await;
        let active_sessions = self.sessions.read().await.len() as u32;
        NoemaLocusDescriptor {
            locus_id: self.locus_id.clone(),
            field_root_id: self.field_root_id.clone(),
            entity_name: ANIMUS_ENTITY_SPECIES.to_string(),
            host_id: self.host_id.clone(),
            role: st.role,
            fencing_epoch: st.fencing_epoch,
            lineage_depth: self.lineage_depth,
            parent_locus_id: self.parent_locus_id.clone(),
            ed25519_public_key_b64: self.keypair.ed25519_public_key_b64(),
            x25519_public_key_b64: self.keypair.x25519_public_key_b64(),
            bind_addr: st.bind_addr.clone(),
            uds_path: st.uds_path.clone(),
            pid: st.pid,
            version: st.version.clone(),
            cognitive_prefix_hash: st.cognitive_prefix_hash.clone(),
            ratchet_step: st.ratchet_step,
            active_sessions,
            healthy: st.healthy,
            capabilities: self.capabilities,
            spawned_at: self.spawned_at.clone(),
            last_heartbeat_at: st.last_heartbeat_at.clone(),
        }
    }

    pub async fn health_snapshot(&self) -> LocusHealthSnapshot {
        let st = self.state.read().await;
        let active_sessions = self.sessions.read().await.len() as u32;
        LocusHealthSnapshot {
            status: if st.healthy {
                "ok".to_string()
            } else {
                "degraded".to_string()
            },
            locus_id: self.locus_id.clone(),
            field_root_id: self.field_root_id.clone(),
            role: st.role,
            fencing_epoch: st.fencing_epoch,
            lineage_depth: self.lineage_depth,
            version: st.version.clone(),
            cognitive_prefix_hash: st.cognitive_prefix_hash.clone(),
            ratchet_step: st.ratchet_step,
            active_sessions,
            healthy: st.healthy,
            last_checkpoint_id: st.last_checkpoint.as_ref().map(|c| c.checkpoint_id.clone()),
        }
    }

    pub async fn accept_handshake(
        &self,
        init: &NoemaHandshakeInit,
        min_revocation_epoch: u64,
        min_fencing_epoch: u64,
    ) -> Result<NoemaHandshakeAck, DaemonError> {
        init.validate_header().map_err(DaemonError::BadRequest)?;
        let (expected_prefix, effective_min_epoch) = {
            let st = self.state.read().await;
            if st.role == LocusRole::Retired {
                return Err(DaemonError::Conflict(format!(
                    "locus '{}' is retired and cannot accept handshakes",
                    self.locus_id
                )));
            }
            (
                st.cognitive_prefix_hash.clone(),
                min_fencing_epoch.max(st.min_accepted_epoch),
            )
        };

        let now = Utc::now().to_rfc3339();
        let cfg = HandshakeAcceptConfig {
            local_lineage_chain: self.lineage_chain.clone(),
            expected_field_root_id: &self.field_root_id,
            root_ed25519_pk: self.root_ed25519_pk,
            min_revocation_epoch,
            min_fencing_epoch: effective_min_epoch,
            expected_cognitive_prefix_hash: &expected_prefix,
            hybrid_pq_kem_slot: init.hybrid_pq_kem_slot.as_deref(),
            now_rfc3339: &now,
        };
        let (session, ack) = NoemaSessionResponder::accept_handshake(init, &self.keypair, cfg)
            .map_err(map_noema_auth_error)?;

        self.insert_session(session).await;
        {
            let mut st = self.state.write().await;
            st.last_heartbeat_at = Utc::now().to_rfc3339();
        }
        Ok(ack)
    }

    pub async fn insert_session(&self, session: NoemaRatchetSession) {
        let session_id = session.session_id().to_string();
        let mut sessions = self.sessions.write().await;
        let mut order = self.session_order.lock().await;
        if let Some(existing) = sessions.get_mut(&session_id) {
            *existing = session;
            return;
        }
        while sessions.len() >= MAX_ACTIVE_NSRP_SESSIONS {
            if let Some(oldest_id) = order.pop_front() {
                sessions.remove(&oldest_id);
            } else if let Some(fallback_key) = sessions.keys().next().cloned() {
                sessions.remove(&fallback_key);
            } else {
                break;
            }
        }
        order.push_back(session_id.clone());
        sessions.insert(session_id, session);
    }

    pub async fn deliver_envelope(
        &self,
        envelope: &NoemaSealedEnvelope,
        min_fencing_epoch: u64,
    ) -> Result<(NoemaEnvelopeAck, Option<NoemaCognitiveCheckpoint>), DaemonError> {
        envelope
            .validate_envelope_header()
            .map_err(DaemonError::BadRequest)?;

        let (expected_prefix, effective_min_epoch) = {
            let st = self.state.read().await;
            if st.role == LocusRole::Retired {
                return Err(DaemonError::Conflict(format!(
                    "locus '{}' is retired and cannot receive envelopes",
                    self.locus_id
                )));
            }
            (
                st.cognitive_prefix_hash.clone(),
                min_fencing_epoch.max(st.min_accepted_epoch),
            )
        };

        let plaintext = {
            let mut sessions = self.sessions.write().await;
            let session = sessions.get_mut(&envelope.session_id).ok_or_else(|| {
                DaemonError::Forbidden(format!(
                    "no active NSRP session '{}' on locus '{}'",
                    envelope.session_id, self.locus_id
                ))
            })?;
            session
                .open(envelope, &expected_prefix, effective_min_epoch)
                .map_err(map_noema_auth_error)?
        };

        let parsed_checkpoint = match serde_json::from_slice::<NoemaCognitiveCheckpoint>(&plaintext)
        {
            Ok(ckpt)
                if ckpt.validate().is_ok()
                    && ckpt.field_root_id == envelope.field_root_id
                    && ckpt.fencing_epoch == envelope.fencing_epoch
                    && ckpt.task_lineage_hash() == envelope.task_lineage_hash =>
            {
                Some(ckpt)
            }
            _ => None,
        };

        let summary = if let Some(ref ckpt) = parsed_checkpoint {
            format!(
                "checkpoint={} edges={} skills={} sessions={}",
                ckpt.checkpoint_id,
                ckpt.causal_edges.len(),
                ckpt.skill_index.len(),
                ckpt.active_session_ids.len()
            )
        } else {
            format!(
                "nsrp-verified {} bytes (step={})",
                plaintext.len(),
                envelope.ratchet_step
            )
        };

        {
            let mut st = self.state.write().await;
            st.ratchet_step = st.ratchet_step.max(envelope.ratchet_step);
            st.last_heartbeat_at = Utc::now().to_rfc3339();
            if let Some(ref ckpt) = parsed_checkpoint {
                st.cognitive_prefix_hash = ckpt.cognitive_prefix_hash.clone();
                st.last_checkpoint = Some(ckpt.clone());
            }
        }

        let ack = NoemaEnvelopeAck {
            envelope_id: envelope.envelope_id.clone(),
            accepted: true,
            receiver_locus_id: self.locus_id.clone(),
            fencing_epoch: envelope.fencing_epoch,
            ratchet_step: envelope.ratchet_step,
            relay_blind: false,
            decrypted_summary: Some(summary),
        };
        Ok((ack, parsed_checkpoint))
    }

    pub async fn seal_checkpoint_on_session(
        &self,
        session_id: &str,
        checkpoint: &NoemaCognitiveCheckpoint,
        rotate_dh: bool,
    ) -> Result<NoemaSealedEnvelope, DaemonError> {
        let envelope = {
            let mut sessions = self.sessions.write().await;
            let session = sessions.get_mut(session_id).ok_or_else(|| {
                DaemonError::Forbidden(format!(
                    "no active NSRP session '{session_id}' on locus '{}'",
                    self.locus_id
                ))
            })?;
            if rotate_dh {
                session.trigger_dh_ratchet();
            }
            seal_checkpoint(session, checkpoint).map_err(map_noema_auth_error)?
        };
        {
            let mut st = self.state.write().await;
            st.ratchet_step = st.ratchet_step.max(envelope.ratchet_step);
            st.last_heartbeat_at = Utc::now().to_rfc3339();
        }
        Ok(envelope)
    }

    pub async fn open_checkpoint_on_session(
        &self,
        session_id: &str,
        envelope: &NoemaSealedEnvelope,
        expected_prefix_hash: &str,
        min_epoch: u64,
    ) -> Result<NoemaCognitiveCheckpoint, DaemonError> {
        let ckpt = {
            let mut sessions = self.sessions.write().await;
            let session = sessions.get_mut(session_id).ok_or_else(|| {
                DaemonError::Forbidden(format!(
                    "no active NSRP session '{session_id}' on locus '{}'",
                    self.locus_id
                ))
            })?;
            open_checkpoint(session, envelope, expected_prefix_hash, min_epoch)
                .map_err(map_noema_auth_error)?
        };
        {
            let mut st = self.state.write().await;
            st.ratchet_step = st.ratchet_step.max(envelope.ratchet_step);
            st.cognitive_prefix_hash = ckpt.cognitive_prefix_hash.clone();
            st.last_checkpoint = Some(ckpt.clone());
            st.last_heartbeat_at = Utc::now().to_rfc3339();
        }
        Ok(ckpt)
    }

    pub async fn shutdown(&self) {
        let handle = self
            .process
            .lock()
            .await
            .replace(LocusProcessHandle::HostPrimary);

        match handle {
            LocusProcessHandle::HostPrimary => {}
            LocusProcessHandle::InProcessListener { shutdown_tx, task } => {
                let _ = shutdown_tx.send(true);
                let abort_handle = task.abort_handle();
                let drain = Duration::from_millis(750);
                if tokio::time::timeout(drain, task).await.is_err() {
                    abort_handle.abort();
                    tracing::debug!(
                        locus_id = %self.locus_id,
                        "in-process locus TCP shutdown drain elapsed"
                    );
                }
            }
            LocusProcessHandle::OsSubprocess {
                pid,
                mut child,
                profile_dir,
            } => {
                send_sigterm_safe(pid).await;
                let exited = tokio::time::timeout(Duration::from_millis(1500), child.wait()).await;
                if exited.is_err() {
                    let _ = child.kill().await;
                    let _ = child.wait().await;
                }
                let sock = profile_dir.join("run").join("animus-daemon.sock");
                let _ = tokio::fs::remove_file(&sock).await;
            }
        }

        self.sessions.write().await.clear();
        self.session_order.lock().await.clear();
        let mut st = self.state.write().await;
        st.role = LocusRole::Retired;
        st.healthy = false;
        st.last_heartbeat_at = Utc::now().to_rfc3339();
    }
}

fn validate_locus_id_segment(locus_id: &str) -> Result<&str, DaemonError> {
    if locus_id.is_empty()
        || locus_id.len() > MAX_LOCUS_ID_SEGMENT_BYTES
        || matches!(locus_id, "." | "..")
        || locus_id.contains(['/', '\\', '%'])
        || locus_id.chars().any(char::is_control)
    {
        return Err(DaemonError::BadRequest(format!(
            "invalid locus_id path segment: '{locus_id}'"
        )));
    }
    Ok(locus_id)
}

fn is_safe_signal_pid(pid: u32) -> bool {
    pid > 1 && pid <= i32::MAX as u32
}

fn build_locus_router(node: Arc<LocusNodeRuntime>) -> Router {
    Router::new()
        .route("/health", get(locus_get_health))
        .route("/healthz", get(locus_get_health))
        .route("/noema/handshake", post(locus_post_handshake))
        .route("/api/v1/noema/handshake", post(locus_post_handshake))
        .route("/noema/envelopes", post(locus_post_envelopes))
        .route("/api/v1/noema/envelopes", post(locus_post_envelopes))
        .layer(DefaultBodyLimit::max(MAX_HTTP_BODY_BYTES))
        .with_state(node)
}

async fn locus_get_health(
    State(node): State<Arc<LocusNodeRuntime>>,
) -> (StatusCode, Json<LocusHealthSnapshot>) {
    let snap = node.health_snapshot().await;
    let status = if snap.healthy {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (status, Json(snap))
}

async fn locus_post_handshake(
    State(node): State<Arc<LocusNodeRuntime>>,
    Json(init): Json<NoemaHandshakeInit>,
) -> Result<Json<NoemaHandshakeAck>, DaemonError> {
    let ack = node.accept_handshake(&init, 1, 1).await?;
    Ok(Json(ack))
}

async fn locus_post_envelopes(
    State(node): State<Arc<LocusNodeRuntime>>,
    Json(envelope): Json<NoemaSealedEnvelope>,
) -> Result<Json<NoemaEnvelopeAck>, DaemonError> {
    let (ack, _ckpt) = node.deliver_envelope(&envelope, 1).await?;
    Ok(Json(ack))
}

async fn allocate_free_loopback_addr() -> Result<SocketAddr, DaemonError> {
    let probe = TcpListener::bind("127.0.0.1:0").await?;
    let addr = probe.local_addr()?;
    drop(probe);
    Ok(addr)
}

fn resolve_daemon_executable() -> Result<(PathBuf, bool), DaemonError> {
    if let Ok(explicit) = std::env::var("ANIMUS_DAEMON_BIN") {
        let path = PathBuf::from(explicit.trim());
        if path.is_file() {
            let is_multi = path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n == "animus" || n == "animus.exe");
            return Ok((path, is_multi));
        }
    }

    let current = std::env::current_exe().map_err(|err| {
        DaemonError::Internal(format!("unable to resolve current executable: {err}"))
    })?;
    let name = current
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();

    if name == "animus" || name == "animus.exe" {
        return Ok((current, true));
    }
    if name == "animus-daemon" || name == "animus-daemon.exe" {
        return Ok((current, false));
    }

    let mut cursor = current.parent();
    for _ in 0..5 {
        let Some(dir) = cursor else { break };
        for (bin, is_multi) in [("animus-daemon", false), ("animus", true)] {
            let candidate = dir.join(bin);
            if candidate.is_file() {
                return Ok((candidate, is_multi));
            }
        }
        cursor = dir.parent();
    }

    Ok((current, false))
}

#[cfg(unix)]
async fn send_sigterm_safe(pid: u32) {
    if !is_safe_signal_pid(pid) {
        return;
    }
    let mut cmd = Command::new("kill");
    cmd.arg("-TERM")
        .arg("--")
        .arg(pid.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let _ = tokio::time::timeout(Duration::from_secs(2), cmd.status()).await;
}

#[cfg(not(unix))]
async fn send_sigterm_safe(pid: u32) {
    let _ = is_safe_signal_pid(pid);
}

pub(crate) fn map_noema_auth_error(err: animus_core::CoreError) -> DaemonError {
    match err {
        animus_core::CoreError::NoemaCipherRejected(msg)
        | animus_core::CoreError::NoemaLineage(msg) => DaemonError::Forbidden(msg),
        animus_core::CoreError::NoemaCrypto(msg) => DaemonError::BadRequest(msg),
        other => DaemonError::from(other),
    }
}

#[cfg(test)]
mod tests {
    use animus_core::noema::{
        HandshakeAcceptConfig, HandshakeInitConfig, NoemaRatchetSession, NoemaSessionInitiator,
        NoemaSessionResponder,
    };
    use animus_protocol::{Channel, ChannelSpec};
    use chrono::Utc;

    use super::{
        is_safe_signal_pid, validate_locus_id_segment, LocusNodeRuntime, MAX_ACTIVE_NSRP_SESSIONS,
        MAX_LOCUS_ID_SEGMENT_BYTES,
    };
    use crate::error::DaemonError;
    use crate::state::DaemonState;

    fn establish_test_session(node: &LocusNodeRuntime, session_id: &str) -> NoemaRatchetSession {
        let now = Utc::now().to_rfc3339();
        let prefix = "a".repeat(64);
        let (initiator, init) = NoemaSessionInitiator::initiate_handshake(
            &node.keypair,
            HandshakeInitConfig {
                local_lineage_chain: node.lineage_chain.clone(),
                responder_locus_id: &node.locus_id,
                session_id: Some(session_id),
                fencing_epoch: 1,
                cognitive_prefix_hash: &prefix,
                hybrid_pq_kem_slot: None,
                root_ed25519_pk: node.root_ed25519_pk,
                min_revocation_epoch: 1,
                now_rfc3339: &now,
            },
        )
        .unwrap();
        let (_resp_session, ack) = NoemaSessionResponder::accept_handshake(
            &init,
            &node.keypair,
            HandshakeAcceptConfig {
                local_lineage_chain: node.lineage_chain.clone(),
                expected_field_root_id: &node.field_root_id,
                root_ed25519_pk: node.root_ed25519_pk,
                min_revocation_epoch: 1,
                min_fencing_epoch: 1,
                expected_cognitive_prefix_hash: &prefix,
                hybrid_pq_kem_slot: None,
                now_rfc3339: &now,
            },
        )
        .unwrap();
        initiator.complete_handshake(&ack, &now).unwrap()
    }

    #[test]
    fn validate_locus_id_segment_rejects_traversal_and_control_chars() {
        let oversized = "a".repeat(MAX_LOCUS_ID_SEGMENT_BYTES + 1);
        let invalid_cases = [
            "",
            ".",
            "..",
            "../escape",
            "a/b",
            "a\\b",
            "locus%2e%2e",
            "locus\0id",
            "locus\nid",
            "locus\tid",
            oversized.as_str(),
        ];

        for candidate in invalid_cases {
            let err = validate_locus_id_segment(candidate).unwrap_err();
            assert!(
                matches!(err, DaemonError::BadRequest(_)),
                "expected BadRequest for {candidate:?}, got {err:?}"
            );
        }
    }

    #[test]
    fn validate_locus_id_segment_accepts_safe_identifiers() {
        let max_len = "z".repeat(MAX_LOCUS_ID_SEGMENT_BYTES);
        for candidate in ["locus-prime-01", "locus_child.2", max_len.as_str()] {
            assert_eq!(validate_locus_id_segment(candidate).unwrap(), candidate);
        }
    }

    #[test]
    fn is_safe_signal_pid_enforces_posix_boundaries() {
        assert!(!is_safe_signal_pid(0));
        assert!(!is_safe_signal_pid(1));
        assert!(!is_safe_signal_pid((i32::MAX as u32) + 1));
        assert!(!is_safe_signal_pid(u32::MAX));
        assert!(is_safe_signal_pid(2));
        assert!(is_safe_signal_pid(4242));
        assert!(is_safe_signal_pid(i32::MAX as u32));
    }

    #[tokio::test]
    async fn insert_session_enforces_fifo_cap_and_updates_in_place() {
        let dir = tempfile::Builder::new()
            .prefix("aloc-")
            .tempdir_in("/tmp")
            .unwrap();
        let spec = ChannelSpec::from_profile_dir(
            Channel::Dev,
            dir.path().join(Channel::Dev.profile_dir_name()),
        );
        animus_core::profile::init_profile(&spec, false).unwrap();
        let config = animus_core::profile::load_profile(&spec).unwrap().config;
        let state = DaemonState::new(spec, config, None).unwrap();
        let prime_id = state.noema.prime_locus_id().await;
        let node = state.noema.get_locus(&prime_id).await.unwrap();

        for idx in 0..MAX_ACTIVE_NSRP_SESSIONS {
            let sid = format!("sess-{idx:04}");
            let session = establish_test_session(&node, &sid);
            node.insert_session(session).await;
        }
        assert_eq!(node.sessions.read().await.len(), MAX_ACTIVE_NSRP_SESSIONS);
        assert!(node.sessions.read().await.contains_key("sess-0000"));

        let refreshed = establish_test_session(&node, "sess-0000");
        node.insert_session(refreshed).await;
        assert_eq!(node.sessions.read().await.len(), MAX_ACTIVE_NSRP_SESSIONS);
        assert!(node.sessions.read().await.contains_key("sess-0000"));
        assert!(node.sessions.read().await.contains_key("sess-0001"));

        let overflow_one = establish_test_session(&node, "sess-overflow-1");
        node.insert_session(overflow_one).await;
        {
            let sessions = node.sessions.read().await;
            assert_eq!(sessions.len(), MAX_ACTIVE_NSRP_SESSIONS);
            assert!(!sessions.contains_key("sess-0000"));
            assert!(sessions.contains_key("sess-0001"));
            assert!(sessions.contains_key("sess-overflow-1"));
        }

        let overflow_two = establish_test_session(&node, "sess-overflow-2");
        node.insert_session(overflow_two).await;
        {
            let sessions = node.sessions.read().await;
            assert_eq!(sessions.len(), MAX_ACTIVE_NSRP_SESSIONS);
            assert!(!sessions.contains_key("sess-0001"));
            assert!(sessions.contains_key("sess-0002"));
            assert!(sessions.contains_key("sess-overflow-2"));
        }
    }

    #[tokio::test]
    async fn shutdown_aborts_unresponsive_in_process_listener_after_drain_timeout() {
        let dir = tempfile::Builder::new()
            .prefix("aloc-sd-")
            .tempdir_in("/tmp")
            .unwrap();
        let spec = ChannelSpec::from_profile_dir(
            Channel::Dev,
            dir.path().join(Channel::Dev.profile_dir_name()),
        );
        animus_core::profile::init_profile(&spec, false).unwrap();
        let config = animus_core::profile::load_profile(&spec).unwrap().config;
        let state = DaemonState::new(spec, config, None).unwrap();
        let prime_id = state.noema.prime_locus_id().await;
        let node = state.noema.get_locus(&prime_id).await.unwrap();

        let session = establish_test_session(&node, "sess-before-shutdown");
        node.insert_session(session).await;

        let (shutdown_tx, _shutdown_rx) = tokio::sync::watch::channel(false);
        let task = tokio::spawn(std::future::pending::<()>());
        let abort_probe = task.abort_handle();
        node.process
            .lock()
            .await
            .replace(super::LocusProcessHandle::InProcessListener { shutdown_tx, task });

        node.shutdown().await;
        for _ in 0..50 {
            if abort_probe.is_finished() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }

        assert!(abort_probe.is_finished());
        assert_eq!(
            node.state.read().await.role,
            animus_protocol::LocusRole::Retired
        );
        assert!(node.sessions.read().await.is_empty());
        assert!(node.session_order.lock().await.is_empty());
    }
}
