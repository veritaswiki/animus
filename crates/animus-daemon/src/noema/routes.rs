mod peer_resolve;

#[cfg(test)]
mod routes_test;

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

use self::peer_resolve::resolve_direct_peer_endpoint;
use crate::error::DaemonError;
use crate::goal_loop::execute_autonomous_goal;
use crate::noema::mitosis::execute_mitosis_upgrade;
use crate::noema::relay_bridge::publish_noema_topology_over_relay;
use crate::state::{DaemonState, OpsAuditEntry};

async fn record_audit_and_publish(state: &Arc<DaemonState>, op: &str, detail: String) {
    state
        .record_ops_audit(OpsAuditEntry {
            timestamp: Utc::now(),
            channel: state.spec.channel,
            op: op.to_string(),
            accepted: true,
            detail,
        })
        .await;
    publish_noema_topology_over_relay(state).await;
}

async fn resolve_remote_endpoint(state: &DaemonState, locus_id: &str) -> Option<String> {
    if state.noema.get_locus(locus_id).await.is_some() {
        return None;
    }
    resolve_direct_peer_endpoint(state, locus_id).await
}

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
    record_audit_and_publish(
        &state,
        "noema.spawn",
        format!(
            "spawned={} total_active={} epoch={}",
            resp.spawned.len(),
            resp.total_active_loci,
            resp.fencing_epoch
        ),
    )
    .await;
    Ok(Json(resp))
}

pub async fn post_noema_locus_promote(
    State(state): State<Arc<DaemonState>>,
    Path(locus_id): Path<String>,
    body: Option<Json<LocusPromoteRequest>>,
) -> Result<Json<LocusPromoteResponse>, DaemonError> {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let resp = state.noema.promote_locus(&locus_id, req).await?;
    record_audit_and_publish(
        &state,
        "noema.promote",
        format!(
            "new_prime={} epoch={} lease={}",
            resp.new_prime.locus_id, resp.lease.fencing_epoch, resp.lease.lease_id
        ),
    )
    .await;
    Ok(Json(resp))
}

pub async fn post_noema_locus_retire(
    State(state): State<Arc<DaemonState>>,
    Path(locus_id): Path<String>,
    body: Option<Json<LocusRetireRequest>>,
) -> Result<Json<LocusRetireResponse>, DaemonError> {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let resp = state.noema.retire_locus(&locus_id, req).await?;
    record_audit_and_publish(
        &state,
        "noema.retire",
        format!(
            "retired={} remaining_active={} epoch={}",
            resp.retired.locus_id, resp.remaining_active_loci, resp.fencing_epoch
        ),
    )
    .await;
    Ok(Json(resp))
}

pub async fn post_noema_mitosis(
    State(state): State<Arc<DaemonState>>,
    body: Option<Json<MitosisUpgradeRequest>>,
) -> Result<Json<MitosisUpgradeRun>, DaemonError> {
    execute_mitosis_upgrade(&state, body.map(|Json(v)| v).unwrap_or_default())
        .await
        .map(Json)
}

pub async fn post_noema_handshake(
    State(state): State<Arc<DaemonState>>,
    Json(init): Json<NoemaHandshakeInit>,
) -> Result<Json<NoemaHandshakeAck>, DaemonError> {
    if let Some(endpoint) = resolve_remote_endpoint(&state, &init.responder_locus_id).await {
        return state
            .noema
            .forward_handshake_direct(&endpoint, &state.harness_id, Some(&state.identity), &init)
            .await
            .map(Json);
    }
    state.noema.handle_handshake(init).await.map(Json)
}

pub async fn post_noema_envelopes(
    State(state): State<Arc<DaemonState>>,
    Json(envelope): Json<NoemaSealedEnvelope>,
) -> Result<Json<NoemaEnvelopeAck>, DaemonError> {
    if let Some(endpoint) = resolve_remote_endpoint(&state, &envelope.receiver_locus_id).await {
        return state
            .noema
            .forward_envelope_direct(
                &endpoint,
                &state.harness_id,
                Some(&state.identity),
                &envelope,
            )
            .await
            .map(Json);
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

    if !node.state.read().await.role.is_active() {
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
    dispatch_locus_goal(&state, &locus_id, req).await.map(Json)
}
