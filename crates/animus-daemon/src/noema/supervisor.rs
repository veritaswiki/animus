use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration as StdDuration;

use animus_core::noema::{
    delegate_child_locus, sign_sovereignty_lease, verify_lineage_chain, ChildDelegationRequest,
    FieldRootKeystore, NoemaCognitiveCheckpoint, NoemaKeypair, SovereigntyLeaseParams,
};
use animus_core::CoreRuntime;
use animus_protocol::security::sha256_hex;
use animus_protocol::{
    Channel, LocusCapabilityMask, LocusLineageCert, LocusRole, LocusSpawnRequest,
    LocusSpawnResponse, MitosisUpgradeRun, NoemaEnvelopeAck, NoemaHandshakeAck, NoemaHandshakeInit,
    NoemaSealedEnvelope, NoemaTopologyResponse, SovereigntyLease, ANIMUS_CIPHER_PROTOCOL,
    ANIMUS_ENTITY_SPECIES, ANIMUS_VERSION,
};
use chrono::{Duration, Utc};
use serde::de::DeserializeOwned;
use serde::Serialize;
use tokio::sync::{mpsc, Mutex as AsyncMutex, RwLock};
use tokio_tungstenite::tungstenite::Message as WsMessage;
use uuid::Uuid;

use crate::a2a_client::{
    read_bounded_body, validate_outbound_http_url, MAX_A2A_JSON_RESPONSE_BYTES,
};
use crate::crypto::DeviceIdentity;
use crate::error::DaemonError;
use crate::noema::locus_node::{map_noema_auth_error, LocusNodeRuntime, LocusRuntimeInit};
use crate::noema::sovereignty::{
    count_active_loci, load_persisted_mitosis_runs, resolve_child_capabilities,
    resolve_max_active_loci,
};
use crate::noema::{
    DEFAULT_CHILD_CERT_VALIDITY_DAYS, DEFAULT_SOVEREIGNTY_LEASE_TTL_SECS, ENV_ANIMUS_NOEMA_MAX_LOCI,
};
use crate::relay::MAX_RELAY_FRAME_BYTES;

pub const MAX_REMOTE_LOCUS_HOSTS: usize = 1024;
const DIRECT_NOEMA_CONNECT_TIMEOUT_SECS: u64 = 5;
const DIRECT_NOEMA_REQUEST_TIMEOUT_SECS: u64 = 30;
const DIRECT_NOEMA_JWT_TTL_SECS: i64 = 60;

#[derive(Debug, Clone, Default)]
pub struct SpawnLocusOptions {
    pub allow_root_parent_fallback: bool,
}

pub(crate) struct FieldControlState {
    pub current_fencing_epoch: u64,
    pub min_revocation_epoch: u64,
    pub prime_locus_id: String,
    pub active_lease: Option<SovereigntyLease>,
    pub loci: HashMap<String, Arc<LocusNodeRuntime>>,
    pub remote_locus_hosts: HashMap<String, String>,
    pub mitosis_runs: VecDeque<MitosisUpgradeRun>,
}

pub struct NoemaFieldSupervisor {
    pub(crate) root_keystore: FieldRootKeystore,
    host_id: String,
    channel: Channel,
    pub(crate) profile_dir: PathBuf,
    pub(crate) control: RwLock<FieldControlState>,
    pub(crate) sovereignty_lock: AsyncMutex<()>,
    mitosis_lock: AsyncMutex<()>,
    relay_outbound: RwLock<Option<mpsc::UnboundedSender<WsMessage>>>,
}

