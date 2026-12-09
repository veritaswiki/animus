pub mod client;
pub mod mcp_bridge;
pub mod tools;

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use animus_core::ai_memory::{
    build_identity_slot, compile_session_frame, render_static_prefix_text,
};
use animus_core::mcp_gateway::McpGatewayRegistry;
use animus_protocol::normalize_lexical_path;
use animus_protocol::security::{truncate_utf8_bytes, DEFAULT_VARLOCK_PLACEHOLDER_PREFIX};
use animus_protocol::{
    AcpPermissionPolicy, ApprovalLane, AttributionVerdict, DaemonStreamEvent, EvolutionProposal,
    GeneComponent, OpenAiCompatConfig, OpenAiCompatRouteTarget, ToolActivityStep,
    ENV_ANIMUS_OPENAI_API_KEY,
};
use chrono::Utc;
use tokio::sync::watch;

use crate::acp_external::ExternalTurnOutcome;
use crate::error::DaemonError;
use crate::openai_compat::client::{
    build_completions_url, build_http_client, send_chat_completion_stream, ChatCompletionRequest,
    ChatMessage, StreamEvent,
};
use crate::openai_compat::mcp_bridge::{
    build_mcp_gateway_registry, execute_mcp_call_tool, MCP_CALL_TOOL_NAME,
};
use crate::openai_compat::tools::{
    execute_workspace_tool, tool_requires_approval, workspace_tool_definitions, ToolExecutionOutput,
};
use crate::state::{
    classify_tool_category, ApprovalStatus, DaemonState, OpsAuditEntry, TurnStreamTracker,
};

const MAX_HISTORY_MESSAGES: usize = 40;

#[derive(Debug, Clone, Default)]
pub struct OpenAiCompatTurnOptions {
    pub model_tier: Option<String>,
    pub model: Option<String>,
    pub reasoning_effort: Option<String>,
    pub permission_policy: Option<AcpPermissionPolicy>,
}

fn trim_non_empty(v: Option<&str>) -> Option<&str> {
    v.map(str::trim).filter(|s| !s.is_empty())
}

fn chat_msg(role: &str, content: Option<String>) -> ChatMessage {
    ChatMessage {
        role: role.to_string(),
        content,
        tool_calls: None,
        tool_call_id: None,
    }
}

pub fn resolve_api_key(cfg: &OpenAiCompatConfig) -> Result<String, DaemonError> {
    if let Some(env_key) = env_non_empty(ENV_ANIMUS_OPENAI_API_KEY) {
        return Ok(env_key);
    }
    if let Some(val) = trim_non_empty(Some(&cfg.api_key_env)).and_then(env_non_empty) {
        return Ok(val);
    }
    let raw = cfg.api_key.trim();
    if raw.starts_with(DEFAULT_VARLOCK_PLACEHOLDER_PREFIX) {
        return Err(DaemonError::ServiceUnavailable(format!(
            "openai-compat api_key contains unresolved Varlock placeholder '{raw}'"
        )));
    }
    Ok(raw.to_string())
}

