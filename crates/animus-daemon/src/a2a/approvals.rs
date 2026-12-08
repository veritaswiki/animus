//! Guarded HITL approval flows (`guarded-approval/v1`) over A2A `TASK_STATE_INPUT_REQUIRED`.

use std::sync::Arc;

use animus_protocol::a2a::{
    error_codes, extensions, A2aStructuredError, Message, Part, PartContent, Role,
    SendMessageResponse, StreamResponse, Task, TaskState, TaskStatus, TaskStatusUpdateEvent,
};
use animus_protocol::{ApprovalLane, HubApprovalAttestation};
use chrono::Utc;
use tokio::sync::broadcast;

use super::tasks::SendMessageOutcome;
use super::{a2a_error, internal_err, task_not_found};
use crate::state::{ApprovalDecisionInput, ApprovalStatus, DaemonState, StoredA2aTask};

pub(crate) fn extract_guarded_approval_trigger(msg: &Message) -> Option<(String, String, String)> {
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

pub(crate) async fn create_guarded_approval_task(
    state: &Arc<DaemonState>,
    task_id: String,
    context_id: String,
    user_msg: Message,
    action: String,
    summary: String,
    diff: String,
) -> Result<SendMessageOutcome, A2aStructuredError> {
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
        .map_err(internal_err)?;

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

pub(crate) async fn try_resume_approval_task(
    state: &Arc<DaemonState>,
    task_id: &str,
    msg: &Message,
) -> Result<Option<SendMessageOutcome>, A2aStructuredError> {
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
        .or_else(|| dec.get("approverId"))
        .or_else(|| dec.get("approver_id"))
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
            ApprovalDecisionInput {
                decision,
                diff_sha256,
                nonce,
                approver,
                reason,
                attestation: attestation.as_ref(),
                require_attestation: state.current_config().a2a.enabled
                    || state.has_approval_peers().await,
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
    let final_state = if record.status == ApprovalStatus::Approved {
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
