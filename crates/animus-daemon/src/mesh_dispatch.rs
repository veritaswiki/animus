use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use animus_acp::{validate_provider_args, AcpProviderRegistry};
use animus_core::context::{JournalAuthor, JournalEntryKind};
use animus_protocol::security::truncate_utf8_bytes;
use animus_protocol::{
    AcpProviderKind, CardBlock, CardSchema, GenUiCard, KpiItem, KpiTone, MeshControlAction,
    MeshDispatchRequest, MeshDispatchResponse, MeshDispatchStatus, MeshTransportKind, Severity,
};
use chrono::Utc;

use crate::acp_session::{execute_external_provider_prompt, execute_live_acp_turn};
use crate::error::DaemonError;
use crate::mesh_transport::dispatch_direct_a2a_peer;
use crate::state::{DaemonState, SessionMessage};

pub async fn dispatch_mesh_request(
    state: &Arc<DaemonState>,
    req: MeshDispatchRequest,
    traceparent: Option<&str>,
    is_session_control: bool,
) -> Result<MeshDispatchResponse, DaemonError> {
    if req.target_host_id.trim().is_empty() {
        return Err(DaemonError::BadRequest(
            "targetHostId must be non-empty".to_string(),
        ));
    }
    if state.mesh.is_local_host(&req.target_host_id) {
        return dispatch_local_mesh(state, req, is_session_control).await;
    }
    let remote = state
        .mesh
        .get_remote_host(&req.target_host_id)
        .await
        .ok_or_else(|| {
            if is_session_control {
                DaemonError::NotFound(format!("mesh host '{}' not found", req.target_host_id))
            } else {
                DaemonError::ServiceUnavailable(format!(
                    "mesh host '{}' is unknown or offline",
                    req.target_host_id
                ))
            }
        })?;
    if !remote.online {
        return Err(DaemonError::ServiceUnavailable(format!(
            "mesh host '{}' is currently offline",
            remote.host_id
        )));
    }
    match remote.transport {
        MeshTransportKind::Local => dispatch_local_mesh(state, req, is_session_control).await,
        MeshTransportKind::DirectA2a => {
            dispatch_direct_a2a_peer(state, &remote, &req, traceparent, is_session_control).await
        }
        MeshTransportKind::RelayWs => {
            if !state.mesh.is_relay_attached().await {
                if remote
                    .endpoint_url
                    .as_deref()
                    .map(str::trim)
                    .is_some_and(|u| !u.is_empty())
                {
                    return dispatch_direct_a2a_peer(
                        state,
                        &remote,
                        &req,
                        traceparent,
                        is_session_control,
                    )
                    .await;
                }
                return Err(DaemonError::ServiceUnavailable(format!(
                    "relay fallback disabled and no direct endpointUrl for mesh host '{}'",
                    remote.host_id
                )));
            }
            let dispatch_id = format!("disp-{}", uuid::Uuid::new_v4().simple());
            let frame_type = if is_session_control {
                "mesh.control"
            } else {
                "mesh.dispatch"
            };
            state
                .mesh
                .forward_via_relay(&req, &dispatch_id, frame_type, traceparent)
                .await
        }
    }
}

