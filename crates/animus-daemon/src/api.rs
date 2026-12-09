use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use animus_acp::{TranscriptReader, TranscriptSummary};
use animus_core::context::{JournalAuthor, JournalEntryKind};
use animus_protocol::daemon_api::{
    ApprovalDecideRequest, HealthResponse, OpsActionRequest, OpsActionResponse, OpsStatusResponse,
    RolloverRequest, RolloverResponse, WidgetActionRequest, WidgetActionResponse,
};
use animus_protocol::hook::{
    evaluate_post_tool_use, evaluate_pre_tool_use, evaluate_stop, is_render_ui_tool, HookDecision,
    HookEvent, HookPayload,
};
use animus_protocol::security::truncate_utf8_bytes;
use animus_protocol::{
    AcpProviderKind, ApprovalLane, DaemonStreamEvent, GenUiMode, RolloverReason, UiArtifactKind,
};
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::Utc;
use futures_util::stream::Stream;
use serde::Deserialize;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::StreamExt;

use crate::acp_session::execute_session_prompt_turn_with_options;
use crate::error::DaemonError;
pub use crate::noema::{
    get_noema_topology, post_noema_envelopes, post_noema_handshake, post_noema_loci_spawn,
    post_noema_locus_execute, post_noema_locus_promote, post_noema_locus_retire,
    post_noema_mitosis,
};
use crate::openai_compat::OpenAiCompatTurnOptions;
use crate::ops::{build_ops_status, execute_ops_action};
pub use crate::preferences::{get_preferences, patch_preferences_handler as patch_preferences};
use crate::state::{DaemonState, SessionMessage};

pub const TIER2_ARTIFACT_CSP: &str = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; connect-src 'none'; form-action 'none'; frame-ancestors 'none';";

const MAX_HOOK_TRANSCRIPT_BYTES: u64 = 8 * 1024 * 1024;

async fn read_transcript_summary_bounded(path: String) -> Option<TranscriptSummary> {
    tokio::task::spawn_blocking(move || {
        let meta = std::fs::symlink_metadata(&path).ok()?; // ASYNC-SYNC-OK:
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            return None;
        }
        if meta.len() > MAX_HOOK_TRANSCRIPT_BYTES {
            return None;
        }
        TranscriptReader::read_file(&path).ok()
    })
    .await
    .ok()
    .flatten()
}

pub async fn get_healthz() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "status": "ok" }))
}

pub async fn get_readyz(
    State(state): State<Arc<DaemonState>>,
) -> (StatusCode, Json<serde_json::Value>) {
    let profile_ok = tokio::fs::metadata(&state.spec.profile_dir)
        .await
        .map(|m| m.is_dir())
        .unwrap_or(false);
    let status_code = if profile_ok {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (
        status_code,
        Json(serde_json::json!({
            "status": if profile_ok { "ready" } else { "not_ready" },
            "profileDirAccessible": profile_ok,
        })),
    )
}

pub async fn get_metrics(State(state): State<Arc<DaemonState>>) -> Json<serde_json::Value> {
    let ops = build_ops_status(&state).await;
    let relay_reconnect_attempts = state.relay_status.read().await.reconnect_attempts;
    let audit_entries = state.ops_audit.read().await.len();
    let acp_bindings = state.acp_bindings.read().await.len();
    let approval_waiters = state.approval_waiters.read().await.len();
    let (p50_us, p95_us, p99_us, latency_samples) = state.latency_histogram.quantiles_us();
    let (inflight, adaptive_limit, rejected_total) = state.adaptive_limiter.snapshot();
    Json(serde_json::json!({
        "status": "ok",
        "version": ops.daemon_version,
        "uptimeSecs": ops.uptime_secs,
        "activeSessions": ops.active_sessions,
        "activeTasks": ops.active_tasks,
        "pendingApprovals": ops.pending_approvals,
        "approvalWaiters": approval_waiters,
        "acpPoolReady": ops.acp_pool_ready,
        "acpActiveBindings": acp_bindings,
        "relayConnected": ops.relay_connected,
        "relayEpoch": ops.relay_epoch,
        "relayReconnectAttempts": relay_reconnect_attempts,
        "opsAuditEntries": audit_entries,
        "latencyP50Us": p50_us,
        "latencyP95Us": p95_us,
        "latencyP99Us": p99_us,
        "latencySamples": latency_samples,
        "adaptiveInflight": inflight,
        "adaptiveLimit": adaptive_limit,
        "adaptiveRejected": rejected_total,
    }))
}

pub async fn get_health(State(state): State<Arc<DaemonState>>) -> Json<HealthResponse> {
    let ops = build_ops_status(&state).await;
    Json(HealthResponse {
        status: "ok".to_string(),
        channel: ops.channel,
        version: ops.daemon_version,
        harness_id: ops.harness_id,
        bind_addr: ops.bind_addr,
        uds_socket_path: ops.uds_socket_path,
        acp_pool_ready: ops.acp_pool_ready,
        active_sessions: ops.active_sessions,
        active_tasks: ops.active_tasks,
        pending_approvals: ops.pending_approvals,
        relay_connected: ops.relay_connected,
        relay_epoch: ops.relay_epoch,
        uptime_secs: ops.uptime_secs,
    })
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateSessionRequest {
    #[serde(default, alias = "session_id")]
    pub session_id: Option<String>,
    #[serde(default, alias = "genui_mode")]
    pub genui_mode: Option<GenUiMode>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub provider: Option<AcpProviderKind>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default, alias = "model_tier", alias = "role", alias = "tier")]
    pub model_tier: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
}

