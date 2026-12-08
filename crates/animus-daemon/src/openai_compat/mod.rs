pub mod client;
pub mod tools;

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use animus_protocol::security::DEFAULT_VARLOCK_PLACEHOLDER_PREFIX;
use animus_protocol::{
    AcpPermissionPolicy, DaemonStreamEvent, OpenAiCompatConfig, OpenAiCompatRouteTarget,
    ENV_ANIMUS_OPENAI_API_KEY,
};
use tokio::sync::watch;

use crate::acp_external::ExternalTurnOutcome;
use crate::error::DaemonError;
use crate::openai_compat::client::{
    build_completions_url, build_http_client, send_chat_completion, ChatCompletionRequest,
    ChatMessage,
};
use crate::openai_compat::tools::{execute_workspace_tool, workspace_tool_definitions};
use crate::state::{DaemonState, TurnStreamTracker};

const MAX_HISTORY_MESSAGES: usize = 40;

#[derive(Debug, Clone, Default)]
pub struct OpenAiCompatTurnOptions {
    pub model_tier: Option<String>,
    pub model: Option<String>,
    pub reasoning_effort: Option<String>,
    pub permission_policy: Option<AcpPermissionPolicy>,
}

pub fn resolve_api_key(cfg: &OpenAiCompatConfig) -> Result<String, DaemonError> {
    if let Some(env_key) = env_non_empty(ENV_ANIMUS_OPENAI_API_KEY) {
        return Ok(env_key);
    }
    let env_name = cfg.api_key_env.trim();
    if !env_name.is_empty() {
        if let Some(val) = env_non_empty(env_name) {
            return Ok(val);
        }
    }
    let raw = cfg.api_key.trim();
    if raw.is_empty() {
        return Ok(String::new());
    }
    if raw.starts_with(DEFAULT_VARLOCK_PLACEHOLDER_PREFIX) {
        return Err(DaemonError::ServiceUnavailable(format!(
            "openai-compat api_key contains unresolved Varlock placeholder '{raw}'"
        )));
    }
    Ok(raw.to_string())
}

pub async fn execute_openai_compat_turn(
    state: &Arc<DaemonState>,
    session_id: &str,
    turn: u32,
    cwd: &str,
    prompt_text: &str,
    options: &OpenAiCompatTurnOptions,
) -> Result<ExternalTurnOutcome, DaemonError> {
    let cfg = state.current_config();
    let openai_cfg = &cfg.acp.openai_compat;
    if !openai_cfg.is_effectively_enabled() {
        return Err(DaemonError::ServiceUnavailable(
            "ACP provider 'openai-compat' is disabled in daemon config".to_string(),
        ));
    }

    let (session_tier, session_model, history_messages) =
        collect_session_context(state, session_id, turn).await;

    let effective_tier = options
        .model_tier
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(session_tier.as_deref());
    let effective_model = options
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(session_model.as_deref());

    let route = openai_cfg
        .resolve_route(
            effective_tier,
            effective_model,
            options.reasoning_effort.as_deref(),
        )
        .map_err(|err| DaemonError::BadRequest(err.to_string()))?;

    let endpoint = build_completions_url(&route.base_url)?;
    let http_client = build_http_client(openai_cfg.timeout_ms)?;
    let api_key = resolve_api_key(openai_cfg)?;
    let policy = options
        .permission_policy
        .unwrap_or(cfg.acp.permission_policy);

    let (cancel_tx, mut cancel_rx) = watch::channel(false);
    state
        .active_external_cancels
        .write()
        .await
        .insert(session_id.to_string(), cancel_tx);

    let result = run_tool_loop(
        state,
        session_id,
        turn,
        cwd,
        prompt_text,
        &route,
        &endpoint,
        &http_client,
        &api_key,
        openai_cfg.max_tool_steps,
        openai_cfg.max_response_bytes,
        policy,
        history_messages,
        &mut cancel_rx,
    )
    .await;

    state
        .active_external_cancels
        .write()
        .await
        .remove(session_id);

    result
}

