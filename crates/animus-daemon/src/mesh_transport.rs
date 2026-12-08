use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use animus_protocol::a2a::{
    extensions, Message, Part, PartContent, Role, SendMessageRequest, SendMessageResponse,
};
use animus_protocol::daemon_api::MeshSessionControlRequest;
use animus_protocol::{
    GenUiCard, MeshDispatchRequest, MeshDispatchResponse, MeshDispatchStatus, MeshHostSummary,
};
use tokio::sync::{mpsc, Semaphore};
use tokio_tungstenite::tungstenite::Message as WsMessage;

use crate::a2a_client::{
    read_bounded_body, validate_outbound_http_url, A2aClient, MAX_A2A_JSON_RESPONSE_BYTES,
};
use crate::error::DaemonError;
use crate::mesh::RELAY_DISPATCH_TIMEOUT_SECS;
use crate::mesh_dispatch::dispatch_local_mesh;
use crate::relay::MAX_RELAY_FRAME_BYTES;
use crate::state::DaemonState;

pub const MAX_CONCURRENT_RELAY_DISPATCHES: usize = 32;
pub const MAX_RELAY_HOSTS_PER_FRAME: usize = 128;

static RELAY_DISPATCH_SEMAPHORE: OnceLock<Arc<Semaphore>> = OnceLock::new();

fn relay_dispatch_semaphore() -> &'static Arc<Semaphore> {
    RELAY_DISPATCH_SEMAPHORE
        .get_or_init(|| Arc::new(Semaphore::new(MAX_CONCURRENT_RELAY_DISPATCHES)))
}

fn send_relay_mesh_frame(
    outbound_tx: &mpsc::UnboundedSender<WsMessage>,
    payload: &serde_json::Value,
) {
    if let Ok(text) = serde_json::to_string(payload) {
        if text.len() <= MAX_RELAY_FRAME_BYTES {
            let _ = outbound_tx.send(WsMessage::Text(text.into()));
        }
    }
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
                let payload = serde_json::json!({
                    "v": 1,
                    "type": "mesh.dispatch.result",
                    "dispatchId": dispatch_id,
                    "streamId": stream_id,
                    "response": null,
                    "error": format!(
                        "relay mesh dispatch overloaded: concurrent limit ({MAX_CONCURRENT_RELAY_DISPATCHES}) reached"
                    ),
                });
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
                                serde_json::json!({
                                    "v": 1,
                                    "type": "mesh.dispatch.result",
                                    "dispatchId": dispatch_id,
                                    "streamId": stream_id,
                                    "response": resp,
                                    "error": null,
                                })
                            }
                            Err(err) => serde_json::json!({
                                "v": 1,
                                "type": "mesh.dispatch.result",
                                "dispatchId": dispatch_id,
                                "streamId": stream_id,
                                "response": null,
                                "error": err.to_string(),
                            }),
                        }
                    }
                    Err(err) => serde_json::json!({
                        "v": 1,
                        "type": "mesh.dispatch.result",
                        "dispatchId": dispatch_id,
                        "streamId": stream_id,
                        "response": null,
                        "error": format!("invalid mesh dispatch payload: {err}"),
                    }),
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

pub async fn dispatch_direct_a2a_peer(
    state: &Arc<DaemonState>,
    peer: &MeshHostSummary,
    req: &MeshDispatchRequest,
    traceparent: Option<&str>,
    is_session_control: bool,
) -> Result<MeshDispatchResponse, DaemonError> {
    let endpoint = peer
        .endpoint_url
        .as_deref()
        .map(|u| u.trim_end_matches('/'))
        .filter(|u| !u.is_empty())
        .ok_or_else(|| {
            DaemonError::ServiceUnavailable(format!(
                "direct A2A peer '{}' has no endpointUrl",
                peer.host_id
            ))
        })?;
    validate_outbound_http_url(endpoint)?;

    let http = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(RELAY_DISPATCH_TIMEOUT_SECS))
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .map_err(|e| DaemonError::Internal(format!("mesh HTTP client error: {e}")))?;

    let (target_url, body_json) = if is_session_control {
        let sid = req.session_id.as_deref().unwrap_or("default");
        validate_mesh_path_segment("host_id", &peer.host_id)?;
        validate_mesh_path_segment("session_id", sid)?;
        let url = format!(
            "{endpoint}/api/v1/mesh/sessions/{}/{}/{}",
            peer.host_id,
            sid,
            req.action.as_str()
        );
        let ctrl = MeshSessionControlRequest {
            target_provider: Some(req.target_provider),
            target_agent_id: req.target_agent_id.clone(),
            prompt: req.prompt.clone(),
            cwd: req.cwd.clone(),
            metadata: req.metadata.clone(),
        };
        (url, serde_json::to_value(ctrl)?)
    } else {
        (
            format!("{endpoint}/api/v1/mesh/dispatch"),
            serde_json::to_value(req)?,
        )
    };
    let validated_target = validate_outbound_http_url(&target_url)?;

    let mut builder = http.post(validated_target).json(&body_json);
    if let Some(tp) = traceparent {
        builder = builder.header("traceparent", tp);
    }

    let resp = builder.send().await.map_err(|e| {
        DaemonError::ServiceUnavailable(format!(
            "direct A2A peer '{}' unreachable: {e}",
            peer.host_id
        ))
    })?;

    if resp.status().is_success() {
        let bytes = read_bounded_body(resp, MAX_A2A_JSON_RESPONSE_BYTES).await?;
        return serde_json::from_slice::<MeshDispatchResponse>(&bytes)
            .map_err(|e| DaemonError::Internal(format!("invalid peer mesh response: {e}")));
    }

    if resp.status().as_u16() == 404 && !is_session_control {
        return fallback_a2a_send_message(state, peer, endpoint, req).await;
    }

    let status_code = resp.status().as_u16();
    let err_text = read_bounded_body(resp, MAX_A2A_JSON_RESPONSE_BYTES)
        .await
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    match status_code {
        400 => Err(DaemonError::BadRequest(err_text)),
        404 => Err(DaemonError::NotFound(err_text)),
        _ => Err(DaemonError::ServiceUnavailable(format!(
            "peer '{}' returned HTTP {status_code}: {err_text}",
            peer.host_id
        ))),
    }
}

