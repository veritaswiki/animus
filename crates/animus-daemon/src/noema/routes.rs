use std::sync::Arc;

use animus_core::noema::merge_checkpoint_into_runtime;
use animus_protocol::{
    GoalRunRequest, GoalRunResult, LocusPromoteRequest, LocusPromoteResponse, LocusRetireRequest,
    LocusRetireResponse, LocusSpawnRequest, LocusSpawnResponse, MitosisUpgradeRequest,
    MitosisUpgradeRun, NoemaEnvelopeAck, NoemaHandshakeAck, NoemaHandshakeInit,
    NoemaSealedEnvelope, NoemaTopologyResponse,
};
use axum::extract::{Path, State};
use axum::Json;
use chrono::Utc;

use crate::error::DaemonError;
use crate::goal_loop::execute_autonomous_goal;
use crate::noema::mitosis::execute_mitosis_upgrade;
use crate::noema::relay_bridge::publish_noema_topology_over_relay;
use crate::state::{DaemonState, OpsAuditEntry};

const MAX_CONFIG_PEER_SCAN_BYTES: usize = 1024 * 1024;

pub async fn get_noema_topology(
    State(state): State<Arc<DaemonState>>,
) -> Json<NoemaTopologyResponse> {
    Json(state.noema.topology_snapshot().await)
}

pub async fn post_noema_loci_spawn(
    State(state): State<Arc<DaemonState>>,
    body: Option<Json<LocusSpawnRequest>>,
) -> Result<Json<LocusSpawnResponse>, DaemonError> {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let resp = state.noema.spawn_loci(req).await?;
    state
        .record_ops_audit(OpsAuditEntry {
            timestamp: Utc::now(),
            channel: state.spec.channel,
            op: "noema.spawn".to_string(),
            accepted: true,
            detail: format!(
                "spawned={} total_active={} epoch={}",
                resp.spawned.len(),
                resp.total_active_loci,
                resp.fencing_epoch
            ),
        })
        .await;
    publish_noema_topology_over_relay(&state).await;
    Ok(Json(resp))
}

pub async fn post_noema_locus_promote(
    State(state): State<Arc<DaemonState>>,
    Path(locus_id): Path<String>,
    body: Option<Json<LocusPromoteRequest>>,
) -> Result<Json<LocusPromoteResponse>, DaemonError> {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let resp = state.noema.promote_locus(&locus_id, req).await?;
    state
        .record_ops_audit(OpsAuditEntry {
            timestamp: Utc::now(),
            channel: state.spec.channel,
            op: "noema.promote".to_string(),
            accepted: true,
            detail: format!(
                "new_prime={} epoch={} lease={}",
                resp.new_prime.locus_id, resp.lease.fencing_epoch, resp.lease.lease_id
            ),
        })
        .await;
    publish_noema_topology_over_relay(&state).await;
    Ok(Json(resp))
}

pub async fn post_noema_locus_retire(
    State(state): State<Arc<DaemonState>>,
    Path(locus_id): Path<String>,
    body: Option<Json<LocusRetireRequest>>,
) -> Result<Json<LocusRetireResponse>, DaemonError> {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let resp = state.noema.retire_locus(&locus_id, req).await?;
    state
        .record_ops_audit(OpsAuditEntry {
            timestamp: Utc::now(),
            channel: state.spec.channel,
            op: "noema.retire".to_string(),
            accepted: true,
            detail: format!(
                "retired={} remaining_active={} epoch={}",
                resp.retired.locus_id, resp.remaining_active_loci, resp.fencing_epoch
            ),
        })
        .await;
    publish_noema_topology_over_relay(&state).await;
    Ok(Json(resp))
}

pub async fn post_noema_mitosis(
    State(state): State<Arc<DaemonState>>,
    body: Option<Json<MitosisUpgradeRequest>>,
) -> Result<Json<MitosisUpgradeRun>, DaemonError> {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let run = execute_mitosis_upgrade(&state, req).await?;
    Ok(Json(run))
}

pub async fn post_noema_handshake(
    State(state): State<Arc<DaemonState>>,
    Json(init): Json<NoemaHandshakeInit>,
) -> Result<Json<NoemaHandshakeAck>, DaemonError> {
    if state
        .noema
        .get_locus(&init.responder_locus_id)
        .await
        .is_none()
    {
        if let Some(endpoint) =
            resolve_direct_peer_endpoint(&state, &init.responder_locus_id).await
        {
            let ack = state
                .noema
                .forward_handshake_direct(
                    &endpoint,
                    &state.harness_id,
                    Some(&state.identity),
                    &init,
                )
                .await?;
            return Ok(Json(ack));
        }
    }
    let ack = state.noema.handle_handshake(init).await?;
    Ok(Json(ack))
}

