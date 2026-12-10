use std::collections::BTreeMap;
use std::convert::Infallible;
use std::time::Duration;

use animus_protocol::a2a::{
    A2aStructuredError, JsonRpcId, JsonRpcResponse, StreamResponse, A2A_HEADER_EXTENSIONS,
    A2A_HEADER_VERSION, A2A_MEDIA_TYPE, A2A_WIRE_VERSION,
};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use futures_util::stream::{self, Stream};
use serde::Serialize;
use tokio::sync::broadcast;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::StreamExt;

use super::super::is_stream_closing_event;
use crate::state::DaemonState;

pub(super) fn parse_list_tasks_params(query: &BTreeMap<String, String>) -> serde_json::Value {
    let mut params = serde_json::Map::new();
    for key in ["contextId", "status", "pageToken"] {
        if let Some(val) = query.get(key) {
            params.insert(key.to_string(), serde_json::json!(val));
        }
    }
    if let Some(ps) = query.get("pageSize").and_then(|s| s.parse::<usize>().ok()) {
        params.insert("pageSize".to_string(), serde_json::json!(ps));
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
    serde_json::Value::Object(params)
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
        Some(rx) => Box::pin(stream::unfold(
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
        )),
        None => Box::pin(stream::empty()),
    }
}

pub(super) fn encode_sse_event(ev: &StreamResponse, jsonrpc_id: Option<&JsonRpcId>) -> Event {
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

pub(super) fn a2a_http_headers(activated_extensions: &[String]) -> HeaderMap {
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

pub(super) fn http_a2a_error_response(err: A2aStructuredError) -> Response {
    let status = StatusCode::from_u16(err.http_status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let body = serde_json::json!({
        "error": {
            "code": err.http_status,
            "status": err.status,
            "message": err.message,
            "details": err.details,
        }
    });
    http_json_response(status, a2a_http_headers(&[]), &body)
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

pub(super) fn is_valid_host_header(host: &str) -> bool {
    !host.is_empty()
        && !host.chars().any(|c| {
            c.is_ascii_control() || c.is_whitespace() || matches!(c, '/' | '?' | '#' | '@' | '\\')
        })
}

pub(crate) fn infer_base_url(state: &DaemonState, headers: &HeaderMap) -> String {
    if let Some(host) = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|h| is_valid_host_header(h))
    {
        return format!("http://{host}");
    }
    format!("http://{}", state.bind_addr)
}
