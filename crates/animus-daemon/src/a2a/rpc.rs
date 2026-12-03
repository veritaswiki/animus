//! Transport-neutral A2A v1.0.1 operation dispatcher and JSON-RPC 2.0 (`POST /a2a`) handler.

use std::collections::BTreeMap;
use std::sync::Arc;

use animus_protocol::a2a::{
    error_codes, methods, A2aStructuredError, JsonRpcError, JsonRpcId, JsonRpcRequest,
    JsonRpcResponse, SendMessageRequest, A2A_HEADER_VERSION, A2A_WIRE_VERSION, JSON_RPC_VERSION,
};
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;

use super::card::build_agent_card;
use super::http::{
    apply_a2a_service_headers, build_a2a_sse_stream, extract_extensions, extract_version,
    http_json_response, infer_base_url,
};
use super::tasks::{
    cancel_task_impl, execute_send_message, get_task_impl, list_tasks_impl, subscribe_to_task_impl,
};
use super::{
    a2a_error, internal_err, invalid_params, negotiate_extensions, validate_a2a_version,
    A2aDispatchOutcome, ListTasksParams, TaskIdParams,
};
use crate::state::DaemonState;

/// Transport-neutral A2A v1.0.1 dispatcher shared by JSON-RPC `/a2a`, HTTP+JSON routes,
/// and Cloudflare Outbound Relay `RelayFrame::A2aRequest`.
pub async fn dispatch_a2a_operation(
    state: &Arc<DaemonState>,
    base_url: &str,
    method: &str,
    params: serde_json::Value,
    a2a_version: Option<&str>,
    requested_extensions: &[String],
) -> Result<A2aDispatchOutcome, A2aStructuredError> {
    validate_a2a_version(a2a_version)?;
    let activated_extensions = negotiate_extensions(requested_extensions);

    match method {
        methods::SEND_MESSAGE => {
            let req: SendMessageRequest =
                serde_json::from_value(params).map_err(|e| invalid_params("SendMessageRequest", e))?;
            let (resp, _events, _rx) = execute_send_message(state, req, false).await?;
            let val = serde_json::to_value(resp).map_err(internal_err)?;
            Ok(A2aDispatchOutcome::Unary {
                result: val,
                activated_extensions,
            })
        }
        methods::SEND_STREAMING_MESSAGE => {
            let req: SendMessageRequest =
                serde_json::from_value(params).map_err(|e| invalid_params("SendMessageRequest", e))?;
            let (_resp, initial_events, live_rx) = execute_send_message(state, req, true).await?;
            Ok(A2aDispatchOutcome::Stream {
                initial_events,
                live_rx,
                activated_extensions,
            })
        }
        methods::GET_TASK => {
            let p: TaskIdParams =
                serde_json::from_value(params).map_err(|e| invalid_params("GetTask params", e))?;
            let task = get_task_impl(state, &p.id, p.history_length).await?;
            Ok(A2aDispatchOutcome::Unary {
                result: serde_json::to_value(task).map_err(internal_err)?,
                activated_extensions,
            })
        }
        methods::LIST_TASKS => {
            let p: ListTasksParams = if params.is_null() {
                ListTasksParams::default()
            } else {
                serde_json::from_value(params)
                    .map_err(|e| invalid_params("ListTasks params", e))?
            };
            let list = list_tasks_impl(state, p).await;
            Ok(A2aDispatchOutcome::Unary {
                result: serde_json::to_value(list).map_err(internal_err)?,
                activated_extensions,
            })
        }
        methods::CANCEL_TASK => {
            let p: TaskIdParams = serde_json::from_value(params)
                .map_err(|e| invalid_params("CancelTask params", e))?;
            let task = cancel_task_impl(state, &p.id).await?;
            Ok(A2aDispatchOutcome::Unary {
                result: serde_json::to_value(task).map_err(internal_err)?,
                activated_extensions,
            })
        }
        methods::SUBSCRIBE_TO_TASK => {
            let p: TaskIdParams = serde_json::from_value(params)
                .map_err(|e| invalid_params("SubscribeToTask params", e))?;
            let (initial_events, live_rx) = subscribe_to_task_impl(state, &p.id).await?;
            Ok(A2aDispatchOutcome::Stream {
                initial_events,
                live_rx: Some(live_rx),
                activated_extensions,
            })
        }
        methods::GET_EXTENDED_AGENT_CARD => {
            let card = build_agent_card(state, base_url, true)?;
            Ok(A2aDispatchOutcome::Unary {
                result: serde_json::to_value(card).map_err(internal_err)?,
                activated_extensions,
            })
        }
        methods::CREATE_TASK_PUSH_NOTIFICATION_CONFIG
        | methods::GET_TASK_PUSH_NOTIFICATION_CONFIG
        | methods::LIST_TASK_PUSH_NOTIFICATION_CONFIGS
        | methods::DELETE_TASK_PUSH_NOTIFICATION_CONFIG => Err(a2a_error(
            error_codes::PUSH_NOTIFICATION_NOT_SUPPORTED,
            400,
            "FAILED_PRECONDITION",
            "Push notifications are disabled on this Animus harness (capabilities.pushNotifications=false)",
            "PUSH_NOTIFICATION_NOT_SUPPORTED",
            "a2a-protocol.org",
        )),
        deprecated
            if matches!(
                deprecated,
                "message/send"
                    | "message/stream"
                    | "tasks/get"
                    | "tasks/cancel"
                    | "tasks/resubscribe"
            ) =>
        {
            Err(a2a_error(
                error_codes::METHOD_NOT_FOUND,
                404,
                "UNIMPLEMENTED",
                &format!(
                    "Deprecated A2A v0.3 method '{deprecated}' is not supported; use A2A v1.0.1 PascalCase methods (e.g. SendMessage, SendStreamingMessage, GetTask, CancelTask, SubscribeToTask)"
                ),
                "METHOD_NOT_FOUND",
                "a2a-protocol.org",
            ))
        }
        other => Err(a2a_error(
            error_codes::METHOD_NOT_FOUND,
            404,
            "UNIMPLEMENTED",
            &format!("A2A method not found: {other}"),
            "METHOD_NOT_FOUND",
            "a2a-protocol.org",
        )),
    }
}

