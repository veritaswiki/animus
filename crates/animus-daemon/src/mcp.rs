//! Control Plane Streamable HTTP MCP Server (`/mcp`).
//!
//! Enforces Dual-Plane MCP architectural invariants:
//! - Hard capped at `<= 2` tools (`animus_render_ui`, `animus_control`).
//! - Single-source compact JSON Schema strictly `< 900 tokens`.
//! - `animus_render_ui` persists Tier 2 HTML out-of-band to channel-isolated artifacts
//!   and returns ONLY `UiArtifactRef { ui_artifact_id, summary, ... }` to the model
//!   (raw HTML is NEVER persisted back into the model trajectory), while broadcasting
//!   real-time `DaemonStreamEvent`s to UI subscribers.

use std::sync::Arc;

use animus_protocol::a2a::error_codes::{INTERNAL_ERROR, INVALID_PARAMS, METHOD_NOT_FOUND};
use animus_protocol::config::MAX_CONTROL_PLANE_TOOLS;
use animus_protocol::genui::{
    CardSchema, RenderUiPayload, Tier2Widget, UiArtifactKind, UiArtifactRef,
};
use animus_protocol::{
    ApprovalLane, DaemonStreamEvent, JsonRpcId, JsonRpcRequest, JsonRpcResponse, ANIMUS_VERSION,
};
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::state::DaemonState;

/// MCP protocol version advertised by the Control Plane Streamable HTTP endpoint.
pub const MCP_PROTOCOL_VERSION: &str = "2025-03-26";

/// Canonical MCP session header for Streamable HTTP transport.
pub const MCP_SESSION_HEADER: &str = "Mcp-Session-Id";

/// Hard upper bound on Control Plane MCP tool schema token footprint (`< 900 tokens`).
pub const MAX_CONTROL_PLANE_SCHEMA_TOKENS: usize = 900;

/// Tool descriptor returned by Control Plane MCP `tools/list` (camelCase MCP wire contract).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ControlPlaneToolDescriptor {
    pub name: String,
    pub description: String,
    pub input_schema: serde_json::Value,
}

/// Returns the single-source Control Plane tool list (hard capped at `<= 2` tools, `< 900 tokens`).
pub fn control_plane_tools() -> Vec<ControlPlaneToolDescriptor> {
    let tools = vec![
        ControlPlaneToolDescriptor {
            name: "animus_render_ui".to_string(),
            description: "Render turn UI. Prefer card_schema (Tier 1). Use html_widget (Tier 2: offline self-contained, no http/https links, no 100vh/h-screen, inline <=450px) only for rich charts/diagrams. Returns UiArtifactRef only.".to_string(),
            input_schema: serde_json::json!({
                "type": "object",
                "required": ["mode"],
                "properties": {
                    "session_id": { "type": "string" },
                    "mode": { "type": "string", "enum": ["card_schema", "html_widget"] },
                    "card": {
                        "type": "object",
                        "required": ["blocks"],
                        "properties": {
                            "schema_version": { "type": "string" },
                            "title": { "type": "string" },
                            "subtitle": { "type": "string" },
                            "blocks": {
                                "type": "array",
                                "items": {
                                    "type": "object",
                                    "required": ["type"],
                                    "properties": {
                                        "type": {
                                            "type": "string",
                                            "enum": ["summary", "kpi_row", "compare_table", "diff_approval", "dag_status", "code_block", "action_bar"]
                                        }
                                    }
                                }
                            }
                        }
                    },
                    "widget": {
                        "type": "object",
                        "required": ["kind", "title"],
                        "properties": {
                            "kind": { "type": "string", "enum": ["ui_template", "html_widget"] },
                            "title": { "type": "string" },
                            "template_uri": { "type": "string", "pattern": "^ui://" },
                            "structured_content": { "type": "object" },
                            "html": { "type": "string" },
                            "summary": { "type": "string" },
                            "max_height_px": { "type": "integer", "maximum": 1800 }
                        }
                    }
                }
            }),
        },
        ControlPlaneToolDescriptor {
            name: "animus_control".to_string(),
            description: "Control harness session lifecycle: context_rollover (write handoff and start clean ACP session), spawn_child_session, or request_approval (Guarded HITL).".to_string(),
            input_schema: serde_json::json!({
                "type": "object",
                "required": ["action"],
                "properties": {
                    "action": { "type": "string", "enum": ["context_rollover", "spawn_child_session", "request_approval"] },
                    "session_id": { "type": "string" },
                    "handoff_summary": { "type": "string" },
                    "prompt": { "type": "string" },
                    "task_id": { "type": "string" },
                    "approval_action": { "type": "string" },
                    "diff": { "type": "string" },
                    "lane": { "type": "string", "enum": ["open", "guarded", "closed"] }
                }
            }),
        },
    ];

    assert!(
        tools.len() <= MAX_CONTROL_PLANE_TOOLS,
        "Control Plane MCP hard cap violated: {} > {}",
        tools.len(),
        MAX_CONTROL_PLANE_TOOLS
    );
    tools
}