pub async fn list_sessions(State(state): State<Arc<DaemonState>>) -> Json<serde_json::Value> {
    let mut sessions: Vec<_> = state.sessions.read().await.values().cloned().collect();
    sessions.sort_by_key(|a| std::cmp::Reverse(a.updated_at));
    Json(serde_json::json!({ "sessions": sessions }))
}

pub async fn create_session(
    State(state): State<Arc<DaemonState>>,
    body: Option<Json<CreateSessionRequest>>,
) -> (StatusCode, Json<serde_json::Value>) {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let effective_mode = req.genui_mode.unwrap_or(GenUiMode::Plain);
    let effective_provider = match req.provider {
        Some(p) => Some(p),
        None if state.acp_pool.is_none() => None,
        None => state.mesh.first_ready_local_provider().await,
    };
    let mut sess = state
        .create_session_full(
            req.session_id,
            Some(effective_mode),
            req.cwd,
            None,
            None,
            effective_provider,
            req.title,
        )
        .await;
    let clean_tier = req
        .model_tier
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let clean_model = req
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    if clean_tier.is_some() || clean_model.is_some() {
        let mut sessions = state.sessions.write().await;
        if let Some(entry) = sessions.get_mut(&sess.session_id) {
            entry.model_tier = clean_tier.clone();
            entry.model = clean_model.clone();
            sess = entry.clone();
        }
    }
    (StatusCode::CREATED, Json(serde_json::json!(sess)))
}