pub async fn post_noema_envelopes(
    State(state): State<Arc<DaemonState>>,
    Json(envelope): Json<NoemaSealedEnvelope>,
) -> Result<Json<NoemaEnvelopeAck>, DaemonError> {
    if state
        .noema
        .get_locus(&envelope.receiver_locus_id)
        .await
        .is_none()
    {
        if let Some(endpoint) =
            resolve_direct_peer_endpoint(&state, &envelope.receiver_locus_id).await
        {
            let ack = state
                .noema
                .forward_envelope_direct(
                    &endpoint,
                    &state.harness_id,
                    Some(&state.identity),
                    &envelope,
                )
                .await?;
            return Ok(Json(ack));
        }
    }
    let (ack, maybe_ckpt) = state.noema.handle_envelope(envelope).await?;
    if let Some(ckpt) = maybe_ckpt {
        let prime_id = state.noema.prime_locus_id().await;
        if ack.receiver_locus_id == prime_id {
            let _mem_guard = state.memory_store_lock.lock().await;
            merge_checkpoint_into_runtime(&state.live_core_runtime(), &ckpt)?;
        }
    }
    Ok(Json(ack))
}

async fn resolve_direct_peer_endpoint(
    state: &DaemonState,
    target_locus_id: &str,
) -> Option<String> {
    let mut candidates = Vec::with_capacity(2);
    if let Some(remote_host_id) = state.noema.remote_host_for_locus(target_locus_id).await {
        candidates.push(remote_host_id);
    }
    candidates.push(target_locus_id.to_string());

    for candidate in &candidates {
        if let Some(host) = state.mesh.get_remote_host(candidate).await {
            if let Some(endpoint) = host
                .endpoint_url
                .as_deref()
                .map(str::trim)
                .filter(|u| !u.is_empty())
            {
                return Some(endpoint.to_string());
            }
        }
    }

    let raw = tokio::fs::read_to_string(&state.spec.config_file)
        .await
        .ok()?;
    if raw.len() > MAX_CONFIG_PEER_SCAN_BYTES {
        return None;
    }
    find_static_peer_endpoint(&raw, &candidates)
}

fn find_static_peer_endpoint(config_toml: &str, candidate_ids: &[String]) -> Option<String> {
    let mut in_peer = false;
    let mut current_id: Option<String> = None;
    let mut current_endpoint: Option<String> = None;

    for raw_line in config_toml.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            if in_peer {
                if let (Some(id), Some(ep)) = (current_id.take(), current_endpoint.take()) {
                    if candidate_ids.iter().any(|c| c == &id) {
                        return Some(ep);
                    }
                }
            }
            in_peer = line == "[[peers]]";
            current_id = None;
            current_endpoint = None;
            continue;
        }
        if !in_peer {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let key = k.trim();
            let val = parse_toml_string_literal(v.trim());
            match key {
                "id" => current_id = val,
                "endpoint" => current_endpoint = val,
                _ => {}
            }
        }
    }

    if in_peer {
        if let (Some(id), Some(ep)) = (current_id, current_endpoint) {
            if candidate_ids.iter().any(|c| c == &id) {
                return Some(ep);
            }
        }
    }
    None
}

fn parse_toml_string_literal(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.starts_with('"') {
        serde_json::from_str::<String>(trimmed).ok()
    } else if let Some(inner) = trimmed.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        Some(inner.to_string())
    } else {
        None
    }
}

pub async fn dispatch_locus_goal(
    state: &Arc<DaemonState>,
    locus_id: &str,
    req: GoalRunRequest,
) -> Result<GoalRunResult, DaemonError> {
    let node = state
        .noema
        .get_locus(locus_id)
        .await
        .ok_or_else(|| DaemonError::NotFound(format!("locus '{locus_id}' not found")))?;

    let is_active = node.state.read().await.role.is_active();
    if !is_active {
        return Err(DaemonError::Conflict(format!(
            "locus '{locus_id}' is retired and cannot execute goals"
        )));
    }
    state.noema.touch_locus_heartbeat(locus_id).await;

    let short_uuid = uuid::Uuid::new_v4().simple().to_string();
    let short_id = short_uuid.get(..8).unwrap_or(short_uuid.as_str());
    let sess = state
        .create_session_with_provider(
            Some(format!("locus-{locus_id}-{short_id}")),
            None,
            req.cwd.clone(),
            None,
            Some(format!("Dispatched onto locus '{locus_id}'")),
            req.provider,
        )
        .await;

    let result = execute_autonomous_goal(state, &sess.session_id, req).await?;
    state.noema.touch_locus_heartbeat(locus_id).await;
    state
        .record_ops_audit(OpsAuditEntry {
            timestamp: Utc::now(),
            channel: state.spec.channel,
            op: "noema.locus.execute".to_string(),
            accepted: result.status == "completed",
            detail: format!(
                "locus={} session={} goal={} status={} turns={}",
                locus_id, result.session_id, result.goal_id, result.status, result.turns_executed
            ),
        })
        .await;
    Ok(result)
}