impl NoemaFieldSupervisor {
    pub fn new(
        core: &CoreRuntime,
        host_id: String,
        bind_addr: String,
    ) -> Result<Self, DaemonError> {
        let root_keystore = core.noema_root_keystore()?;
        let field_root_id = root_keystore.field_root_id().to_string();
        let prime_locus_id = root_keystore.prime_locus_id().to_string();
        let root_pk = root_keystore.root_ed25519_public_key();
        let root_chain = vec![root_keystore.root_cert().clone()];

        let prefix_hash = core
            .compile_ai_memory_frame(None, None, None)
            .map(|f| f.prefix_hash)
            .unwrap_or_else(|_| sha256_hex(field_root_id.as_bytes()));

        let now = Utc::now();
        let issued_at = now.to_rfc3339();
        let expires_at = (now + Duration::seconds(DEFAULT_SOVEREIGNTY_LEASE_TTL_SECS)).to_rfc3339();
        let lease_uuid = Uuid::new_v4().simple().to_string();
        let initial_lease_id = format!(
            "lease-e1-{}",
            lease_uuid.get(..12).unwrap_or(lease_uuid.as_str())
        );
        let initial_lease = sign_sovereignty_lease(
            root_keystore.keypair(),
            &root_chain,
            &root_chain,
            &root_pk,
            1,
            None,
            &SovereigntyLeaseParams {
                lease_id: &initial_lease_id,
                previous_prime_id: None,
                fencing_epoch: 1,
                issued_at: &issued_at,
                expires_at: &expires_at,
                reason: "initial prime sovereignty bootstrap",
            },
        )?;

        let prime_node = LocusNodeRuntime::new_primary(LocusRuntimeInit {
            locus_id: prime_locus_id.clone(),
            field_root_id: field_root_id.clone(),
            host_id: host_id.clone(),
            root_ed25519_pk: root_pk,
            keypair: root_keystore.keypair().clone(),
            lineage_chain: root_chain,
            capabilities: LocusCapabilityMask::sovereign_full(),
            parent_locus_id: None,
            lineage_depth: 0,
            role: LocusRole::Prime,
            fencing_epoch: 1,
            bind_addr: Some(bind_addr),
            uds_path: Some(core.spec.uds_socket_path.to_string_lossy().into_owned()),
            pid: Some(std::process::id()),
            version: ANIMUS_VERSION.to_string(),
            cognitive_prefix_hash: prefix_hash,
        });

        let mut loci = HashMap::new();
        loci.insert(prime_locus_id.clone(), prime_node);

        let mitosis_runs = load_persisted_mitosis_runs(&core.spec.profile_dir);

        Ok(Self {
            root_keystore,
            host_id,
            channel: core.spec.channel,
            profile_dir: core.spec.profile_dir.clone(),
            control: RwLock::new(FieldControlState {
                current_fencing_epoch: 1,
                min_revocation_epoch: 1,
                prime_locus_id,
                active_lease: Some(initial_lease),
                loci,
                remote_locus_hosts: HashMap::new(),
                mitosis_runs,
            }),
            sovereignty_lock: AsyncMutex::new(()),
            mitosis_lock: AsyncMutex::new(()),
            relay_outbound: RwLock::new(None),
        })
    }

    pub fn field_root_id(&self) -> &str {
        self.root_keystore.field_root_id()
    }

    pub fn root_ed25519_public_key(&self) -> [u8; 32] {
        self.root_keystore.root_ed25519_public_key()
    }

    pub fn host_id(&self) -> &str {
        &self.host_id
    }

    pub(crate) fn mitosis_lock(&self) -> &AsyncMutex<()> {
        &self.mitosis_lock
    }

    pub async fn prime_locus_id(&self) -> String {
        self.control.read().await.prime_locus_id.clone()
    }

    pub async fn current_fencing_epoch(&self) -> u64 {
        self.control.read().await.current_fencing_epoch
    }

    pub async fn get_locus(&self, locus_id: &str) -> Option<Arc<LocusNodeRuntime>> {
        self.control.read().await.loci.get(locus_id).cloned()
    }

    pub async fn remote_host_for_locus(&self, locus_id: &str) -> Option<String> {
        self.control
            .read()
            .await
            .remote_locus_hosts
            .get(locus_id)
            .cloned()
    }

    pub async fn lineage_chain_for(&self, locus_id: &str) -> Option<Vec<LocusLineageCert>> {
        self.control
            .read()
            .await
            .loci
            .get(locus_id)
            .map(|node| node.lineage_chain.clone())
    }

