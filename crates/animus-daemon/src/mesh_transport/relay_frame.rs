use std::sync::{Arc, OnceLock};

use animus_protocol::{
    AcpProviderKind, MeshDispatchRequest, MeshDispatchResponse, MeshDispatchStatus, MeshHostSummary,
};
use tokio::sync::{mpsc, Semaphore};
use tokio_tungstenite::tungstenite::Message as WsMessage;

use super::{MAX_CONCURRENT_RELAY_DISPATCHES, MAX_RELAY_HOSTS_PER_FRAME};
use crate::mesh_dispatch::dispatch_local_mesh;
use crate::relay::MAX_RELAY_FRAME_BYTES;
use crate::state::DaemonState;

static RELAY_DISPATCH_SEMAPHORE: OnceLock<Arc<Semaphore>> = OnceLock::new();

pub(super) fn relay_dispatch_semaphore() -> &'static Arc<Semaphore> {
    RELAY_DISPATCH_SEMAPHORE
        .get_or_init(|| Arc::new(Semaphore::new(MAX_CONCURRENT_RELAY_DISPATCHES)))
}

pub(super) fn send_relay_mesh_frame(
    outbound_tx: &mpsc::UnboundedSender<WsMessage>,
    payload: &serde_json::Value,
) {
    if let Ok(text) = serde_json::to_string(payload) {
        if text.len() <= MAX_RELAY_FRAME_BYTES {
            let _ = outbound_tx.send(WsMessage::Text(text.into()));
        }
    }
}

fn relay_dispatch_result_frame(
    dispatch_id: &str,
    stream_id: Option<&str>,
    response: Option<&MeshDispatchResponse>,
    error: Option<&str>,
) -> serde_json::Value {
    serde_json::json!({
        "v": 1,
        "type": "mesh.dispatch.result",
        "dispatchId": dispatch_id,
        "streamId": stream_id,
        "response": response,
        "error": error,
    })
}

pub async fn try_handle_relay_mesh_frame(
    state: &Arc<DaemonState>,
    val: &serde_json::Value,
    outbound_tx: &mpsc::UnboundedSender<WsMessage>,
) -> bool {
    let Some(frame_type) = val.get("type").and_then(serde_json::Value::as_str) else {
        return false;
    };

    match frame_type {
        "mesh.dispatch" | "mesh.control" => {
            let is_control = frame_type == "mesh.control";
            let dispatch_id = val
                .get("dispatchId")
                .or_else(|| val.get("streamId"))
                .and_then(serde_json::Value::as_str)
                .map(ToString::to_string)
                .unwrap_or_else(|| format!("disp-{}", uuid::Uuid::new_v4().simple()));
            let stream_id = val
                .get("streamId")
                .and_then(serde_json::Value::as_str)
                .map(ToString::to_string);

            let Ok(permit) = Arc::clone(relay_dispatch_semaphore()).try_acquire_owned() else {
                let err = format!(
                    "relay mesh dispatch overloaded: concurrent limit ({MAX_CONCURRENT_RELAY_DISPATCHES}) reached"
                );
                let payload = relay_dispatch_result_frame(
                    &dispatch_id,
                    stream_id.as_deref(),
                    None,
                    Some(&err),
                );
                send_relay_mesh_frame(outbound_tx, &payload);
                return true;
            };

            let req_val = val.get("request").cloned().unwrap_or_else(|| val.clone());
            let parsed_req = serde_json::from_value::<MeshDispatchRequest>(req_val);
            let state_cloned = Arc::clone(state);
            let tx = outbound_tx.clone();

            tokio::spawn(async move {
                let _permit = permit;
                let payload = match parsed_req {
                    Ok(mut req) => {
                        if req.target_host_id.trim().is_empty() {
                            req.target_host_id = state_cloned.mesh.local_host_id().to_string();
                        }
                        match dispatch_local_mesh(&state_cloned, req, is_control).await {
                            Ok(mut resp) => {
                                resp.dispatch_id = dispatch_id.clone();
                                relay_dispatch_result_frame(
                                    &dispatch_id,
                                    stream_id.as_deref(),
                                    Some(&resp),
                                    None,
                                )
                            }
                            Err(err) => relay_dispatch_result_frame(
                                &dispatch_id,
                                stream_id.as_deref(),
                                None,
                                Some(&err.to_string()),
                            ),
                        }
                    }
                    Err(err) => relay_dispatch_result_frame(
                        &dispatch_id,
                        stream_id.as_deref(),
                        None,
                        Some(&format!("invalid mesh dispatch payload: {err}")),
                    ),
                };
                send_relay_mesh_frame(&tx, &payload);
            });
            true
        }
        "mesh.dispatch.result" => {
            if let Some(dispatch_id) = val.get("dispatchId").and_then(serde_json::Value::as_str) {
                if let Some(resp_val) = val.get("response").filter(|v| !v.is_null()) {
                    if let Ok(resp) =
                        serde_json::from_value::<MeshDispatchResponse>(resp_val.clone())
                    {
                        let _ = state.mesh.resolve_relay_dispatch(dispatch_id, resp).await;
                    }
                } else if let Some(err_str) = val.get("error").and_then(serde_json::Value::as_str) {
                    let failed = MeshDispatchResponse {
                        dispatch_id: dispatch_id.to_string(),
                        host_id: String::new(),
                        agent_id: String::new(),
                        provider: AcpProviderKind::Antigravity,
                        session_id: String::new(),
                        task_id: None,
                        status: MeshDispatchStatus::Failed,
                        reply: None,
                        genui_cards: Vec::new(),
                        error: Some(err_str.to_string()),
                        latency_ms: 0,
                    };
                    let _ = state.mesh.resolve_relay_dispatch(dispatch_id, failed).await;
                }
            }
            true
        }
        "mesh.hosts" | "mesh.presence" => {
            if let Some(hosts_arr) = val.get("hosts").and_then(serde_json::Value::as_array) {
                for host_val in hosts_arr.iter().take(MAX_RELAY_HOSTS_PER_FRAME) {
                    if let Ok(host) = serde_json::from_value::<MeshHostSummary>(host_val.clone()) {
                        state.mesh.upsert_remote_host(host).await;
                    }
                }
            }
            if let Some(host_val) = val.get("host") {
                if let Ok(host) = serde_json::from_value::<MeshHostSummary>(host_val.clone()) {
                    state.mesh.upsert_remote_host(host).await;
                }
            }
            true
        }
        _ => false,
    }
}