/// Conservative token estimate (`ceil(chars / 3.5)`) for verifying `< 900 tokens` budget.
pub fn estimate_schema_tokens(tools: &[ControlPlaneToolDescriptor]) -> usize {
    let serialized = serde_json::to_string(tools).unwrap_or_default();
    ((serialized.len() as f64) / 3.5).ceil() as usize
}

/// Handles `POST /mcp` Streamable HTTP JSON-RPC 2.0 requests.
pub async fn handle_mcp_post(
    State(state): State<Arc<DaemonState>>,
    headers: HeaderMap,
    Json(req): Json<JsonRpcRequest>,
) -> Response {
    if !state.config.mcp.control_plane_enabled {
        let id = req.id.unwrap_or(JsonRpcId::Null);
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(JsonRpcResponse::err(
                id,
                -32000,
                "Control Plane MCP is disabled in profile config",
            )),
        )
            .into_response();
    }

    // Notifications (no `id`) receive 202 Accepted per MCP Streamable HTTP spec.
    if req.id.is_none() || req.method.starts_with("notifications/") {
        return StatusCode::ACCEPTED.into_response();
    }

    let id = req.id.clone().unwrap_or(JsonRpcId::Null);
    let session_header = headers
        .get(MCP_SESSION_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(ToString::to_string);

    let mut out_headers = HeaderMap::new();
    match req.method.as_str() {
        "initialize" => {
            let sid =
                session_header.unwrap_or_else(|| format!("mcp-{}", uuid::Uuid::new_v4().simple()));
            state
                .mcp_sessions
                .write()
                .await
                .insert(sid.clone(), Utc::now());
            if let Ok(val) = HeaderValue::from_str(&sid) {
                out_headers.insert(MCP_SESSION_HEADER, val);
            }

            let resp = JsonRpcResponse::ok(
                id,
                serde_json::json!({
                    "protocolVersion": MCP_PROTOCOL_VERSION,
                    "capabilities": {
                        "tools": { "listChanged": false }
                    },
                    "serverInfo": {
                        "name": "animus-control-plane",
                        "version": ANIMUS_VERSION
                    }
                }),
            );
            (StatusCode::OK, out_headers, Json(resp)).into_response()
        }
        "ping" => (
            StatusCode::OK,
            Json(JsonRpcResponse::ok(id, serde_json::json!({}))),
        )
            .into_response(),
        "tools/list" => {
            let tools = control_plane_tools();
            let resp = JsonRpcResponse::ok(id, serde_json::json!({ "tools": tools }));
            (StatusCode::OK, Json(resp)).into_response()
        }
        "tools/call" => {
            let params = req.params.unwrap_or(serde_json::Value::Null);
            let tool_name = params
                .get("name")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let arguments = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| serde_json::json!({}));

            let call_res = match tool_name {
                "animus_render_ui" => execute_render_ui(&state, arguments).await,
                "animus_control" => execute_control(&state, arguments).await,
                other => Err((
                    INVALID_PARAMS,
                    format!(
                        "unknown Control Plane tool '{other}'; only animus_render_ui and animus_control are permitted"
                    ),
                )),
            };

            match call_res {
                Ok(structured) => {
                    let text_json = serde_json::to_string(&structured).unwrap_or_default();
                    let resp = JsonRpcResponse::ok(
                        id,
                        serde_json::json!({
                            "content": [
                                { "type": "text", "text": text_json }
                            ],
                            "structuredContent": structured,
                            "isError": false
                        }),
                    );
                    (StatusCode::OK, Json(resp)).into_response()
                }
                Err((code, msg)) => {
                    let resp = JsonRpcResponse::err(id, code, msg);
                    (StatusCode::OK, Json(resp)).into_response()
                }
            }
        }
        other => (
            StatusCode::OK,
            Json(JsonRpcResponse::err(
                id,
                METHOD_NOT_FOUND,
                format!("MCP method not found: {other}"),
            )),
        )
            .into_response(),
    }
}

