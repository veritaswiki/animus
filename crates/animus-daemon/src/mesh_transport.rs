use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use animus_protocol::a2a::{
    extensions, Message, Part, PartContent, Role, SendMessageRequest, SendMessageResponse,
};
use animus_protocol::daemon_api::MeshSessionControlRequest;
use animus_protocol::{
    AcpProviderKind, GenUiCard, MeshDispatchRequest, MeshDispatchResponse, MeshDispatchStatus,
    MeshHostSummary,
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
static DIRECT_PEER_HTTP_CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();

fn relay_dispatch_semaphore() -> &'static Arc<Semaphore> {
    RELAY_DISPATCH_SEMAPHORE
        .get_or_init(|| Arc::new(Semaphore::new(MAX_CONCURRENT_RELAY_DISPATCHES)))
}

fn direct_peer_http_client() -> Result<&'static reqwest::Client, DaemonError> {
    DIRECT_PEER_HTTP_CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(5))
                .timeout(Duration::from_secs(RELAY_DISPATCH_TIMEOUT_SECS))
                .redirect(reqwest::redirect::Policy::none())
                .no_proxy()
                .build()
                .map_err(|e| format!("mesh HTTP client error: {e}"))
        })
        .as_ref()
        .map_err(|e| DaemonError::Internal(e.clone()))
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

    let (target_url, raw_body) = if is_session_control {
        let sid = req.session_id.as_deref().unwrap_or("default");
        validate_mesh_path_segment("host_id", &peer.host_id)?;
        validate_mesh_path_segment("session_id", sid)?;
        let ctrl = MeshSessionControlRequest {
            target_provider: Some(req.target_provider),
            target_agent_id: req.target_agent_id.clone(),
            prompt: req.prompt.clone(),
            cwd: req.cwd.clone(),
            metadata: req.metadata.clone(),
        };
        (
            format!(
                "{endpoint}/api/v1/mesh/sessions/{}/{}/{}",
                peer.host_id,
                sid,
                req.action.as_str()
            ),
            serde_json::to_vec(&ctrl)?,
        )
    } else {
        (
            format!("{endpoint}/api/v1/mesh/dispatch"),
            serde_json::to_vec(req)?,
        )
    };
    let validated_target = validate_outbound_http_url(&target_url)?;
    let peer_jwt = state.identity.sign_a2a_bearer_jwt(
        &state.harness_id,
        validated_target.as_str(),
        &raw_body,
        60,
    )?;

    let mut builder = direct_peer_http_client()?
        .post(validated_target)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .header(reqwest::header::AUTHORIZATION, format!("Bearer {peer_jwt}"))
        .body(raw_body);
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