    pub async fn keypair_for(&self, locus_id: &str) -> Option<NoemaKeypair> {
        self.control
            .read()
            .await
            .loci
            .get(locus_id)
            .map(|node| node.keypair.clone())
    }

    pub async fn touch_locus_heartbeat(&self, locus_id: &str) {
        if let Some(node) = self.get_locus(locus_id).await {
            let mut st = node.state.write().await;
            st.last_heartbeat_at = Utc::now().to_rfc3339();
        }
    }

    pub async fn sync_cognitive_prefix_hash(&self, locus_id: Option<&str>, prefix_hash: &str) {
        let targets: Vec<Arc<LocusNodeRuntime>> = {
            let ctrl = self.control.read().await;
            match locus_id {
                Some(id) => ctrl.loci.get(id).cloned().into_iter().collect(),
                None => ctrl.loci.values().cloned().collect(),
            }
        };
        for node in targets {
            let mut st = node.state.write().await;
            if st.role.is_active() {
                st.cognitive_prefix_hash = prefix_hash.to_string();
                st.last_heartbeat_at = Utc::now().to_rfc3339();
            }
        }
    }

    pub async fn attach_relay_sender(&self, tx: mpsc::UnboundedSender<WsMessage>) {
        *self.relay_outbound.write().await = Some(tx);
    }

    pub async fn detach_relay_sender(&self) {
        *self.relay_outbound.write().await = None;
    }

    pub async fn relay_sender(&self) -> Option<mpsc::UnboundedSender<WsMessage>> {
        self.relay_outbound.read().await.clone()
    }

    pub async fn upsert_remote_locus_host(&self, locus_id: String, remote_host_id: String) {
        if locus_id.trim().is_empty() || remote_host_id == self.host_id {
            return;
        }
        let mut ctrl = self.control.write().await;
        if ctrl.loci.contains_key(&locus_id) {
            return;
        }
        if let Some(existing) = ctrl.remote_locus_hosts.get_mut(&locus_id) {
            *existing = remote_host_id;
            return;
        }
        if ctrl.remote_locus_hosts.len() >= MAX_REMOTE_LOCUS_HOSTS {
            tracing::debug!(
                locus_id = %locus_id,
                remote_host_id = %remote_host_id,
                cap = MAX_REMOTE_LOCUS_HOSTS,
                "remote locus host registry at capacity; dropping new entry"
            );
            return;
        }
        ctrl.remote_locus_hosts.insert(locus_id, remote_host_id);
    }

    pub async fn spawn_loci(
        &self,
        req: LocusSpawnRequest,
    ) -> Result<LocusSpawnResponse, DaemonError> {
        self.spawn_loci_with_options(req, SpawnLocusOptions::default())
            .await
    }

    pub async fn spawn_loci_with_options(
        &self,
        req: LocusSpawnRequest,
        opts: SpawnLocusOptions,
    ) -> Result<LocusSpawnResponse, DaemonError> {
        req.validate().map_err(DaemonError::BadRequest)?;
        if !matches!(
            req.role,
            LocusRole::Fork | LocusRole::Shadow | LocusRole::Standby
        ) {
            return Err(DaemonError::BadRequest(format!(
                "unsupported spawn role '{}': expected fork, shadow, or standby",
                req.role
            )));
        }

        let max_loci = resolve_max_active_loci();
        let (parent_node, current_epoch, min_rev_epoch, active_count) = {
            let ctrl = self.control.read().await;
            let active_count = count_active_loci(&ctrl.loci).await;
            let requested = usize::from(req.count);
            if active_count.saturating_add(requested) > max_loci {
                return Err(DaemonError::BadRequest(format!(
                    "spawning {requested} locus/loci would exceed adaptive host safety limit ({max_loci}; currently {active_count} active; override via {ENV_ANIMUS_NOEMA_MAX_LOCI})"
                )));
            }

            let parent_id = req
                .parent_locus_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&ctrl.prime_locus_id);

            let mut candidate = ctrl.loci.get(parent_id).cloned().ok_or_else(|| {
                DaemonError::NotFound(format!("parent locus '{parent_id}' not found"))
            })?;

            if !candidate.capabilities.can_spawn && opts.allow_root_parent_fallback {
                if let Some(root_node) = ctrl.loci.get(self.root_keystore.prime_locus_id()) {
                    if root_node.capabilities.can_spawn {
                        candidate = Arc::clone(root_node);
                    }
                }
            }

            (
                candidate,
                ctrl.current_fencing_epoch,
                ctrl.min_revocation_epoch,
                active_count,
            )
        };

