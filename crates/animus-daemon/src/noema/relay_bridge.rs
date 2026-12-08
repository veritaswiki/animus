use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use animus_core::noema::merge_checkpoint_into_runtime;
use animus_protocol::a2a::{
    error_codes, A2aStructuredError, Message, Part, PartContent, Role, SendMessageRequest,
    SendMessageResponse, StreamResponse,
};
use animus_protocol::{
    LocusPromoteRequest, LocusRetireRequest, LocusSpawnRequest, MitosisUpgradeRequest,
    NoemaSealedEnvelope,
};
use tokio::sync::{mpsc, Semaphore};
use tokio_tungstenite::tungstenite::Message as WsMessage;
use uuid::Uuid;

use crate::a2a::a2a_error;
use crate::error::DaemonError;
use crate::noema::mitosis::execute_mitosis_upgrade;
use crate::noema::{NOEMA_CIPHER_EXTENSION_URI, NOEMA_FIELD_EXTENSION_URI};
use crate::relay::MAX_RELAY_FRAME_BYTES;
use crate::state::DaemonState;

pub const MAX_CONCURRENT_NOEMA_RELAY_OPS: usize = 32;
pub const MAX_NOEMA_TOPOLOGY_LOCI_PER_FRAME: usize = 256;

static NOEMA_RELAY_OP_SEMAPHORE: OnceLock<Arc<Semaphore>> = OnceLock::new();

fn noema_relay_op_semaphore() -> Arc<Semaphore> {
    Arc::clone(
        NOEMA_RELAY_OP_SEMAPHORE
            .get_or_init(|| Arc::new(Semaphore::new(MAX_CONCURRENT_NOEMA_RELAY_OPS))),
    )
}

pub async fn build_noema_update_frame(state: &DaemonState) -> serde_json::Value {
    let topology = state.noema.topology_snapshot().await;
    serde_json::json!({
        "v": 1,
        "type": "noema.update",
        "harnessId": state.harness_id,
        "noema": topology,
    })
}

pub async fn publish_noema_topology_over_relay(state: &DaemonState) {
    let Some(tx) = state.noema.relay_sender().await else {
        return;
    };
    let frame = build_noema_update_frame(state).await;
    send_json_frame(&tx, &frame);
}

