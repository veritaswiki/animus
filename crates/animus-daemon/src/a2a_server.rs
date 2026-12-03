//! Google A2A `v1.0.1` (`A2A-Version: 1.0`, ProtoJSON ADR-001) Server & Transport-Neutral Engine.
//!
//! Serves identical A2A v1.0.1 semantics across three bindings:
//! 1. Local JSON-RPC 2.0 (`POST /a2a`, PascalCase methods + SSE for streaming methods)
//! 2. Local HTTP+JSON+SSE (`application/a2a+json`, `/message:send`, `/message:stream`,
//!    `/tasks`, `/tasks/{id}`, `/tasks/{id}:cancel`, `GET` & `POST` `/tasks/{id}:subscribe`,
//!    `/extendedAgentCard`)
//! 3. Cloudflare Outbound Relay (`RelayFrame::A2aRequest` -> `A2aResponse` / `A2aStreamEvent` + `A2aStreamEnd`)

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use animus_protocol::a2a::{
    error_codes, extensions, methods, A2aErrorInfo, A2aStructuredError, AgentCapabilities,
    AgentCard, AgentExtension, AgentInterface, AgentProvider, AgentSkill, Artifact,
    HttpAuthSecurityScheme, JsonRpcError, JsonRpcId, JsonRpcRequest, JsonRpcResponse, Message,
    Part, PartContent, Role, SecurityRequirement, SecurityScheme, SendMessageRequest,
    SendMessageResponse, StreamResponse, StringList, Task, TaskArtifactUpdateEvent, TaskState,
    TaskStatus, TaskStatusUpdateEvent, A2A_HEADER_EXTENSIONS, A2A_HEADER_VERSION, A2A_MEDIA_TYPE,
    A2A_WIRE_VERSION, JSON_RPC_VERSION,
};
use animus_protocol::security::sha256_hex;
use animus_protocol::{
    ApprovalLane, CardBlock, CardSchema, HubApprovalAttestation, KpiItem, KpiTone, Severity,
    ANIMUS_VERSION,
};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::Utc;
use futures_util::stream::{self, Stream};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::StreamExt;

use crate::ops::{execute_ops_action, OpsActionRequest};
use crate::state::{DaemonState, StoredA2aTask};