pub async fn dispatch_local_mesh(
    state: &Arc<DaemonState>,
    req: MeshDispatchRequest,
    require_existing_session: bool,
) -> Result<MeshDispatchResponse, DaemonError> {
    let started = Instant::now();
    let cfg = state.current_config();
    let registry = AcpProviderRegistry::from_config(&cfg.acp)?;
    let route =
        registry.resolve_route(Some(req.target_provider), req.target_agent_id.as_deref())?;
    validate_provider_args(route.spec.kind, &extract_extra_args(&req.metadata))?;

    let host_id = state.mesh.local_host_id().to_string();
    let agent_id = format!("{host_id}:{}", route.spec.id);
    let dispatch_id = format!("disp-{}", uuid::Uuid::new_v4().simple());

    let (session_id, status, reply, task_id) = match req.action {
        MeshControlAction::Prompt => {
            execute_prompt_action(state, &req, route.spec.kind, require_existing_session).await?
        }
        MeshControlAction::Steer => execute_steer_action(state, &req, route.spec.kind).await?,
        MeshControlAction::Interrupt | MeshControlAction::Cancel => {
            let is_cancel = req.action == MeshControlAction::Cancel;
            let sid = require_session_id(&req)?;
            let (role, note) = if is_cancel {
                ("cancel", "Session canceled")
            } else {
                ("interrupt", "Session interrupted")
            };
            let (turn, _) = record_turn_input(
                state,
                &sid,
                None,
                role,
                note,
                JournalEntryKind::Decision,
                note.to_string(),
                false,
            )
            .await?;
            let (goal_c, ext_c, acp_c) = cancel_session_tasks(state, &sid).await;
            let reply_text = if is_cancel {
                state.close_session_acp_binding(&sid).await;
                format!(
                    "Canceled session '{sid}' at turn {turn} on '{host_id}' ({}, acp_cancel={acp_c}, ext_cancel={ext_c}, goal_cancel={goal_c})",
                    route.spec.kind
                )
            } else {
                format!(
                    "Interrupted active turn {turn} on session '{sid}' ({}, acp_cancel={acp_c}, ext_cancel={ext_c}, goal_cancel={goal_c})",
                    route.spec.kind
                )
            };
            (sid, MeshDispatchStatus::Completed, reply_text, None)
        }
        MeshControlAction::Fork => {
            let sid = require_session_id(&req)?;
            let parent = get_session_or_not_found(state, &sid).await?;
            let forked = state
                .create_session_with_provider(
                    None,
                    Some(parent.genui_mode),
                    Some(parent.cwd.clone()),
                    Some(parent.session_id.clone()),
                    Some(format!(
                        "Forked from {} at turn {}",
                        parent.session_id, parent.turn
                    )),
                    Some(route.spec.kind),
                )
                .await;
            let reply_text = format!(
                "Forked session '{}' -> '{}' on '{host_id}' ({})",
                parent.session_id, forked.session_id, route.spec.kind
            );
            (
                forked.session_id,
                MeshDispatchStatus::Completed,
                reply_text,
                None,
            )
        }
        MeshControlAction::Attach => {
            let sid = require_session_id(&req)?;
            let sess = get_session_or_not_found(state, &sid).await?;
            let reply_text = format!(
                "Attached to session '{}' on '{host_id}' (provider={}, turn={}, messages={})",
                sess.session_id,
                sess.provider,
                sess.turn,
                sess.messages.len()
            );
            (sid, MeshDispatchStatus::Running, reply_text, None)
        }
    };

    let latency_ms = started.elapsed().as_millis() as u64;
    let card = build_mesh_genui_card(
        &host_id,
        route.spec.kind,
        req.action,
        &session_id,
        &reply,
        latency_ms,
    );
    Ok(MeshDispatchResponse {
        dispatch_id,
        host_id,
        agent_id,
        provider: route.spec.kind,
        session_id,
        task_id,
        status,
        reply: Some(reply),
        genui_cards: vec![card],
        error: None,
        latency_ms,
    })
}

async fn get_session_or_not_found(
    state: &Arc<DaemonState>,
    sid: &str,
) -> Result<crate::state::SessionState, DaemonError> {
    state
        .sessions
        .read()
        .await
        .get(sid)
        .cloned()
        .ok_or_else(|| DaemonError::NotFound(format!("session '{sid}' not found")))
}

async fn cancel_session_tasks(state: &Arc<DaemonState>, sid: &str) -> (bool, bool, bool) {
    let goal = state.cancel_active_goal(sid).await;
    let ext = state.cancel_active_external_process(sid).await;
    let acp = send_acp_session_cancel(state, sid).await;
    (goal, ext, acp)
}