pub async fn build_deterministic_system_prompt(
    state: &DaemonState,
    session_id: &str,
    cwd: &str,
    route_system_prompt: Option<&str>,
) -> (Option<String>, String) {
    let norm_cwd = trim_non_empty(Some(cwd))
        .map(|c| normalize_lexical_path(Path::new(c)).display().to_string())
        .unwrap_or_default();
    let handoff_goal = state
        .sessions
        .read()
        .await
        .get(session_id)
        .and_then(|s| s.handoff_summary.clone());
    let identity = build_identity_slot(
        "id-kernel-k2",
        format!("channel={} workspace={norm_cwd}", state.spec.channel),
        100,
        None,
    );
    let max_bytes = state.current_config().memory.always_on_max_bytes;
    let (prefix_block, prefix_hash) = match compile_session_frame(
        vec![identity],
        handoff_goal.as_deref(),
        &[],
        Vec::new(),
        max_bytes,
    ) {
        Ok(frame) => (render_static_prefix_text(&frame), frame.prefix_hash),
        Err(_) => (String::new(), String::new()),
    };
    if !prefix_hash.is_empty() {
        if let Some(sess) = state.sessions.write().await.get_mut(session_id) {
            sess.context_prefix_hash = Some(prefix_hash.clone());
        }
    }
    let trimmed_prefix = prefix_block.trim_end();
    let combined = match (
        trim_non_empty(route_system_prompt),
        trimmed_prefix.is_empty(),
    ) {
        (Some(sys), false) => Some(format!("{sys}\n\n{trimmed_prefix}")),
        (Some(sys), true) => Some(sys.to_string()),
        (None, false) => Some(trimmed_prefix.to_string()),
        (None, true) => None,
    };
    (combined, prefix_hash)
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
    let route = openai_cfg
        .resolve_route(
            trim_non_empty(options.model_tier.as_deref()).or(session_tier.as_deref()),
            trim_non_empty(options.model.as_deref()).or(session_model.as_deref()),
            options.reasoning_effort.as_deref(),
        )
        .map_err(|err| DaemonError::BadRequest(err.to_string()))?;
    let endpoint = build_completions_url(&route.base_url)?;
    let http_client = build_http_client(openai_cfg.timeout_ms)?;
    let api_key = resolve_api_key(openai_cfg)?;
    let policy = options
        .permission_policy
        .unwrap_or(cfg.acp.permission_policy);
    let mcp_registry = build_mcp_gateway_registry(state).await;

    let (cancel_tx, mut cancel_rx) = watch::channel(false);
    state
        .active_external_cancels
        .write()
        .await
        .insert(session_id.to_string(), cancel_tx);

    let result = run_tool_loop(
        state,
        &mcp_registry,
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
    mcp_registry: &McpGatewayRegistry,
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

    let (sys_prompt, _prefix_hash) =
        build_deterministic_system_prompt(state, session_id, cwd, route.system_prompt.as_deref())
            .await;
    let mut messages = Vec::new();
    if let Some(sys) = sys_prompt {
        messages.push(chat_msg("system", Some(sys)));
    }
    messages.extend(history_messages);
    messages.push(chat_msg("user", Some(prompt_text.to_string())));

    let workspace_path = Path::new(cwd);
    let tools_schema = if !cwd.trim().is_empty() && workspace_path.is_dir() {
        workspace_tool_definitions()
    } else {
        Vec::new()
    };

    let mut tracker = TurnStreamTracker::new(session_id.to_string(), turn);
    let (mut total_prompt_tokens, mut total_completion_tokens) = (0u64, 0u64);
    let mut final_text = String::new();
    let mut final_stop_reason = "end_turn".to_string();
    let mut final_text_streamed = false;
    let mut call_counter: u32 = 0;

    for step in 0..max_tool_steps {
        let payload = ChatCompletionRequest {
            model: route.model.clone(),
            messages: messages.clone(),
            tools: tools_schema.clone(),
            tool_choice: (!tools_schema.is_empty()).then(|| "auto".to_string()),
            reasoning_effort: route.reasoning_effort.clone(),
            stream: Some(true),
        };
        let outcome = send_chat_completion_stream(
            http_client,
            endpoint,
            api_key,
            &payload,
            max_response_bytes,
            cancel_rx,
            |ev| match ev {
                StreamEvent::TextDelta(delta) => state.emit_event(DaemonStreamEvent::TextDelta {
                    session_id: session_id.to_string(),
                    turn,
                    delta,
                }),
                StreamEvent::ThinkingDelta(chunk) => {
                    tracker.on_thinking_chunk(state, Some(route_label.clone()), chunk);
                }
            },
        )
        .await?;

        if let Some(usage) = outcome.response.usage {
            total_prompt_tokens = total_prompt_tokens.saturating_add(usage.prompt_tokens);
            total_completion_tokens =
                total_completion_tokens.saturating_add(usage.completion_tokens);
        }
        let Some(choice) = outcome.response.choices.into_iter().next() else {
            return Err(DaemonError::ServiceUnavailable(
                "openai-compat returned empty choices array".to_string(),
            ));
        };
        if !outcome.streamed_thinking {
            if let Some(r) = trim_non_empty(choice.message.reasoning_content.as_deref()) {
                tracker.on_thinking_chunk(state, Some(route_label.clone()), r.to_string());
            }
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
                let call_idx = call_counter;
                call_counter = call_counter.saturating_add(1);
                let output = dispatch_tool_with_approval(
                    state,
                    mcp_registry,
                    session_id,
                    turn,
                    call_idx,
                    workspace_path,
                    policy,
                    &tc.function.name,
                    &tc.function.arguments,
                    cancel_rx,
                )
                .await;
                let raw_output = serde_json::json!({ "ok": output.ok, "summary": output.summary });
                tracker.on_tool_call_updated(
                    state,
                    &tc.id,
                    Some(if output.ok { "completed" } else { "failed" }),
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
        final_text_streamed = outcome.streamed_text;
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
    if !final_text_streamed && !final_text.is_empty() {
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

#[allow(clippy::too_many_arguments)]
async fn dispatch_tool_with_approval(
    state: &Arc<DaemonState>,
    mcp_registry: &McpGatewayRegistry,
    session_id: &str,
    turn: u32,
    call_idx: u32,
    workspace_path: &Path,
    policy: AcpPermissionPolicy,
    tool_name: &str,
    raw_arguments: &str,
    cancel_rx: &mut watch::Receiver<bool>,
) -> ToolExecutionOutput {
    let effective_policy = if tool_requires_approval(policy, tool_name, raw_arguments) {
        match await_guarded_tool_approval(state, session_id, tool_name, raw_arguments, cancel_rx)
            .await
        {
            Ok(()) => AcpPermissionPolicy::FullAccess,
            Err(reason) => {
                return ToolExecutionOutput {
                    ok: false,
                    content: format!("error: {reason}"),
                    summary: format!("{tool_name} approval denied"),
                };
            }
        }
    } else {
        policy
    };
    if tool_name == MCP_CALL_TOOL_NAME {
        return execute_mcp_call_tool(mcp_registry, workspace_path, raw_arguments, turn, call_idx)
            .await;
    }
    execute_workspace_tool(
        workspace_path,
        effective_policy,
        tool_name,
        raw_arguments,
        cancel_rx,
    )
    .await
}

async fn await_guarded_tool_approval(
    state: &Arc<DaemonState>,
    session_id: &str,
    tool_name: &str,
    raw_arguments: &str,
    cancel_rx: &mut watch::Receiver<bool>,
) -> Result<(), String> {
    if *cancel_rx.borrow() {
        return Err("approval cancelled: turn already cancelled".to_string());
    }
    let arg_preview = truncate_utf8_bytes(raw_arguments.trim(), 160).to_string();
    let wait_timeout = state.acp_permission_wait_timeout();
    let ttl_secs = i64::try_from(wait_timeout.as_secs().max(30)).unwrap_or(300);
    let record = state
        .create_approval(
            session_id.to_string(),
            ApprovalLane::Guarded,
            format!("openai_compat.{tool_name}"),
            format!("OpenAI-compat tool approval '{tool_name}' ({arg_preview})"),
            raw_arguments,
            ttl_secs,
        )
        .await
        .map_err(|err| format!("failed to create guarded approval challenge: {err}"))?;

    let approval_id = record.challenge.approval_id.clone();
    state.emit_event(DaemonStreamEvent::ToolActivityGroup {
        session_id: session_id.to_string(),
        turn_id: format!("{session_id}:approval"),
        group_id: approval_id.clone(),
        status: "awaiting_approval".to_string(),
        semantic_label: format!("Awaiting approval: {tool_name}"),
        completed_count: 0,
        total_count: 1,
        duration_ms: 0,
        steps: vec![ToolActivityStep {
            step_id: approval_id.clone(),
            category: classify_tool_category(tool_name).to_string(),
            title: tool_name.to_string(),
            target: Some(arg_preview.clone()),
            status: "awaiting_approval".to_string(),
            exit_code: None,
            diff_summary: None,
            duration_ms: 0,
        }],
    });
    state.emit_event(DaemonStreamEvent::ApprovalRequested {
        proposal: Box::new(EvolutionProposal {
            proposal_id: approval_id.clone(),
            component: GeneComponent::C5,
            title: record.challenge.summary.clone(),
            rationale: arg_preview.clone(),
            target_path: tool_name.to_string(),
            unified_diff: raw_arguments.to_string(),
            lane: ApprovalLane::Guarded,
            verdict: AttributionVerdict::NoEntry,
            experimental: false,
            quantified_goal: arg_preview,
            kill_date: record.challenge.expires_at,
            revert_rate: 0.0,
            parent_cas_hash: record.challenge.diff_sha256.clone(),
            candidate_cas_hash: None,
            created_at: Utc::now(),
        }),
    });

    let final_status = tokio::select! {
        biased;
        _ = cancel_rx.changed() => ApprovalStatus::Rejected,
        status = state.wait_for_approval(&approval_id, wait_timeout) => status,
    };
    state
        .record_ops_audit(OpsAuditEntry {
            timestamp: Utc::now(),
            channel: state.spec.channel,
            op: "openai_compat.permission.hitl".to_string(),
            accepted: final_status == ApprovalStatus::Approved,
            detail: format!("approval_id={approval_id} tool={tool_name} status={final_status:?}"),
        })
        .await;
    match final_status {
        ApprovalStatus::Approved => Ok(()),
        ApprovalStatus::Rejected => Err(format!(
            "operator rejected guarded approval '{approval_id}' for tool '{tool_name}'"
        )),
        ApprovalStatus::Expired | ApprovalStatus::Pending => Err(format!(
            "guarded approval '{approval_id}' timed out for tool '{tool_name}'"
        )),
    }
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
    let mut history: Vec<_> = sess
        .messages
        .iter()
        .filter(|m| m.turn < current_turn && matches!(m.role.as_str(), "user" | "assistant"))
        .rev()
        .take(MAX_HISTORY_MESSAGES)
        .map(|m| chat_msg(&m.role, Some(m.text.clone())))
        .collect();
    history.reverse();
    (sess.model_tier.clone(), sess.model.clone(), history)
}

fn estimate_tokens(text: &str, reported: u64, allow_zero: bool) -> u64 {
    if reported > 0 {
        reported
    } else if allow_zero && text.is_empty() {
        0
    } else {
        ((text.len() as u64).saturating_add(3) / 4).max(1)
    }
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
    let input_tokens = estimate_tokens(prompt_text, reported_prompt_tokens, false);
    let output_tokens = estimate_tokens(reply_text, reported_completion_tokens, true);
    if let Some(sess) = state.sessions.write().await.get_mut(session_id) {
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
    let parts: Vec<&str> = [
        route.route_key.as_deref(),
        Some(route.model.as_str()),
        route.reasoning_effort.as_deref(),
    ]
    .into_iter()
    .flatten()
    .collect();
    format!("openai-compat [{}]", parts.join(" · "))
}

fn env_non_empty(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::ApprovalDecisionInput;
    use animus_protocol::{Channel, ChannelSpec, ProfileConfig};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn spawn_two_step_sse_server(
        write_path: &'static str,
    ) -> Result<String, Box<dyn std::error::Error>> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let step = Arc::new(AtomicUsize::new(0));
        tokio::spawn(async move {
            for _ in 0..2 {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let mut req_buf = [0u8; 8192];
                let _ = socket.read(&mut req_buf).await;
                let cur = step.fetch_add(1, Ordering::SeqCst);
                let chunks = if cur == 0 {
                    let args =
                        serde_json::json!({ "path": write_path, "content": "approved-body" })
                            .to_string();
                    let event = serde_json::json!({
                        "choices": [{
                            "delta": { "tool_calls": [{ "index": 0, "id": "call_write_1", "type": "function", "function": { "name": "write_file", "arguments": args } }] },
                            "finish_reason": "tool_calls"
                        }]
                    });
                    vec![format!("data: {event}\n\n"), "data: [DONE]\n\n".to_string()]
                } else {
                    vec![
                        "data: {\"choices\":[{\"delta\":{\"content\":\"All \"}}]}\n\n".to_string(),
                        "data: {\"choices\":[{\"delta\":{\"content\":\"done\"},\"finish_reason\":\"stop\"}]}\n\n".to_string(),
                        "data: [DONE]\n\n".to_string(),
                    ]
                };
                let header = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
                let _ = socket.write_all(header.as_bytes()).await;
                for chunk in chunks {
                    let frame = format!("{:x}\r\n{}\r\n", chunk.len(), chunk);
                    let _ = socket.write_all(frame.as_bytes()).await;
                    let _ = socket.flush().await;
                }
                let _ = socket.write_all(b"0\r\n\r\n").await;
                let _ = socket.shutdown().await;
            }
        });
        Ok(format!("http://{addr}/v1"))
    }

    fn build_test_state(
        profile_dir: &Path,
        base_url: String,
    ) -> Result<Arc<DaemonState>, Box<dyn std::error::Error>> {
        let spec = ChannelSpec::from_profile_dir(Channel::Dev, profile_dir.to_path_buf());
        let mut cfg = ProfileConfig::default();
        cfg.channel.mode = Channel::Dev;
        cfg.acp.permission_policy = AcpPermissionPolicy::ApprovalRequired;
        cfg.acp.openai_compat.enabled = true;
        cfg.acp.openai_compat.base_url = base_url;
        cfg.acp.openai_compat.model = "mock-model".to_string();
        let state = DaemonState::new(spec, cfg, None)?;
        Ok(state)
    }

    #[tokio::test]
    async fn approval_required_suspends_and_executes_on_approve_or_blocks_on_reject(
    ) -> Result<(), Box<dyn std::error::Error>> {
        for (decision, should_exist) in [("approve", true), ("reject", false)] {
            let tmp = tempfile::tempdir()?;
            let ws = tmp.path().join("ws");
            tokio::fs::create_dir_all(&ws).await?;
            let profile = tmp.path().join("profile");
            let base_url = spawn_two_step_sse_server("out.txt").await?;
            let state = build_test_state(&profile, base_url)?;
            let mut ev_rx = state.event_tx.subscribe();

            let decider_state = Arc::clone(&state);
            let decision_str = decision.to_string();
            let decider = tokio::spawn(async move {
                let mut text_deltas = Vec::new();
                let mut decided = false;
                while let Ok(ev) = ev_rx.recv().await {
                    match ev {
                        DaemonStreamEvent::ApprovalRequested { proposal } if !decided => {
                            decided = true;
                            let _ = decider_state
                                .decide_approval(
                                    &proposal.proposal_id,
                                    ApprovalDecisionInput {
                                        decision: &decision_str,
                                        diff_sha256: &proposal.parent_cas_hash,
                                        nonce: None,
                                        approver: Some("test-operator".to_string()),
                                        reason: Some(format!("test-{decision_str}")),
                                        attestation: None,
                                        require_attestation: false,
                                    },
                                )
                                .await;
                        }
                        DaemonStreamEvent::TextDelta { delta, .. } => {
                            text_deltas.push(delta);
                            if text_deltas.concat() == "All done" {
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                (decided, text_deltas)
            });

            let outcome = execute_openai_compat_turn(
                &state,
                "sess-approval-test",
                1,
                ws.to_str().ok_or("non-utf8 workspace")?,
                "write out.txt",
                &OpenAiCompatTurnOptions {
                    permission_policy: Some(AcpPermissionPolicy::ApprovalRequired),
                    ..Default::default()
                },
            )
            .await?;

            assert_eq!(outcome.response_text, "All done");
            let (decided, deltas) = decider.await?;
            assert!(decided, "expected ApprovalRequested event for {decision}");
            assert_eq!(deltas, vec!["All ".to_string(), "done".to_string()]);
            assert_eq!(ws.join("out.txt").exists(), should_exist);
        }
        Ok(())
    }

    #[tokio::test]
    async fn kernel_k2_static_prefix_is_byte_identical_across_turns(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let ws = tmp.path().join("ws");
        tokio::fs::create_dir_all(&ws).await?;
        let state = build_test_state(
            &tmp.path().join("profile"),
            "http://127.0.0.1:9/v1".to_string(),
        )?;
        let sess = state
            .create_session(
                Some("sess-k2-prefix".to_string()),
                None,
                Some(ws.display().to_string()),
                None,
                Some("Maintain strict KV prefix cache stability".to_string()),
            )
            .await;

        let (prompt_t1, hash_t1) = build_deterministic_system_prompt(
            &state,
            &sess.session_id,
            &ws.display().to_string(),
            Some("You are Animus."),
        )
        .await;

        {
            let mut sessions = state.sessions.write().await;
            if let Some(s) = sessions.get_mut(&sess.session_id) {
                s.turn = 2;
                s.updated_at = Utc::now();
            }
        }

        let (prompt_t2, hash_t2) = build_deterministic_system_prompt(
            &state,
            &sess.session_id,
            &ws.display().to_string(),
            Some("You are Animus."),
        )
        .await;

        assert_eq!(prompt_t1, prompt_t2);
        assert_eq!(hash_t1, hash_t2);
        assert!(!hash_t1.is_empty());
        let text = prompt_t1.expect("non-empty system prompt");
        assert!(text.starts_with("You are Animus."));
        assert!(text.contains("[PREFIX:identity_invariant]"));
        assert!(text.contains("[PREFIX:active_goal]"));
        assert!(!text.contains("[DYNAMIC:"));
        let stored_hash = state
            .sessions
            .read()
            .await
            .get(&sess.session_id)
            .and_then(|s| s.context_prefix_hash.clone());
        assert_eq!(stored_hash.as_deref(), Some(hash_t1.as_str()));
        Ok(())
    }
}