/// `POST /a2a` — Google A2A v1.0.1 JSON-RPC 2.0 endpoint (unary JSON + SSE for streaming methods).
pub async fn post_a2a_jsonrpc(
    State(state): State<Arc<DaemonState>>,
    headers: HeaderMap,
    Query(query): Query<BTreeMap<String, String>>,
    Json(rpc): Json<JsonRpcRequest>,
) -> Response {
    let id = rpc.id.clone().unwrap_or(JsonRpcId::Null);
    if rpc.jsonrpc != JSON_RPC_VERSION {
        return jsonrpc_error_response(
            id,
            a2a_error(
                error_codes::INVALID_REQUEST,
                400,
                "INVALID_ARGUMENT",
                "jsonrpc must be '2.0'",
                "INVALID_REQUEST",
                "a2a-protocol.org",
            ),
        );
    }

    let version = extract_version(&headers, &query);
    let req_exts = extract_extensions(&headers);
    let base_url = infer_base_url(&state, &headers);
    let params = rpc.params.unwrap_or(serde_json::Value::Null);

    match dispatch_a2a_operation(
        &state,
        &base_url,
        &rpc.method,
        params,
        version.as_deref(),
        &req_exts,
    )
    .await
    {
        Ok(A2aDispatchOutcome::Unary {
            result,
            activated_extensions,
        }) => {
            let mut h = HeaderMap::new();
            h.insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/json"),
            );
            apply_a2a_service_headers(&mut h, &activated_extensions);
            let resp = JsonRpcResponse::ok(id, result);
            http_json_response(StatusCode::OK, h, &resp)
        }
        Ok(A2aDispatchOutcome::Stream {
            initial_events,
            live_rx,
            activated_extensions,
        }) => {
            let sse = build_a2a_sse_stream(initial_events, live_rx, Some(id));
            let mut resp = sse.into_response();
            apply_a2a_service_headers(resp.headers_mut(), &activated_extensions);
            resp
        }
        Err(err) => jsonrpc_error_response(id, err),
    }
}

fn jsonrpc_error_response(id: JsonRpcId, err: A2aStructuredError) -> Response {
    let body = JsonRpcResponse {
        jsonrpc: JSON_RPC_VERSION.to_string(),
        id,
        result: None,
        error: Some(JsonRpcError {
            code: err.code,
            message: err.message,
            data: if err.details.is_empty() {
                None
            } else {
                Some(serde_json::to_value(&err.details).unwrap_or(serde_json::Value::Null))
            },
        }),
    };
    let mut h = HeaderMap::new();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    h.insert(
        A2A_HEADER_VERSION,
        HeaderValue::from_static(A2A_WIRE_VERSION),
    );
    http_json_response(StatusCode::OK, h, &body)
}
