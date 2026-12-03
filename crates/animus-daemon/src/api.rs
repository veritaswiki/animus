//! Desktop / Web Control API routes (`/api/v1/...`).

use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use animus_acp::{AcpContentBlock, AcpSessionUpdate, SessionNewRequest, TranscriptReader};
use animus_hook::{
    evaluate_post_tool_use, evaluate_pre_tool_use, evaluate_stop_gate, is_render_ui_tool,
    HookEvent, HookPayload,
};
use animus_protocol::{ApprovalLane, Channel, DaemonStreamEvent, GenUiMode, UiArtifactKind};
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::Utc;
use futures_util::stream::Stream;
use serde::{Deserialize, Serialize};
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::StreamExt;

use crate::crypto::HubApprovalAttestation;
use crate::error::DaemonError;
use crate::ops::{build_ops_status, execute_ops_action, OpsActionRequest};
use crate::state::{DaemonState, SessionMessage};

/// Strict Content-Security-Policy applied when serving Tier 2 HTML artifacts over `/api/v1/artifacts/{id}`.
pub const TIER2_ARTIFACT_CSP: &str = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; connect-src 'none'; form-action 'none'; frame-ancestors 'none';";

/// `GET /api/v1/health`
pub async fn get_health(State(state): State<Arc<DaemonState>>) -> Json<serde_json::Value> {
    let ops = build_ops_status(&state).await;
    Json(serde_json::json!({
        "status": "ok",
        "channel": ops.channel,
        "version": ops.daemon_version,
        "harnessId": ops.harness_id,
        "bindAddr": ops.bind_addr,
        "udsSocketPath": ops.uds_socket_path,
        "acpPoolReady": ops.acp_pool_ready,
        "activeSessions": ops.active_sessions,
        "activeTasks": ops.active_tasks,
        "pendingApprovals": ops.pending_approvals,
        "relayConnected": ops.relay_connected,
        "relayEpoch": ops.relay_epoch,
        "uptimeSecs": ops.uptime_secs
    }))
}

/// Request payload for `POST /api/v1/sessions`.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateSessionRequest {
    #[serde(default, alias = "session_id")]
    pub session_id: Option<String>,
    #[serde(default, alias = "genui_mode")]
    pub genui_mode: Option<GenUiMode>,
    #[serde(default)]
    pub cwd: Option<String>,
}

/// `GET /api/v1/sessions`
pub async fn list_sessions(State(state): State<Arc<DaemonState>>) -> Json<serde_json::Value> {
    let mut sessions: Vec<_> = state.sessions.read().await.values().cloned().collect();
    sessions.sort_by_key(|a| std::cmp::Reverse(a.updated_at));
    Json(serde_json::json!({ "sessions": sessions }))
}

/// `POST /api/v1/sessions`
pub async fn create_session(
    State(state): State<Arc<DaemonState>>,
    body: Option<Json<CreateSessionRequest>>,
) -> (StatusCode, Json<serde_json::Value>) {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let sess = state
        .create_session(req.session_id, req.genui_mode, req.cwd, None, None)
        .await;
    (StatusCode::CREATED, Json(serde_json::json!(sess)))
}

/// `GET /api/v1/sessions/{id}`
pub async fn get_session(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, DaemonError> {
    let sess = state
        .sessions
        .read()
        .await
        .get(&id)
        .cloned()
        .ok_or_else(|| DaemonError::NotFound(format!("session '{id}' not found")))?;
    Ok(Json(serde_json::json!(sess)))
}

/// Request payload for `POST /api/v1/sessions/{id}/prompt`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionPromptRequest {
    pub prompt: String,
    #[serde(default, alias = "genui_mode")]
    pub genui_mode: Option<GenUiMode>,
}

