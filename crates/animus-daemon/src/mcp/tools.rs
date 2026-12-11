use std::fmt::Display;
use std::sync::Arc;

use animus_protocol::a2a::error_codes::{INTERNAL_ERROR, INVALID_PARAMS};
use animus_protocol::genui::{
    CardSchema, RenderUiPayload, Tier2Widget, UiArtifactKind, UiArtifactRef,
};
use animus_protocol::{ApprovalLane, CardBlock, DaemonStreamEvent, RolloverReason};
use serde_json::{json, Value};

use crate::state::DaemonState;

pub(super) type ToolResult = Result<Value, (i32, String)>;

pub(super) fn arg_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str)
}

pub(super) fn arg_str_or<'a>(args: &'a Value, key: &str, default: &'a str) -> &'a str {
    arg_str(args, key).unwrap_or(default)
}

fn internal_err(err: impl Display) -> (i32, String) {
    (INTERNAL_ERROR, err.to_string())
}

pub(super) async fn execute_render_ui(state: &Arc<DaemonState>, mut args: Value) -> ToolResult {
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
            let card_val = serde_json::to_value(&card).map_err(internal_err)?;
            let artifact_ref = state
                .artifacts
                .put_json(UiArtifactKind::CardSchema, &card_val, &summary)
                .map_err(internal_err)?;

            state.emit_event(DaemonStreamEvent::GenUiCard {
                session_id: resolved_session,
                turn,
                artifact_ref: artifact_ref.clone(),
                card,
            });
            artifact_ref
        }
        RenderUiPayload::HtmlWidget { widget } => {
            widget
                .validate(state.current_config().genui.max_inline_height_px)
                .map_err(|err| {
                    (
                        INVALID_PARAMS,
                        format!("Tier 2 widget validation failed: {err}"),
                    )
                })?;

            let artifact_ref = match &widget {
                Tier2Widget::HtmlWidget { html, summary, .. } => state
                    .artifacts
                    .put_html(html, summary)
                    .map_err(internal_err)?,
                Tier2Widget::UiTemplate {
                    title,
                    template_uri,
                    ..
                } => {
                    let widget_val = serde_json::to_value(&widget).map_err(internal_err)?;
                    let summary = format!("{title} ({template_uri})");
                    state
                        .artifacts
                        .put_json(UiArtifactKind::UiTemplate, &widget_val, &summary)
                        .map_err(internal_err)?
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

    serde_json::to_value(&artifact_ref).map_err(internal_err)
}

pub(super) async fn execute_control(state: &Arc<DaemonState>, args: Value) -> ToolResult {
    let action = arg_str(&args, "action").ok_or_else(|| {
        (
            INVALID_PARAMS,
            "animus_control requires 'action'".to_string(),
        )
    })?;

    match action {
        "context_rollover" => {
            let old_session_id = arg_str_or(&args, "session_id", "default");
            let handoff_summary = arg_str_or(
                &args,
                "handoff_summary",
                "Context rollover requested by model.",
            )
            .to_string();

            let outcome = state
                .rollover_session(
                    old_session_id,
                    Some(handoff_summary),
                    RolloverReason::ModelAutonomous,
                    true,
                )
                .await
                .map_err(internal_err)?;

            Ok(json!({
                "status": "rolled_over",
                "old_session_id": outcome.old_session_id,
                "new_session_id": outcome.new_session.session_id,
                "handoff_summary": outcome.handoff_summary,
                "working_context_path": outcome.handoff.working_context_path.display().to_string()
            }))
        }
        "spawn_child_session" => {
            let parent_id = arg_str(&args, "session_id").map(ToString::to_string);
            let child = state
                .create_session(
                    None,
                    Some(state.current_config().genui.mode),
                    None,
                    parent_id.clone(),
                    None,
                )
                .await;
            Ok(json!({
                "status": "spawned",
                "parent_session_id": parent_id,
                "child_session_id": child.session_id
            }))
        }
        "request_approval" => {
            let task_id = arg_str_or(&args, "task_id", "task-local").to_string();
            let approval_action =
                arg_str_or(&args, "approval_action", "evolution.apply_diff").to_string();
            let summary = arg_str(&args, "handoff_summary")
                .or_else(|| arg_str(&args, "prompt"))
                .unwrap_or("Guarded action requires human approval")
                .to_string();
            let diff = arg_str_or(&args, "diff", "");
            let lane: ApprovalLane = args
                .get("lane")
                .cloned()
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or(ApprovalLane::Guarded);

            let record = state
                .create_approval(task_id, lane, approval_action, summary, diff, 600)
                .await
                .map_err(internal_err)?;

            Ok(json!({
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

pub(super) fn summarize_card(card: &CardSchema) -> String {
    if let Some(title) = card.title.as_deref().filter(|t| !t.trim().is_empty()) {
        return title.to_string();
    }
    for block in &card.blocks {
        if let CardBlock::Summary { headline, .. } = block {
            if !headline.trim().is_empty() {
                return headline.clone();
            }
        }
    }
    format!("CardSchema ({} block(s))", card.blocks.len())
}
