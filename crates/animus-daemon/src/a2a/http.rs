use std::collections::BTreeMap;
use std::sync::Arc;

use animus_protocol::a2a::{error_codes, methods, A2A_HEADER_VERSION, A2A_WIRE_VERSION};
use animus_protocol::security::sha256_hex;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;

use super::card::build_agent_card;
use super::rpc::dispatch_a2a_operation;
use super::{a2a_error, internal_err, invalid_params, A2aDispatchOutcome};
use crate::state::DaemonState;

#[cfg(test)]
mod tests;
mod wire;

pub(crate) use wire::{
    apply_a2a_service_headers, build_a2a_sse_stream, extract_extensions, extract_version,
    http_json_response, infer_base_url,
};

use wire::{a2a_http_headers, http_a2a_error_response, parse_list_tasks_params};

enum HttpDispatchMode {
    Unary { cache_control: Option<&'static str> },
    Stream { allow_unary_fallback: bool },
}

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
            let mut resp = build_a2a_sse_stream(initial_events, live_rx, None).into_response();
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
        (HttpDispatchMode::Unary { .. }, A2aDispatchOutcome::Stream { .. })
        | (HttpDispatchMode::Stream { .. }, A2aDispatchOutcome::Unary { .. }) => {
            http_a2a_error_response(internal_err(format!(
                "unexpected outcome for A2A method '{method}'"
            )))
        }
    }
}

async fn dispatch_subscribe(
    state: &Arc<DaemonState>,
    headers: &HeaderMap,
    query: &BTreeMap<String, String>,
    task_id: &str,
) -> Response {
    if task_id.trim().is_empty() {
        return http_a2a_error_response(invalid_params("task id", "cannot be empty"));
    }
    dispatch_http_operation(
        state,
        headers,
        query,
        methods::SUBSCRIBE_TO_TASK,
        serde_json::json!({ "id": task_id }),
        HttpDispatchMode::Stream {
            allow_unary_fallback: false,
        },
    )
    .await
}

pub async fn get_agent_card(State(state): State<Arc<DaemonState>>, headers: HeaderMap) -> Response {
    let base_url = infer_base_url(&state, &headers);
    let cache_key = (base_url.clone(), false);
    let cached = state.agent_card_cache.read().await.get(&cache_key).cloned();

    let entry = match cached {
        Some(hit) => hit,
        None => {
            let card = match build_agent_card(&state, &base_url, false) {
                Ok(c) => c,
                Err(err) => return http_a2a_error_response(err),
            };
            let body_str = match serde_json::to_string(&card) {
                Ok(s) => s,
                Err(err) => return http_a2a_error_response(internal_err(err)),
            };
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

    let mut resp_headers = HeaderMap::new();
    if let Ok(val) = HeaderValue::from_str(&entry.etag) {
        resp_headers.insert(header::ETAG, val);
    }
    resp_headers.insert(
        A2A_HEADER_VERSION,
        HeaderValue::from_static(A2A_WIRE_VERSION),
    );

    if headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.trim() == entry.etag)
    {
        return (StatusCode::NOT_MODIFIED, resp_headers).into_response();
    }

    resp_headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    resp_headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=300"),
    );
    (StatusCode::OK, resp_headers, entry.body).into_response()
}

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

pub async fn get_tasks_http(
    State(state): State<Arc<DaemonState>>,
    headers: HeaderMap,
    Query(query): Query<BTreeMap<String, String>>,
) -> Response {
    dispatch_http_operation(
        &state,
        &headers,
        &query,
        methods::LIST_TASKS,
        parse_list_tasks_params(&query),
        HttpDispatchMode::Unary {
            cache_control: None,
        },
    )
    .await
}

pub async fn get_task_or_subscribe_http(
    State(state): State<Arc<DaemonState>>,
    Path(id_or_action): Path<String>,
    headers: HeaderMap,
    Query(query): Query<BTreeMap<String, String>>,
) -> Response {
    if let Some(task_id) = id_or_action.strip_suffix(":subscribe") {
        return dispatch_subscribe(&state, &headers, &query, task_id).await;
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

pub async fn post_task_action_http(
    State(state): State<Arc<DaemonState>>,
    Path(id_or_action): Path<String>,
    headers: HeaderMap,
    Query(query): Query<BTreeMap<String, String>>,
) -> Response {
    if let Some(task_id) = id_or_action.strip_suffix(":subscribe") {
        return dispatch_subscribe(&state, &headers, &query, task_id).await;
    }

    if let Some(task_id) = id_or_action.strip_suffix(":cancel") {
        if task_id.trim().is_empty() {
            return http_a2a_error_response(invalid_params("task id", "cannot be empty"));
        }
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