/// Builds a signed A2A v1.0.1 [`AgentCard`] advertising `JSONRPC` and `HTTP+JSON`
/// interfaces plus all three official Animus extensions (`genui/v1`, `guarded-approval/v1`, `ops-control/v1`).
pub fn build_agent_card(
    state: &DaemonState,
    base_url: &str,
    extended: bool,
) -> Result<AgentCard, A2aStructuredError> {
    let trimmed = base_url.trim_end_matches('/');
    let mut skills = vec![
        AgentSkill {
            id: "coding-session".to_string(),
            name: "ACP Coding & Self-Evolution Session".to_string(),
            description: "Executes tasks via isolated Antigravity ACP with FreeHand context engineering and Tier 1/2 GenUI output.".to_string(),
            tags: vec![
                "coding".to_string(),
                "acp".to_string(),
                "genui".to_string(),
                "harness".to_string(),
            ],
            examples: vec!["Analyze workspace tests and render status card".to_string()],
            input_modes: vec!["text/plain".to_string(), "application/json".to_string()],
            output_modes: vec![
                "text/plain".to_string(),
                extensions::MEDIA_TYPE_CARD.to_string(),
                "application/json".to_string(),
            ],
            security_requirements: Vec::new(),
        },
        AgentSkill {
            id: "ops-control".to_string(),
            name: "Harness Lifecycle & Deploy Control".to_string(),
            description: "Inspect daemon health, trigger channel-scoped deploy, restart daemon, or roll back release.".to_string(),
            tags: vec!["ops".to_string(), "deploy".to_string(), "rollback".to_string()],
            examples: vec!["ops.status".to_string()],
            input_modes: vec!["application/json".to_string()],
            output_modes: vec!["application/json".to_string(), "text/plain".to_string()],
            security_requirements: vec![SecurityRequirement {
                schemes: BTreeMap::from([(
                    "animusBearer".to_string(),
                    StringList {
                        list: vec!["ops:admin".to_string()],
                    },
                )]),
            }],
        },
    ];

    if extended {
        skills.push(AgentSkill {
            id: "guarded-approval".to_string(),
            name: "Guarded Diff & Evolution HITL Approval".to_string(),
            description: "Resume TASK_STATE_INPUT_REQUIRED challenges with cryptographically bound diffSha256 decisions.".to_string(),
            tags: vec!["approval".to_string(), "hitl".to_string(), "evolution".to_string()],
            examples: Vec::new(),
            input_modes: vec!["application/json".to_string()],
            output_modes: vec![
                extensions::MEDIA_TYPE_APPROVAL_CHALLENGE.to_string(),
                extensions::MEDIA_TYPE_CARD.to_string(),
            ],
            security_requirements: Vec::new(),
        });
    }

    let mut genui_params = BTreeMap::new();
    genui_params.insert(
        "tiers".to_string(),
        serde_json::json!(["card_schema", "ui_template", "html_widget"]),
    );
    genui_params.insert("maxInlineBytes".to_string(), serde_json::json!(65536));

    let mut ops_params = BTreeMap::new();
    ops_params.insert(
        "channel".to_string(),
        serde_json::json!(state.spec.channel.as_str()),
    );

    let jsonrpc_url = if trimmed.contains("/a2a/") || trimmed.ends_with("/a2a") {
        trimmed.to_string()
    } else {
        format!("{trimmed}/a2a")
    };

    let mut card = AgentCard {
        name: format!("{} ({})", state.config.a2a.agent_name, state.spec.channel),
        description: state.config.a2a.agent_description.clone(),
        supported_interfaces: vec![
            AgentInterface {
                url: jsonrpc_url,
                protocol_binding: "JSONRPC".to_string(),
                protocol_version: A2A_WIRE_VERSION.to_string(),
                tenant: Some(state.harness_id.clone()),
            },
            AgentInterface {
                url: trimmed.to_string(),
                protocol_binding: "HTTP+JSON".to_string(),
                protocol_version: A2A_WIRE_VERSION.to_string(),
                tenant: Some(state.harness_id.clone()),
            },
        ],
        provider: Some(AgentProvider {
            organization: "Animus Open Source".to_string(),
            url: "https://animus.wiki".to_string(),
        }),
        version: ANIMUS_VERSION.to_string(),
        documentation_url: Some("https://animus.wiki/docs/a2a".to_string()),
        icon_url: None,
        capabilities: AgentCapabilities {
            streaming: Some(true),
            push_notifications: Some(false),
            extended_agent_card: Some(true),
            extensions: vec![
                AgentExtension {
                    uri: extensions::GENUI_V1.to_string(),
                    description: Some(
                        "Tier 1 CardSchema & Tier 2 sandboxed UiArtifactRef rendering".to_string(),
                    ),
                    required: false,
                    params: genui_params,
                },
                AgentExtension {
                    uri: extensions::GUARDED_APPROVAL_V1.to_string(),
                    description: Some(
                        "Cryptographically bound HITL approval over TASK_STATE_INPUT_REQUIRED"
                            .to_string(),
                    ),
                    required: false,
                    params: BTreeMap::new(),
                },
                AgentExtension {
                    uri: extensions::OPS_CONTROL_V1.to_string(),
                    description: Some(
                        "Channel-isolated deploy/restart/rollback lifecycle control".to_string(),
                    ),
                    required: false,
                    params: ops_params,
                },
            ],
        },
        security_schemes: BTreeMap::from([(
            "animusBearer".to_string(),
            SecurityScheme::HttpAuth(HttpAuthSecurityScheme {
                description: Some(
                    "Short-lived Ed25519-signed Harness JWT or Cloudflare Access session"
                        .to_string(),
                ),
                scheme: "Bearer".to_string(),
                bearer_format: Some("JWT".to_string()),
            }),
        )]),
        security_requirements: vec![SecurityRequirement {
            schemes: BTreeMap::from([(
                "animusBearer".to_string(),
                StringList {
                    list: vec!["a2a:invoke".to_string()],
                },
            )]),
        }],
        default_input_modes: vec!["text/plain".to_string(), "application/json".to_string()],
        default_output_modes: vec![
            "text/plain".to_string(),
            "application/json".to_string(),
            extensions::MEDIA_TYPE_CARD.to_string(),
        ],
        skills,
        signatures: Vec::new(),
    };

    state.identity.sign_agent_card(&mut card).map_err(|e| {
        a2a_error(
            error_codes::INTERNAL_ERROR,
            500,
            "INTERNAL",
            &e.to_string(),
            "INTERNAL_ERROR",
            "animus.wiki",
        )
    })?;
    Ok(card)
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
            let req: SendMessageRequest = serde_json::from_value(params).map_err(|e| {
                a2a_error(
                    error_codes::INVALID_PARAMS,
                    400,
                    "INVALID_ARGUMENT",
                    &format!("invalid SendMessageRequest: {e}"),
                    "INVALID_PARAMS",
                    "a2a-protocol.org",
                )
            })?;
            let (resp, _events, _rx) = execute_send_message(state, req, false).await?;
            let val = serde_json::to_value(resp).map_err(internal_err)?;
            Ok(A2aDispatchOutcome::Unary {
                result: val,
                activated_extensions,
            })
        }
        methods::SEND_STREAMING_MESSAGE => {
            let req: SendMessageRequest = serde_json::from_value(params).map_err(|e| {
                a2a_error(
                    error_codes::INVALID_PARAMS,
                    400,
                    "INVALID_ARGUMENT",
                    &format!("invalid SendMessageRequest: {e}"),
                    "INVALID_PARAMS",
                    "a2a-protocol.org",
                )
            })?;
            let (_resp, initial_events, live_rx) = execute_send_message(state, req, true).await?;
            Ok(A2aDispatchOutcome::Stream {
                initial_events,
                live_rx,
                activated_extensions,
            })
        }
        methods::GET_TASK => {
            let p: TaskIdParams = serde_json::from_value(params).map_err(|e| {
                a2a_error(
                    error_codes::INVALID_PARAMS,
                    400,
                    "INVALID_ARGUMENT",
                    &format!("invalid GetTask params: {e}"),
                    "INVALID_PARAMS",
                    "a2a-protocol.org",
                )
            })?;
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
                serde_json::from_value(params).map_err(|e| {
                    a2a_error(
                        error_codes::INVALID_PARAMS,
                        400,
                        "INVALID_ARGUMENT",
                        &format!("invalid ListTasks params: {e}"),
                        "INVALID_PARAMS",
                        "a2a-protocol.org",
                    )
                })?
            };
            let list = list_tasks_impl(state, p).await;
            Ok(A2aDispatchOutcome::Unary {
                result: serde_json::to_value(list).map_err(internal_err)?,
                activated_extensions,
            })
        }
        methods::CANCEL_TASK => {
            let p: TaskIdParams = serde_json::from_value(params).map_err(|e| {
                a2a_error(
                    error_codes::INVALID_PARAMS,
                    400,
                    "INVALID_ARGUMENT",
                    &format!("invalid CancelTask params: {e}"),
                    "INVALID_PARAMS",
                    "a2a-protocol.org",
                )
            })?;
            let task = cancel_task_impl(state, &p.id).await?;
            Ok(A2aDispatchOutcome::Unary {
                result: serde_json::to_value(task).map_err(internal_err)?,
                activated_extensions,
            })
        }
        methods::SUBSCRIBE_TO_TASK => {
            let p: TaskIdParams = serde_json::from_value(params).map_err(|e| {
                a2a_error(
                    error_codes::INVALID_PARAMS,
                    400,
                    "INVALID_ARGUMENT",
                    &format!("invalid SubscribeToTask params: {e}"),
                    "INVALID_PARAMS",
                    "a2a-protocol.org",
                )
            })?;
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

async fn execute_send_message(
    state: &Arc<DaemonState>,
    req: SendMessageRequest,
    streaming: bool,
) -> Result<
    (
        SendMessageResponse,
        Vec<StreamResponse>,
        Option<broadcast::Receiver<StreamResponse>>,
    ),
    A2aStructuredError,
> {
    if req.message.parts.is_empty() {
        return Err(a2a_error(
            error_codes::INVALID_PARAMS,
            400,
            "INVALID_ARGUMENT",
            "Message.parts must be non-empty",
            "INVALID_PARAMS",
            "a2a-protocol.org",
        ));
    }

    let return_immediately = req
        .configuration
        .as_ref()
        .and_then(|c| c.return_immediately)
        .unwrap_or(false);
    let history_length = req.configuration.as_ref().and_then(|c| c.history_length);

    // Check if resuming an existing INPUT_REQUIRED task (guarded-approval/v1).
    if let Some(existing_task_id) = &req.message.task_id {
        if let Some(resumed) =
            try_resume_approval_task(state, existing_task_id, &req.message).await?
        {
            return Ok(resumed);
        }
    }

    let task_id = req
        .message
        .task_id
        .clone()
        .unwrap_or_else(|| format!("task-{}", uuid::Uuid::new_v4().simple()));
    let context_id = req
        .message
        .context_id
        .clone()
        .unwrap_or_else(|| format!("ctx-{}", uuid::Uuid::new_v4().simple()));

    // Check for ops-control/v1 structured command payload.
    if let Some(ops_req) = extract_ops_action_request(&req.message) {
        return execute_a2a_ops_task(state, task_id, context_id, req.message, ops_req).await;
    }

    // Check if message triggers a Guarded approval challenge (`TASK_STATE_INPUT_REQUIRED`).
    if let Some((action, summary, diff)) = extract_guarded_approval_trigger(&req.message) {
        return create_guarded_approval_task(
            state,
            task_id,
            context_id,
            req.message,
            action,
            summary,
            diff,
        )
        .await;
    }

    let prompt_text = extract_message_text(&req.message);
    let (stream_tx, _) = broadcast::channel(64);
    let now = Utc::now();

    let mut task = Task {
        id: task_id.clone(),
        context_id: Some(context_id.clone()),
        status: TaskStatus {
            state: TaskState::Submitted,
            message: None,
            timestamp: Some(now),
        },
        artifacts: Vec::new(),
        history: vec![req.message.clone()],
        metadata: req.metadata.clone(),
    };

    let mut events = vec![StreamResponse::Task(task.clone())];

    if return_immediately {
        task.status = TaskStatus {
            state: TaskState::Working,
            message: None,
            timestamp: Some(Utc::now()),
        };
        let working_ev = StreamResponse::StatusUpdate(TaskStatusUpdateEvent {
            task_id: task_id.clone(),
            context_id: context_id.clone(),
            status: task.status.clone(),
            metadata: None,
        });
        events.push(working_ev);

        let rx = if streaming {
            Some(stream_tx.subscribe())
        } else {
            None
        };
        let mut stored_task = task.clone();
        apply_history_length(&mut stored_task, history_length);
        state
            .insert_a2a_task(
                task_id,
                StoredA2aTask {
                    task,
                    events: events.clone(),
                    push_configs: Default::default(),
                    stream_tx,
                    updated_at: Utc::now(),
                },
            )
            .await;
        return Ok((SendMessageResponse::Task(stored_task), events, rx));
    }

    // Transition -> WORKING
    let working_status = TaskStatus {
        state: TaskState::Working,
        message: None,
        timestamp: Some(Utc::now()),
    };
    task.status = working_status.clone();
    events.push(StreamResponse::StatusUpdate(TaskStatusUpdateEvent {
        task_id: task_id.clone(),
        context_id: context_id.clone(),
        status: working_status,
        metadata: None,
    }));

    // Build Tier 1 GenUI CardSchema + text/plain fallback dual-Part Artifact
    let reply_summary = format!(
        "Harness '{}' (channel={}) processed: {}",
        state.harness_id, state.spec.channel, prompt_text
    );
    let card = CardSchema {
        schema_version: "1.0".to_string(),
        title: Some(format!("Animus ({})", state.spec.channel)),
        subtitle: Some(format!("Task {task_id}")),
        blocks: vec![
            CardBlock::Summary {
                headline: "A2A Turn Completed".to_string(),
                body: reply_summary.clone(),
                severity: Some(Severity::Success),
                badges: vec![
                    state.spec.channel.as_str().to_string(),
                    "a2a-1.0".to_string(),
                ],
            },
            CardBlock::KpiRow {
                items: vec![KpiItem {
                    label: "Channel".to_string(),
                    value: state.spec.channel.as_str().to_string(),
                    delta: None,
                    tone: KpiTone::Positive,
                }],
            },
        ],
    };

    let card_value = serde_json::to_value(&card).map_err(internal_err)?;
    let artifact = Artifact {
        artifact_id: format!("art-{}", uuid::Uuid::new_v4().simple()),
        name: Some("genui-card".to_string()),
        description: Some("Tier 1 CardSchema with text/plain fallback".to_string()),
        parts: vec![
            Part::data(card_value, extensions::MEDIA_TYPE_CARD),
            Part::text(reply_summary.clone()),
        ],
        metadata: None,
        extensions: vec![extensions::GENUI_V1.to_string()],
    };

    task.artifacts.push(artifact.clone());
    events.push(StreamResponse::ArtifactUpdate(TaskArtifactUpdateEvent {
        task_id: task_id.clone(),
        context_id: context_id.clone(),
        artifact,
        append: Some(false),
        last_chunk: Some(true),
        metadata: None,
    }));

    let agent_msg = Message {
        message_id: format!("msg-{}", uuid::Uuid::new_v4().simple()),
        context_id: Some(context_id.clone()),
        task_id: Some(task_id.clone()),
        role: Role::Agent,
        parts: vec![Part::text(reply_summary)],
        metadata: None,
        extensions: vec![extensions::GENUI_V1.to_string()],
        reference_task_ids: Vec::new(),
    };
    task.history.push(agent_msg.clone());
    let completed_status = TaskStatus {
        state: TaskState::Completed,
        message: Some(agent_msg),
        timestamp: Some(Utc::now()),
    };
    task.status = completed_status.clone();
    events.push(StreamResponse::StatusUpdate(TaskStatusUpdateEvent {
        task_id: task_id.clone(),
        context_id: context_id.clone(),
        status: completed_status,
        metadata: None,
    }));

    let mut returned_task = task.clone();
    apply_history_length(&mut returned_task, history_length);

    state
        .insert_a2a_task(
            task_id,
            StoredA2aTask {
                task,
                events: events.clone(),
                push_configs: Default::default(),
                stream_tx,
                updated_at: Utc::now(),
            },
        )
        .await;

    Ok((SendMessageResponse::Task(returned_task), events, None))
}

async fn create_guarded_approval_task(
    state: &Arc<DaemonState>,
    task_id: String,
    context_id: String,
    user_msg: Message,
    action: String,
    summary: String,
    diff: String,
) -> Result<
    (
        SendMessageResponse,
        Vec<StreamResponse>,
        Option<broadcast::Receiver<StreamResponse>>,
    ),
    A2aStructuredError,
> {
    let record = state
        .create_approval(
            task_id.clone(),
            ApprovalLane::Guarded,
            action,
            summary.clone(),
            &diff,
            600,
        )
        .await
        .map_err(|e| {
            a2a_error(
                error_codes::INTERNAL_ERROR,
                500,
                "INTERNAL",
                &e.to_string(),
                "INTERNAL_ERROR",
                "animus.wiki",
            )
        })?;

    let challenge_val = serde_json::to_value(&record.challenge).map_err(internal_err)?;
    let challenge_msg = Message {
        message_id: format!("msg-{}", uuid::Uuid::new_v4().simple()),
        context_id: Some(context_id.clone()),
        task_id: Some(task_id.clone()),
        role: Role::Agent,
        parts: vec![
            Part::data(challenge_val, extensions::MEDIA_TYPE_APPROVAL_CHALLENGE),
            Part::text(format!(
                "Approval required ({}): {}",
                record.challenge.approval_id, summary
            )),
        ],
        metadata: None,
        extensions: vec![extensions::GUARDED_APPROVAL_V1.to_string()],
        reference_task_ids: Vec::new(),
    };

    let status = TaskStatus {
        state: TaskState::InputRequired,
        message: Some(challenge_msg.clone()),
        timestamp: Some(Utc::now()),
    };

    let task = Task {
        id: task_id.clone(),
        context_id: Some(context_id.clone()),
        status: status.clone(),
        artifacts: Vec::new(),
        history: vec![user_msg, challenge_msg],
        metadata: None,
    };

    let events = vec![
        StreamResponse::Task(task.clone()),
        StreamResponse::StatusUpdate(TaskStatusUpdateEvent {
            task_id: task_id.clone(),
            context_id,
            status,
            metadata: None,
        }),
    ];

    let (stream_tx, _) = broadcast::channel(64);
    state
        .insert_a2a_task(
            task_id,
            StoredA2aTask {
                task: task.clone(),
                events: events.clone(),
                push_configs: Default::default(),
                stream_tx,
                updated_at: Utc::now(),
            },
        )
        .await;

    Ok((SendMessageResponse::Task(task), events, None))
}

async fn try_resume_approval_task(
    state: &Arc<DaemonState>,
    task_id: &str,
    msg: &Message,
) -> Result<
    Option<(
        SendMessageResponse,
        Vec<StreamResponse>,
        Option<broadcast::Receiver<StreamResponse>>,
    )>,
    A2aStructuredError,
> {
    let existing_state = {
        let tasks = state.a2a_tasks.read().await;
        tasks.get(task_id).map(|t| t.task.status.state)
    };
    if existing_state != Some(TaskState::InputRequired) {
        return Ok(None);
    }

    let decision_obj = msg.parts.iter().find_map(|p| match &p.content {
        PartContent::Data(v) if v.get("approvalId").is_some() => Some(v),
        _ => None,
    });
    let Some(dec) = decision_obj else {
        return Ok(None);
    };

    let attestation: Option<HubApprovalAttestation> = match dec.get("attestation") {
        None | Some(serde_json::Value::Null) => None,
        Some(v) => Some(serde_json::from_value(v.clone()).map_err(|err| {
            a2a_error(
                error_codes::APPROVAL_REQUIRED,
                403,
                "PERMISSION_DENIED",
                &format!("malformed Hub approval attestation: {err}"),
                "INVALID_ATTESTATION",
                "animus.wiki",
            )
        })?),
    };
    let approval_id = dec
        .get("approvalId")
        .and_then(serde_json::Value::as_str)
        .or_else(|| attestation.as_ref().map(|a| a.payload.approval_id.as_str()))
        .unwrap_or_default();
    let decision = dec
        .get("decision")
        .and_then(serde_json::Value::as_str)
        .or_else(|| attestation.as_ref().map(|a| a.payload.decision.as_str()))
        .unwrap_or_default();
    let diff_sha256 = dec
        .get("diffSha256")
        .and_then(serde_json::Value::as_str)
        .or_else(|| attestation.as_ref().map(|a| a.payload.diff_sha256.as_str()))
        .unwrap_or_default();
    let nonce = dec
        .get("nonce")
        .and_then(serde_json::Value::as_str)
        .or_else(|| attestation.as_ref().map(|a| a.payload.nonce.as_str()));
    let approver = dec
        .get("approverSub")
        .or_else(|| dec.get("approver"))
        .and_then(serde_json::Value::as_str)
        .or_else(|| {
            attestation
                .as_ref()
                .map(|a| a.payload.approver_sub.as_str())
        })
        .map(ToString::to_string)
        .or_else(|| Some("a2a-approver".to_string()));
    let reason = dec
        .get("reason")
        .and_then(serde_json::Value::as_str)
        .map(ToString::to_string);

    let record = state
        .decide_approval(
            approval_id,
            crate::state::ApprovalDecisionInput {
                decision,
                diff_sha256,
                nonce,
                approver,
                reason,
                attestation: attestation.as_ref(),
                require_attestation: state.config.a2a.enabled,
            },
        )
        .await
        .map_err(|e| {
            a2a_error(
                error_codes::APPROVAL_REQUIRED,
                403,
                "PERMISSION_DENIED",
                &e.to_string(),
                "APPROVAL_REQUIRED",
                "animus.wiki",
            )
        })?;

    let mut tasks = state.a2a_tasks.write().await;
    let stored = tasks
        .get_mut(task_id)
        .ok_or_else(|| task_not_found(task_id))?;
    let context_id = stored
        .task
        .context_id
        .clone()
        .unwrap_or_else(|| "ctx-default".to_string());
    stored.task.history.push(msg.clone());

    let mut new_events = Vec::new();
    let final_state = if record.status == crate::state::ApprovalStatus::Approved {
        let working = TaskStatus {
            state: TaskState::Working,
            message: None,
            timestamp: Some(Utc::now()),
        };
        let working_ev = StreamResponse::StatusUpdate(TaskStatusUpdateEvent {
            task_id: task_id.to_string(),
            context_id: context_id.clone(),
            status: working,
            metadata: None,
        });
        let _ = stored.stream_tx.send(working_ev.clone());
        stored.events.push(working_ev.clone());
        new_events.push(working_ev);
        TaskState::Completed
    } else {
        TaskState::Rejected
    };

    let summary_text = format!(
        "Approval '{}' resolved with state {:?}",
        record.challenge.approval_id, final_state
    );
    let agent_msg = Message {
        message_id: format!("msg-{}", uuid::Uuid::new_v4().simple()),
        context_id: Some(context_id.clone()),
        task_id: Some(task_id.to_string()),
        role: Role::Agent,
        parts: vec![Part::text(summary_text)],
        metadata: None,
        extensions: vec![extensions::GUARDED_APPROVAL_V1.to_string()],
        reference_task_ids: Vec::new(),
    };
    stored.task.history.push(agent_msg.clone());
    stored.task.status = TaskStatus {
        state: final_state,
        message: Some(agent_msg),
        timestamp: Some(Utc::now()),
    };
    stored.updated_at = Utc::now();

    let final_ev = StreamResponse::StatusUpdate(TaskStatusUpdateEvent {
        task_id: task_id.to_string(),
        context_id,
        status: stored.task.status.clone(),
        metadata: None,
    });
    let _ = stored.stream_tx.send(final_ev.clone());
    stored.events.push(final_ev.clone());
    new_events.push(final_ev);

    Ok(Some((
        SendMessageResponse::Task(stored.task.clone()),
        new_events,
        None,
    )))
}

async fn execute_a2a_ops_task(
    state: &Arc<DaemonState>,
    task_id: String,
    context_id: String,
    user_msg: Message,
    ops_req: OpsActionRequest,
) -> Result<
    (
        SendMessageResponse,
        Vec<StreamResponse>,
        Option<broadcast::Receiver<StreamResponse>>,
    ),
    A2aStructuredError,
> {
    let ops_result = execute_ops_action(state, ops_req).await;
    let (final_state, body_val, text_summary) = match ops_result {
        Ok(resp) => {
            let msg = resp.message.clone();
            let val = serde_json::to_value(resp).map_err(internal_err)?;
            (TaskState::Completed, val, msg)
        }
        Err(err) => {
            let msg = err.to_string();
            let val = serde_json::json!({ "accepted": false, "error": msg });
            (TaskState::Rejected, val, msg)
        }
    };

    let artifact = Artifact {
        artifact_id: format!("art-{}", uuid::Uuid::new_v4().simple()),
        name: Some("ops-result".to_string()),
        description: Some("Channel-isolated ops-control/v1 result".to_string()),
        parts: vec![
            Part::data(body_val, "application/json"),
            Part::text(text_summary.clone()),
        ],
        metadata: None,
        extensions: vec![extensions::OPS_CONTROL_V1.to_string()],
    };
    let agent_msg = Message {
        message_id: format!("msg-{}", uuid::Uuid::new_v4().simple()),
        context_id: Some(context_id.clone()),
        task_id: Some(task_id.clone()),
        role: Role::Agent,
        parts: vec![Part::text(text_summary)],
        metadata: None,
        extensions: vec![extensions::OPS_CONTROL_V1.to_string()],
        reference_task_ids: Vec::new(),
    };
    let status = TaskStatus {
        state: final_state,
        message: Some(agent_msg.clone()),
        timestamp: Some(Utc::now()),
    };
    let task = Task {
        id: task_id.clone(),
        context_id: Some(context_id.clone()),
        status: status.clone(),
        artifacts: vec![artifact.clone()],
        history: vec![user_msg, agent_msg],
        metadata: None,
    };
    let events = vec![
        StreamResponse::Task(task.clone()),
        StreamResponse::ArtifactUpdate(TaskArtifactUpdateEvent {
            task_id: task_id.clone(),
            context_id: context_id.clone(),
            artifact,
            append: Some(false),
            last_chunk: Some(true),
            metadata: None,
        }),
        StreamResponse::StatusUpdate(TaskStatusUpdateEvent {
            task_id: task_id.clone(),
            context_id,
            status,
            metadata: None,
        }),
    ];

    let (stream_tx, _) = broadcast::channel(64);
    state
        .insert_a2a_task(
            task_id,
            StoredA2aTask {
                task: task.clone(),
                events: events.clone(),
                push_configs: Default::default(),
                stream_tx,
                updated_at: Utc::now(),
            },
        )
        .await;

    Ok((SendMessageResponse::Task(task), events, None))
}

async fn get_task_impl(
    state: &Arc<DaemonState>,
    id: &str,
    history_length: Option<i32>,
) -> Result<Task, A2aStructuredError> {
    let tasks = state.a2a_tasks.read().await;
    let stored = tasks.get(id).ok_or_else(|| task_not_found(id))?;
    let mut task = stored.task.clone();
    apply_history_length(&mut task, history_length);
    Ok(task)
}

async fn list_tasks_impl(state: &Arc<DaemonState>, params: ListTasksParams) -> ListTasksResponse {
    let tasks = state.a2a_tasks.read().await;
    let mut matched: Vec<&StoredA2aTask> = tasks
        .values()
        .filter(|t| {
            if let Some(ctx) = &params.context_id {
                if t.task.context_id.as_deref() != Some(ctx.as_str()) {
                    return false;
                }
            }
            if let Some(st) = params.status {
                if t.task.status.state != st {
                    return false;
                }
            }
            true
        })
        .collect();
    matched.sort_by_key(|a| std::cmp::Reverse(a.updated_at));

    let total_size = matched.len();
    let offset = params
        .page_token
        .as_deref()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);
    let page_size = params.page_size.unwrap_or(50).clamp(1, 100);
    let include_artifacts = params.include_artifacts.unwrap_or(true);

    let slice: Vec<Task> = matched
        .into_iter()
        .skip(offset)
        .take(page_size)
        .map(|s| {
            let mut t = s.task.clone();
            apply_history_length(&mut t, params.history_length);
            if !include_artifacts {
                t.artifacts.clear();
            }
            t
        })
        .collect();

    let next_offset = offset + slice.len();
    let next_page_token = if next_offset < total_size {
        next_offset.to_string()
    } else {
        String::new()
    };

    ListTasksResponse {
        tasks: slice,
        next_page_token,
        page_size,
        total_size,
    }
}