#[allow(clippy::too_many_arguments)]
async fn record_turn_input(
    state: &Arc<DaemonState>,
    sid: &str,
    provider: Option<AcpProviderKind>,
    role: &str,
    text: &str,
    entry_kind: JournalEntryKind,
    journal_summary: String,
    increment_turn: bool,
) -> Result<(u32, String), DaemonError> {
    let (turn, cwd) = {
        let mut sessions = state.sessions.write().await;
        let sess = sessions
            .get_mut(sid)
            .ok_or_else(|| DaemonError::NotFound(format!("session '{sid}' not found")))?;
        if let Some(p) = provider {
            sess.provider = p;
            sess.ui_emitted = false;
        }
        if increment_turn {
            sess.turn = sess.turn.saturating_add(1);
        }
        sess.updated_at = Utc::now();
        DaemonState::push_session_message(
            sess,
            SessionMessage {
                turn: sess.turn,
                role: role.to_string(),
                text: text.to_string(),
                artifact_ref: None,
                timestamp: sess.updated_at,
            },
        );
        (sess.turn, sess.cwd.clone())
    };
    state.append_journal_entry(
        sid,
        turn,
        JournalAuthor::Human,
        entry_kind,
        journal_summary,
        Vec::new(),
    );
    Ok((turn, cwd))
}

async fn record_turn_reply(state: &Arc<DaemonState>, sid: &str, turn: u32, reply_text: &str) {
    if let Some(sess) = state.sessions.write().await.get_mut(sid) {
        sess.updated_at = Utc::now();
        DaemonState::push_session_message(
            sess,
            SessionMessage {
                turn,
                role: "assistant".to_string(),
                text: reply_text.to_string(),
                artifact_ref: None,
                timestamp: sess.updated_at,
            },
        );
    }
    state.append_journal_entry(
        sid,
        turn,
        JournalAuthor::Agent,
        JournalEntryKind::Message,
        truncate_utf8_bytes(reply_text, 512).to_string(),
        Vec::new(),
    );
    let _ = state.persist_session(sid).await;
}

async fn execute_prompt_action(
    state: &Arc<DaemonState>,
    req: &MeshDispatchRequest,
    provider: AcpProviderKind,
    require_existing_session: bool,
) -> Result<(String, MeshDispatchStatus, String, Option<String>), DaemonError> {
    let prompt_text = req
        .prompt
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            DaemonError::BadRequest("prompt is required for mesh prompt action".to_string())
        })?;
    let sid = resolve_or_create_local_session(
        state,
        req.session_id.as_deref(),
        provider,
        req.cwd.clone(),
        require_existing_session,
    )
    .await?;
    let (turn, cwd) = record_turn_input(
        state,
        &sid,
        Some(provider),
        "user",
        prompt_text,
        JournalEntryKind::Message,
        truncate_utf8_bytes(prompt_text, 512).to_string(),
        true,
    )
    .await?;
    let reply_text =
        execute_local_provider_prompt(state, &sid, turn, &cwd, provider, prompt_text).await?;
    record_turn_reply(state, &sid, turn, &reply_text).await;
    Ok((
        sid,
        MeshDispatchStatus::Completed,
        reply_text,
        Some(format!("task-{}", uuid::Uuid::new_v4().simple())),
    ))
}

async fn execute_steer_action(
    state: &Arc<DaemonState>,
    req: &MeshDispatchRequest,
    provider: AcpProviderKind,
) -> Result<(String, MeshDispatchStatus, String, Option<String>), DaemonError> {
    let sid = require_session_id(req)?;
    let directive = req
        .prompt
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            DaemonError::BadRequest("prompt directive is required for steer".to_string())
        })?;
    let (turn, cwd) = record_turn_input(
        state,
        &sid,
        None,
        "steer",
        directive,
        JournalEntryKind::Decision,
        format!("steer: {}", truncate_utf8_bytes(directive, 400)),
        true,
    )
    .await?;
    let _ = state.cancel_active_goal(&sid).await;
    let _ = state.cancel_active_external_process(&sid).await;
    if let Some(binding) = state.acp_bindings.read().await.get(&sid).cloned() {
        if binding.turn_lock.try_lock().is_err() && binding.client.is_alive() {
            if let Err(err) = binding.client.session_cancel(&binding.acp_session_id).await {
                tracing::warn!(session_id = %sid, error = %err, "pre-steer session/cancel failed; proceeding with steer prompt");
            }
        }
    }
    let reply_text =
        execute_local_provider_prompt(state, &sid, turn, &cwd, provider, directive).await?;
    record_turn_reply(state, &sid, turn, &reply_text).await;
    Ok((sid, MeshDispatchStatus::Completed, reply_text, None))
}