/// `POST /api/v1/sessions/{id}/prompt`
pub async fn prompt_session(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Json(req): Json<SessionPromptRequest>,
) -> Result<Json<serde_json::Value>, DaemonError> {
    if req.prompt.trim().is_empty() {
        return Err(DaemonError::BadRequest(
            "prompt cannot be empty".to_string(),
        ));
    }

    let (turn, cwd) = {
        let mut sessions = state.sessions.write().await;
        let sess = sessions
            .get_mut(&id)
            .ok_or_else(|| DaemonError::NotFound(format!("session '{id}' not found")))?;
        if let Some(mode) = req.genui_mode {
            sess.genui_mode = mode;
        }
        sess.turn = sess.turn.saturating_add(1);
        sess.ui_emitted = false;
        sess.updated_at = Utc::now();
        sess.messages.push(SessionMessage {
            turn: sess.turn,
            role: "user".to_string(),
            text: req.prompt.clone(),
            artifact_ref: None,
            timestamp: Utc::now(),
        });
        (sess.turn, sess.cwd.clone())
    };

    let mut response_text = String::new();
    let mut stop_reason = "end_turn".to_string();

    if let Some(pool) = &state.acp_pool {
        let client = pool.acquire().await?;
        let mcp_url = format!("http://{}/mcp", state.spec.http_bind_addr);
        let acp_sess = client
            .session_new(&SessionNewRequest::new(cwd, mcp_url))
            .await?;
        let outcome = client
            .session_prompt(
                &acp_sess.session_id,
                vec![AcpContentBlock::text(&req.prompt)],
            )
            .await?;
        stop_reason = outcome.result.stop_reason;

        for ev in outcome.updates {
            match ev.update {
                AcpSessionUpdate::AgentMessageChunk { text } => {
                    response_text.push_str(&text);
                    state.emit_event(DaemonStreamEvent::TextDelta {
                        session_id: id.clone(),
                        turn,
                        delta: text,
                    });
                }
                AcpSessionUpdate::ToolCall {
                    tool_call_id, name, ..
                } => {
                    state.emit_event(DaemonStreamEvent::ToolCallStarted {
                        session_id: id.clone(),
                        turn,
                        tool_call_id,
                        tool_name: name,
                    });
                }
                AcpSessionUpdate::UsageUpdate {
                    input_tokens,
                    output_tokens,
                    cache_read_tokens,
                    size,
                    ..
                } => {
                    let mut sessions = state.sessions.write().await;
                    if let Some(sess) = sessions.get_mut(&id) {
                        sess.meter.turn = turn;
                        sess.meter.input_tokens = input_tokens;
                        sess.meter.output_tokens =
                            sess.meter.output_tokens.saturating_add(output_tokens);
                        sess.meter.cache_read_tokens = cache_read_tokens;
                        if size > 0 {
                            sess.meter.context_window_tokens = size;
                        }
                        sess.meter.rollover_recommended =
                            input_tokens >= state.config.memory.rollover_fallback_tokens;
                        state.emit_event(DaemonStreamEvent::ContextMeterUpdated {
                            meter: sess.meter.clone(),
                        });
                    }
                }
                _ => {}
            }
        }
        let _ = client.close().await;
    } else {
        response_text = format!(
            "Accepted prompt on channel '{}': {}",
            state.spec.channel, req.prompt
        );
        state.emit_event(DaemonStreamEvent::TextDelta {
            session_id: id.clone(),
            turn,
            delta: response_text.clone(),
        });
    }

    let updated = {
        let mut sessions = state.sessions.write().await;
        if let Some(sess) = sessions.get_mut(&id) {
            sess.messages.push(SessionMessage {
                turn,
                role: "assistant".to_string(),
                text: response_text.clone(),
                artifact_ref: None,
                timestamp: Utc::now(),
            });
            sess.updated_at = Utc::now();
            Some(sess.clone())
        } else {
            None
        }
    };

    Ok(Json(serde_json::json!({
        "sessionId": id,
        "turn": turn,
        "stopReason": stop_reason,
        "response": response_text,
        "session": updated
    })))
}

/// Request payload for switching `GenUiMode` on an active session.
#[derive(Debug, Deserialize)]
pub struct SetGenUiModeRequest {
    #[serde(alias = "genui_mode", alias = "genuiMode")]
    pub mode: GenUiMode,
}

/// `PATCH /api/v1/sessions/{id}/genui-mode` (and `POST` alias)
pub async fn set_session_genui_mode(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Json(req): Json<SetGenUiModeRequest>,
) -> Result<Json<serde_json::Value>, DaemonError> {
    let mut sessions = state.sessions.write().await;
    let sess = sessions
        .get_mut(&id)
        .ok_or_else(|| DaemonError::NotFound(format!("session '{id}' not found")))?;
    sess.genui_mode = req.mode;
    sess.updated_at = Utc::now();
    Ok(Json(serde_json::json!({
        "sessionId": sess.session_id,
        "genuiMode": sess.genui_mode
    })))
}

/// Request payload for `POST /api/v1/sessions/{id}/rollover`.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRolloverRequest {
    #[serde(default, alias = "handoff_summary")]
    pub handoff_summary: Option<String>,
}

/// `POST /api/v1/sessions/{id}/rollover`
pub async fn rollover_session(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    body: Option<Json<SessionRolloverRequest>>,
) -> Result<Json<serde_json::Value>, DaemonError> {
    let old = state
        .sessions
        .read()
        .await
        .get(&id)
        .cloned()
        .ok_or_else(|| DaemonError::NotFound(format!("session '{id}' not found")))?;
    let summary = body
        .and_then(|Json(r)| r.handoff_summary)
        .unwrap_or_else(|| format!("Rolled over from {} at turn {}", old.session_id, old.turn));

    let new_sess = state
        .create_session(
            None,
            Some(old.genui_mode),
            Some(old.cwd),
            Some(old.session_id.clone()),
            Some(summary.clone()),
        )
        .await;

    state.emit_event(DaemonStreamEvent::SessionRollover {
        old_session_id: old.session_id.clone(),
        new_session_id: new_sess.session_id.clone(),
        handoff_summary: summary.clone(),
    });

    Ok(Json(serde_json::json!({
        "oldSessionId": old.session_id,
        "newSessionId": new_sess.session_id,
        "handoffSummary": summary,
        "session": new_sess
    })))
}