pub async fn get_session(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, DaemonError> {
    let sess = state
        .sessions
        .read()
        .await
        .get(&id)
        .cloned()
        .ok_or_else(|| DaemonError::NotFound(format!("session '{id}' not found")))?;
    Ok(Json(serde_json::json!(sess)))
}

pub async fn delete_session(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, DaemonError> {
    state.delete_session(&id).await?;
    Ok(Json(serde_json::json!({
        "deleted": true,
        "sessionId": id
    })))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionPromptRequest {
    pub prompt: String,
    #[serde(default, alias = "genui_mode")]
    pub genui_mode: Option<GenUiMode>,
    #[serde(default)]
    pub provider: Option<AcpProviderKind>,
    #[serde(default, alias = "model_tier", alias = "role", alias = "tier")]
    pub model_tier: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default, alias = "reasoning_effort")]
    pub reasoning_effort: Option<String>,
}

pub async fn prompt_session(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Json(req): Json<SessionPromptRequest>,
) -> Result<Json<serde_json::Value>, DaemonError> {
    if req.prompt.trim().is_empty() {
        return Err(DaemonError::BadRequest(
            "prompt cannot be empty".to_string(),
        ));
    }

    let (turn, cwd, provider) = {
        let mut sessions = state.sessions.write().await;
        let sess = sessions
            .get_mut(&id)
            .ok_or_else(|| DaemonError::NotFound(format!("session '{id}' not found")))?;
        if let Some(mode) = req.genui_mode {
            sess.genui_mode = mode;
        }
        if let Some(p) = req.provider {
            sess.provider = p;
        }
        sess.turn = sess.turn.saturating_add(1);
        sess.ui_emitted = false;
        sess.updated_at = Utc::now();
        DaemonState::push_session_message(
            sess,
            SessionMessage {
                turn: sess.turn,
                role: "user".to_string(),
                text: req.prompt.clone(),
                artifact_ref: None,
                timestamp: Utc::now(),
            },
        );
        (sess.turn, sess.cwd.clone(), sess.provider)
    };
    state.append_journal_entry(
        &id,
        turn,
        JournalAuthor::Human,
        JournalEntryKind::Message,
        truncate_utf8_bytes(req.prompt.trim(), 512).to_string(),
        Vec::new(),
    );

    let openai_options = OpenAiCompatTurnOptions {
        model_tier: req.model_tier.clone(),
        model: req.model.clone(),
        reasoning_effort: req.reasoning_effort.clone(),
        permission_policy: None,
    };
    let effective_prompt =
        crate::context_inject::inject_prompt_for_api_turn(&state, &id, &cwd, provider, &req.prompt)
            .await;
    let outcome = execute_session_prompt_turn_with_options(
        &state,
        &id,
        turn,
        &cwd,
        provider,
        req.provider,
        &effective_prompt,
        &openai_options,
    )
    .await?;
    let response_text = outcome.response_text;
    let stop_reason = outcome.stop_reason;

    let updated = {
        let mut sessions = state.sessions.write().await;
        if let Some(sess) = sessions.get_mut(&id) {
            DaemonState::push_session_message(
                sess,
                SessionMessage {
                    turn,
                    role: "assistant".to_string(),
                    text: response_text.clone(),
                    artifact_ref: None,
                    timestamp: Utc::now(),
                },
            );
            sess.updated_at = Utc::now();
            Some(sess.clone())
        } else {
            None
        }
    };
    state.append_journal_entry(
        &id,
        turn,
        JournalAuthor::Agent,
        JournalEntryKind::Message,
        truncate_utf8_bytes(response_text.trim(), 512).to_string(),
        Vec::new(),
    );

    Ok(Json(serde_json::json!({
        "sessionId": id,
        "turn": turn,
        "stopReason": stop_reason,
        "response": response_text,
        "session": updated
    })))
}

pub async fn cancel_session(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, DaemonError> {
    if !state.sessions.read().await.contains_key(&id) {
        return Err(DaemonError::NotFound(format!("session '{id}' not found")));
    }
    let goal_cancelled = state.cancel_active_goal(&id).await;
    let external_cancelled = state.cancel_active_external_process(&id).await;
    let acp_cancelled = {
        let maybe_binding = state.acp_bindings.read().await.get(&id).cloned();
        if let Some(binding) = maybe_binding {
            if binding.client.is_alive() {
                binding
                    .client
                    .session_cancel(&binding.acp_session_id)
                    .await
                    .is_ok()
            } else {
                false
            }
        } else {
            false
        }
    };
    Ok(Json(serde_json::json!({
        "sessionId": id,
        "cancelled": true,
        "acpCancelled": acp_cancelled,
        "externalCancelled": external_cancelled,
        "goalCancelled": goal_cancelled
    })))
}

#[derive(Debug, Deserialize)]
pub struct SetGenUiModeRequest {
    #[serde(alias = "genui_mode", alias = "genuiMode")]
    pub mode: GenUiMode,
}

pub async fn set_session_genui_mode(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Json(req): Json<SetGenUiModeRequest>,
) -> Result<Json<serde_json::Value>, DaemonError> {
    let mut sessions = state.sessions.write().await;
    let sess = sessions
        .get_mut(&id)
        .ok_or_else(|| DaemonError::NotFound(format!("session '{id}' not found")))?;
    sess.genui_mode = req.mode;
    sess.updated_at = Utc::now();
    Ok(Json(serde_json::json!({
        "sessionId": sess.session_id,
        "genuiMode": sess.genui_mode
    })))
}

pub async fn rollover_session(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    body: Option<Json<RolloverRequest>>,
) -> Result<Json<RolloverResponse>, DaemonError> {
    let summary = body.and_then(|Json(r)| r.handoff_summary);
    let outcome = state
        .rollover_session(&id, summary, RolloverReason::OperatorRequested, false)
        .await?;

    Ok(Json(RolloverResponse {
        old_session_id: outcome.old_session_id,
        new_session_id: outcome.new_session.session_id.clone(),
        handoff_summary: outcome.handoff_summary,
        session: Some(serde_json::to_value(outcome.new_session)?),
    }))
}

pub async fn stream_events(
    State(state): State<Arc<DaemonState>>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let rx = state.event_tx.subscribe();
    let seq = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(1));
    let stream = BroadcastStream::new(rx).filter_map(move |item| match item {
        Ok(event) => {
            let id = seq.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let payload = serde_json::to_string(&event).unwrap_or_else(|_| "{}".to_string());
            Some(Ok(Event::default().id(id.to_string()).data(payload)))
        }
        Err(tokio_stream::wrappers::errors::BroadcastStreamRecvError::Lagged(skipped)) => {
            tracing::warn!(skipped, "SSE subscriber lagged behind broadcast channel");
            let payload = format!(r#"{{"skipped":{skipped}}}"#);
            Some(Ok(Event::default().event("resync_required").data(payload)))
        }
    });

    Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("keepalive"),
    )
}

pub async fn get_artifact(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
) -> Result<Response, DaemonError> {
    let (meta, bytes) = state.artifacts.get(&id)?;
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(&meta.content_type)
            .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    if meta.kind == UiArtifactKind::HtmlWidget {
        headers.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(TIER2_ARTIFACT_CSP),
        );
    }
    Ok((StatusCode::OK, headers, bytes).into_response())
}