pub async fn try_handle_relay_noema_frame(
    state: &Arc<DaemonState>,
    val: &serde_json::Value,
    outbound_tx: &mpsc::UnboundedSender<WsMessage>,
) -> bool {
    let Some(frame_type) = val.get("type").and_then(serde_json::Value::as_str) else {
        return false;
    };

    match frame_type {
        "noema.envelope" => {
            let request_id = extract_request_id(val);
            let Ok(permit) = noema_relay_op_semaphore().try_acquire_owned() else {
                let reply = serde_json::json!({
                    "v": 1,
                    "type": "noema.envelope.ack",
                    "requestId": request_id,
                    "ack": null,
                    "error": format!(
                        "noema relay overloaded: max {MAX_CONCURRENT_NOEMA_RELAY_OPS} concurrent operations reached"
                    ),
                });
                send_json_frame(outbound_tx, &reply);
                return true;
            };
            let env_val = val.get("envelope").cloned().unwrap_or_else(|| val.clone());
            let state_cloned = Arc::clone(state);
            let tx = outbound_tx.clone();
            tokio::spawn(async move {
                let _permit = permit;
                let reply = match serde_json::from_value::<NoemaSealedEnvelope>(env_val) {
                    Ok(env) => match state_cloned.noema.handle_envelope(env).await {
                        Ok((ack, maybe_ckpt)) => {
                            maybe_merge_prime_checkpoint(
                                &state_cloned,
                                &ack.receiver_locus_id,
                                maybe_ckpt,
                            )
                            .await;
                            serde_json::json!({
                                "v": 1,
                                "type": "noema.envelope.ack",
                                "requestId": request_id,
                                "ack": ack,
                                "error": null,
                            })
                        }
                        Err(err) => serde_json::json!({
                            "v": 1,
                            "type": "noema.envelope.ack",
                            "requestId": request_id,
                            "ack": null,
                            "error": err.to_string(),
                        }),
                    },
                    Err(err) => serde_json::json!({
                        "v": 1,
                        "type": "noema.envelope.ack",
                        "requestId": request_id,
                        "ack": null,
                        "error": format!("invalid noema.envelope payload: {err}"),
                    }),
                };
                send_json_frame(&tx, &reply);
            });
            true
        }
        "noema.spawn" | "noema.promote" | "noema.retire" | "noema.mitosis" => {
            let op = frame_type.to_string();
            let request_id = extract_request_id(val);
            let Ok(permit) = noema_relay_op_semaphore().try_acquire_owned() else {
                let reply = serde_json::json!({
                    "v": 1,
                    "type": "noema.control.result",
                    "op": op,
                    "requestId": request_id,
                    "result": null,
                    "error": format!(
                        "noema relay overloaded: max {MAX_CONCURRENT_NOEMA_RELAY_OPS} concurrent operations reached"
                    ),
                });
                send_json_frame(outbound_tx, &reply);
                return true;
            };
            let locus_id = extract_locus_id(val);
            let payload_val = val
                .get("request")
                .or_else(|| val.get("payload"))
                .cloned()
                .unwrap_or_else(|| val.clone());
            let state_cloned = Arc::clone(state);
            let tx = outbound_tx.clone();

            tokio::spawn(async move {
                let _permit = permit;
                let outcome =
                    execute_noema_control_op(&state_cloned, &op, locus_id.as_deref(), payload_val)
                        .await;
                let reply = match outcome {
                    Ok(result) => {
                        publish_noema_topology_over_relay(&state_cloned).await;
                        serde_json::json!({
                            "v": 1,
                            "type": "noema.control.result",
                            "op": op,
                            "requestId": request_id,
                            "result": result,
                            "error": null,
                        })
                    }
                    Err(err) => serde_json::json!({
                        "v": 1,
                        "type": "noema.control.result",
                        "op": op,
                        "requestId": request_id,
                        "result": null,
                        "error": err.to_string(),
                    }),
                };
                send_json_frame(&tx, &reply);
            });
            true
        }
        "noema.topology" => {
            ingest_remote_topology(state, val).await;
            true
        }
        _ => false,
    }
}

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