async fn cancel_task_impl(state: &Arc<DaemonState>, id: &str) -> Result<Task, A2aStructuredError> {
    let mut tasks = state.a2a_tasks.write().await;
    let stored = tasks.get_mut(id).ok_or_else(|| task_not_found(id))?;
    if stored.task.status.state.is_terminal() {
        return Err(a2a_error(
            error_codes::TASK_NOT_CANCELABLE,
            400,
            "FAILED_PRECONDITION",
            &format!(
                "Task '{}' is already in terminal state {:?}",
                id, stored.task.status.state
            ),
            "TASK_NOT_CANCELABLE",
            "a2a-protocol.org",
        ));
    }

    stored.task.status = TaskStatus {
        state: TaskState::Canceled,
        message: None,
        timestamp: Some(Utc::now()),
    };
    stored.updated_at = Utc::now();

    let cancel_ev = StreamResponse::StatusUpdate(TaskStatusUpdateEvent {
        task_id: id.to_string(),
        context_id: stored
            .task
            .context_id
            .clone()
            .unwrap_or_else(|| "ctx-default".to_string()),
        status: stored.task.status.clone(),
        metadata: None,
    });
    stored.events.push(cancel_ev.clone());
    let _ = stored.stream_tx.send(cancel_ev);

    Ok(stored.task.clone())
}