async fn fallback_a2a_send_message(
    state: &Arc<DaemonState>,
    peer: &MeshHostSummary,
    endpoint: &str,
    req: &MeshDispatchRequest,
) -> Result<MeshDispatchResponse, DaemonError> {
    let started = Instant::now();
    let client = A2aClient::new().with_identity(state.harness_id.clone(), state.identity.clone());
    let text = req
        .prompt
        .clone()
        .unwrap_or_else(|| format!("mesh.{}", req.action.as_str()));
    let send_req = SendMessageRequest {
        tenant: Some(peer.host_id.clone()),
        message: Message {
            message_id: format!("msg-{}", uuid::Uuid::new_v4().simple()),
            context_id: req.session_id.clone(),
            task_id: None,
            role: Role::User,
            parts: vec![Part::text(text)],
            metadata: None,
            extensions: vec![extensions::GENUI_V1.to_string()],
            reference_task_ids: Vec::new(),
        },
        configuration: None,
        metadata: None,
    };

    let outcome = client.send_message_http(endpoint, &send_req).await?;
    let (task_id, reply, cards) = match outcome {
        SendMessageResponse::Task(task) => {
            let reply_text = task
                .status
                .message
                .as_ref()
                .and_then(|m| {
                    m.parts.iter().find_map(|p| match &p.content {
                        PartContent::Text(t) => Some(t.clone()),
                        _ => None,
                    })
                })
                .unwrap_or_else(|| format!("A2A task {} completed", task.id));
            let mut extracted_cards = Vec::new();
            for art in &task.artifacts {
                for part in &art.parts {
                    if let PartContent::Data(val) = &part.content {
                        if let Ok(card) = serde_json::from_value::<GenUiCard>(val.clone()) {
                            extracted_cards.push(card);
                        }
                    }
                }
            }
            (Some(task.id), reply_text, extracted_cards)
        }
        SendMessageResponse::Message(msg) => {
            let reply_text = msg
                .parts
                .iter()
                .find_map(|p| match &p.content {
                    PartContent::Text(t) => Some(t.clone()),
                    _ => None,
                })
                .unwrap_or_default();
            (msg.task_id, reply_text, Vec::new())
        }
    };

    Ok(MeshDispatchResponse {
        dispatch_id: format!("disp-{}", uuid::Uuid::new_v4().simple()),
        host_id: peer.host_id.clone(),
        agent_id: req
            .target_agent_id
            .clone()
            .unwrap_or_else(|| format!("{}:{}", peer.host_id, req.target_provider)),
        provider: req.target_provider,
        session_id: req
            .session_id
            .clone()
            .unwrap_or_else(|| format!("sess-{}", uuid::Uuid::new_v4().simple())),
        task_id,
        status: MeshDispatchStatus::Completed,
        reply: Some(reply),
        genui_cards: cards,
        error: None,
        latency_ms: started.elapsed().as_millis() as u64,
    })
}