async fn send_acp_session_cancel(state: &Arc<DaemonState>, session_id: &str) -> bool {
    if let Some(binding) = state.acp_bindings.read().await.get(session_id).cloned() {
        if binding.client.is_alive() {
            match binding.client.session_cancel(&binding.acp_session_id).await {
                Ok(()) => return true,
                Err(err) => tracing::warn!(
                    session_id = %session_id,
                    acp_session_id = %binding.acp_session_id,
                    error = %err,
                    "ACP session/cancel returned error"
                ),
            }
        }
    }
    false
}

async fn resolve_or_create_local_session(
    state: &Arc<DaemonState>,
    session_id: Option<&str>,
    provider: AcpProviderKind,
    cwd: Option<String>,
    require_existing: bool,
) -> Result<String, DaemonError> {
    if let Some(sid) = session_id.map(str::trim).filter(|s| !s.is_empty()) {
        if state.sessions.read().await.contains_key(sid) {
            return Ok(sid.to_string());
        }
        if require_existing {
            return Err(DaemonError::NotFound(format!("session '{sid}' not found")));
        }
        return Ok(state
            .create_session_with_provider(
                Some(sid.to_string()),
                None,
                cwd,
                None,
                None,
                Some(provider),
            )
            .await
            .session_id);
    }
    if require_existing {
        return Err(DaemonError::BadRequest(
            "sessionId is required for session control".to_string(),
        ));
    }
    Ok(state
        .create_session_with_provider(None, None, cwd, None, None, Some(provider))
        .await
        .session_id)
}

async fn execute_local_provider_prompt(
    state: &Arc<DaemonState>,
    session_id: &str,
    turn: u32,
    cwd: &str,
    provider: AcpProviderKind,
    prompt_text: &str,
) -> Result<String, DaemonError> {
    if provider == AcpProviderKind::Antigravity {
        return Ok(
            execute_live_acp_turn(state, session_id, turn, cwd, prompt_text)
                .await?
                .response_text,
        );
    }
    execute_external_provider_prompt(state, session_id, turn, cwd, provider, prompt_text).await
}

fn require_session_id(req: &MeshDispatchRequest) -> Result<String, DaemonError> {
    req.session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .ok_or_else(|| {
            DaemonError::BadRequest(format!(
                "sessionId is required for mesh '{}' action",
                req.action.as_str()
            ))
        })
}