async fn subscribe_to_task_impl(
    state: &Arc<DaemonState>,
    id: &str,
) -> Result<(Vec<StreamResponse>, broadcast::Receiver<StreamResponse>), A2aStructuredError> {
    let tasks = state.a2a_tasks.read().await;
    let stored = tasks.get(id).ok_or_else(|| task_not_found(id))?;
    if stored.task.status.state.is_terminal() {
        return Err(a2a_error(
            error_codes::UNSUPPORTED_OPERATION,
            400,
            "FAILED_PRECONDITION",
            &format!(
                "Cannot subscribe to terminal task '{}' ({:?})",
                id, stored.task.status.state
            ),
            "UNSUPPORTED_OPERATION",
            "a2a-protocol.org",
        ));
    }
    Ok((stored.events.clone(), stored.stream_tx.subscribe()))
}

// ============================================================================
// Axum HTTP Route Handlers
// ============================================================================

/// `GET /.well-known/agent-card.json`
pub async fn get_agent_card(State(state): State<Arc<DaemonState>>, headers: HeaderMap) -> Response {
    let base_url = infer_base_url(&state, &headers);
    let card = match build_agent_card(&state, &base_url, false) {
        Ok(c) => c,
        Err(err) => return http_a2a_error_response(err),
    };
    let body = serde_json::to_string(&card).unwrap_or_else(|_| "{}".to_string());
    let etag = format!("\"{}\"", &sha256_hex(body.as_bytes())[..16]);
    let etag_header = HeaderValue::from_str(&etag).ok();

    if let Some(if_none_match) = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
    {
        if if_none_match.trim() == etag {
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
    (StatusCode::OK, resp_headers, body).into_response()
}

/// `GET /extendedAgentCard` (HTTP+JSON binding)
pub async fn get_extended_agent_card_http(
    State(state): State<Arc<DaemonState>>,
    headers: HeaderMap,
    Query(query): Query<BTreeMap<String, String>>,
) -> Response {
    let version = extract_version(&headers, &query);
    let req_exts = extract_extensions(&headers);
    let base_url = infer_base_url(&state, &headers);

    match dispatch_a2a_operation(
        &state,
        &base_url,
        methods::GET_EXTENDED_AGENT_CARD,
        serde_json::json!({}),
        version.as_deref(),
        &req_exts,
    )
    .await
    {
        Ok(A2aDispatchOutcome::Unary {
            result,
            activated_extensions,
        }) => {
            let mut h = a2a_http_headers(&activated_extensions);
            h.insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("private, no-store"),
            );
            http_json_response(StatusCode::OK, h, &result)
        }
        Ok(A2aDispatchOutcome::Stream { .. }) => http_a2a_error_response(a2a_error(
            error_codes::INTERNAL_ERROR,
            500,
            "INTERNAL",
            "unexpected stream outcome",
            "INTERNAL_ERROR",
            "animus.wiki",
        )),
        Err(err) => http_a2a_error_response(err),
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

/// `POST /message:send` (HTTP+JSON binding, `application/a2a+json`).
pub async fn post_message_send_http(
    State(state): State<Arc<DaemonState>>,
    headers: HeaderMap,
    Query(query): Query<BTreeMap<String, String>>,
    Json(params): Json<serde_json::Value>,
) -> Response {
    let version = extract_version(&headers, &query);
    let req_exts = extract_extensions(&headers);
    let base_url = infer_base_url(&state, &headers);

    match dispatch_a2a_operation(
        &state,
        &base_url,
        methods::SEND_MESSAGE,
        params,
        version.as_deref(),
        &req_exts,
    )
    .await
    {
        Ok(A2aDispatchOutcome::Unary {
            result,
            activated_extensions,
        }) => http_json_response(
            StatusCode::OK,
            a2a_http_headers(&activated_extensions),
            &result,
        ),
        Ok(A2aDispatchOutcome::Stream { .. }) => http_a2a_error_response(a2a_error(
            error_codes::INTERNAL_ERROR,
            500,
            "INTERNAL",
            "unexpected stream outcome",
            "INTERNAL_ERROR",
            "animus.wiki",
        )),
        Err(err) => http_a2a_error_response(err),
    }
}

/// `POST /message:stream` (HTTP+JSON+SSE binding).
pub async fn post_message_stream_http(
    State(state): State<Arc<DaemonState>>,
    headers: HeaderMap,
    Query(query): Query<BTreeMap<String, String>>,
    Json(params): Json<serde_json::Value>,
) -> Response {
    let version = extract_version(&headers, &query);
    let req_exts = extract_extensions(&headers);
    let base_url = infer_base_url(&state, &headers);

    match dispatch_a2a_operation(
        &state,
        &base_url,
        methods::SEND_STREAMING_MESSAGE,
        params,
        version.as_deref(),
        &req_exts,
    )
    .await
    {
        Ok(A2aDispatchOutcome::Stream {
            initial_events,
            live_rx,
            activated_extensions,
        }) => {
            let sse = build_a2a_sse_stream(initial_events, live_rx, None);
            let mut resp = sse.into_response();
            apply_a2a_service_headers(resp.headers_mut(), &activated_extensions);
            resp
        }
        Ok(A2aDispatchOutcome::Unary {
            result,
            activated_extensions,
        }) => http_json_response(
            StatusCode::OK,
            a2a_http_headers(&activated_extensions),
            &result,
        ),
        Err(err) => http_a2a_error_response(err),
    }
}

/// `GET /tasks` (HTTP+JSON binding for `ListTasks`).
pub async fn get_tasks_http(
    State(state): State<Arc<DaemonState>>,
    headers: HeaderMap,
    Query(query): Query<BTreeMap<String, String>>,
) -> Response {
    let version = extract_version(&headers, &query);
    let req_exts = extract_extensions(&headers);
    let base_url = infer_base_url(&state, &headers);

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

    match dispatch_a2a_operation(
        &state,
        &base_url,
        methods::LIST_TASKS,
        serde_json::Value::Object(params),
        version.as_deref(),
        &req_exts,
    )
    .await
    {
        Ok(A2aDispatchOutcome::Unary {
            result,
            activated_extensions,
        }) => http_json_response(
            StatusCode::OK,
            a2a_http_headers(&activated_extensions),
            &result,
        ),
        Ok(A2aDispatchOutcome::Stream { .. }) => http_a2a_error_response(a2a_error(
            error_codes::INTERNAL_ERROR,
            500,
            "INTERNAL",
            "unexpected stream outcome",
            "INTERNAL_ERROR",
            "animus.wiki",
        )),
        Err(err) => http_a2a_error_response(err),
    }
}

/// Handles `GET /tasks/{id}` AND `GET /tasks/{id}:subscribe` cleanly under Axum 0.8 matchit rules.
pub async fn get_task_or_subscribe_http(
    State(state): State<Arc<DaemonState>>,
    Path(id_or_action): Path<String>,
    headers: HeaderMap,
    Query(query): Query<BTreeMap<String, String>>,
) -> Response {
    let version = extract_version(&headers, &query);
    let req_exts = extract_extensions(&headers);
    let base_url = infer_base_url(&state, &headers);

    if let Some(task_id) = id_or_action.strip_suffix(":subscribe") {
        return handle_subscribe_http(&state, &base_url, task_id, version.as_deref(), &req_exts)
            .await;
    }

    let history_length = query
        .get("historyLength")
        .and_then(|s| s.parse::<i32>().ok());
    let params = serde_json::json!({
        "id": id_or_action,
        "historyLength": history_length
    });
    match dispatch_a2a_operation(
        &state,
        &base_url,
        methods::GET_TASK,
        params,
        version.as_deref(),
        &req_exts,
    )
    .await
    {
        Ok(A2aDispatchOutcome::Unary {
            result,
            activated_extensions,
        }) => http_json_response(
            StatusCode::OK,
            a2a_http_headers(&activated_extensions),
            &result,
        ),
        Ok(A2aDispatchOutcome::Stream { .. }) => http_a2a_error_response(a2a_error(
            error_codes::INTERNAL_ERROR,
            500,
            "INTERNAL",
            "unexpected stream outcome",
            "INTERNAL_ERROR",
            "animus.wiki",
        )),
        Err(err) => http_a2a_error_response(err),
    }
}

/// Handles `POST /tasks/{id}:cancel` AND `POST /tasks/{id}:subscribe` (dual GET/POST tolerance per spec §1.3!).
pub async fn post_task_action_http(
    State(state): State<Arc<DaemonState>>,
    Path(id_or_action): Path<String>,
    headers: HeaderMap,
    Query(query): Query<BTreeMap<String, String>>,
) -> Response {
    let version = extract_version(&headers, &query);
    let req_exts = extract_extensions(&headers);
    let base_url = infer_base_url(&state, &headers);

    if let Some(task_id) = id_or_action.strip_suffix(":subscribe") {
        return handle_subscribe_http(&state, &base_url, task_id, version.as_deref(), &req_exts)
            .await;
    }

    if let Some(task_id) = id_or_action.strip_suffix(":cancel") {
        match dispatch_a2a_operation(
            &state,
            &base_url,
            methods::CANCEL_TASK,
            serde_json::json!({ "id": task_id }),
            version.as_deref(),
            &req_exts,
        )
        .await
        {
            Ok(A2aDispatchOutcome::Unary {
                result,
                activated_extensions,
            }) => http_json_response(
                StatusCode::OK,
                a2a_http_headers(&activated_extensions),
                &result,
            ),
            Ok(A2aDispatchOutcome::Stream { .. }) => http_a2a_error_response(a2a_error(
                error_codes::INTERNAL_ERROR,
                500,
                "INTERNAL",
                "unexpected stream outcome",
                "INTERNAL_ERROR",
                "animus.wiki",
            )),
            Err(err) => http_a2a_error_response(err),
        }
    } else {
        http_a2a_error_response(a2a_error(
            error_codes::METHOD_NOT_FOUND,
            404,
            "NOT_FOUND",
            &format!(
                "unknown task POST action '{id_or_action}'; expected ':cancel' or ':subscribe'"
            ),
            "METHOD_NOT_FOUND",
            "a2a-protocol.org",
        ))
    }
}

async fn handle_subscribe_http(
    state: &Arc<DaemonState>,
    base_url: &str,
    task_id: &str,
    version: Option<&str>,
    req_exts: &[String],
) -> Response {
    match dispatch_a2a_operation(
        state,
        base_url,
        methods::SUBSCRIBE_TO_TASK,
        serde_json::json!({ "id": task_id }),
        version,
        req_exts,
    )
    .await
    {
        Ok(A2aDispatchOutcome::Stream {
            initial_events,
            live_rx,
            activated_extensions,
        }) => {
            let sse = build_a2a_sse_stream(initial_events, live_rx, None);
            let mut resp = sse.into_response();
            apply_a2a_service_headers(resp.headers_mut(), &activated_extensions);
            resp
        }
        Ok(A2aDispatchOutcome::Unary { .. }) => http_a2a_error_response(a2a_error(
            error_codes::INTERNAL_ERROR,
            500,
            "INTERNAL",
            "unexpected unary outcome for SubscribeToTask",
            "INTERNAL_ERROR",
            "animus.wiki",
        )),
        Err(err) => http_a2a_error_response(err),
    }
}

// ============================================================================
// Helpers & Formatting
// ============================================================================

fn build_a2a_sse_stream(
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
            // Emit events inclusively through the first terminal/interrupted event, then close SSE.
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

fn a2a_http_headers(activated_extensions: &[String]) -> HeaderMap {
    let mut h = HeaderMap::new();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(A2A_MEDIA_TYPE),
    );
    apply_a2a_service_headers(&mut h, activated_extensions);
    h
}

fn apply_a2a_service_headers(headers: &mut HeaderMap, activated_extensions: &[String]) {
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

fn http_json_response<T: Serialize>(status: StatusCode, headers: HeaderMap, body: &T) -> Response {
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

fn extract_version(headers: &HeaderMap, query: &BTreeMap<String, String>) -> Option<String> {
    headers
        .get(A2A_HEADER_VERSION)
        .and_then(|v| v.to_str().ok())
        .map(ToString::to_string)
        .or_else(|| query.get(A2A_HEADER_VERSION).cloned())
}

fn extract_extensions(headers: &HeaderMap) -> Vec<String> {
    headers
        .get_all(A2A_HEADER_EXTENSIONS)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .map(ToString::to_string)
        .collect()
}

fn infer_base_url(state: &DaemonState, headers: &HeaderMap) -> String {
    if let Some(host) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) {
        return format!("http://{host}");
    }
    format!("http://{}", state.bind_addr)
}

fn extract_message_text(msg: &Message) -> String {
    let texts: Vec<&str> = msg
        .parts
        .iter()
        .filter_map(|p| match &p.content {
            PartContent::Text(t) => Some(t.as_str()),
            _ => None,
        })
        .collect();
    if !texts.is_empty() {
        texts.join("\n")
    } else {
        serde_json::to_string(&msg.parts).unwrap_or_default()
    }
}

fn extract_ops_action_request(msg: &Message) -> Option<OpsActionRequest> {
    msg.parts.iter().find_map(|p| match &p.content {
        PartContent::Data(v)
            if v.get("op")
                .and_then(|o| o.as_str())
                .is_some_and(|o| o.starts_with("ops.")) =>
        {
            serde_json::from_value::<OpsActionRequest>(v.clone()).ok()
        }
        _ => None,
    })
}

fn extract_guarded_approval_trigger(msg: &Message) -> Option<(String, String, String)> {
    msg.parts.iter().find_map(|p| match &p.content {
        PartContent::Data(v)
            if v.get("requireApproval")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false) =>
        {
            let action = v
                .get("action")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("evolution.apply_diff")
                .to_string();
            let summary = v
                .get("summary")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("Guarded change requires HITL approval")
                .to_string();
            let diff = v
                .get("diff")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .to_string();
            Some((action, summary, diff))
        }
        _ => None,
    })
}

fn apply_history_length(task: &mut Task, history_length: Option<i32>) {
    if let Some(len) = history_length {
        if len <= 0 {
            task.history.clear();
        } else {
            let keep = len as usize;
            if task.history.len() > keep {
                let start = task.history.len() - keep;
                task.history = task.history.split_off(start);
            }
        }
    }
}

fn task_not_found(id: &str) -> A2aStructuredError {
    a2a_error(
        error_codes::TASK_NOT_FOUND,
        404,
        "NOT_FOUND",
        &format!("Task '{id}' not found"),
        "TASK_NOT_FOUND",
        "a2a-protocol.org",
    )
}

fn internal_err(err: serde_json::Error) -> A2aStructuredError {
    a2a_error(
        error_codes::INTERNAL_ERROR,
        500,
        "INTERNAL",
        &err.to_string(),
        "INTERNAL_ERROR",
        "animus.wiki",
    )
}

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
