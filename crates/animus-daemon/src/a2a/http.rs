//! Axum HTTP+JSON+SSE routes (`application/a2a+json`) and SSE/header helpers for A2A v1.0.1.

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use animus_protocol::a2a::{
    error_codes, methods, A2aStructuredError, JsonRpcId, JsonRpcResponse, StreamResponse,
    A2A_HEADER_EXTENSIONS, A2A_HEADER_VERSION, A2A_MEDIA_TYPE, A2A_WIRE_VERSION,
};
use animus_protocol::security::sha256_hex;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures_util::stream::{self, Stream};
use serde::Serialize;
use tokio::sync::broadcast;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::StreamExt;

use super::card::build_agent_card;
use super::rpc::dispatch_a2a_operation;
use super::{a2a_error, internal_err, is_stream_closing_event, A2aDispatchOutcome};
use crate::state::DaemonState;

enum HttpDispatchMode {
    Unary { cache_control: Option<&'static str> },
    Stream { allow_unary_fallback: bool },
}

/// Unified HTTP+JSON+SSE dispatch helper consolidating version/extension negotiation,
/// `dispatch_a2a_operation`, media headers, SSE framing, and structured error mapping.
async fn dispatch_http_operation(
    state: &Arc<DaemonState>,
    headers: &HeaderMap,
    query: &BTreeMap<String, String>,
    method: &str,
    params: serde_json::Value,
    mode: HttpDispatchMode,
) -> Response {
    let version = extract_version(headers, query);
    let req_exts = extract_extensions(headers);
    let base_url = infer_base_url(state, headers);

    let outcome = match dispatch_a2a_operation(
        state,
        &base_url,
        method,
        params,
        version.as_deref(),
        &req_exts,
    )
    .await
    {
        Ok(outcome) => outcome,
        Err(err) => return http_a2a_error_response(err),
    };

    match (mode, outcome) {
        (
            HttpDispatchMode::Unary { cache_control },
            A2aDispatchOutcome::Unary {
                result,
                activated_extensions,
            },
        ) => {
            let mut h = a2a_http_headers(&activated_extensions);
            if let Some(cc) = cache_control {
                h.insert(header::CACHE_CONTROL, HeaderValue::from_static(cc));
            }
            http_json_response(StatusCode::OK, h, &result)
        }
        (
            HttpDispatchMode::Stream { .. },
            A2aDispatchOutcome::Stream {
                initial_events,
                live_rx,
                activated_extensions,
            },
        ) => {
            let sse = build_a2a_sse_stream(initial_events, live_rx, None);
            let mut resp = sse.into_response();
            apply_a2a_service_headers(resp.headers_mut(), &activated_extensions);
            resp
        }
        (
            HttpDispatchMode::Stream {
                allow_unary_fallback: true,
            },
            A2aDispatchOutcome::Unary {
                result,
                activated_extensions,
            },
        ) => http_json_response(
            StatusCode::OK,
            a2a_http_headers(&activated_extensions),
            &result,
        ),
        (HttpDispatchMode::Unary { .. }, A2aDispatchOutcome::Stream { .. }) => {
            http_a2a_error_response(internal_err(format!(
                "unexpected stream outcome for unary method '{method}'"
            )))
        }
        (HttpDispatchMode::Stream { .. }, A2aDispatchOutcome::Unary { .. }) => {
            http_a2a_error_response(internal_err(format!(
                "unexpected unary outcome for streaming method '{method}'"
            )))
        }
    }
}

/// `GET /.well-known/agent-card.json` (zero-copy cached JWS-signed card + ETag)
pub async fn get_agent_card(State(state): State<Arc<DaemonState>>, headers: HeaderMap) -> Response {
    let base_url = infer_base_url(&state, &headers);
    let cache_key = (base_url.clone(), false);

    let cached = {
        let guard = state.agent_card_cache.read().await;
        guard.get(&cache_key).cloned()
    };

    let entry = match cached {
        Some(hit) => hit,
        None => {
            let card = match build_agent_card(&state, &base_url, false) {
                Ok(c) => c,
                Err(err) => return http_a2a_error_response(err),
            };
            let body_str = serde_json::to_string(&card).unwrap_or_else(|_| "{}".to_string());
            let digest = sha256_hex(body_str.as_bytes());
            let etag = format!("\"{}\"", digest.get(..16).unwrap_or(digest.as_str()));
            let entry = crate::state::CachedAgentCard {
                body: axum::body::Bytes::from(body_str),
                etag,
            };
            let mut guard = state.agent_card_cache.write().await;
            if guard.len() >= crate::state::MAX_AGENT_CARD_CACHE_ENTRIES {
                guard.clear();
            }
            guard.insert(cache_key, entry.clone());
            entry
        }
    };

    let etag_header = HeaderValue::from_str(&entry.etag).ok();

    if let Some(if_none_match) = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
    {
        if if_none_match.trim() == entry.etag {
            let mut h = HeaderMap::new();
            if let Some(val) = etag_header {
                h.insert(header::ETAG, val);
            }
            h.insert(
                A2A_HEADER_VERSION,
                HeaderValue::from_static(A2A_WIRE_VERSION),
            );
            return (StatusCode::NOT_MODIFIED, h).into_response();
        }
    }

    let mut resp_headers = HeaderMap::new();
    resp_headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    resp_headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=300"),
    );
    if let Some(val) = etag_header {
        resp_headers.insert(header::ETAG, val);
    }
    resp_headers.insert(
        A2A_HEADER_VERSION,
        HeaderValue::from_static(A2A_WIRE_VERSION),
    );
    (StatusCode::OK, resp_headers, entry.body).into_response()
}

