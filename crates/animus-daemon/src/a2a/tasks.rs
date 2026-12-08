//! Core A2A v1.0.1 task lifecycle engine (`SendMessage`, `GetTask`, `ListTasks`, `CancelTask`,
//! `SubscribeToTask`, and `ops-control/v1` task execution).

use std::sync::Arc;

use animus_protocol::a2a::{
    error_codes, extensions, A2aStructuredError, Artifact, Message, Part, PartContent, Role,
    SendMessageRequest, SendMessageResponse, StreamResponse, Task, TaskArtifactUpdateEvent,
    TaskState, TaskStatus, TaskStatusUpdateEvent,
};
use animus_protocol::{
    AcpProviderKind, CardBlock, CardSchema, KpiItem, KpiTone, MeshControlAction,
    MeshDispatchRequest, Severity,
};
use chrono::Utc;
use tokio::sync::broadcast;

use super::approvals::{
    create_guarded_approval_task, extract_guarded_approval_trigger, try_resume_approval_task,
};
use super::{a2a_error, internal_err, task_not_found, ListTasksParams, ListTasksResponse};
use crate::error::DaemonError;
use crate::mesh_dispatch::dispatch_local_mesh;
use crate::ops::{execute_ops_action, OpsActionRequest};
use crate::state::{DaemonState, StoredA2aTask};

/// Combined response + initial stream events + optional live subscription produced by task creation.
pub(crate) type SendMessageOutcome = (
    SendMessageResponse,
    Vec<StreamResponse>,
    Option<broadcast::Receiver<StreamResponse>>,
);

pub(crate) async fn execute_send_message(
    state: &Arc<DaemonState>,
    req: SendMessageRequest,
    streaming: bool,
) -> Result<SendMessageOutcome, A2aStructuredError> {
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

    // Check for Project NOEMA relay-blind envelope or control operations (`noema.*`).
    if let Some(noema_outcome) =
        crate::noema::try_handle_a2a_noema_send_message(state, &req).await?
    {
        return Ok(noema_outcome);
    }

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
    const A2A_TASK_STREAM_CAPACITY: usize = 64;
    let (stream_tx, _) = broadcast::channel(A2A_TASK_STREAM_CAPACITY);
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

    let explicit_provider = extract_a2a_provider(&req)?;
    let target_provider =
        explicit_provider.unwrap_or_else(|| state.current_config().acp.default_provider);
    let mesh_req = MeshDispatchRequest {
        target_host_id: state.mesh.local_host_id().to_string(),
        target_provider,
        target_agent_id: extract_a2a_meta_str(&req, &["targetAgentId", "target_agent_id"]),
        session_id: Some(context_id.clone()),
        action: MeshControlAction::Prompt,
        prompt: Some(prompt_text.clone()),
        cwd: extract_a2a_meta_str(&req, &["cwd"]),
        metadata: req.metadata.clone().unwrap_or_default(),
    };

    let (reply_summary, maybe_card) = match dispatch_local_mesh(state, mesh_req, false).await {
        Ok(resp) => (
            resp.reply.unwrap_or_default(),
            resp.genui_cards.into_iter().next(),
        ),
        Err(DaemonError::ServiceUnavailable(_))
            if explicit_provider.is_none()
                && target_provider == AcpProviderKind::Antigravity
                && state.acp_pool.is_none() =>
        {
            let outcome = crate::acp_session::execute_session_prompt_turn(
                state,
                &context_id,
                1,
                "",
                target_provider,
                None,
                &prompt_text,
            )
            .await
            .map_err(daemon_err_to_a2a)?;
            (outcome.response_text, None)
        }
        Err(err) => return Err(daemon_err_to_a2a(err)),
    };

    let card = maybe_card.unwrap_or_else(|| CardSchema {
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
    });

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

async fn execute_a2a_ops_task(
    state: &Arc<DaemonState>,
    task_id: String,
    context_id: String,
    user_msg: Message,
    ops_req: OpsActionRequest,
) -> Result<SendMessageOutcome, A2aStructuredError> {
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

pub(crate) async fn get_task_impl(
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

pub(crate) async fn list_tasks_impl(
    state: &Arc<DaemonState>,
    params: ListTasksParams,
) -> ListTasksResponse {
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

pub(crate) async fn cancel_task_impl(
    state: &Arc<DaemonState>,
    id: &str,
) -> Result<Task, A2aStructuredError> {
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

pub(crate) async fn subscribe_to_task_impl(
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

fn extract_a2a_meta_str(req: &SendMessageRequest, keys: &[&str]) -> Option<String> {
    for map in [req.metadata.as_ref(), req.message.metadata.as_ref()]
        .into_iter()
        .flatten()
    {
        for key in keys {
            if let Some(val) = map
                .get(*key)
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                return Some(val.to_string());
            }
        }
    }
    None
}

fn extract_a2a_provider(
    req: &SendMessageRequest,
) -> Result<Option<AcpProviderKind>, A2aStructuredError> {
    let Some(raw) = extract_a2a_meta_str(req, &["targetProvider", "target_provider", "provider"])
    else {
        return Ok(None);
    };
    AcpProviderKind::parse(&raw).map(Some).map_err(|e| {
        a2a_error(
            error_codes::INVALID_PARAMS,
            400,
            "INVALID_ARGUMENT",
            &e.to_string(),
            "INVALID_PARAMS",
            "a2a-protocol.org",
        )
    })
}

fn daemon_err_to_a2a(err: DaemonError) -> A2aStructuredError {
    let msg = err.to_string();
    match err {
        DaemonError::BadRequest(_) | DaemonError::Protocol(_) => a2a_error(
            error_codes::INVALID_PARAMS,
            400,
            "INVALID_ARGUMENT",
            &msg,
            "INVALID_PARAMS",
            "a2a-protocol.org",
        ),
        DaemonError::NotFound(_) => a2a_error(
            error_codes::TASK_NOT_FOUND,
            404,
            "NOT_FOUND",
            &msg,
            "TASK_NOT_FOUND",
            "a2a-protocol.org",
        ),
        DaemonError::Forbidden(_) | DaemonError::SecurityViolation(_) => a2a_error(
            error_codes::APPROVAL_REQUIRED,
            403,
            "PERMISSION_DENIED",
            &msg,
            "PERMISSION_DENIED",
            "animus.wiki",
        ),
        DaemonError::ServiceUnavailable(_) => a2a_error(
            -32000,
            503,
            "UNAVAILABLE",
            &msg,
            "UNAVAILABLE",
            "animus.wiki",
        ),
        other => internal_err(other),
    }
}
