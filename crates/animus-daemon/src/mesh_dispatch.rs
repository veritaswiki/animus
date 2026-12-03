//! Local multi-ACP Agent Mesh execution engine (`Prompt`/`Steer`/`Interrupt`/`Fork`/`Attach`/`Cancel`)
//! and top-level host transport router.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use animus_acp::{
    validate_provider_args, AcpContentBlock, AcpProviderRegistry, AcpSessionUpdate,
    SessionNewRequest,
};
use animus_core::context::{JournalAuthor, JournalEntryKind};
use animus_protocol::security::truncate_utf8_bytes;
use animus_protocol::{
    AcpProviderKind, CardBlock, CardSchema, DaemonStreamEvent, GenUiCard, KpiItem, KpiTone,
    MeshControlAction, MeshDispatchRequest, MeshDispatchResponse, MeshDispatchStatus,
    MeshTransportKind, Severity,
};
use chrono::Utc;

use crate::error::DaemonError;
use crate::mesh_transport::dispatch_direct_a2a_peer;
use crate::state::{DaemonState, SessionMessage};

/// Dispatches a Mesh request to the local daemon, a Direct A2A peer, or via Relay WS.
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

    let remote = match state.mesh.get_remote_host(&req.target_host_id).await {
        Some(h) => h,
        None => {
            return if is_session_control {
                Err(DaemonError::NotFound(format!(
                    "mesh host '{}' not found",
                    req.target_host_id
                )))
            } else {
                Err(DaemonError::ServiceUnavailable(format!(
                    "mesh host '{}' is unknown or offline",
                    req.target_host_id
                )))
            };
        }
    };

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

/// Executes a Mesh dispatch or interactive session control verb against this local daemon.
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

    // Validate provider CLI arguments (strictly blocks Antigravity custom agent flags -> 400).
    let extra_args = extract_extra_args(&req.metadata);
    validate_provider_args(route.spec.kind, &extra_args)?;

    let host_id = state.mesh.local_host_id().to_string();
    let agent_id = format!("{host_id}:{}", route.spec.id);
    let dispatch_id = format!("disp-{}", uuid::Uuid::new_v4().simple());

    let (session_id, status, reply, task_id) = match req.action {
        MeshControlAction::Prompt => {
            execute_prompt_action(state, &req, route.spec.kind, require_existing_session).await?
        }
        MeshControlAction::Steer => {
            execute_steer_action(state, &req, &host_id, route.spec.kind).await?
        }
        MeshControlAction::Interrupt => {
            let sid = require_session_id(&req)?;
            let turn =
                record_control_marker(state, &sid, "interrupt", "Session interrupted").await?;
            let reply_text = format!(
                "Interrupted active turn {turn} on session '{sid}' ({})",
                route.spec.kind
            );
            (sid, MeshDispatchStatus::Completed, reply_text, None)
        }
        MeshControlAction::Fork => {
            let sid = require_session_id(&req)?;
            let parent = state
                .sessions
                .read()
                .await
                .get(&sid)
                .cloned()
                .ok_or_else(|| DaemonError::NotFound(format!("session '{sid}' not found")))?;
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
            let sess = state
                .sessions
                .read()
                .await
                .get(&sid)
                .cloned()
                .ok_or_else(|| DaemonError::NotFound(format!("session '{sid}' not found")))?;
            let reply_text = format!(
                "Attached to session '{}' on '{host_id}' (provider={}, turn={}, messages={})",
                sess.session_id,
                sess.provider,
                sess.turn,
                sess.messages.len()
            );
            (sid, MeshDispatchStatus::Running, reply_text, None)
        }
        MeshControlAction::Cancel => {
            let sid = require_session_id(&req)?;
            let turn = record_control_marker(state, &sid, "cancel", "Session canceled").await?;
            let reply_text = format!(
                "Canceled session '{sid}' at turn {turn} on '{host_id}' ({})",
                route.spec.kind
            );
            (sid, MeshDispatchStatus::Completed, reply_text, None)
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

    let (turn, cwd) = {
        let mut sessions = state.sessions.write().await;
        let sess = sessions
            .get_mut(&sid)
            .ok_or_else(|| DaemonError::NotFound(format!("session '{sid}' not found")))?;
        sess.provider = provider;
        sess.turn = sess.turn.saturating_add(1);
        sess.ui_emitted = false;
        sess.updated_at = Utc::now();
        DaemonState::push_session_message(
            sess,
            SessionMessage {
                turn: sess.turn,
                role: "user".to_string(),
                text: prompt_text.to_string(),
                artifact_ref: None,
                timestamp: Utc::now(),
            },
        );
        (sess.turn, sess.cwd.clone())
    };

    state.append_journal_entry(
        &sid,
        turn,
        JournalAuthor::Human,
        JournalEntryKind::Message,
        truncate_utf8_bytes(prompt_text, 512).to_string(),
        Vec::new(),
    );

    let reply_text =
        execute_local_provider_prompt(state, &sid, turn, &cwd, provider, prompt_text).await?;

    {
        let mut sessions = state.sessions.write().await;
        if let Some(sess) = sessions.get_mut(&sid) {
            DaemonState::push_session_message(
                sess,
                SessionMessage {
                    turn,
                    role: "assistant".to_string(),
                    text: reply_text.clone(),
                    artifact_ref: None,
                    timestamp: Utc::now(),
                },
            );
            sess.updated_at = Utc::now();
        }
    }
    state.append_journal_entry(
        &sid,
        turn,
        JournalAuthor::Agent,
        JournalEntryKind::Message,
        truncate_utf8_bytes(&reply_text, 512).to_string(),
        Vec::new(),
    );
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
    host_id: &str,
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
    let turn = {
        let mut sessions = state.sessions.write().await;
        let sess = sessions
            .get_mut(&sid)
            .ok_or_else(|| DaemonError::NotFound(format!("session '{sid}' not found")))?;
        sess.turn = sess.turn.saturating_add(1);
        sess.updated_at = Utc::now();
        DaemonState::push_session_message(
            sess,
            SessionMessage {
                turn: sess.turn,
                role: "steer".to_string(),
                text: directive.to_string(),
                artifact_ref: None,
                timestamp: Utc::now(),
            },
        );
        sess.turn
    };
    state.append_journal_entry(
        &sid,
        turn,
        JournalAuthor::Human,
        JournalEntryKind::Decision,
        format!("steer: {}", truncate_utf8_bytes(directive, 400)),
        Vec::new(),
    );
    let reply_text = format!(
        "Steered session '{sid}' on '{host_id}' ({provider}) with directive: {}",
        truncate_utf8_bytes(directive, 160)
    );
    state.emit_event(DaemonStreamEvent::TextDelta {
        session_id: sid.clone(),
        turn,
        delta: reply_text.clone(),
    });
    Ok((sid, MeshDispatchStatus::Completed, reply_text, None))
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
        let created = state
            .create_session_with_provider(
                Some(sid.to_string()),
                None,
                cwd,
                None,
                None,
                Some(provider),
            )
            .await;
        return Ok(created.session_id);
    }
    if require_existing {
        return Err(DaemonError::BadRequest(
            "sessionId is required for session control".to_string(),
        ));
    }
    let created = state
        .create_session_with_provider(None, None, cwd, None, None, Some(provider))
        .await;
    Ok(created.session_id)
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
        if let Some(pool) = &state.acp_pool {
            let client = pool.acquire().await?;
            let mcp_url = format!("http://{}/mcp", state.bind_addr);
            let acp_sess = client
                .session_new(&SessionNewRequest::new(cwd, mcp_url))
                .await?;
            let outcome = client
                .session_prompt(
                    &acp_sess.session_id,
                    vec![AcpContentBlock::text(prompt_text)],
                )
                .await?;
            let mut reply = String::new();
            for ev in outcome.updates {
                if let AcpSessionUpdate::AgentMessageChunk { text } = ev.update {
                    reply.push_str(&text);
                    state.emit_event(DaemonStreamEvent::TextDelta {
                        session_id: session_id.to_string(),
                        turn,
                        delta: text,
                    });
                }
            }
            let _ = client.close().await;
            return Ok(reply);
        }
    }

    let reply = format!(
        "Dispatched to {} on '{}' (channel={}): {}",
        provider,
        state.mesh.local_host_id(),
        state.spec.channel,
        prompt_text
    );
    state.emit_event(DaemonStreamEvent::TextDelta {
        session_id: session_id.to_string(),
        turn,
        delta: reply.clone(),
    });
    Ok(reply)
}

