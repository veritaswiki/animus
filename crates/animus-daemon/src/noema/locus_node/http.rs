use std::sync::Arc;

use animus_protocol::{
    NoemaEnvelopeAck, NoemaHandshakeAck, NoemaHandshakeInit, NoemaSealedEnvelope,
};
use axum::extract::{DefaultBodyLimit, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};

use super::{LocusHealthSnapshot, LocusNodeRuntime};
use crate::error::DaemonError;
use crate::security_mw::MAX_HTTP_BODY_BYTES;

pub(super) fn build_locus_router(node: Arc<LocusNodeRuntime>) -> Router {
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

pub(super) async fn locus_get_health(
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