/// `GET /extendedAgentCard` (HTTP+JSON binding)
pub async fn get_extended_agent_card_http(
    State(state): State<Arc<DaemonState>>,
    headers: HeaderMap,
    Query(query): Query<BTreeMap<String, String>>,
) -> Response {
    dispatch_http_operation(
        &state,
        &headers,
        &query,
        methods::GET_EXTENDED_AGENT_CARD,
        serde_json::json!({}),
        HttpDispatchMode::Unary {
            cache_control: Some("private, no-store"),
        },
    )
    .await
}

/// `POST /message:send` (HTTP+JSON binding, `application/a2a+json`).
pub async fn post_message_send_http(
    State(state): State<Arc<DaemonState>>,
    headers: HeaderMap,
    Query(query): Query<BTreeMap<String, String>>,
    Json(params): Json<serde_json::Value>,
) -> Response {
    dispatch_http_operation(
        &state,
        &headers,
        &query,
        methods::SEND_MESSAGE,
        params,
        HttpDispatchMode::Unary {
            cache_control: None,
        },
    )
    .await
}

/// `POST /message:stream` (HTTP+JSON+SSE binding).
pub async fn post_message_stream_http(
    State(state): State<Arc<DaemonState>>,
    headers: HeaderMap,
    Query(query): Query<BTreeMap<String, String>>,
    Json(params): Json<serde_json::Value>,
) -> Response {
    dispatch_http_operation(
        &state,
        &headers,
        &query,
        methods::SEND_STREAMING_MESSAGE,
        params,
        HttpDispatchMode::Stream {
            allow_unary_fallback: true,
        },
    )
    .await
}

/// `GET /tasks` (HTTP+JSON binding for `ListTasks`).
pub async fn get_tasks_http(
    State(state): State<Arc<DaemonState>>,
    headers: HeaderMap,
    Query(query): Query<BTreeMap<String, String>>,
) -> Response {
    let mut params = serde_json::Map::new();
    if let Some(ctx) = query.get("contextId") {
        params.insert("contextId".to_string(), serde_json::json!(ctx));
    }
    if let Some(st) = query.get("status") {
        params.insert("status".to_string(), serde_json::json!(st));
    }
    if let Some(ps) = query.get("pageSize").and_then(|s| s.parse::<usize>().ok()) {
        params.insert("pageSize".to_string(), serde_json::json!(ps));
    }
    if let Some(pt) = query.get("pageToken") {
        params.insert("pageToken".to_string(), serde_json::json!(pt));
    }
    if let Some(hl) = query
        .get("historyLength")
        .and_then(|s| s.parse::<i32>().ok())
    {
        params.insert("historyLength".to_string(), serde_json::json!(hl));
    }
    if let Some(inc) = query
        .get("includeArtifacts")
        .and_then(|s| s.parse::<bool>().ok())
    {
        params.insert("includeArtifacts".to_string(), serde_json::json!(inc));
    }

    dispatch_http_operation(
        &state,
        &headers,
        &query,
        methods::LIST_TASKS,
        serde_json::Value::Object(params),
        HttpDispatchMode::Unary {
            cache_control: None,
        },
    )
    .await
}