async fn record_control_marker(
    state: &Arc<DaemonState>,
    session_id: &str,
    role: &str,
    note: &str,
) -> Result<u32, DaemonError> {
    let turn = {
        let mut sessions = state.sessions.write().await;
        let sess = sessions
            .get_mut(session_id)
            .ok_or_else(|| DaemonError::NotFound(format!("session '{session_id}' not found")))?;
        sess.updated_at = Utc::now();
        DaemonState::push_session_message(
            sess,
            SessionMessage {
                turn: sess.turn,
                role: role.to_string(),
                text: note.to_string(),
                artifact_ref: None,
                timestamp: Utc::now(),
            },
        );
        sess.turn
    };
    state.append_journal_entry(
        session_id,
        turn,
        JournalAuthor::Human,
        JournalEntryKind::Decision,
        note.to_string(),
        Vec::new(),
    );
    Ok(turn)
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
    for key in ["extraArgs", "extra_args", "args"] {
        if let Some(arr) = metadata.get(key).and_then(serde_json::Value::as_array) {
            return arr
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(ToString::to_string)
                .collect();
        }
    }
    Vec::new()
}

fn build_mesh_genui_card(
    host_id: &str,
    provider: AcpProviderKind,
    action: MeshControlAction,
    session_id: &str,
    reply: &str,
    latency_ms: u64,
) -> GenUiCard {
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
                    KpiItem {
                        label: "Host".to_string(),
                        value: host_id.to_string(),
                        delta: None,
                        tone: KpiTone::Neutral,
                    },
                    KpiItem {
                        label: "Session".to_string(),
                        value: truncate_utf8_bytes(session_id, 24).to_string(),
                        delta: None,
                        tone: KpiTone::Positive,
                    },
                    KpiItem {
                        label: "Latency".to_string(),
                        value: format!("{latency_ms}ms"),
                        delta: None,
                        tone: KpiTone::Positive,
                    },
                ],
            },
        ],
    }
}