#[allow(clippy::too_many_arguments)]
async fn run_tool_loop(
    state: &Arc<DaemonState>,
    session_id: &str,
    turn: u32,
    cwd: &str,
    prompt_text: &str,
    route: &OpenAiCompatRouteTarget,
    endpoint: &str,
    http_client: &reqwest::Client,
    api_key: &str,
    max_tool_steps: u32,
    max_response_bytes: usize,
    policy: AcpPermissionPolicy,
    history_messages: Vec<ChatMessage>,
    cancel_rx: &mut watch::Receiver<bool>,
) -> Result<ExternalTurnOutcome, DaemonError> {
    let turn_id = format!("{session_id}:turn-{turn}");
    let route_label = format_route_label(route);
    let started = Instant::now();

    state.emit_thinking_delta(
        session_id.to_string(),
        turn_id.clone(),
        Some(format!("Routing {route_label}…")),
        "",
        0,
    );

    let mut messages = Vec::new();
    if let Some(sys) = route.system_prompt.as_deref() {
        messages.push(ChatMessage {
            role: "system".to_string(),
            content: Some(sys.to_string()),
            tool_calls: None,
            tool_call_id: None,
        });
    }
    messages.extend(history_messages);
    messages.push(ChatMessage {
        role: "user".to_string(),
        content: Some(prompt_text.to_string()),
        tool_calls: None,
        tool_call_id: None,
    });

    let workspace_path = Path::new(cwd);
    let tools_schema = if !cwd.trim().is_empty() && workspace_path.is_dir() {
        workspace_tool_definitions()
    } else {
        Vec::new()
    };

    let mut tracker = TurnStreamTracker::new(session_id.to_string(), turn);
    let mut total_prompt_tokens: u64 = 0;
    let mut total_completion_tokens: u64 = 0;
    let mut final_text = String::new();
    let mut final_stop_reason = "end_turn".to_string();

    for step in 0..max_tool_steps {
        let payload = ChatCompletionRequest {
            model: route.model.clone(),
            messages: messages.clone(),
            tools: tools_schema.clone(),
            tool_choice: (!tools_schema.is_empty()).then(|| "auto".to_string()),
            reasoning_effort: route.reasoning_effort.clone(),
        };

        let response = send_chat_completion(
            http_client,
            endpoint,
            api_key,
            &payload,
            max_response_bytes,
            cancel_rx,
        )
        .await?;

        if let Some(usage) = response.usage {
            total_prompt_tokens = total_prompt_tokens.saturating_add(usage.prompt_tokens);
            total_completion_tokens =
                total_completion_tokens.saturating_add(usage.completion_tokens);
        }

        let Some(choice) = response.choices.into_iter().next() else {
            return Err(DaemonError::ServiceUnavailable(
                "openai-compat returned empty choices array".to_string(),
            ));
        };

        if let Some(reasoning) = choice
            .message
            .reasoning_content
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            tracker.on_thinking_chunk(state, Some(route_label.clone()), reasoning.to_string());
        }

        let tool_calls = choice.message.tool_calls.unwrap_or_default();
        if !tool_calls.is_empty() && !tools_schema.is_empty() {
            messages.push(ChatMessage {
                role: "assistant".to_string(),
                content: choice.message.content.clone(),
                tool_calls: Some(tool_calls.clone()),
                tool_call_id: None,
            });

            for tc in tool_calls {
                let raw_input = serde_json::from_str::<serde_json::Value>(&tc.function.arguments)
                    .unwrap_or_else(|_| serde_json::json!({ "raw": tc.function.arguments }));
                tracker.on_tool_call_started(
                    state,
                    tc.id.clone(),
                    tc.function.name.clone(),
                    Some(format!("{} (step {})", tc.function.name, step + 1)),
                    Some("running".to_string()),
                    Some(&raw_input),
                );

                let output = execute_workspace_tool(
                    workspace_path,
                    policy,
                    &tc.function.name,
                    &tc.function.arguments,
                    cancel_rx,
                )
                .await;

                let status_str = if output.ok { "completed" } else { "failed" };
                let raw_output = serde_json::json!({
                    "ok": output.ok,
                    "summary": output.summary,
                });
                tracker.on_tool_call_updated(
                    state,
                    &tc.id,
                    Some(status_str),
                    Some(&raw_output),
                    None,
                );

                messages.push(ChatMessage {
                    role: "tool".to_string(),
                    content: Some(output.content),
                    tool_calls: None,
                    tool_call_id: Some(tc.id),
                });
            }
            continue;
        }

        final_text = choice.message.content.unwrap_or_default();
        final_stop_reason = choice
            .finish_reason
            .unwrap_or_else(|| "end_turn".to_string());
        break;
    }

    if final_text.is_empty() && final_stop_reason == "end_turn" {
        final_stop_reason = "max_tool_steps".to_string();
    }

    let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    tracker.finish(state);
    state.emit_thinking_summary(
        session_id.to_string(),
        turn_id,
        format!("Completed via {route_label}"),
        elapsed_ms,
        0,
    );

    if !final_text.is_empty() {
        state.emit_event(DaemonStreamEvent::TextDelta {
            session_id: session_id.to_string(),
            turn,
            delta: final_text.clone(),
        });
    }

    update_openai_session_meter(
        state,
        session_id,
        turn,
        prompt_text,
        &final_text,
        total_prompt_tokens,
        total_completion_tokens,
    )
    .await;

    Ok(ExternalTurnOutcome {
        response_text: final_text,
        stop_reason: final_stop_reason,
    })
}

