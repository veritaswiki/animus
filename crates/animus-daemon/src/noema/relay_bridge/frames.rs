use animus_protocol::NoemaEnvelopeAck;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use uuid::Uuid;

use super::{MAX_CONCURRENT_NOEMA_RELAY_OPS, MAX_NOEMA_TOPOLOGY_LOCI_PER_FRAME};
use crate::relay::MAX_RELAY_FRAME_BYTES;
use crate::state::DaemonState;

pub(super) fn overload_error_message() -> String {
    format!(
        "noema relay overloaded: max {MAX_CONCURRENT_NOEMA_RELAY_OPS} concurrent operations reached"
    )
}

pub(super) fn build_envelope_ack_ok(request_id: &str, ack: NoemaEnvelopeAck) -> serde_json::Value {
    serde_json::json!({
        "v": 1,
        "type": "noema.envelope.ack",
        "requestId": request_id,
        "ack": ack,
        "error": null,
    })
}

pub(super) fn build_envelope_ack_err(request_id: &str, error: String) -> serde_json::Value {
    serde_json::json!({
        "v": 1,
        "type": "noema.envelope.ack",
        "requestId": request_id,
        "ack": null,
        "error": error,
    })
}

pub(super) fn build_control_result_ok(
    op: &str,
    request_id: &str,
    result: serde_json::Value,
) -> serde_json::Value {
    serde_json::json!({
        "v": 1,
        "type": "noema.control.result",
        "op": op,
        "requestId": request_id,
        "result": result,
        "error": null,
    })
}

pub(super) fn build_control_result_err(
    op: &str,
    request_id: &str,
    error: String,
) -> serde_json::Value {
    serde_json::json!({
        "v": 1,
        "type": "noema.control.result",
        "op": op,
        "requestId": request_id,
        "result": null,
        "error": error,
    })
}

pub(super) async fn ingest_remote_topology(state: &DaemonState, val: &serde_json::Value) {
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

pub(super) fn extract_request_id(val: &serde_json::Value) -> String {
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

pub(super) fn extract_locus_id(val: &serde_json::Value) -> Option<String> {
    val.get("locusId")
        .or_else(|| val.get("request").and_then(|r| r.get("locusId")))
        .or_else(|| val.get("payload").and_then(|p| p.get("locusId")))
        .and_then(serde_json::Value::as_str)
        .map(ToString::to_string)
}

pub(super) fn send_json_frame(tx: &mpsc::UnboundedSender<WsMessage>, payload: &serde_json::Value) {
    if let Ok(text) = serde_json::to_string(payload) {
        if text.len() <= MAX_RELAY_FRAME_BYTES {
            let _ = tx.send(WsMessage::Text(text.into()));
        }
    }
}