/// Handles `DELETE /mcp` to terminate an MCP Streamable HTTP session cleanly.
pub async fn handle_mcp_delete(
    State(state): State<Arc<DaemonState>>,
    headers: HeaderMap,
) -> StatusCode {
    if let Some(sid) = headers
        .get(MCP_SESSION_HEADER)
        .and_then(|v| v.to_str().ok())
    {
        state.mcp_sessions.write().await.remove(sid);
    }
    StatusCode::NO_CONTENT
}

async fn execute_render_ui(
    state: &Arc<DaemonState>,
    mut args: serde_json::Value,
) -> Result<serde_json::Value, (i32, String)> {
    let session_id = args
        .as_object_mut()
        .and_then(|m| m.remove("session_id"))
        .and_then(|v| v.as_str().map(ToString::to_string));

    let payload: RenderUiPayload = serde_json::from_value(args).map_err(|err| {
        (
            INVALID_PARAMS,
            format!("invalid animus_render_ui payload: {err}"),
        )
    })?;

    let (resolved_session, turn) = match state.mark_ui_emitted(session_id.as_deref()).await {
        Some((sid, turn)) => (sid, turn),
        None => {
            let sid = session_id.unwrap_or_else(|| "default".to_string());
            let sess = state.ensure_session(&sid).await;
            let _ = state.mark_ui_emitted(Some(&sess.session_id)).await;
            (sess.session_id, sess.turn)
        }
    };

    let artifact_ref: UiArtifactRef = match payload {
        RenderUiPayload::CardSchema { card } => {
            let summary = summarize_card(&card);
            let card_val =
                serde_json::to_value(&card).map_err(|e| (INTERNAL_ERROR, e.to_string()))?;
            let artifact_ref = state
                .artifacts
                .put_json(UiArtifactKind::CardSchema, &card_val, &summary)
                .map_err(|e| (INTERNAL_ERROR, e.to_string()))?;

            state.emit_event(DaemonStreamEvent::GenUiCard {
                session_id: resolved_session,
                turn,
                artifact_ref: artifact_ref.clone(),
                card,
            });
            artifact_ref
        }
        RenderUiPayload::HtmlWidget { widget } => {
            // Canonical validation enforces `ui://`, height bounds, `MAX_TIER2_HTML_BYTES`,
            // and offline Tier 2 HTML hygiene in a single place (`animus_protocol::genui`).
            widget
                .validate(state.config.genui.max_inline_height_px)
                .map_err(|err| {
                    (
                        INVALID_PARAMS,
                        format!("Tier 2 widget validation failed: {err}"),
                    )
                })?;

            let artifact_ref = match &widget {
                Tier2Widget::HtmlWidget { html, summary, .. } => {
                    // Persist raw HTML strictly out-of-band; NEVER return raw HTML to the model!
                    state
                        .artifacts
                        .put_html(html, summary)
                        .map_err(|e| (INTERNAL_ERROR, e.to_string()))?
                }
                Tier2Widget::UiTemplate {
                    title,
                    template_uri,
                    ..
                } => {
                    let widget_val = serde_json::to_value(&widget)
                        .map_err(|e| (INTERNAL_ERROR, e.to_string()))?;
                    let summary = format!("{title} ({template_uri})");
                    state
                        .artifacts
                        .put_json(UiArtifactKind::UiTemplate, &widget_val, &summary)
                        .map_err(|e| (INTERNAL_ERROR, e.to_string()))?
                }
            };

            state.emit_event(DaemonStreamEvent::GenUiWidget {
                session_id: resolved_session,
                turn,
                artifact_ref: artifact_ref.clone(),
                widget,
            });
            artifact_ref
        }
    };

    // Return ONLY UiArtifactRef { ui_artifact_id, summary, kind, content_sha256 } to the model.
    serde_json::to_value(&artifact_ref).map_err(|e| (INTERNAL_ERROR, e.to_string()))
}