/// `GET /api/v1/events` — real-time Server-Sent Events stream of [`DaemonStreamEvent`].
pub async fn stream_events(
    State(state): State<Arc<DaemonState>>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let rx = state.event_tx.subscribe();
    let stream = BroadcastStream::new(rx).filter_map(|item| match item {
        Ok(event) => {
            let payload = serde_json::to_string(&event).unwrap_or_else(|_| "{}".to_string());
            Some(Ok(Event::default().data(payload)))
        }
        Err(_) => None,
    });

    Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("keepalive"),
    )
}

/// `GET /api/v1/artifacts/{id}` — serves out-of-band Tier 2 HTML / JSON artifacts with strict security CSP.
pub async fn get_artifact(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
) -> Result<Response, DaemonError> {
    let (meta, bytes) = state.artifacts.get(&id)?;
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(&meta.content_type)
            .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    if meta.kind == UiArtifactKind::HtmlWidget {
        headers.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(TIER2_ARTIFACT_CSP),
        );
    }
    Ok((StatusCode::OK, headers, bytes).into_response())
}

/// Optional request payload for `POST /api/v1/artifacts/{id}/action` (Tier 2 widget bidirectional action).
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactActionRequest {
    #[serde(default, alias = "action_id")]
    pub action_id: Option<String>,
    #[serde(default)]
    pub payload: Option<serde_json::Value>,
}

/// `POST /api/v1/artifacts/{id}/action` — accepts host-validated interactive widget actions.
pub async fn post_artifact_action(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    body: Option<Json<ArtifactActionRequest>>,
) -> Result<Json<serde_json::Value>, DaemonError> {
    let (_meta, _bytes) = state.artifacts.get(&id)?;
    let req = body.map(|Json(v)| v).unwrap_or_default();
    tracing::debug!(
        artifact_id = %id,
        action_id = ?req.action_id,
        "accepted Tier 2 widget action"
    );
    Ok(Json(serde_json::json!({
        "accepted": true,
        "artifactId": id
    })))
}

/// Request payload for `POST /api/v1/approvals`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateApprovalRequest {
    pub task_id: String,
    #[serde(default)]
    pub lane: ApprovalLane,
    pub action: String,
    pub summary: String,
    pub diff: String,
    #[serde(default)]
    pub ttl_secs: Option<i64>,
}

/// Request payload for `POST /api/v1/approvals/{id}/decide`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecideApprovalRequest {
    pub decision: String,
    #[serde(alias = "diff_sha256")]
    pub diff_sha256: String,
    #[serde(default)]
    pub nonce: Option<String>,
    #[serde(default)]
    pub approver: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub attestation: Option<HubApprovalAttestation>,
}

/// `GET /api/v1/approvals`
pub async fn list_approvals(State(state): State<Arc<DaemonState>>) -> Json<serde_json::Value> {
    let items: Vec<_> = state.approvals.read().await.values().cloned().collect();
    Json(serde_json::json!({ "approvals": items }))
}

/// `POST /api/v1/approvals`
pub async fn create_approval(
    State(state): State<Arc<DaemonState>>,
    Json(req): Json<CreateApprovalRequest>,
) -> Result<(StatusCode, Json<serde_json::Value>), DaemonError> {
    let rec = state
        .create_approval(
            req.task_id,
            req.lane,
            req.action,
            req.summary,
            &req.diff,
            req.ttl_secs.unwrap_or(600),
        )
        .await?;
    Ok((StatusCode::CREATED, Json(serde_json::json!(rec))))
}

/// `POST /api/v1/approvals/{id}/decide` (and `POST /api/v1/approvals/{id}` alias)
pub async fn decide_approval(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Json(req): Json<DecideApprovalRequest>,
) -> Result<Json<serde_json::Value>, DaemonError> {
    let rec = state
        .decide_approval(
            &id,
            crate::state::ApprovalDecisionInput {
                decision: &req.decision,
                diff_sha256: &req.diff_sha256,
                nonce: req.nonce.as_deref(),
                approver: req.approver,
                reason: req.reason,
                attestation: req.attestation.as_ref(),
            },
        )
        .await?;
    Ok(Json(serde_json::json!(rec)))
}

