use std::sync::{Arc, OnceLock};

use animus_protocol::NoemaSealedEnvelope;
use tokio::sync::{mpsc, Semaphore};
use tokio_tungstenite::tungstenite::Message as WsMessage;

use crate::state::DaemonState;

mod a2a_dispatch;
mod frames;
#[cfg(test)]
mod relay_bridge_test;

pub use a2a_dispatch::try_handle_a2a_noema_send_message;

use a2a_dispatch::{execute_noema_control_op, maybe_merge_prime_checkpoint};
use frames::{
    build_control_result_err, build_control_result_ok, build_envelope_ack_err,
    build_envelope_ack_ok, extract_locus_id, extract_request_id, ingest_remote_topology,
    overload_error_message, send_json_frame,
};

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
                let reply = build_envelope_ack_err(&request_id, overload_error_message());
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
                            build_envelope_ack_ok(&request_id, ack)
                        }
                        Err(err) => build_envelope_ack_err(&request_id, err.to_string()),
                    },
                    Err(err) => build_envelope_ack_err(
                        &request_id,
                        format!("invalid noema.envelope payload: {err}"),
                    ),
                };
                send_json_frame(&tx, &reply);
            });
            true
        }
        "noema.spawn" | "noema.promote" | "noema.retire" | "noema.mitosis" => {
            let op = frame_type.to_string();
            let request_id = extract_request_id(val);
            let Ok(permit) = noema_relay_op_semaphore().try_acquire_owned() else {
                let reply = build_control_result_err(&op, &request_id, overload_error_message());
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
                        build_control_result_ok(&op, &request_id, result)
                    }
                    Err(err) => build_control_result_err(&op, &request_id, err.to_string()),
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