async fn collect_session_context(
    state: &DaemonState,
    session_id: &str,
    current_turn: u32,
) -> (Option<String>, Option<String>, Vec<ChatMessage>) {
    let sessions = state.sessions.read().await;
    let Some(sess) = sessions.get(session_id) else {
        return (None, None, Vec::new());
    };
    let history: Vec<ChatMessage> = sess
        .messages
        .iter()
        .filter(|m| m.turn < current_turn && matches!(m.role.as_str(), "user" | "assistant"))
        .rev()
        .take(MAX_HISTORY_MESSAGES)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .map(|m| ChatMessage {
            role: m.role.clone(),
            content: Some(m.text.clone()),
            tool_calls: None,
            tool_call_id: None,
        })
        .collect();
    (sess.model_tier.clone(), sess.model.clone(), history)
}

async fn update_openai_session_meter(
    state: &DaemonState,
    session_id: &str,
    turn: u32,
    prompt_text: &str,
    reply_text: &str,
    reported_prompt_tokens: u64,
    reported_completion_tokens: u64,
) {
    let input_tokens = if reported_prompt_tokens > 0 {
        reported_prompt_tokens
    } else {
        ((prompt_text.len() as u64).saturating_add(3) / 4).max(1)
    };
    let output_tokens = if reported_completion_tokens > 0 {
        reported_completion_tokens
    } else if reply_text.is_empty() {
        0
    } else {
        ((reply_text.len() as u64).saturating_add(3) / 4).max(1)
    };

    let mut sessions = state.sessions.write().await;
    if let Some(sess) = sessions.get_mut(session_id) {
        sess.meter.turn = turn;
        sess.meter.input_tokens = sess.meter.input_tokens.saturating_add(input_tokens);
        sess.meter.output_tokens = sess.meter.output_tokens.saturating_add(output_tokens);
        sess.meter.rollover_recommended = sess
            .meter
            .evaluate_rollover(
                state.current_config().memory.rollover_fallback_tokens,
                sess.consecutive_low_cache_turns,
            )
            .is_some();
        state.emit_event(DaemonStreamEvent::ContextMeterUpdated {
            meter: sess.meter.clone(),
        });
    }
}

fn format_route_label(route: &OpenAiCompatRouteTarget) -> String {
    let mut parts = Vec::new();
    if let Some(ref key) = route.route_key {
        parts.push(key.clone());
    }
    parts.push(route.model.clone());
    if let Some(ref effort) = route.reasoning_effort {
        parts.push(effort.clone());
    }
    format!("openai-compat [{}]", parts.join(" · "))
}

fn env_non_empty(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}
