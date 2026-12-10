use std::collections::BTreeMap;
use std::sync::Arc;

use animus_core::noema::merge_checkpoint_into_runtime;
use animus_protocol::a2a::{
    error_codes, A2aStructuredError, Message, Part, PartContent, Role, SendMessageRequest,
    SendMessageResponse, StreamResponse,
};
use animus_protocol::{
    LocusPromoteRequest, LocusRetireRequest, LocusSpawnRequest, MitosisUpgradeRequest,
    NoemaSealedEnvelope,
};
use uuid::Uuid;

use super::publish_noema_topology_over_relay;
use crate::a2a::a2a_error;
use crate::error::DaemonError;
use crate::noema::mitosis::execute_mitosis_upgrade;
use crate::noema::{NOEMA_CIPHER_EXTENSION_URI, NOEMA_FIELD_EXTENSION_URI};
use crate::state::DaemonState;

pub async fn try_handle_a2a_noema_send_message(
    state: &Arc<DaemonState>,
    req: &SendMessageRequest,
) -> Result<
    Option<(
        SendMessageResponse,
        Vec<StreamResponse>,
        Option<tokio::sync::broadcast::Receiver<StreamResponse>>,
    )>,
    A2aStructuredError,
> {
    let data_part = req.message.parts.iter().find_map(|p| match &p.content {
        PartContent::Data(v) => Some(v),
        _ => None,
    });

    let op = req
        .metadata
        .as_ref()
        .and_then(|m| m.get("op"))
        .and_then(serde_json::Value::as_str)
        .or_else(|| {
            data_part
                .and_then(|d| d.get("op"))
                .and_then(serde_json::Value::as_str)
        });

    let Some(op_name) = op.filter(|s| s.starts_with("noema.")) else {
        return Ok(None);
    };

    let result_json = if op_name == "noema.envelope" {
        let env_val = data_part.cloned().ok_or_else(|| {
            a2a_error(
                error_codes::INVALID_PARAMS,
                400,
                "INVALID_ARGUMENT",
                "noema.envelope requires a Data part containing NoemaSealedEnvelope",
                "INVALID_NOEMA_ENVELOPE",
                "animus.wiki",
            )
        })?;
        let env: NoemaSealedEnvelope = serde_json::from_value(env_val).map_err(|e| {
            a2a_error(
                error_codes::INVALID_PARAMS,
                400,
                "INVALID_ARGUMENT",
                &format!("invalid NoemaSealedEnvelope: {e}"),
                "INVALID_NOEMA_ENVELOPE",
                "animus.wiki",
            )
        })?;
        let (ack, maybe_ckpt) = state
            .noema
            .handle_envelope(env)
            .await
            .map_err(daemon_err_to_a2a)?;
        maybe_merge_prime_checkpoint(state, &ack.receiver_locus_id, maybe_ckpt).await;
        serde_json::to_value(ack).map_err(|e| {
            a2a_error(
                error_codes::INTERNAL_ERROR,
                500,
                "INTERNAL",
                &e.to_string(),
                "SERIALIZE_ERROR",
                "animus.wiki",
            )
        })?
    } else {
        let locus_id = req
            .metadata
            .as_ref()
            .and_then(|m| m.get("locusId"))
            .and_then(serde_json::Value::as_str)
            .or_else(|| {
                data_part
                    .and_then(|d| d.get("locusId"))
                    .and_then(serde_json::Value::as_str)
            });
        let payload = data_part.cloned().unwrap_or_else(|| serde_json::json!({}));
        let res = execute_noema_control_op(state, op_name, locus_id, payload)
            .await
            .map_err(daemon_err_to_a2a)?;
        publish_noema_topology_over_relay(state).await;
        res
    };

    let agent_msg = Message {
        message_id: format!("msg-noema-{}", Uuid::new_v4().simple()),
        context_id: req.message.context_id.clone(),
        task_id: req.message.task_id.clone(),
        role: Role::Agent,
        parts: vec![Part::data(result_json, "application/json")],
        metadata: Some(BTreeMap::from([(
            "op".to_string(),
            serde_json::json!(op_name),
        )])),
        extensions: vec![
            NOEMA_FIELD_EXTENSION_URI.to_string(),
            NOEMA_CIPHER_EXTENSION_URI.to_string(),
        ],
        reference_task_ids: Vec::new(),
    };
    let events = vec![StreamResponse::Message(agent_msg.clone())];
    Ok(Some((
        SendMessageResponse::Message(agent_msg),
        events,
        None,
    )))
}

