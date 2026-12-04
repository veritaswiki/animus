//! Animus Polycentric Field Control API HTTP route handlers
//! (OpenAPI 3.1 `/api/v1/field/*` & backwards-compatible `/api/v1/noema/*`).
//!
//! All 7 routes run behind [`crate::security_mw::security_and_trace_middleware`]
//! (DNS Rebinding guard, CSRF guard, optional `ANIMUS_LOCAL_AUTH_REQUIRED` Bearer auth,
//! W3C `traceparent` propagation, and RFC 9457 `application/problem+json` errors).

use std::sync::Arc;

use animus_core::noema::merge_checkpoint_into_runtime;
use animus_protocol::{
    LocusPromoteRequest, LocusPromoteResponse, LocusRetireRequest, LocusRetireResponse,
    LocusSpawnRequest, LocusSpawnResponse, MitosisUpgradeRequest, MitosisUpgradeRun,
    NoemaEnvelopeAck, NoemaHandshakeAck, NoemaHandshakeInit, NoemaSealedEnvelope,
    NoemaTopologyResponse,
};
use axum::extract::{Path, State};
use axum::Json;
use chrono::Utc;

use crate::error::DaemonError;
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
            let _ = merge_checkpoint_into_runtime(&state.live_core_runtime(), &ckpt);
        }
    }
    Ok(Json(ack))
}