/// Handles `GET /tasks/{id}` AND `GET /tasks/{id}:subscribe` cleanly under Axum 0.8 matchit rules.
pub async fn get_task_or_subscribe_http(
    State(state): State<Arc<DaemonState>>,
    Path(id_or_action): Path<String>,
    headers: HeaderMap,
    Query(query): Query<BTreeMap<String, String>>,
) -> Response {
    if let Some(task_id) = id_or_action.strip_suffix(":subscribe") {
        return dispatch_http_operation(
            &state,
            &headers,
            &query,
            methods::SUBSCRIBE_TO_TASK,
            serde_json::json!({ "id": task_id }),
            HttpDispatchMode::Stream {
                allow_unary_fallback: false,
            },
        )
        .await;
    }

    let history_length = query
        .get("historyLength")
        .and_then(|s| s.parse::<i32>().ok());
    dispatch_http_operation(
        &state,
        &headers,
        &query,
        methods::GET_TASK,
        serde_json::json!({
            "id": id_or_action,
            "historyLength": history_length
        }),
        HttpDispatchMode::Unary {
            cache_control: None,
        },
    )
    .await
}

/// Handles `POST /tasks/{id}:cancel` AND `POST /tasks/{id}:subscribe` (dual GET/POST tolerance per spec §1.3!).
pub async fn post_task_action_http(
    State(state): State<Arc<DaemonState>>,
    Path(id_or_action): Path<String>,
    headers: HeaderMap,
    Query(query): Query<BTreeMap<String, String>>,
) -> Response {
    if let Some(task_id) = id_or_action.strip_suffix(":subscribe") {
        return dispatch_http_operation(
            &state,
            &headers,
            &query,
            methods::SUBSCRIBE_TO_TASK,
            serde_json::json!({ "id": task_id }),
            HttpDispatchMode::Stream {
                allow_unary_fallback: false,
            },
        )
        .await;
    }

    if let Some(task_id) = id_or_action.strip_suffix(":cancel") {
        return dispatch_http_operation(
            &state,
            &headers,
            &query,
            methods::CANCEL_TASK,
            serde_json::json!({ "id": task_id }),
            HttpDispatchMode::Unary {
                cache_control: None,
            },
        )
        .await;
    }

    http_a2a_error_response(a2a_error(
        error_codes::METHOD_NOT_FOUND,
        404,
        "NOT_FOUND",
        &format!("unknown task POST action '{id_or_action}'; expected ':cancel' or ':subscribe'"),
        "METHOD_NOT_FOUND",
        "a2a-protocol.org",
    ))
}

pub(crate) fn build_a2a_sse_stream(
    initial_events: Vec<StreamResponse>,
    live_rx: Option<broadcast::Receiver<StreamResponse>>,
    jsonrpc_id: Option<JsonRpcId>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let terminated = initial_events.iter().any(is_stream_closing_event);
    let rpc_id_init = jsonrpc_id.clone();

    let init_stream = stream::iter(
        initial_events
            .into_iter()
            .map(move |ev| Ok::<Event, Infallible>(encode_sse_event(&ev, rpc_id_init.as_ref()))),
    );

    let live_stream = async_stream_or_empty(if terminated { None } else { live_rx }, jsonrpc_id);

    Sse::new(init_stream.chain(live_stream)).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("keepalive"),
    )
}