/// `POST /api/v1/hooks/{event}` — handles all 6 Antigravity synchronous lifecycle hooks.
pub async fn handle_hook(
    State(state): State<Arc<DaemonState>>,
    Path(raw_event): Path<String>,
    Json(payload): Json<HookPayload>,
) -> Result<Json<serde_json::Value>, DaemonError> {
    let event = HookEvent::parse(&raw_event)
        .ok_or_else(|| DaemonError::BadRequest(format!("unknown hook event '{raw_event}'")))?;

    let conv_id = payload
        .conversation_id
        .clone()
        .unwrap_or_else(|| "default".to_string());

    let response = match event {
        HookEvent::SessionStart => {
            let sess = state
                .create_session(Some(conv_id), None, payload.cwd.clone(), None, None)
                .await;
            serde_json::json!({
                "injectSteps": [
                    {
                        "systemMessage": {
                            "systemMessage": format!(
                                "[animus-session] channel={} session={} genui_mode={:?}",
                                sess.channel, sess.session_id, sess.genui_mode
                            )
                        }
                    }
                ]
            })
        }
        HookEvent::PreInvocation => {
            let _ = state.ensure_session(&conv_id).await;
            let meter = {
                let mut sessions = state.sessions.write().await;
                let sess = sessions.get_mut(&conv_id).expect("session ensured");

                if let Some(transcript_path) = &payload.transcript_path {
                    if let Ok(summary) = TranscriptReader::read_file(transcript_path) {
                        sess.meter = summary.to_context_meter(
                            &sess.session_id,
                            sess.meter.context_window_tokens,
                            state.config.memory.rollover_fallback_tokens,
                        );
                    }
                }
                if let Some(inv_num) = payload.invocation_num {
                    sess.meter.turn = inv_num;
                    sess.turn = inv_num;
                } else {
                    sess.meter.turn = sess.meter.turn.saturating_add(1);
                    sess.turn = sess.meter.turn;
                }
                sess.updated_at = Utc::now();
                sess.meter.clone()
            };

            state.emit_event(DaemonStreamEvent::ContextMeterUpdated {
                meter: meter.clone(),
            });

            serde_json::json!({
                "injectSteps": [
                    {
                        "systemMessage": {
                            "systemMessage": meter.format_meter_line()
                        }
                    }
                ],
                "terminationBehavior": ""
            })
        }
        HookEvent::PreToolUse => evaluate_pre_tool_use(&payload),
        HookEvent::PostToolUse => {
            // Strictly obey `hooks.md` empirical boundary: stdin has NO raw tool output.
            if let Some(tc) = &payload.tool_call {
                if is_render_ui_tool(&tc.name) && payload.error.is_none() {
                    let _ = state.ensure_session(&conv_id).await;
                    let _ = state.mark_ui_emitted(Some(&conv_id)).await;
                }
            }
            evaluate_post_tool_use(&payload)
        }
        HookEvent::PostInvocation => {
            if let Some(transcript_path) = &payload.transcript_path {
                if let Ok(summary) = TranscriptReader::read_file(transcript_path) {
                    let mut sessions = state.sessions.write().await;
                    if let Some(sess) = sessions.get_mut(&conv_id) {
                        sess.meter = summary.to_context_meter(
                            &sess.session_id,
                            sess.meter.context_window_tokens,
                            state.config.memory.rollover_fallback_tokens,
                        );
                        state.emit_event(DaemonStreamEvent::ContextMeterUpdated {
                            meter: sess.meter.clone(),
                        });
                    }
                }
            }
            serde_json::json!({
                "injectSteps": [],
                "terminationBehavior": ""
            })
        }
        HookEvent::Stop => {
            let sess = state.ensure_session(&conv_id).await;
            let decision = evaluate_stop_gate(
                sess.genui_mode,
                state.config.genui.stop_hook_enforced,
                sess.ui_emitted,
                &payload,
            );

            // Reset `ui_emitted` once the turn is allowed to conclude cleanly.
            if decision["decision"] != "continue" {
                if let Some(s) = state.sessions.write().await.get_mut(&conv_id) {
                    s.ui_emitted = false;
                }
            }
            decision
        }
    };

    Ok(Json(response))
}

/// `GET /api/v1/ops/status`
pub async fn get_ops_status(
    State(state): State<Arc<DaemonState>>,
) -> Json<crate::ops::OpsStatusResponse> {
    Json(build_ops_status(&state).await)
}

/// `POST /api/v1/ops/action`
pub async fn post_ops_action(
    State(state): State<Arc<DaemonState>>,
    Json(req): Json<OpsActionRequest>,
) -> Result<Json<crate::ops::OpsActionResponse>, DaemonError> {
    let resp = execute_ops_action(&state, req).await?;
    Ok(Json(resp))
}

/// Simple serializable wrapper for health/ops channel responses.
#[derive(Debug, Clone, Serialize)]
pub struct ChannelInfo {
    pub channel: Channel,
}
