//! Google A2A `v1.0.1` (`A2A-Version: 1.0`, ProtoJSON ADR-001) Server & Transport-Neutral Engine.
//!
//! Serves identical A2A v1.0.1 semantics across three bindings:
//! 1. Local JSON-RPC 2.0 (`POST /a2a`, PascalCase methods + SSE for streaming methods)
//! 2. Local HTTP+JSON+SSE (`application/a2a+json`, `/message:send`, `/message:stream`,
//!    `/tasks`, `/tasks/{id}`, `/tasks/{id}:cancel`, `GET` & `POST` `/tasks/{id}:subscribe`,
//!    `/extendedAgentCard`)
//! 3. Cloudflare Outbound Relay (`RelayFrame::A2aRequest` -> `A2aResponse` / `A2aStreamEvent` + `A2aStreamEnd`)

mod approvals;
mod card;
mod http;
mod rpc;
mod tasks;

use animus_protocol::a2a::{
    error_codes, extensions, A2aErrorInfo, A2aStructuredError, StreamResponse, Task, TaskState,
    A2A_WIRE_VERSION,
};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

pub use card::build_agent_card;
pub use http::{
    get_agent_card, get_extended_agent_card_http, get_task_or_subscribe_http, get_tasks_http,
    post_message_send_http, post_message_stream_http, post_task_action_http,
};
pub use rpc::{dispatch_a2a_operation, post_a2a_jsonrpc};

/// Outcome returned by [`dispatch_a2a_operation`] for both unary and streaming operations.
pub enum A2aDispatchOutcome {
    Unary {
        result: serde_json::Value,
        activated_extensions: Vec<String>,
    },
    Stream {
        initial_events: Vec<StreamResponse>,
        live_rx: Option<broadcast::Receiver<StreamResponse>>,
        activated_extensions: Vec<String>,
    },
}

/// Parameters for `ListTasks`.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListTasksParams {
    #[serde(default)]
    pub context_id: Option<String>,
    #[serde(default)]
    pub status: Option<TaskState>,
    #[serde(default)]
    pub page_size: Option<usize>,
    #[serde(default)]
    pub page_token: Option<String>,
    #[serde(default)]
    pub history_length: Option<i32>,
    #[serde(default)]
    pub include_artifacts: Option<bool>,
}

/// Response for `ListTasks` (`a2a.proto`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListTasksResponse {
    pub tasks: Vec<Task>,
    pub next_page_token: String,
    pub page_size: usize,
    pub total_size: usize,
}

/// Parameters for `GetTask`, `CancelTask`, and `SubscribeToTask`.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskIdParams {
    pub id: String,
    #[serde(default)]
    pub history_length: Option<i32>,
}

/// Validates `A2A-Version: 1.0` per A2A v1.0.1 Section 3.6.
///
/// Missing version defaults to `"0.3"` per specification and returns `VersionNotSupportedError` (`-32009`).
pub fn validate_a2a_version(version_opt: Option<&str>) -> Result<(), A2aStructuredError> {
    let raw = version_opt.map(str::trim).filter(|s| !s.is_empty());
    match raw {
        Some(A2A_WIRE_VERSION) => Ok(()),
        Some(other) => Err(a2a_error(
            error_codes::VERSION_NOT_SUPPORTED,
            400,
            "FAILED_PRECONDITION",
            &format!(
                "Unsupported A2A-Version '{other}'; only wire version '{A2A_WIRE_VERSION}' is supported"
            ),
            "VERSION_NOT_SUPPORTED",
            "a2a-protocol.org",
        )),
        None => Err(a2a_error(
            error_codes::VERSION_NOT_SUPPORTED,
            400,
            "FAILED_PRECONDITION",
            "Missing A2A-Version header (interpreted as '0.3' per A2A v1.0.1); send 'A2A-Version: 1.0'",
            "VERSION_NOT_SUPPORTED",
            "a2a-protocol.org",
        )),
    }
}

/// Parses requested `A2A-Extensions` header values and returns the subset supported by Animus.
pub fn negotiate_extensions(requested: &[String]) -> Vec<String> {
    const SUPPORTED: &[&str] = &[
        extensions::GENUI_V1,
        extensions::GUARDED_APPROVAL_V1,
        extensions::OPS_CONTROL_V1,
        crate::noema::NOEMA_FIELD_EXTENSION_URI,
        crate::noema::NOEMA_CIPHER_EXTENSION_URI,
    ];
    let mut active = Vec::new();
    for raw in requested {
        for part in raw.split(',') {
            let trimmed = part.trim();
            if SUPPORTED.contains(&trimmed) && !active.iter().any(|x| x == trimmed) {
                active.push(trimmed.to_string());
            }
        }
    }
    active
}

/// Returns `true` when `ev` closes an active A2A SSE / Relay stream (terminal or interrupted).
pub fn is_stream_closing_event(ev: &StreamResponse) -> bool {
    match ev {
        StreamResponse::Message(_) => true,
        StreamResponse::StatusUpdate(u) => {
            u.status.state.is_terminal() || u.status.state.is_interrupted()
        }
        StreamResponse::Task(t) => t.status.state.is_terminal() || t.status.state.is_interrupted(),
        StreamResponse::ArtifactUpdate(_) => false,
    }
}

/// Constructs a structured A2A v1.0.1 error carrying Google AIP `ErrorInfo` metadata.
pub fn a2a_error(
    code: i32,
    http_status: u16,
    status: &str,
    message: &str,
    reason: &str,
    domain: &str,
) -> A2aStructuredError {
    A2aStructuredError {
        code,
        http_status,
        status: status.to_string(),
        message: message.to_string(),
        details: vec![A2aErrorInfo::new(reason, domain)],
    }
}

pub(crate) fn invalid_params(context: &str, err: impl std::fmt::Display) -> A2aStructuredError {
    a2a_error(
        error_codes::INVALID_PARAMS,
        400,
        "INVALID_ARGUMENT",
        &format!("invalid {context}: {err}"),
        "INVALID_PARAMS",
        "a2a-protocol.org",
    )
}

pub(crate) fn task_not_found(id: &str) -> A2aStructuredError {
    a2a_error(
        error_codes::TASK_NOT_FOUND,
        404,
        "NOT_FOUND",
        &format!("Task '{id}' not found"),
        "TASK_NOT_FOUND",
        "a2a-protocol.org",
    )
}

pub(crate) fn internal_err(err: impl std::fmt::Display) -> A2aStructuredError {
    a2a_error(
        error_codes::INTERNAL_ERROR,
        500,
        "INTERNAL",
        &err.to_string(),
        "INTERNAL_ERROR",
        "animus.wiki",
    )
}
