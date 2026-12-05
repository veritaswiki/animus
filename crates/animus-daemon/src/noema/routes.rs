//! Animus Polycentric Field Control API HTTP route handlers
//! (OpenAPI 3.1 `/api/v1/field/*` & backwards-compatible `/api/v1/noema/*`).
//!
//! All 7 routes run behind [`crate::security_mw::security_and_trace_middleware`]
//! (DNS Rebinding guard, CSRF guard, optional `ANIMUS_LOCAL_AUTH_REQUIRED` Bearer auth,
//! W3C `traceparent` propagation, and RFC 9457 `application/problem+json` errors).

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

/// `GET /api/v1/noema/topology`
pub async fn get_noema_topology(
    State(state): State<Arc<DaemonState>>,
) -> Json<NoemaTopologyResponse> {
    Json(state.noema.topology_snapshot().await)
}

/// `POST /api/v1/noema/loci/spawn`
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

/// `POST /api/v1/noema/loci/{locus_id}/promote`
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

/// `POST /api/v1/noema/loci/{locus_id}/retire`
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

/// `POST /api/v1/noema/mitosis`
pub async fn post_noema_mitosis(
    State(state): State<Arc<DaemonState>>,
    body: Option<Json<MitosisUpgradeRequest>>,
) -> Result<Json<MitosisUpgradeRun>, DaemonError> {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let run = execute_mitosis_upgrade(&state, req).await?;
    Ok(Json(run))
}

/// `POST /api/v1/noema/handshake`
pub async fn post_noema_handshake(
    State(state): State<Arc<DaemonState>>,
    Json(init): Json<NoemaHandshakeInit>,
) -> Result<Json<NoemaHandshakeAck>, DaemonError> {
    let ack = state.noema.handle_handshake(init).await?;
    Ok(Json(ack))
}

/// `POST /api/v1/noema/envelopes`
pub async fn post_noema_envelopes(
    State(state): State<Arc<DaemonState>>,
    Json(envelope): Json<NoemaSealedEnvelope>,
) -> Result<Json<NoemaEnvelopeAck>, DaemonError> {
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

/// Dispatches an autonomous multi-turn ACP [`GoalRunRequest`] onto an active Polycentric Field
/// Locus (e.g. a parallel Fork or Shadow substitute), creating a locus-scoped session and
/// executing the real [`crate::goal_loop::execute_autonomous_goal`] loop.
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

/// `POST /api/v1/field/loci/{locus_id}/execute` (and `/api/v1/noema/loci/{locus_id}/execute`)
pub async fn post_noema_locus_execute(
    State(state): State<Arc<DaemonState>>,
    Path(locus_id): Path<String>,
    Json(req): Json<GoalRunRequest>,
) -> Result<Json<GoalRunResult>, DaemonError> {
    let result = dispatch_locus_goal(&state, &locus_id, req).await?;
    Ok(Json(result))
}