        let (parent_role, parent_prefix, parent_version) = {
            let st = parent_node.state.read().await;
            (
                st.role,
                st.cognitive_prefix_hash.clone(),
                st.version.clone(),
            )
        };
        if !parent_role.is_active() {
            return Err(DaemonError::Conflict(format!(
                "parent locus '{}' is retired and cannot spawn children",
                parent_node.locus_id
            )));
        }
        if !parent_node.capabilities.can_spawn {
            return Err(DaemonError::Forbidden(format!(
                "parent locus '{}' lacks canSpawn capability",
                parent_node.locus_id
            )));
        }

        let child_caps = resolve_child_capabilities(
            req.role,
            req.capabilities,
            &parent_node.capabilities,
            &parent_node.locus_id,
        )?;
        let parent_leaf_cert = parent_node.lineage_chain.last().ok_or_else(|| {
            DaemonError::Internal(format!(
                "parent locus '{}' missing lineage certificate",
                parent_node.locus_id
            ))
        })?;

        let next_depth = parent_node.lineage_depth.checked_add(1).ok_or_else(|| {
            DaemonError::BadRequest("maximum NOEMA lineage depth exceeded".to_string())
        })?;
        let now = Utc::now();
        let issued_at = now.to_rfc3339();
        let expires_at = (now + Duration::days(DEFAULT_CHILD_CERT_VALIDITY_DAYS)).to_rfc3339();
        let target_host = req
            .target_host_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.host_id)
            .to_string();

        let mut new_nodes = Vec::with_capacity(usize::from(req.count));
        let mut spawned_descriptors = Vec::with_capacity(usize::from(req.count));
        let root_pk = self.root_ed25519_public_key();

        for idx in 0..req.count {
            let child_kp = NoemaKeypair::generate()?;
            let child_uuid = Uuid::new_v4().simple().to_string();
            let suffix = child_uuid.get(..8).unwrap_or(child_uuid.as_str());
            let child_id = format!("locus-d{next_depth}-{:02}-{suffix}", idx + 1);
            let child_ed_b64 = child_kp.ed25519_public_key_b64();
            let child_x_b64 = child_kp.x25519_public_key_b64();

            let child_cert = delegate_child_locus(
                &parent_node.keypair,
                parent_leaf_cert,
                &ChildDelegationRequest {
                    cert_id: None,
                    child_locus_id: &child_id,
                    child_ed25519_public_key_b64: &child_ed_b64,
                    child_x25519_public_key_b64: &child_x_b64,
                    requested_capabilities: child_caps,
                    fencing_epoch: current_epoch,
                    revocation_epoch: min_rev_epoch,
                    issued_at: &issued_at,
                    expires_at: &expires_at,
                },
            )
            .map_err(|err| DaemonError::BadRequest(err.to_string()))?;

            let mut child_chain = parent_node.lineage_chain.clone();
            child_chain.push(child_cert);

            verify_lineage_chain(
                &child_chain,
                self.field_root_id(),
                &root_pk,
                min_rev_epoch,
                &issued_at,
            )
            .map_err(map_noema_auth_error)?;

            let runtime_init = LocusRuntimeInit {
                locus_id: child_id,
                field_root_id: self.field_root_id().to_string(),
                host_id: target_host.clone(),
                root_ed25519_pk: root_pk,
                keypair: child_kp,
                lineage_chain: child_chain,
                capabilities: child_caps,
                parent_locus_id: Some(parent_node.locus_id.clone()),
                lineage_depth: next_depth,
                role: req.role,
                fencing_epoch: current_epoch,
                bind_addr: None,
                uds_path: None,
                pid: None,
                version: parent_version.clone(),
                cognitive_prefix_hash: parent_prefix.clone(),
            };

            let node = if req.spawn_os_process {
                LocusNodeRuntime::start_os_subprocess(runtime_init, &self.profile_dir, self.channel)
                    .await?
            } else {
                LocusNodeRuntime::start_in_process(runtime_init).await?
            };

            spawned_descriptors.push(node.descriptor().await);
            new_nodes.push(node);
        }

        let total_active_loci = {
            let mut ctrl = self.control.write().await;
            for node in new_nodes {
                ctrl.loci.insert(node.locus_id.clone(), node);
            }
            active_count + spawned_descriptors.len()
        };

        Ok(LocusSpawnResponse {
            field_root_id: self.field_root_id().to_string(),
            fencing_epoch: current_epoch,
            spawned: spawned_descriptors,
            total_active_loci,
        })
    }

    pub async fn handle_handshake(
        &self,
        init: NoemaHandshakeInit,
    ) -> Result<NoemaHandshakeAck, DaemonError> {
        init.validate_header().map_err(DaemonError::BadRequest)?;
        let (target_node, min_rev_epoch, min_fencing_epoch) = {
            let ctrl = self.control.read().await;
            let node = ctrl
                .loci
                .get(&init.responder_locus_id)
                .cloned()
                .ok_or_else(|| {
                    DaemonError::NotFound(format!(
                        "responder NOEMA locus '{}' not found on local host '{}'",
                        init.responder_locus_id, self.host_id
                    ))
                })?;
            (node, ctrl.min_revocation_epoch, ctrl.current_fencing_epoch)
        };

        target_node
            .accept_handshake(&init, min_rev_epoch, min_fencing_epoch)
            .await
    }

    pub async fn forward_handshake_direct(
        &self,
        endpoint: &str,
        caller_harness_id: &str,
        identity: Option<&DeviceIdentity>,
        init: &NoemaHandshakeInit,
    ) -> Result<NoemaHandshakeAck, DaemonError> {
        init.validate_header().map_err(DaemonError::BadRequest)?;
        post_direct_noema_json(
            endpoint,
            "/api/v1/noema/handshake",
            caller_harness_id,
            identity,
            init,
        )
        .await
    }

    pub async fn forward_envelope_direct(
        &self,
        endpoint: &str,
        caller_harness_id: &str,
        identity: Option<&DeviceIdentity>,
        envelope: &NoemaSealedEnvelope,
    ) -> Result<NoemaEnvelopeAck, DaemonError> {
        envelope
            .validate_envelope_header()
            .map_err(DaemonError::BadRequest)?;
        post_direct_noema_json(
            endpoint,
            "/api/v1/noema/envelopes",
            caller_harness_id,
            identity,
            envelope,
        )
        .await
    }

    pub async fn handle_envelope(
        &self,
        envelope: NoemaSealedEnvelope,
    ) -> Result<(NoemaEnvelopeAck, Option<NoemaCognitiveCheckpoint>), DaemonError> {
        envelope
            .validate_envelope_header()
            .map_err(DaemonError::BadRequest)?;

        let (local_target, min_fencing_epoch, known_remote_host) = {
            let ctrl = self.control.read().await;
            (
                ctrl.loci.get(&envelope.receiver_locus_id).cloned(),
                ctrl.current_fencing_epoch,
                ctrl.remote_locus_hosts
                    .get(&envelope.receiver_locus_id)
                    .cloned(),
            )
        };

        if let Some(node) = local_target {
            return node.deliver_envelope(&envelope, min_fencing_epoch).await;
        }

        if let Some(tx) = self.relay_sender().await {
            let frame = serde_json::json!({
                "v": 1,
                "type": "noema.envelope",
                "relayBlind": true,
                "targetHostId": known_remote_host,
                "envelope": envelope,
            });
            let encoded = serde_json::to_string(&frame)?;
            if encoded.len() > MAX_RELAY_FRAME_BYTES {
                return Err(DaemonError::BadRequest(format!(
                    "NOEMA envelope relay frame exceeds {} byte cap",
                    MAX_RELAY_FRAME_BYTES
                )));
            }
            tx.send(WsMessage::Text(encoded.into())).map_err(|_| {
                DaemonError::ServiceUnavailable("outbound relay channel closed".to_string())
            })?;
            return Ok((
                NoemaEnvelopeAck {
                    envelope_id: envelope.envelope_id,
                    accepted: true,
                    receiver_locus_id: envelope.receiver_locus_id,
                    fencing_epoch: envelope.fencing_epoch,
                    ratchet_step: envelope.ratchet_step,
                    relay_blind: true,
                    decrypted_summary: None,
                },
                None,
            ));
        }

        if let Some(remote_host) = known_remote_host {
            return Err(DaemonError::ServiceUnavailable(format!(
                "remote NOEMA locus '{}' on host '{}' unreachable (relay offline)",
                envelope.receiver_locus_id, remote_host
            )));
        }

        Err(DaemonError::NotFound(format!(
            "receiver NOEMA locus '{}' not found locally and relay transport is offline",
            envelope.receiver_locus_id
        )))
    }

    pub async fn topology_snapshot(&self) -> NoemaTopologyResponse {
        let (epoch, prime_id, active_lease, nodes, mitosis_runs) = {
            let ctrl = self.control.read().await;
            (
                ctrl.current_fencing_epoch,
                ctrl.prime_locus_id.clone(),
                ctrl.active_lease.clone(),
                ctrl.loci.values().cloned().collect::<Vec<_>>(),
                ctrl.mitosis_runs.iter().cloned().collect::<Vec<_>>(),
            )
        };

        let mut loci = Vec::with_capacity(nodes.len());
        for node in nodes {
            loci.push(node.descriptor().await);
        }
        loci.sort_by(|a, b| {
            (!a.role.is_sovereign())
                .cmp(&(!b.role.is_sovereign()))
                .then_with(|| a.lineage_depth.cmp(&b.lineage_depth))
                .then_with(|| a.locus_id.cmp(&b.locus_id))
        });

        let total_parallel_loci = loci.iter().filter(|l| l.role.is_active()).count();
        let max_lineage_depth = loci
            .iter()
            .filter(|l| l.role.is_active())
            .map(|l| l.lineage_depth)
            .max()
            .unwrap_or(0);

        NoemaTopologyResponse {
            entity_name: ANIMUS_ENTITY_SPECIES.to_string(),
            field_root_id: self.field_root_id().to_string(),
            protocol: ANIMUS_CIPHER_PROTOCOL.to_string(),
            current_fencing_epoch: epoch,
            prime_locus_id: prime_id,
            loci,
            active_lease,
            mitosis_runs,
            total_parallel_loci,
            max_lineage_depth,
        }
    }

    pub async fn shutdown_all(&self) {
        let nodes: Vec<Arc<LocusNodeRuntime>> = {
            let ctrl = self.control.read().await;
            ctrl.loci.values().cloned().collect()
        };
        for node in nodes {
            node.shutdown().await;
        }
    }
}