fn validate_mesh_path_segment(label: &str, value: &str) -> Result<(), DaemonError> {
    if value.is_empty()
        || value.len() > 128
        || value == "."
        || value == ".."
        || value.contains("..")
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err(DaemonError::BadRequest(format!(
            "invalid mesh path segment '{label}'"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use animus_core::profile::init_profile;
    use animus_protocol::{Channel, MeshTransportKind, ProfileConfig, ANIMUS_VERSION};
    use tempfile::tempdir;

    fn build_test_state() -> (tempfile::TempDir, Arc<DaemonState>) {
        let dir = tempdir().expect("create temp profile dir");
        let spec = Channel::Dev.spec(dir.path());
        init_profile(&spec, true).expect("init test profile");
        let state =
            DaemonState::new(spec, ProfileConfig::default(), None).expect("build daemon state");
        (dir, state)
    }

    #[test]
    fn validate_mesh_path_segment_allows_valid_and_rejects_traversal() {
        let max_len = "a".repeat(128);
        for valid in [
            "host-1",
            "node_01.prod",
            "sess-abc_123.v2",
            max_len.as_str(),
        ] {
            assert!(
                validate_mesh_path_segment("host_id", valid).is_ok(),
                "expected valid segment: {valid}"
            );
        }

        let too_long = "a".repeat(129);
        for invalid in [
            "",
            ".",
            "..",
            "../etc",
            "a..b",
            "host/evil",
            "host?x=1",
            "host#frag",
            "host name",
            too_long.as_str(),
        ] {
            let err = validate_mesh_path_segment("session_id", invalid)
                .expect_err("expected invalid segment to fail");
            assert!(
                matches!(err, DaemonError::BadRequest(_)),
                "expected BadRequest for '{invalid}', got {err:?}"
            );
        }
    }

    #[tokio::test]
    async fn relay_dispatch_rejects_synchronously_when_semaphore_saturated() {
        let (_dir, state) = build_test_state();
        let (tx, mut rx) = mpsc::unbounded_channel();
        let permits = Arc::clone(relay_dispatch_semaphore())
            .try_acquire_many_owned(MAX_CONCURRENT_RELAY_DISPATCHES as u32)
            .expect("acquire all relay dispatch permits");

        for frame_type in ["mesh.dispatch", "mesh.control"] {
            let frame = serde_json::json!({
                "v": 1,
                "type": frame_type,
                "dispatchId": "disp-overload-1",
                "streamId": "stream-overload-1",
                "request": {},
            });
            assert!(try_handle_relay_mesh_frame(&state, &frame, &tx).await);

            let msg = rx
                .try_recv()
                .expect("expected synchronous overload response frame");
            let WsMessage::Text(text) = msg else {
                panic!("expected text websocket frame");
            };
            assert!(text.len() <= MAX_RELAY_FRAME_BYTES);
            let parsed: serde_json::Value =
                serde_json::from_str(text.as_str()).expect("valid json error frame");
            assert_eq!(parsed["type"], "mesh.dispatch.result");
            assert_eq!(parsed["dispatchId"], "disp-overload-1");
            assert_eq!(parsed["streamId"], "stream-overload-1");
            assert!(parsed["response"].is_null());
            let err_msg = parsed["error"].as_str().expect("error string present");
            assert!(err_msg.contains("overloaded"));
            assert!(err_msg.contains(&MAX_CONCURRENT_RELAY_DISPATCHES.to_string()));
        }

        let oversized_id = "x".repeat(MAX_RELAY_FRAME_BYTES + 16);
        let oversized_frame = serde_json::json!({
            "v": 1,
            "type": "mesh.dispatch",
            "dispatchId": oversized_id,
            "streamId": "stream-oversized",
        });
        assert!(try_handle_relay_mesh_frame(&state, &oversized_frame, &tx).await);
        assert!(rx.try_recv().is_err());

        drop(permits);
        assert_eq!(
            relay_dispatch_semaphore().available_permits(),
            MAX_CONCURRENT_RELAY_DISPATCHES
        );
    }

    #[tokio::test]
    async fn relay_hosts_frame_truncates_at_max_relay_hosts_per_frame() {
        let (_dir, state) = build_test_state();
        let (tx, _rx) = mpsc::unbounded_channel();

        let total_hosts = MAX_RELAY_HOSTS_PER_FRAME + 20;
        let hosts: Vec<MeshHostSummary> = (0..total_hosts)
            .map(|idx| MeshHostSummary {
                host_id: format!("remote-host-{idx:03}"),
                hostname: format!("node-{idx:03}"),
                os: "linux".to_string(),
                arch: "x86_64".to_string(),
                channel: Channel::Dev,
                version: ANIMUS_VERSION.to_string(),
                online: true,
                transport: MeshTransportKind::Local,
                endpoint_url: None,
                last_seen_at: "2026-01-01T00:00:00Z".to_string(),
                agents: Vec::new(),
                active_session_count: 0,
            })
            .collect();

        let frame = serde_json::json!({
            "v": 1,
            "type": "mesh.hosts",
            "hosts": hosts,
        });
        assert!(try_handle_relay_mesh_frame(&state, &frame, &tx).await);

        assert!(state
            .mesh
            .get_remote_host("remote-host-000")
            .await
            .is_some());
        let last_included = format!("remote-host-{:03}", MAX_RELAY_HOSTS_PER_FRAME - 1);
        let first_dropped = format!("remote-host-{MAX_RELAY_HOSTS_PER_FRAME:03}");
        let last_dropped = format!("remote-host-{:03}", total_hosts - 1);
        assert!(state.mesh.get_remote_host(&last_included).await.is_some());
        assert!(state.mesh.get_remote_host(&first_dropped).await.is_none());
        assert!(state.mesh.get_remote_host(&last_dropped).await.is_none());

        let snapshot = state.mesh.list_hosts(&state).await;
        assert_eq!(snapshot.hosts.len(), 1 + MAX_RELAY_HOSTS_PER_FRAME);
    }
}
