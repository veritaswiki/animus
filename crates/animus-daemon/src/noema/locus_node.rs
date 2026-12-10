mod http;
#[cfg(test)]
mod locus_node_test;
mod process;

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use animus_core::noema::{
    open_checkpoint, seal_checkpoint, HandshakeAcceptConfig, NoemaCognitiveCheckpoint,
    NoemaKeypair, NoemaRatchetSession, NoemaSessionResponder,
};
use animus_protocol::{
    LocusCapabilityMask, LocusLineageCert, LocusRole, NoemaEnvelopeAck, NoemaHandshakeAck,
    NoemaHandshakeInit, NoemaLocusDescriptor, NoemaSealedEnvelope, ANIMUS_ENTITY_SPECIES,
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex as AsyncMutex, RwLock};

use crate::error::DaemonError;
use process::OwnedProcessHandle;

pub use process::LocusProcessHandle;

pub const MAX_ACTIVE_NSRP_SESSIONS: usize = 256;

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
}

pub(crate) fn map_noema_auth_error(err: animus_core::CoreError) -> DaemonError {
    match err {
        animus_core::CoreError::NoemaCipherRejected(msg)
        | animus_core::CoreError::NoemaLineage(msg) => DaemonError::Forbidden(msg),
        animus_core::CoreError::NoemaCrypto(msg) => DaemonError::BadRequest(msg),
        other => DaemonError::from(other),
    }
}