pub async fn post_noema_locus_execute(
    State(state): State<Arc<DaemonState>>,
    Path(locus_id): Path<String>,
    Json(req): Json<GoalRunRequest>,
) -> Result<Json<GoalRunResult>, DaemonError> {
    let result = dispatch_locus_goal(&state, &locus_id, req).await?;
    Ok(Json(result))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use animus_core::noema::{HandshakeInitConfig, NoemaSessionInitiator};
    use animus_protocol::{
        Channel, ChannelSpec, LocusRole, LocusSpawnRequest, MeshHostSummary, MeshTransportKind,
        ANIMUS_VERSION,
    };
    use axum::extract::State;
    use axum::http::{header, Request};
    use axum::middleware::{self, Next};
    use axum::response::Response;
    use axum::routing::post;
    use axum::{Json, Router};
    use chrono::Utc;
    use tokio::net::TcpListener;
    use tokio::sync::Mutex;

    use super::{post_noema_envelopes, post_noema_handshake};
    use crate::crypto::verify_ed25519_b64url;
    use crate::state::DaemonState;

    fn copy_noema_root_identity(src_spec: &ChannelSpec, dst_spec: &ChannelSpec) {
        let src_dir = animus_core::profile::noema_dir_for(src_spec);
        let dst_dir = animus_core::profile::noema_dir_for(dst_spec);
        std::fs::create_dir_all(&dst_dir).unwrap();
        let src_file = animus_core::profile::noema_root_identity_file_for(src_spec);
        let dst_file = animus_core::profile::noema_root_identity_file_for(dst_spec);
        std::fs::copy(&src_file, &dst_file).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&dst_dir, std::fs::Permissions::from_mode(0o700));
            let _ = std::fs::set_permissions(&dst_file, std::fs::Permissions::from_mode(0o600));
        }
    }

    #[tokio::test]
    async fn zero_relay_direct_noema_handshake_and_sealed_envelope_delivery() {
        let dir_a = tempfile::Builder::new()
            .prefix("nma-")
            .tempdir_in("/tmp")
            .unwrap();
        let dir_b = tempfile::Builder::new()
            .prefix("nmb-")
            .tempdir_in("/tmp")
            .unwrap();

        let spec_a = ChannelSpec::from_profile_dir(
            Channel::Dev,
            dir_a.path().join(Channel::Dev.profile_dir_name()),
        );
        let spec_b = ChannelSpec::from_profile_dir(
            Channel::Dev,
            dir_b.path().join(Channel::Dev.profile_dir_name()),
        );
        animus_core::profile::init_profile(&spec_a, false).unwrap();
        animus_core::profile::init_profile(&spec_b, false).unwrap();

        let cfg_a = animus_core::profile::load_profile(&spec_a).unwrap().config;
        let state_a = Arc::new(DaemonState::new(spec_a.clone(), cfg_a, None).unwrap());

        copy_noema_root_identity(&spec_a, &spec_b);
        let cfg_b = animus_core::profile::load_profile(&spec_b).unwrap().config;
        let state_b = Arc::new(DaemonState::new(spec_b, cfg_b, None).unwrap());

        assert!(state_a.noema.relay_sender().await.is_none());
        assert!(state_b.noema.relay_sender().await.is_none());

        let spawned_b = state_b
            .noema
            .spawn_loci(LocusSpawnRequest {
                count: 1,
                role: LocusRole::Fork,
                target_host_id: None,
                parent_locus_id: None,
                spawn_os_process: false,
                capabilities: None,
            })
            .await
            .unwrap();
        let peer_b_locus_id = spawned_b.spawned[0].locus_id.clone();

        let shared_prefix = animus_protocol::security::sha256_hex(b"zero-relay-prefix");
        let prime_a_id = state_a.noema.prime_locus_id().await;
        state_a
            .noema
            .sync_cognitive_prefix_hash(Some(&prime_a_id), &shared_prefix)
            .await;
        state_b
            .noema
            .sync_cognitive_prefix_hash(Some(&peer_b_locus_id), &shared_prefix)
            .await;

        let captured_auth: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let captured_mw = Arc::clone(&captured_auth);

        let router_b = Router::new()
            .route("/api/v1/noema/handshake", post(post_noema_handshake))
            .route("/api/v1/noema/envelopes", post(post_noema_envelopes))
            .layer(middleware::from_fn(
                move |req: Request<axum::body::Body>, next: Next| {
                    let store = Arc::clone(&captured_mw);
                    async move {
                        if let Some(auth) = req
                            .headers()
                            .get(header::AUTHORIZATION)
                            .and_then(|v| v.to_str().ok())
                        {
                            store.lock().await.push(auth.to_string());
                        }
                        let resp: Response = next.run(req).await;
                        resp
                    }
                },
            ))
            .with_state(Arc::clone(&state_b));

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let peer_b_addr = listener.local_addr().unwrap();
        let server_task = tokio::spawn(async move {
            let _ = axum::serve(listener, router_b).await;
        });

        state_a
            .mesh
            .upsert_remote_host(MeshHostSummary {
                host_id: "peer-b-direct".to_string(),
                hostname: "peer-b.example.com".to_string(),
                os: "linux".to_string(),
                arch: "x86_64".to_string(),
                channel: Channel::Dev,
                version: ANIMUS_VERSION.to_string(),
                online: true,
                transport: MeshTransportKind::DirectA2a,
                endpoint_url: Some(format!("http://{peer_b_addr}")),
                last_seen_at: Utc::now().to_rfc3339(),
                agents: Vec::new(),
                active_session_count: 0,
            })
            .await;
        state_a
            .noema
            .upsert_remote_locus_host(peer_b_locus_id.clone(), "peer-b-direct".to_string())
            .await;

        let prime_a = state_a.noema.get_locus(&prime_a_id).await.unwrap();
        let session_id = "nsrp-direct-zero-relay-01";
        let now_init = Utc::now().to_rfc3339();
        let (initiator, init_msg) = NoemaSessionInitiator::initiate_handshake(
            &prime_a.keypair,
            HandshakeInitConfig {
                local_lineage_chain: prime_a.lineage_chain.clone(),
                responder_locus_id: &peer_b_locus_id,
                session_id: Some(session_id),
                fencing_epoch: state_a.noema.current_fencing_epoch().await,
                cognitive_prefix_hash: &shared_prefix,
                hybrid_pq_kem_slot: Some("ml-kem-768-reserved-v1"),
                root_ed25519_pk: state_a.noema.root_ed25519_public_key(),
                min_revocation_epoch: 1,
                now_rfc3339: &now_init,
            },
        )
        .unwrap();

        let Json(handshake_ack) = post_noema_handshake(State(Arc::clone(&state_a)), Json(init_msg))
            .await
            .unwrap();
        assert_eq!(handshake_ack.responder_locus_id, peer_b_locus_id);

        let now_complete = Utc::now().to_rfc3339();
        let established = initiator
            .complete_handshake(&handshake_ack, &now_complete)
            .unwrap();
        prime_a.insert_session(established).await;

        let checkpoint = state_a
            .live_core_runtime()
            .export_cognitive_checkpoint(&prime_a_id, 1, Vec::new())
            .unwrap();
        let sealed_envelope = prime_a
            .seal_checkpoint_on_session(session_id, &checkpoint, false)
            .await
            .unwrap();

        let Json(envelope_ack) =
            post_noema_envelopes(State(Arc::clone(&state_a)), Json(sealed_envelope))
                .await
                .unwrap();
        assert!(envelope_ack.accepted);
        assert!(!envelope_ack.relay_blind);
        assert_eq!(envelope_ack.receiver_locus_id, peer_b_locus_id);

        let auth_headers = captured_auth.lock().await.clone();
        assert_eq!(auth_headers.len(), 2);
        let peer_a_vk = state_a.identity.verifying_key();
        for header_val in &auth_headers {
            let token = header_val
                .strip_prefix("Bearer ")
                .expect("expected Bearer Peer JWT");
            let parts: Vec<&str> = token.split('.').collect();
            assert_eq!(parts.len(), 3);
            let signing_input = format!("{}.{}", parts[0], parts[1]);
            assert!(
                verify_ed25519_b64url(&peer_a_vk, signing_input.as_bytes(), parts[2]).unwrap()
            );
        }

        let peer_b_node = state_b.noema.get_locus(&peer_b_locus_id).await.unwrap();
        assert_eq!(peer_b_node.health_snapshot().await.ratchet_step, 1);

        server_task.abort();
        state_b.noema.shutdown_all().await;
        state_a.noema.shutdown_all().await;
    }
}
