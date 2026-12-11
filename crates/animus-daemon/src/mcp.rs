mod schema;
mod tools;

#[cfg(test)]
mod mcp_test;

use std::sync::Arc;

use animus_protocol::a2a::error_codes::{INVALID_PARAMS, METHOD_NOT_FOUND};
use animus_protocol::{JsonRpcId, JsonRpcRequest, JsonRpcResponse, ANIMUS_VERSION};
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};

use crate::state::DaemonState;

pub use schema::{
    control_plane_tools, estimate_schema_tokens, ControlPlaneToolDescriptor,
    MAX_CONTROL_PLANE_SCHEMA_TOKENS, MCP_PROTOCOL_VERSION, MCP_SESSION_HEADER,
};

pub async fn handle_mcp_post(
    State(state): State<Arc<DaemonState>>,
    headers: HeaderMap,
    Json(req): Json<JsonRpcRequest>,
) -> Response {
    if !state.current_config().mcp.control_plane_enabled {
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

    if req.id.is_none() || req.method.starts_with("notifications/") {
        return StatusCode::ACCEPTED.into_response();
    }

    let id = req.id.unwrap_or(JsonRpcId::Null);
    match req.method.as_str() {
        "initialize" => {
            let sid = session_header(&headers)
                .map(ToString::to_string)
                .unwrap_or_else(|| format!("mcp-{}", uuid::Uuid::new_v4().simple()));
            state.register_mcp_session(sid.clone()).await;

            let mut out_headers = HeaderMap::new();
            if let Ok(val) = HeaderValue::from_str(&sid) {
                out_headers.insert(MCP_SESSION_HEADER, val);
            }

            let resp = JsonRpcResponse::ok(
                id,
                json!({
                    "protocolVersion": MCP_PROTOCOL_VERSION,
                    "capabilities": { "tools": { "listChanged": false } },
                    "serverInfo": {
                        "name": "animus-control-plane",
                        "version": ANIMUS_VERSION
                    }
                }),
            );
            (StatusCode::OK, out_headers, Json(resp)).into_response()
        }
        "ping" => json_ok(id, json!({})),
        "tools/list" => json_ok(id, json!({ "tools": control_plane_tools() })),
        "tools/call" => {
            let params = req.params.unwrap_or(Value::Null);
            let tool_name = tools::arg_str_or(&params, "name", "");
            let arguments = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));

            let call_res = match tool_name {
                "animus_render_ui" => tools::execute_render_ui(&state, arguments).await,
                "animus_control" => tools::execute_control(&state, arguments).await,
                other => Err((
                    INVALID_PARAMS,
                    format!(
                        "unknown Control Plane tool '{other}'; only animus_render_ui and animus_control are permitted"
                    ),
                )),
            };

            match call_res {
                Ok(structured) => json_ok(id, format_tool_result(structured)),
                Err((code, msg)) => json_err(id, code, msg),
            }
        }
        other => json_err(
            id,
            METHOD_NOT_FOUND,
            format!("MCP method not found: {other}"),
        ),
    }
}

pub async fn handle_mcp_delete(
    State(state): State<Arc<DaemonState>>,
    headers: HeaderMap,
) -> StatusCode {
    if let Some(sid) = session_header(&headers) {
        state.mcp_sessions.write().await.remove(sid);
    }
    StatusCode::NO_CONTENT
}

fn session_header(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(MCP_SESSION_HEADER)
        .and_then(|v| v.to_str().ok())
}

fn format_tool_result(structured: Value) -> Value {
    let text_json = serde_json::to_string(&structured).unwrap_or_default();
    json!({
        "content": [{ "type": "text", "text": text_json }],
        "structuredContent": structured,
        "isError": false
    })
}

fn json_ok(id: JsonRpcId, value: Value) -> Response {
    (StatusCode::OK, Json(JsonRpcResponse::ok(id, value))).into_response()
}

fn json_err(id: JsonRpcId, code: i32, msg: impl Into<String>) -> Response {
    (StatusCode::OK, Json(JsonRpcResponse::err(id, code, msg))).into_response()
}