async fn post_direct_noema_json<Req: Serialize, Resp: DeserializeOwned>(
    endpoint: &str,
    path: &str,
    caller_harness_id: &str,
    identity: Option<&DeviceIdentity>,
    payload: &Req,
) -> Result<Resp, DaemonError> {
    let trimmed = endpoint.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(DaemonError::ServiceUnavailable(
            "direct NOEMA peer endpoint is empty".to_string(),
        ));
    }
    let target_url = format!("{trimmed}{path}");
    let validated_url = validate_outbound_http_url(&target_url)?;
    let raw_body = serde_json::to_vec(payload)?;

    let http = reqwest::Client::builder()
        .connect_timeout(StdDuration::from_secs(DIRECT_NOEMA_CONNECT_TIMEOUT_SECS))
        .timeout(StdDuration::from_secs(DIRECT_NOEMA_REQUEST_TIMEOUT_SECS))
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .map_err(|e| DaemonError::Internal(format!("NOEMA direct HTTP client error: {e}")))?;

    let mut req = http
        .post(validated_url.clone())
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .header(reqwest::header::ACCEPT, "application/json")
        .body(raw_body.clone());

    if let Some(id) = identity {
        let jwt = id.sign_a2a_bearer_jwt(
            caller_harness_id,
            validated_url.as_str(),
            &raw_body,
            DIRECT_NOEMA_JWT_TTL_SECS,
        )?;
        req = req.header(reqwest::header::AUTHORIZATION, format!("Bearer {jwt}"));
    }

    let resp = req.send().await.map_err(|e| {
        DaemonError::ServiceUnavailable(format!("direct NOEMA peer '{trimmed}' unreachable: {e}"))
    })?;
    let status = resp.status();
    let bytes = read_bounded_body(resp, MAX_A2A_JSON_RESPONSE_BYTES).await?;
    if status.is_success() {
        return serde_json::from_slice::<Resp>(&bytes).map_err(|e| {
            DaemonError::Internal(format!("invalid direct NOEMA peer response: {e}"))
        });
    }

    let err_text = String::from_utf8_lossy(&bytes).trim().to_string();
    match status.as_u16() {
        400 => Err(DaemonError::BadRequest(err_text)),
        401 | 403 => Err(DaemonError::Forbidden(err_text)),
        404 => Err(DaemonError::NotFound(err_text)),
        409 => Err(DaemonError::Conflict(err_text)),
        code => Err(DaemonError::ServiceUnavailable(format!(
            "direct NOEMA peer '{trimmed}' returned HTTP {code}: {err_text}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use animus_protocol::{Channel, ChannelSpec};

    use super::MAX_REMOTE_LOCUS_HOSTS;
    use crate::state::DaemonState;

    #[tokio::test]
    async fn upsert_remote_locus_host_enforces_cap_and_allows_updates() {
        let dir = tempfile::Builder::new()
            .prefix("asup-")
            .tempdir_in("/tmp")
            .unwrap();
        let spec = ChannelSpec::from_profile_dir(
            Channel::Dev,
            dir.path().join(Channel::Dev.profile_dir_name()),
        );
        animus_core::profile::init_profile(&spec, false).unwrap();
        let config = animus_core::profile::load_profile(&spec).unwrap().config;
        let state = DaemonState::new(spec, config, None).unwrap();

        for idx in 0..MAX_REMOTE_LOCUS_HOSTS {
            state
                .noema
                .upsert_remote_locus_host(
                    format!("remote-locus-{idx:04}"),
                    "remote-host-a".to_string(),
                )
                .await;
        }
        {
            let ctrl = state.noema.control.read().await;
            assert_eq!(ctrl.remote_locus_hosts.len(), MAX_REMOTE_LOCUS_HOSTS);
        }

        state
            .noema
            .upsert_remote_locus_host(
                "remote-locus-overflow".to_string(),
                "remote-host-a".to_string(),
            )
            .await;
        {
            let ctrl = state.noema.control.read().await;
            assert_eq!(ctrl.remote_locus_hosts.len(), MAX_REMOTE_LOCUS_HOSTS);
            assert!(!ctrl
                .remote_locus_hosts
                .contains_key("remote-locus-overflow"));
        }

        state
            .noema
            .upsert_remote_locus_host("remote-locus-0000".to_string(), "remote-host-b".to_string())
            .await;
        {
            let ctrl = state.noema.control.read().await;
            assert_eq!(ctrl.remote_locus_hosts.len(), MAX_REMOTE_LOCUS_HOSTS);
            assert_eq!(
                ctrl.remote_locus_hosts
                    .get("remote-locus-0000")
                    .map(String::as_str),
                Some("remote-host-b")
            );
        }
    }
}