async fn execute_noema_control_op(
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

async fn maybe_merge_prime_checkpoint(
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

async fn ingest_remote_topology(state: &DaemonState, val: &serde_json::Value) {
    let default_host = val
        .get("harnessId")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let loci_arr = val
        .get("noema")
        .and_then(|n| n.get("loci"))
        .or_else(|| val.get("loci"))
        .and_then(serde_json::Value::as_array);
    let Some(loci) = loci_arr else {
        return;
    };
    for item in loci.iter().take(MAX_NOEMA_TOPOLOGY_LOCI_PER_FRAME) {
        let Some(locus_id) = item.get("locusId").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let host_id = item
            .get("hostId")
            .and_then(serde_json::Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(default_host);
        if !host_id.is_empty() {
            state
                .noema
                .upsert_remote_locus_host(locus_id.to_string(), host_id.to_string())
                .await;
        }
    }
}

fn extract_request_id(val: &serde_json::Value) -> String {
    val.get("requestId")
        .or_else(|| val.get("streamId"))
        .or_else(|| val.get("dispatchId"))
        .and_then(serde_json::Value::as_str)
        .map(ToString::to_string)
        .unwrap_or_else(|| {
            let req_uuid = Uuid::new_v4().simple().to_string();
            format!(
                "noema-req-{}",
                req_uuid.get(..12).unwrap_or(req_uuid.as_str())
            )
        })
}

fn extract_locus_id(val: &serde_json::Value) -> Option<String> {
    val.get("locusId")
        .or_else(|| val.get("request").and_then(|r| r.get("locusId")))
        .or_else(|| val.get("payload").and_then(|p| p.get("locusId")))
        .and_then(serde_json::Value::as_str)
        .map(ToString::to_string)
}

fn send_json_frame(tx: &mpsc::UnboundedSender<WsMessage>, payload: &serde_json::Value) {
    if let Ok(text) = serde_json::to_string(payload) {
        if text.len() <= MAX_RELAY_FRAME_BYTES {
            let _ = tx.send(WsMessage::Text(text.into()));
        }
    }
}

fn daemon_err_to_a2a(err: DaemonError) -> A2aStructuredError {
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

#[cfg(test)]
mod tests {
    use std::sync::{Arc, OnceLock};
    use std::time::Duration;

    use animus_core::profile::init_profile;
    use animus_protocol::{Channel, ProfileConfig};
    use tempfile::TempDir;
    use tokio::sync::mpsc::error::TryRecvError;
    use tokio::sync::{mpsc, Mutex as AsyncMutex};
    use tokio_tungstenite::tungstenite::Message as WsMessage;

    use super::{
        noema_relay_op_semaphore, try_handle_relay_noema_frame, MAX_CONCURRENT_NOEMA_RELAY_OPS,
        MAX_NOEMA_TOPOLOGY_LOCI_PER_FRAME, MAX_RELAY_FRAME_BYTES,
    };
    use crate::state::DaemonState;

    static TEST_SEMAPHORE_LOCK: OnceLock<AsyncMutex<()>> = OnceLock::new();

    fn build_test_state() -> (TempDir, Arc<DaemonState>) {
        let dir = tempfile::tempdir().expect("tempdir");
        let spec = Channel::Dev.spec(dir.path());
        init_profile(&spec, true).expect("init_profile");
        let state = DaemonState::new(spec, ProfileConfig::default(), None).expect("state");
        (dir, state)
    }

    fn parse_text_frame(msg: WsMessage) -> (usize, serde_json::Value) {
        match msg {
            WsMessage::Text(text) => {
                let len = text.len();
                let parsed = serde_json::from_str(&text).expect("valid json frame");
                (len, parsed)
            }
            other => panic!("expected text ws frame, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn relay_noema_semaphore_overload_oversized_and_recovery() {
        let _guard = TEST_SEMAPHORE_LOCK
            .get_or_init(|| AsyncMutex::new(()))
            .lock()
            .await;
        let (_dir, state) = build_test_state();
        let (tx, mut rx) = mpsc::unbounded_channel();

        let sem = noema_relay_op_semaphore();
        let mut permits = Vec::with_capacity(MAX_CONCURRENT_NOEMA_RELAY_OPS);
        for _ in 0..MAX_CONCURRENT_NOEMA_RELAY_OPS {
            let permit = sem
                .clone()
                .try_acquire_owned()
                .expect("acquire permit to saturate semaphore");
            permits.push(permit);
        }
        assert_eq!(sem.available_permits(), 0);

        let envelope_frame = serde_json::json!({
            "type": "noema.envelope",
            "requestId": "req-env-overload",
            "envelope": {},
        });
        assert!(try_handle_relay_noema_frame(&state, &envelope_frame, &tx).await);
        let (env_len, env_reply) =
            parse_text_frame(rx.try_recv().expect("sync envelope overload reply"));
        assert!(env_len <= MAX_RELAY_FRAME_BYTES);
        assert_eq!(env_reply["type"], "noema.envelope.ack");
        assert_eq!(env_reply["requestId"], "req-env-overload");
        assert!(env_reply["ack"].is_null());
        let env_err = env_reply["error"]
            .as_str()
            .expect("envelope overload error string");
        assert!(env_err.contains("overloaded"));

        let spawn_frame = serde_json::json!({
            "type": "noema.spawn",
            "requestId": "req-spawn-overload",
            "request": {},
        });
        assert!(try_handle_relay_noema_frame(&state, &spawn_frame, &tx).await);
        let (spawn_len, spawn_reply) =
            parse_text_frame(rx.try_recv().expect("sync spawn overload reply"));
        assert!(spawn_len <= MAX_RELAY_FRAME_BYTES);
        assert_eq!(spawn_reply["type"], "noema.control.result");
        assert_eq!(spawn_reply["op"], "noema.spawn");
        assert_eq!(spawn_reply["requestId"], "req-spawn-overload");
        assert!(spawn_reply["result"].is_null());
        let spawn_err = spawn_reply["error"]
            .as_str()
            .expect("spawn overload error string");
        assert!(spawn_err.contains("overloaded"));

        let oversized_request_id = "r".repeat(MAX_RELAY_FRAME_BYTES + 1024);
        let oversized_envelope = serde_json::json!({
            "type": "noema.envelope",
            "requestId": oversized_request_id,
            "envelope": {},
        });
        assert!(try_handle_relay_noema_frame(&state, &oversized_envelope, &tx).await);
        assert!(matches!(rx.try_recv(), Err(TryRecvError::Empty)));

        let oversized_spawn = serde_json::json!({
            "type": "noema.spawn",
            "requestId": "s".repeat(MAX_RELAY_FRAME_BYTES + 1024),
            "request": {},
        });
        assert!(try_handle_relay_noema_frame(&state, &oversized_spawn, &tx).await);
        assert!(matches!(rx.try_recv(), Err(TryRecvError::Empty)));

        drop(permits);
        assert_eq!(sem.available_permits(), MAX_CONCURRENT_NOEMA_RELAY_OPS);

        let recovered_envelope = serde_json::json!({
            "type": "noema.envelope",
            "requestId": "req-env-recovered",
            "envelope": {},
        });
        assert!(try_handle_relay_noema_frame(&state, &recovered_envelope, &tx).await);
        let (_, rec_env_reply) = parse_text_frame(
            tokio::time::timeout(Duration::from_secs(5), rx.recv())
                .await
                .expect("recovered envelope reply within timeout")
                .expect("channel open"),
        );
        assert_eq!(rec_env_reply["type"], "noema.envelope.ack");
        assert_eq!(rec_env_reply["requestId"], "req-env-recovered");
        let rec_env_err = rec_env_reply["error"]
            .as_str()
            .expect("invalid payload error after recovery");
        assert!(rec_env_err.contains("invalid noema.envelope payload"));

        let recovered_spawn = serde_json::json!({
            "type": "noema.spawn",
            "requestId": "req-spawn-recovered",
            "request": {},
        });
        assert!(try_handle_relay_noema_frame(&state, &recovered_spawn, &tx).await);
        let (_, rec_spawn_reply) = parse_text_frame(
            tokio::time::timeout(Duration::from_secs(5), rx.recv())
                .await
                .expect("recovered spawn reply within timeout")
                .expect("channel open"),
        );
        assert_eq!(rec_spawn_reply["type"], "noema.control.result");
        assert_eq!(rec_spawn_reply["op"], "noema.spawn");
        assert_eq!(rec_spawn_reply["requestId"], "req-spawn-recovered");
        assert!(rec_spawn_reply["error"]
            .as_str()
            .is_none_or(|err| !err.contains("overloaded")));
    }

    #[tokio::test]
    async fn ingest_remote_topology_truncates_loci_at_per_frame_limit() {
        let (_dir, state) = build_test_state();
        let (tx, _rx) = mpsc::unbounded_channel();

        let total = MAX_NOEMA_TOPOLOGY_LOCI_PER_FRAME + 40;
        let loci: Vec<serde_json::Value> = (0..total)
            .map(|idx| {
                serde_json::json!({
                    "locusId": format!("remote-locus-{idx}"),
                    "hostId": "remote-host-alpha",
                })
            })
            .collect();
        let topology_frame = serde_json::json!({
            "type": "noema.topology",
            "harnessId": "remote-host-alpha",
            "noema": {
                "loci": loci,
            },
        });

        assert!(try_handle_relay_noema_frame(&state, &topology_frame, &tx).await);

        let control = state.noema.control.read().await;
        assert_eq!(
            control.remote_locus_hosts.len(),
            MAX_NOEMA_TOPOLOGY_LOCI_PER_FRAME
        );
        assert_eq!(
            control
                .remote_locus_hosts
                .get("remote-locus-0")
                .map(String::as_str),
            Some("remote-host-alpha")
        );
        let last_included = format!("remote-locus-{}", MAX_NOEMA_TOPOLOGY_LOCI_PER_FRAME - 1);
        assert_eq!(
            control
                .remote_locus_hosts
                .get(&last_included)
                .map(String::as_str),
            Some("remote-host-alpha")
        );
        let first_truncated = format!("remote-locus-{MAX_NOEMA_TOPOLOGY_LOCI_PER_FRAME}");
        assert!(!control.remote_locus_hosts.contains_key(&first_truncated));
    }
}