fn async_stream_or_empty(
    live_rx: Option<broadcast::Receiver<StreamResponse>>,
    jsonrpc_id: Option<JsonRpcId>,
) -> futures_util::stream::BoxStream<'static, Result<Event, Infallible>> {
    match live_rx {
        Some(rx) => {
            let s = stream::unfold(
                (BroadcastStream::new(rx), false, jsonrpc_id),
                |(mut stream, done, rpc_id)| async move {
                    if done {
                        return None;
                    }
                    while let Some(item) = stream.next().await {
                        if let Ok(ev) = item {
                            let closing = is_stream_closing_event(&ev);
                            let sse_ev = encode_sse_event(&ev, rpc_id.as_ref());
                            return Some((Ok(sse_ev), (stream, closing, rpc_id)));
                        }
                    }
                    None
                },
            );
            Box::pin(s)
        }
        None => Box::pin(stream::empty()),
    }
}

fn encode_sse_event(ev: &StreamResponse, jsonrpc_id: Option<&JsonRpcId>) -> Event {
    let data = match jsonrpc_id {
        Some(id) => {
            let val = serde_json::to_value(ev).unwrap_or(serde_json::Value::Null);
            let resp = JsonRpcResponse::ok(id.clone(), val);
            serde_json::to_string(&resp).unwrap_or_else(|_| "{}".to_string())
        }
        None => serde_json::to_string(ev).unwrap_or_else(|_| "{}".to_string()),
    };
    Event::default().data(data)
}

fn a2a_http_headers(activated_extensions: &[String]) -> HeaderMap {
    let mut h = HeaderMap::new();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(A2A_MEDIA_TYPE),
    );
    apply_a2a_service_headers(&mut h, activated_extensions);
    h
}

pub(crate) fn apply_a2a_service_headers(headers: &mut HeaderMap, activated_extensions: &[String]) {
    headers.insert(
        A2A_HEADER_VERSION,
        HeaderValue::from_static(A2A_WIRE_VERSION),
    );
    if !activated_extensions.is_empty() {
        if let Ok(val) = HeaderValue::from_str(&activated_extensions.join(",")) {
            headers.insert(A2A_HEADER_EXTENSIONS, val);
        }
    }
}

pub(crate) fn http_json_response<T: Serialize>(
    status: StatusCode,
    headers: HeaderMap,
    body: &T,
) -> Response {
    match serde_json::to_string(body) {
        Ok(encoded) => (status, headers, encoded).into_response(),
        Err(err) => {
            tracing::error!(error = %err, "failed to serialize A2A response payload");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                headers,
                r#"{"error":{"code":500,"status":"INTERNAL","message":"JSON serialization failure"}}"#,
            )
                .into_response()
        }
    }
}

fn http_a2a_error_response(err: A2aStructuredError) -> Response {
    let status = StatusCode::from_u16(err.http_status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let body = serde_json::json!({
        "error": {
            "code": err.http_status,
            "status": err.status,
            "message": err.message,
            "details": err.details,
        }
    });
    let mut h = HeaderMap::new();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(A2A_MEDIA_TYPE),
    );
    h.insert(
        A2A_HEADER_VERSION,
        HeaderValue::from_static(A2A_WIRE_VERSION),
    );
    http_json_response(status, h, &body)
}

pub(crate) fn extract_version(
    headers: &HeaderMap,
    query: &BTreeMap<String, String>,
) -> Option<String> {
    headers
        .get(A2A_HEADER_VERSION)
        .and_then(|v| v.to_str().ok())
        .map(ToString::to_string)
        .or_else(|| query.get(A2A_HEADER_VERSION).cloned())
}

pub(crate) fn extract_extensions(headers: &HeaderMap) -> Vec<String> {
    headers
        .get_all(A2A_HEADER_EXTENSIONS)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .map(ToString::to_string)
        .collect()
}

pub(crate) fn infer_base_url(state: &DaemonState, headers: &HeaderMap) -> String {
    if let Some(host) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) {
        return format!("http://{host}");
    }
    format!("http://{}", state.bind_addr)
}