async fn execute_control(
    state: &Arc<DaemonState>,
    args: serde_json::Value,
) -> Result<serde_json::Value, (i32, String)> {
    let action = args
        .get("action")
        .and_then(serde_json::Value::as_str)
        .ok_or((
            INVALID_PARAMS,
            "animus_control requires 'action'".to_string(),
        ))?;

    match action {
        "context_rollover" => {
            let old_session_id = args
                .get("session_id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("default")
                .to_string();
            let handoff_summary = args
                .get("handoff_summary")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("Context rollover requested by model.")
                .to_string();

            let old = state.ensure_session(&old_session_id).await;
            let new_sess = state
                .create_session(
                    None,
                    Some(old.genui_mode),
                    Some(old.cwd),
                    Some(old.session_id.clone()),
                    Some(handoff_summary.clone()),
                )
                .await;

            state.emit_event(DaemonStreamEvent::SessionRollover {
                old_session_id: old.session_id.clone(),
                new_session_id: new_sess.session_id.clone(),
                handoff_summary: handoff_summary.clone(),
            });

            Ok(serde_json::json!({
                "status": "rolled_over",
                "old_session_id": old.session_id,
                "new_session_id": new_sess.session_id,
                "handoff_summary": handoff_summary
            }))
        }
        "spawn_child_session" => {
            let parent_id = args
                .get("session_id")
                .and_then(serde_json::Value::as_str)
                .map(ToString::to_string);
            let child = state
                .create_session(
                    None,
                    Some(state.config.genui.mode),
                    None,
                    parent_id.clone(),
                    None,
                )
                .await;
            Ok(serde_json::json!({
                "status": "spawned",
                "parent_session_id": parent_id,
                "child_session_id": child.session_id
            }))
        }
        "request_approval" => {
            let task_id = args
                .get("task_id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("task-local")
                .to_string();
            let approval_action = args
                .get("approval_action")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("evolution.apply_diff")
                .to_string();
            let summary = args
                .get("handoff_summary")
                .or_else(|| args.get("prompt"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or("Guarded action requires human approval")
                .to_string();
            let diff = args
                .get("diff")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            let lane: ApprovalLane = args
                .get("lane")
                .cloned()
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or(ApprovalLane::Guarded);

            let record = state
                .create_approval(task_id, lane, approval_action, summary, diff, 600)
                .await
                .map_err(|e| (INTERNAL_ERROR, e.to_string()))?;

            Ok(serde_json::json!({
                "status": "pending_approval",
                "approval_id": record.challenge.approval_id,
                "diff_sha256": record.challenge.diff_sha256,
                "nonce": record.challenge.nonce,
                "expires_at": record.challenge.expires_at
            }))
        }
        other => Err((
            INVALID_PARAMS,
            format!("unsupported animus_control action '{other}'"),
        )),
    }
}

fn summarize_card(card: &CardSchema) -> String {
    if let Some(title) = &card.title {
        if !title.trim().is_empty() {
            return title.clone();
        }
    }
    for block in &card.blocks {
        if let animus_protocol::CardBlock::Summary { headline, .. } = block {
            if !headline.trim().is_empty() {
                return headline.clone();
            }
        }
    }
    format!("CardSchema ({} block(s))", card.blocks.len())
}