fn first_text_part(parts: &[Part]) -> Option<String> {
    parts.iter().find_map(|p| match &p.content {
        PartContent::Text(t) => Some(t.clone()),
        _ => None,
    })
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

    let (task_id, reply, cards) = match client.send_message_http(endpoint, &send_req).await? {
        SendMessageResponse::Task(task) => {
            let reply_text = task
                .status
                .message
                .as_ref()
                .and_then(|m| first_text_part(&m.parts))
                .unwrap_or_else(|| format!("A2A task {} completed", task.id));
            let cards = task
                .artifacts
                .iter()
                .flat_map(|a| a.parts.iter())
                .filter_map(|p| match &p.content {
                    PartContent::Data(val) => serde_json::from_value::<GenUiCard>(val.clone()).ok(),
                    _ => None,
                })
                .collect();
            (Some(task.id), reply_text, cards)
        }
        SendMessageResponse::Message(msg) => {
            let reply_text = first_text_part(&msg.parts).unwrap_or_default();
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
        || matches!(value, "." | "..")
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

    #[tokio::test]
    async fn zero_relay_loopback_direct_mesh_jwt_a2a_executor_and_peer_approvals() {
        use std::collections::BTreeMap;
        use std::fs;

        use animus_core::profile::write_private_file;
        use animus_protocol::{
            AcpProviderKind, HubApprovalAttestation, HubApprovalAttestationPayload,
            MeshControlAction, TaskState,
        };
        use base64::engine::general_purpose::URL_SAFE_NO_PAD;
        use base64::Engine;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        use crate::crypto::{sha256_b64url, verify_ed25519_b64url, DeviceIdentity};
        use crate::server::start_dual_server;

        let dir_a = tempfile::Builder::new()
            .prefix("zr-a-")
            .tempdir_in("/tmp")
            .expect("dir a");
        let spec_a = Channel::Dev.spec(dir_a.path());
        init_profile(&spec_a, false).expect("init a");
        let state_a = DaemonState::new(spec_a, ProfileConfig::default(), None).expect("state a");
        let srv_a = start_dual_server(Arc::clone(&state_a), "127.0.0.1:0")
            .await
            .expect("srv a");

        let dir_b = tempfile::Builder::new()
            .prefix("zr-b-")
            .tempdir_in("/tmp")
            .expect("dir b");
        let spec_b = Channel::Stable.spec(dir_b.path());
        init_profile(&spec_b, false).expect("init b");

        let bin_dir = tempfile::tempdir().expect("bin dir");
        let exec_script = bin_dir.path().join("exec-provider.sh");
        fs::write(&exec_script, "#!/bin/sh\nprintf 'REAL_EXEC:%s' \"$1\"\n").expect("write script");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&exec_script, fs::Permissions::from_mode(0o755)).expect("chmod");
        }

        let readonly_peer = DeviceIdentity::ephemeral(Channel::Dev).expect("readonly peer");
        let rogue_peer = DeviceIdentity::ephemeral(Channel::Dev).expect("rogue peer");
        let peers_toml = format!(
            "\n[[peers]]\nid = \"{}\"\nkey_id = \"{}\"\npublic_key_b64 = \"{}\"\ncapabilities = [\"dispatch\", \"approve\"]\nenabled = true\n\n[[peers]]\nid = \"peer-readonly\"\nkey_id = \"{}\"\npublic_key_b64 = \"{}\"\ncapabilities = [\"dispatch\"]\nenabled = true\n",
            state_a.harness_id,
            state_a.identity.key_id(),
            state_a.identity.public_key_b64url(),
            readonly_peer.key_id(),
            readonly_peer.public_key_b64url(),
        );
        let existing_cfg = fs::read_to_string(&spec_b.config_file).unwrap_or_default();
        write_private_file(&spec_b.config_file, &format!("{existing_cfg}{peers_toml}"))
            .expect("write peers toml");

        let mut cfg_b = ProfileConfig::default();
        cfg_b.a2a.enabled = false;
        cfg_b.acp.default_provider = AcpProviderKind::Custom;
        cfg_b.acp.custom_providers =
            BTreeMap::from([("custom".to_string(), exec_script.display().to_string())]);
        let state_b = DaemonState::new(spec_b, cfg_b, None).expect("state b");
        let srv_b = start_dual_server(Arc::clone(&state_b), "127.0.0.1:0")
            .await
            .expect("srv b");
        let url_b = format!("http://{}", srv_b.http_addr);

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let spy_addr = listener.local_addr().expect("spy addr");
        let expected_vk = state_a.identity.verifying_key();
        let expected_iss = format!("harness:{}", state_a.harness_id);
        let spy_task = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let mut raw_bytes = Vec::new();
            let mut tmp = [0u8; 4096];
            let header_end = loop {
                let n = socket.read(&mut tmp).await.expect("read");
                assert!(n > 0);
                raw_bytes.extend_from_slice(&tmp[..n]);
                if let Some(pos) = raw_bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                    break pos;
                }
            };
            let head = String::from_utf8_lossy(&raw_bytes[..header_end]).into_owned();
            let content_len = head
                .lines()
                .find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    if k.trim().eq_ignore_ascii_case("content-length") {
                        v.trim().parse::<usize>().ok()
                    } else {
                        None
                    }
                })
                .unwrap_or(0);
            while raw_bytes.len() < header_end + 4 + content_len {
                let n = socket.read(&mut tmp).await.expect("read body");
                if n == 0 {
                    break;
                }
                raw_bytes.extend_from_slice(&tmp[..n]);
            }
            let body =
                String::from_utf8_lossy(&raw_bytes[header_end + 4..header_end + 4 + content_len])
                    .into_owned();
            let auth_line = head
                .lines()
                .find(|l| l.to_ascii_lowercase().starts_with("authorization:"))
                .expect("authorization header present");
            let token = auth_line
                .split_once(':')
                .map(|(_, v)| v.trim())
                .and_then(|v| v.strip_prefix("Bearer "))
                .expect("bearer jwt");
            let parts: Vec<&str> = token.split('.').collect();
            assert_eq!(parts.len(), 3);
            let signing_input = format!("{}.{}", parts[0], parts[1]);
            assert!(
                verify_ed25519_b64url(&expected_vk, signing_input.as_bytes(), parts[2])
                    .expect("verify jwt")
            );
            let claims: serde_json::Value =
                serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[1]).expect("decode claims"))
                    .expect("json claims");
            assert_eq!(claims["iss"], expected_iss);
            assert_eq!(claims["b256"], sha256_b64url(body.as_bytes()));

            let resp_body = serde_json::json!({
                "dispatchId": "disp-spy-1",
                "hostId": "spy-peer",
                "agentId": "spy-peer:custom",
                "provider": "custom",
                "sessionId": "sess-spy-1",
                "status": "completed",
                "reply": "SPY_OK",
                "genuiCards": [],
                "latencyMs": 1
            })
            .to_string();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                resp_body.len(),
                resp_body
            );
            let _ = socket.write_all(resp.as_bytes()).await;
        });

        let spy_peer = MeshHostSummary {
            host_id: "spy-peer".to_string(),
            hostname: "spy".to_string(),
            os: "linux".to_string(),
            arch: "x86_64".to_string(),
            channel: Channel::Dev,
            version: ANIMUS_VERSION.to_string(),
            online: true,
            transport: MeshTransportKind::DirectA2a,
            endpoint_url: Some(format!("http://{spy_addr}")),
            last_seen_at: "2026-01-01T00:00:00Z".to_string(),
            agents: Vec::new(),
            active_session_count: 0,
        };
        let spy_req = MeshDispatchRequest {
            target_host_id: "spy-peer".to_string(),
            target_provider: AcpProviderKind::Custom,
            target_agent_id: None,
            session_id: None,
            action: MeshControlAction::Prompt,
            prompt: Some("jwt-bound-payload".to_string()),
            cwd: None,
            metadata: BTreeMap::new(),
        };
        let spy_resp = dispatch_direct_a2a_peer(&state_a, &spy_peer, &spy_req, None, false)
            .await
            .expect("spy dispatch");
        assert_eq!(spy_resp.reply.as_deref(), Some("SPY_OK"));
        spy_task.await.expect("spy assertions");

        let mut peer_b = state_b.mesh.local_host_summary(&state_b).await;
        peer_b.transport = MeshTransportKind::DirectA2a;
        peer_b.endpoint_url = Some(url_b.clone());
        let direct_req = MeshDispatchRequest {
            target_host_id: state_b.harness_id.clone(),
            target_provider: AcpProviderKind::Custom,
            target_agent_id: None,
            session_id: None,
            action: MeshControlAction::Prompt,
            prompt: Some("hello-zero-relay".to_string()),
            cwd: None,
            metadata: BTreeMap::new(),
        };
        let direct_resp = dispatch_direct_a2a_peer(&state_a, &peer_b, &direct_req, None, false)
            .await
            .expect("direct mesh dispatch");
        assert_eq!(direct_resp.status, MeshDispatchStatus::Completed);
        assert_eq!(
            direct_resp.reply.as_deref(),
            Some("REAL_EXEC:hello-zero-relay")
        );

        let a2a =
            A2aClient::new().with_identity(state_a.harness_id.clone(), state_a.identity.clone());
        let a2a_req = SendMessageRequest {
            tenant: Some(state_b.harness_id.clone()),
            message: Message {
                message_id: "msg-zr-1".to_string(),
                context_id: Some("ctx-zr-1".to_string()),
                task_id: None,
                role: Role::User,
                parts: vec![Part::text("from-a2a-executor")],
                metadata: None,
                extensions: vec![extensions::GENUI_V1.to_string()],
                reference_task_ids: Vec::new(),
            },
            configuration: None,
            metadata: None,
        };
        let SendMessageResponse::Task(exec_task) = a2a
            .send_message_http(&url_b, &a2a_req)
            .await
            .expect("a2a send_message")
        else {
            panic!("expected Task");
        };
        assert_eq!(exec_task.status.state, TaskState::Completed);
        let agent_text = exec_task
            .status
            .message
            .as_ref()
            .and_then(|m| {
                m.parts.iter().find_map(|p| match &p.content {
                    PartContent::Text(t) => Some(t.as_str()),
                    _ => None,
                })
            })
            .unwrap_or("");
        assert_eq!(agent_text, "REAL_EXEC:from-a2a-executor");

        assert!(state_b.relay_status.read().await.hub_pub_key_b64.is_none());
        let guarded_req = SendMessageRequest {
            tenant: None,
            message: Message {
                message_id: "msg-zr-guard-1".to_string(),
                context_id: Some("ctx-zr-guard".to_string()),
                task_id: None,
                role: Role::User,
                parts: vec![Part::data(
                    serde_json::json!({
                        "requireApproval": true,
                        "action": "evolution.apply_diff",
                        "summary": "Zero-relay peer approval",
                        "diff": "+allow_peer = true"
                    }),
                    "application/json",
                )],
                metadata: None,
                extensions: vec![extensions::GUARDED_APPROVAL_V1.to_string()],
                reference_task_ids: Vec::new(),
            },
            configuration: None,
            metadata: None,
        };
        let SendMessageResponse::Task(paused) = a2a
            .send_message_http(&url_b, &guarded_req)
            .await
            .expect("guarded challenge")
        else {
            panic!("expected INPUT_REQUIRED task");
        };
        assert_eq!(paused.status.state, TaskState::InputRequired);
        let chal = match &paused.status.message.as_ref().expect("chal msg").parts[0].content {
            PartContent::Data(v) => v.clone(),
            _ => panic!("expected challenge data"),
        };
        let approval_id = chal["approvalId"].as_str().expect("approvalId").to_string();
        let diff_sha = chal["diffSha256"].as_str().expect("diffSha256").to_string();
        let nonce = chal["nonce"].as_str().expect("nonce").to_string();

        let sign_att = |signer: &DeviceIdentity, key_id: &str, approver_sub: &str| {
            let mut att = HubApprovalAttestation {
                payload: HubApprovalAttestationPayload {
                    approval_id: approval_id.clone(),
                    task_id: paused.id.clone(),
                    diff_sha256: diff_sha.clone(),
                    decision: "approve".to_string(),
                    approver_sub: approver_sub.to_string(),
                    nonce: nonce.clone(),
                    issued_at: chrono::Utc::now()
                        .format("%Y-%m-%dT%H:%M:%S.000Z")
                        .to_string(),
                    expires_at: (chrono::Utc::now() + chrono::Duration::seconds(300))
                        .format("%Y-%m-%dT%H:%M:%S.000Z")
                        .to_string(),
                },
                key_id: key_id.to_string(),
                alg: "EdDSA".to_string(),
                signature: String::new(),
            };
            att.signature = signer.sign_b64url(&att.canonical_signing_bytes());
            att
        };

        let make_resume = |att: Option<HubApprovalAttestation>| SendMessageRequest {
            tenant: None,
            message: Message {
                message_id: format!("msg-res-{}", uuid::Uuid::new_v4().simple()),
                context_id: paused.context_id.clone(),
                task_id: Some(paused.id.clone()),
                role: Role::User,
                parts: vec![Part::data(
                    serde_json::json!({
                        "approvalId": approval_id,
                        "decision": "approve",
                        "diffSha256": diff_sha,
                        "nonce": nonce,
                        "attestation": att
                    }),
                    "application/json",
                )],
                metadata: None,
                extensions: vec![extensions::GUARDED_APPROVAL_V1.to_string()],
                reference_task_ids: Vec::new(),
            },
            configuration: None,
            metadata: None,
        };

        assert!(a2a
            .send_message_http(&url_b, &make_resume(None))
            .await
            .is_err());

        let readonly_att = sign_att(&readonly_peer, readonly_peer.key_id(), "peer-readonly");
        assert!(a2a
            .send_message_http(&url_b, &make_resume(Some(readonly_att)))
            .await
            .is_err());

        let forged_att = sign_att(&rogue_peer, state_a.identity.key_id(), &state_a.harness_id);
        assert!(a2a
            .send_message_http(&url_b, &make_resume(Some(forged_att)))
            .await
            .is_err());

        let valid_att = sign_att(
            &state_a.identity,
            state_a.identity.key_id(),
            &state_a.harness_id,
        );
        let SendMessageResponse::Task(resumed) = a2a
            .send_message_http(&url_b, &make_resume(Some(valid_att)))
            .await
            .expect("authorized peer approval should succeed")
        else {
            panic!("expected completed task");
        };
        assert_eq!(resumed.status.state, TaskState::Completed);

        srv_a.shutdown().await;
        srv_b.shutdown().await;
    }

    #[tokio::test]
    async fn relay_dispatch_result_error_frame_unblocks_pending_waiter() {
        let (_dir, state) = build_test_state();
        let (ws_tx, mut ws_rx) = mpsc::unbounded_channel();
        state.mesh.attach_relay_sender(ws_tx.clone()).await;

        let req = MeshDispatchRequest {
            target_host_id: "remote-err-host".to_string(),
            target_provider: animus_protocol::AcpProviderKind::Custom,
            target_agent_id: None,
            session_id: None,
            action: animus_protocol::MeshControlAction::Prompt,
            prompt: Some("ping".to_string()),
            cwd: None,
            metadata: std::collections::BTreeMap::new(),
        };
        let state_bg = Arc::clone(&state);
        let waiter = tokio::spawn(async move {
            state_bg
                .mesh
                .forward_via_relay(&req, "disp-err-unblock", "mesh.dispatch", None)
                .await
        });

        let _outbound = tokio::time::timeout(Duration::from_secs(2), ws_rx.recv())
            .await
            .expect("outbound frame")
            .expect("some frame");

        let err_frame = serde_json::json!({
            "v": 1,
            "type": "mesh.dispatch.result",
            "dispatchId": "disp-err-unblock",
            "response": null,
            "error": "remote peer overloaded"
        });
        assert!(try_handle_relay_mesh_frame(&state, &err_frame, &ws_tx).await);

        let resp = tokio::time::timeout(Duration::from_secs(2), waiter)
            .await
            .expect("waiter should unblock immediately")
            .expect("join ok")
            .expect("resolved response");
        assert_eq!(resp.status, MeshDispatchStatus::Failed);
        assert_eq!(resp.error.as_deref(), Some("remote peer overloaded"));
    }
}