pub(super) async fn execute_noema_control_op(
    state: &Arc<DaemonState>,
    op: &str,
    locus_id: Option<&str>,
    payload: serde_json::Value,
) -> Result<serde_json::Value, DaemonError> {
    match op {
        "noema.spawn" => {
            let req: LocusSpawnRequest = serde_json::from_value(payload).unwrap_or_default();
            let resp = state.noema.spawn_loci(req).await?;
            Ok(serde_json::to_value(resp)?)
        }
        "noema.promote" => {
            let target_id = locus_id
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    DaemonError::BadRequest("noema.promote requires non-empty locusId".to_string())
                })?;
            let req: LocusPromoteRequest = serde_json::from_value(payload).unwrap_or_default();
            let resp = state.noema.promote_locus(target_id, req).await?;
            Ok(serde_json::to_value(resp)?)
        }
        "noema.retire" => {
            let target_id = locus_id
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    DaemonError::BadRequest("noema.retire requires non-empty locusId".to_string())
                })?;
            let req: LocusRetireRequest = serde_json::from_value(payload).unwrap_or_default();
            let resp = state.noema.retire_locus(target_id, req).await?;
            Ok(serde_json::to_value(resp)?)
        }
        "noema.mitosis" => {
            let req: MitosisUpgradeRequest = serde_json::from_value(payload).unwrap_or_default();
            let run = execute_mitosis_upgrade(state, req).await?;
            Ok(serde_json::to_value(run)?)
        }
        other => Err(DaemonError::BadRequest(format!(
            "unsupported NOEMA control operation '{other}'"
        ))),
    }
}

pub(super) async fn maybe_merge_prime_checkpoint(
    state: &DaemonState,
    receiver_locus_id: &str,
    maybe_ckpt: Option<animus_core::noema::NoemaCognitiveCheckpoint>,
) {
    if let Some(ckpt) = maybe_ckpt {
        let prime_id = state.noema.prime_locus_id().await;
        if receiver_locus_id == prime_id {
            let _mem_guard = state.memory_store_lock.lock().await;
            if let Err(err) = merge_checkpoint_into_runtime(&state.live_core_runtime(), &ckpt) {
                tracing::warn!(
                    receiver_locus_id = %receiver_locus_id,
                    checkpoint_id = %ckpt.checkpoint_id,
                    error = %err,
                    "failed to merge prime cognitive checkpoint into runtime"
                );
            }
        }
    }
}

pub(super) fn daemon_err_to_a2a(err: DaemonError) -> A2aStructuredError {
    let (code, http_status, status, reason) = match &err {
        DaemonError::BadRequest(_) | DaemonError::Crypto(_) | DaemonError::Protocol(_) => (
            error_codes::INVALID_PARAMS,
            400,
            "INVALID_ARGUMENT",
            "BAD_REQUEST",
        ),
        DaemonError::Forbidden(_) | DaemonError::SecurityViolation(_) => (
            error_codes::INVALID_PARAMS,
            403,
            "PERMISSION_DENIED",
            "FORBIDDEN",
        ),
        DaemonError::NotFound(_) => (error_codes::TASK_NOT_FOUND, 404, "NOT_FOUND", "NOT_FOUND"),
        DaemonError::Conflict(_) => (
            error_codes::UNSUPPORTED_OPERATION,
            409,
            "FAILED_PRECONDITION",
            "CONFLICT",
        ),
        DaemonError::ServiceUnavailable(_) => (
            error_codes::INTERNAL_ERROR,
            503,
            "UNAVAILABLE",
            "SERVICE_UNAVAILABLE",
        ),
        _ => (
            error_codes::INTERNAL_ERROR,
            500,
            "INTERNAL",
            "INTERNAL_ERROR",
        ),
    };
    a2a_error(
        code,
        http_status,
        status,
        &err.to_string(),
        reason,
        "animus.wiki",
    )
}