fn extract_extra_args(metadata: &BTreeMap<String, serde_json::Value>) -> Vec<String> {
    ["extraArgs", "extra_args", "args"]
        .into_iter()
        .find_map(|k| metadata.get(k).and_then(serde_json::Value::as_array))
        .map(|arr| {
            arr.iter()
                .filter_map(serde_json::Value::as_str)
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn build_mesh_genui_card(
    host_id: &str,
    provider: AcpProviderKind,
    action: MeshControlAction,
    session_id: &str,
    reply: &str,
    latency_ms: u64,
) -> GenUiCard {
    let kpi = |label: &str, value: String, tone: KpiTone| KpiItem {
        label: label.to_string(),
        value,
        delta: None,
        tone,
    };
    CardSchema {
        schema_version: "1.0".to_string(),
        title: Some(format!("Mesh {} Complete", action.as_str())),
        subtitle: Some(format!("{host_id} / {provider}")),
        blocks: vec![
            CardBlock::Summary {
                headline: format!("Action '{}' succeeded", action.as_str()),
                body: truncate_utf8_bytes(reply, 512).to_string(),
                severity: Some(Severity::Success),
                badges: vec![
                    "mesh".to_string(),
                    provider.as_str().to_string(),
                    action.as_str().to_string(),
                ],
            },
            CardBlock::KpiRow {
                items: vec![
                    kpi("Host", host_id.to_string(), KpiTone::Neutral),
                    kpi(
                        "Session",
                        truncate_utf8_bytes(session_id, 24).to_string(),
                        KpiTone::Positive,
                    ),
                    kpi("Latency", format!("{latency_ms}ms"), KpiTone::Positive),
                ],
            },
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use animus_core::profile::init_profile;
    use animus_protocol::{Channel, MeshHostSummary, ProfileConfig, ANIMUS_VERSION};
    use tempfile::tempdir;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn build_state() -> (tempfile::TempDir, Arc<DaemonState>) {
        let dir = tempdir().expect("tempdir");
        let spec = Channel::Dev.spec(dir.path());
        init_profile(&spec, true).expect("init");
        let mut cfg = ProfileConfig::default();
        cfg.a2a.enabled = false;
        let state = DaemonState::new(spec, cfg, None).expect("state");
        (dir, state)
    }

    fn relay_host(host_id: &str, endpoint_url: Option<String>) -> MeshHostSummary {
        MeshHostSummary {
            host_id: host_id.to_string(),
            hostname: host_id.to_string(),
            os: "linux".to_string(),
            arch: "x86_64".to_string(),
            channel: Channel::Dev,
            version: ANIMUS_VERSION.to_string(),
            online: true,
            transport: MeshTransportKind::RelayWs,
            endpoint_url,
            last_seen_at: "2026-01-01T00:00:00Z".to_string(),
            agents: Vec::new(),
            active_session_count: 0,
        }
    }

    fn prompt_req(host_id: &str) -> MeshDispatchRequest {
        MeshDispatchRequest {
            target_host_id: host_id.to_string(),
            target_provider: AcpProviderKind::Custom,
            target_agent_id: None,
            session_id: None,
            action: MeshControlAction::Prompt,
            prompt: Some("hello".to_string()),
            cwd: None,
            metadata: BTreeMap::new(),
        }
    }

    #[tokio::test]
    async fn relay_ws_fails_closed_when_detached_and_no_direct_endpoint() {
        let (_dir, state) = build_state();
        state
            .mesh
            .upsert_remote_host(relay_host("peer-no-url", None))
            .await;
        let err = dispatch_mesh_request(&state, prompt_req("peer-no-url"), None, false)
            .await
            .unwrap_err();
        assert!(
            matches!(err, DaemonError::ServiceUnavailable(msg) if msg.contains("relay fallback disabled"))
        );
    }

    #[tokio::test]
    async fn relay_ws_prefers_direct_p2p_when_endpoint_url_present() {
        let (_dir, state) = build_state();
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let srv = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let body = serde_json::json!({
                "dispatchId": "disp-direct-pref",
                "hostId": "peer-direct-pref",
                "agentId": "peer-direct-pref:custom",
                "provider": "custom",
                "sessionId": "sess-dp",
                "status": "completed",
                "reply": "DIRECT_P2P_WIN",
                "genuiCards": [],
                "latencyMs": 1
            })
            .to_string();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        });

        state
            .mesh
            .upsert_remote_host(relay_host(
                "peer-direct-pref",
                Some(format!("http://{addr}")),
            ))
            .await;
        let resp = dispatch_mesh_request(&state, prompt_req("peer-direct-pref"), None, false)
            .await
            .expect("direct p2p dispatch");
        assert_eq!(resp.reply.as_deref(), Some("DIRECT_P2P_WIN"));
        srv.await.expect("server task");
    }
}