pub async fn post_artifact_action(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    body: Option<Json<WidgetActionRequest>>,
) -> Result<Json<WidgetActionResponse>, DaemonError> {
    let (_meta, _bytes) = state.artifacts.get(&id)?;
    let req = body.map(|Json(v)| v).unwrap_or_default();
    tracing::debug!(
        artifact_id = %id,
        action_id = ?req.action_id,
        "accepted Tier 2 widget action"
    );
    Ok(Json(WidgetActionResponse {
        accepted: true,
        artifact_id: id,
    }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateApprovalRequest {
    pub task_id: String,
    #[serde(default)]
    pub lane: ApprovalLane,
    pub action: String,
    pub summary: String,
    pub diff: String,
    #[serde(default)]
    pub ttl_secs: Option<i64>,
}

pub async fn list_approvals(State(state): State<Arc<DaemonState>>) -> Json<serde_json::Value> {
    let items: Vec<_> = state.approvals.read().await.values().cloned().collect();
    Json(serde_json::json!({ "approvals": items }))
}

pub async fn create_approval(
    State(state): State<Arc<DaemonState>>,
    Json(req): Json<CreateApprovalRequest>,
) -> Result<(StatusCode, Json<serde_json::Value>), DaemonError> {
    let rec = state
        .create_approval(
            req.task_id,
            req.lane,
            req.action,
            req.summary,
            &req.diff,
            req.ttl_secs.unwrap_or(600),
        )
        .await?;
    Ok((StatusCode::CREATED, Json(serde_json::json!(rec))))
}

pub async fn decide_approval(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Json(req): Json<ApprovalDecideRequest>,
) -> Result<Json<serde_json::Value>, DaemonError> {
    let rec = state
        .decide_approval(
            &id,
            crate::state::ApprovalDecisionInput {
                decision: &req.decision,
                diff_sha256: &req.diff_sha256,
                nonce: req.nonce.as_deref(),
                approver: req.approver,
                reason: req.reason,
                attestation: req.attestation.as_ref(),
                require_attestation: false,
            },
        )
        .await?;
    Ok(Json(serde_json::json!(rec)))
}

pub async fn handle_hook(
    State(state): State<Arc<DaemonState>>,
    Path(raw_event): Path<String>,
    headers: HeaderMap,
    Json(payload): Json<HookPayload>,
) -> Result<Json<serde_json::Value>, DaemonError> {
    let event = HookEvent::parse(&raw_event)
        .ok_or_else(|| DaemonError::BadRequest(format!("unknown hook event '{raw_event}'")))?;
    let hook_provider = headers
        .get("x-animus-acp-provider")
        .and_then(|v| v.to_str().ok())
        .and_then(|raw| AcpProviderKind::parse(raw).ok());
    let hook_noema_locus = headers
        .get("x-animus-noema-locus")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 128)
        .map(ToString::to_string);
    if let Some(ref locus_id) = hook_noema_locus {
        state.noema.touch_locus_heartbeat(locus_id).await;
    }
    let live_cfg = state.current_config();

    let conv_id = payload
        .conversation_id
        .clone()
        .unwrap_or_else(|| "default".to_string());

    let response = match event {
        HookEvent::SessionStart => {
            let sess = state
                .create_session_with_provider(
                    Some(conv_id),
                    None,
                    payload.cwd.clone(),
                    None,
                    None,
                    hook_provider,
                )
                .await;
            let locus_suffix = hook_noema_locus
                .as_deref()
                .map(|l| format!(" noema_locus={l}"))
                .unwrap_or_default();
            let system_message = crate::context_inject::build_session_start_inject_message(
                &state,
                &sess,
                &locus_suffix,
            )
            .await;
            serde_json::json!({
                "injectSteps": [
                    {
                        "systemMessage": {
                            "systemMessage": system_message
                        }
                    }
                ]
            })
        }
        HookEvent::PreInvocation => {
            let _ = state.ensure_session(&conv_id).await;
            let transcript_summary = match payload.transcript_path.as_ref() {
                Some(path) => read_transcript_summary_bounded(path.clone()).await,
                None => None,
            };
            let meter = {
                let mut sessions = state.sessions.write().await;
                let sess = sessions.get_mut(&conv_id).ok_or_else(|| {
                    DaemonError::Internal(format!("session '{conv_id}' missing after ensure"))
                })?;
                if let Some(p) = hook_provider {
                    sess.provider = p;
                }

                if let Some(summary) = transcript_summary {
                    sess.meter = summary.to_context_meter(
                        &sess.session_id,
                        sess.meter.context_window_tokens,
                        live_cfg.memory.rollover_fallback_tokens,
                    );
                }
                if let Some(inv_num) = payload.invocation_num {
                    sess.meter.turn = inv_num;
                    sess.turn = inv_num;
                } else {
                    sess.meter.turn = sess.meter.turn.saturating_add(1);
                    sess.turn = sess.meter.turn;
                }
                sess.updated_at = Utc::now();
                sess.meter.clone()
            };

            state.emit_event(DaemonStreamEvent::ContextMeterUpdated {
                meter: meter.clone(),
            });

            serde_json::json!({
                "injectSteps": [
                    {
                        "systemMessage": {
                            "systemMessage": meter.format_meter_line()
                        }
                    }
                ],
                "terminationBehavior": ""
            })
        }
        HookEvent::PreToolUse => evaluate_pre_tool_use(&payload).to_json_value(),
        HookEvent::PostToolUse => {
            if let Some(tc) = &payload.tool_call {
                if is_render_ui_tool(&tc.name) && payload.error.is_none() {
                    let _ = state.ensure_session(&conv_id).await;
                    let _ = state.mark_ui_emitted(Some(&conv_id)).await;
                }
            }
            evaluate_post_tool_use(&payload).to_json_value()
        }
        HookEvent::PostInvocation => {
            if let Some(transcript_path) = payload.transcript_path.clone() {
                if let Some(summary) = read_transcript_summary_bounded(transcript_path).await {
                    let meter = {
                        let mut sessions = state.sessions.write().await;
                        sessions.get_mut(&conv_id).map(|sess| {
                            sess.meter = summary.to_context_meter(
                                &sess.session_id,
                                sess.meter.context_window_tokens,
                                live_cfg.memory.rollover_fallback_tokens,
                            );
                            sess.meter.clone()
                        })
                    };
                    if let Some(meter) = meter {
                        state.emit_event(DaemonStreamEvent::ContextMeterUpdated { meter });
                    }
                }
            }
            serde_json::json!({
                "injectSteps": [],
                "terminationBehavior": ""
            })
        }
        HookEvent::Stop => {
            let sess = state.ensure_session(&conv_id).await;
            let decision = evaluate_stop(
                sess.genui_mode,
                live_cfg.genui.stop_hook_enforced,
                sess.ui_emitted,
                &payload,
            );

            if decision.decision != Some(HookDecision::Continue) {
                if let Some(s) = state.sessions.write().await.get_mut(&conv_id) {
                    s.ui_emitted = false;
                }
            }
            decision.to_json_value()
        }
    };

    Ok(Json(response))
}

pub async fn get_ops_status(State(state): State<Arc<DaemonState>>) -> Json<OpsStatusResponse> {
    Json(build_ops_status(&state).await)
}

pub async fn post_ops_action(
    State(state): State<Arc<DaemonState>>,
    Json(req): Json<OpsActionRequest>,
) -> Result<Json<OpsActionResponse>, DaemonError> {
    let resp = execute_ops_action(&state, req).await?;
    Ok(Json(resp))
}

#[cfg(test)]
mod tests {
    use super::{read_transcript_summary_bounded, MAX_HOOK_TRANSCRIPT_BYTES};

    #[tokio::test]
    async fn read_transcript_summary_bounded_reads_valid_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("transcript.jsonl");
        let content = r#"{"type":"PLANNER_RESPONSE","input_tokens":1200,"cache_read_tokens":800,"output_tokens":150}"#;
        std::fs::write(&path, format!("{content}\n")).expect("write transcript");

        let summary = read_transcript_summary_bounded(path.to_string_lossy().into_owned())
            .await
            .expect("valid transcript should parse");
        assert_eq!(summary.total_input_tokens, 1200);
        assert_eq!(summary.total_cache_read_tokens, 800);
        assert_eq!(summary.total_output_tokens, 150);
    }

    #[tokio::test]
    async fn read_transcript_summary_bounded_rejects_oversized_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("oversized.jsonl");
        let file = std::fs::File::create(&path).expect("create oversized file");
        file.set_len(MAX_HOOK_TRANSCRIPT_BYTES + 1)
            .expect("set oversized len");

        let summary = read_transcript_summary_bounded(path.to_string_lossy().into_owned()).await;
        assert!(summary.is_none());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn read_transcript_summary_bounded_rejects_symlink() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("real.jsonl");
        let link = dir.path().join("link.jsonl");
        std::fs::write(
            &target,
            "{\"type\":\"PLANNER_RESPONSE\",\"input_tokens\":500,\"cache_read_tokens\":100,\"output_tokens\":50}\n",
        )
        .expect("write target");
        std::os::unix::fs::symlink(&target, &link).expect("create symlink");

        let summary = read_transcript_summary_bounded(link.to_string_lossy().into_owned()).await;
        assert!(summary.is_none());
    }

    #[tokio::test]
    async fn read_transcript_summary_bounded_returns_none_for_missing_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let missing = dir.path().join("does-not-exist.jsonl");

        let summary = read_transcript_summary_bounded(missing.to_string_lossy().into_owned()).await;
        assert!(summary.is_none());
    }
}
