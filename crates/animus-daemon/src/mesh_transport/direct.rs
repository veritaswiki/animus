use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use animus_protocol::a2a::{
    extensions, Message, Part, PartContent, Role, SendMessageRequest, SendMessageResponse,
};
use animus_protocol::daemon_api::MeshSessionControlRequest;
use animus_protocol::{
    GenUiCard, MeshDispatchRequest, MeshDispatchResponse, MeshDispatchStatus, MeshHostSummary,
};

use crate::a2a_client::{
    read_bounded_body, validate_outbound_http_url, A2aClient, MAX_A2A_JSON_RESPONSE_BYTES,
};
use crate::error::DaemonError;
use crate::mesh::RELAY_DISPATCH_TIMEOUT_SECS;
use crate::state::DaemonState;

static DIRECT_PEER_HTTP_CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();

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
        .map(|u| u.trim().trim_end_matches('/'))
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
        latency_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
    })
}

pub(super) fn validate_mesh_path_segment(label: &str, value: &str) -> Result<(), DaemonError> {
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
