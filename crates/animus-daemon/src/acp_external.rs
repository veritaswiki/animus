use std::collections::BTreeMap;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use animus_acp::{resolve_provider_binary, AcpError, AcpProviderRegistry};
use animus_protocol::security::scrub_env;
use animus_protocol::{AcpProviderKind, DaemonStreamEvent};
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::watch;

use crate::acp_session::execute_live_acp_turn;
use crate::error::DaemonError;
use crate::openai_compat::{execute_openai_compat_turn, OpenAiCompatTurnOptions};
use crate::state::DaemonState;

const EXTERNAL_PROVIDER_TIMEOUT: Duration = Duration::from_secs(300);

const MAX_EXTERNAL_STDERR_BYTES: usize = 65_536;

const MAX_EXTERNAL_RESPONSE_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct ExternalTurnOutcome {
    pub response_text: String,
    pub stop_reason: String,
}

struct ExternalProcessGuard {
    state: Arc<DaemonState>,
    session_id: String,
    stderr_abort: Option<tokio::task::AbortHandle>,
    disarmed: bool,
}

impl ExternalProcessGuard {
    fn new(
        state: Arc<DaemonState>,
        session_id: String,
        stderr_abort: Option<tokio::task::AbortHandle>,
    ) -> Self {
        Self {
            state,
            session_id,
            stderr_abort,
            disarmed: false,
        }
    }

    fn abort_stderr(&self) {
        if let Some(handle) = &self.stderr_abort {
            handle.abort();
        }
    }

    fn disarm(&mut self) {
        self.disarmed = true;
    }
}

impl Drop for ExternalProcessGuard {
    fn drop(&mut self) {
        if self.disarmed {
            return;
        }
        self.disarmed = true;
        if let Some(handle) = self.stderr_abort.take() {
            handle.abort();
        }
        if let Ok(mut cancels) = self.state.active_external_cancels.try_write() {
            cancels.remove(&self.session_id);
        } else if let Ok(rt) = tokio::runtime::Handle::try_current() {
            let state = Arc::clone(&self.state);
            let session_id = self.session_id.clone();
            rt.spawn(async move {
                state
                    .active_external_cancels
                    .write()
                    .await
                    .remove(&session_id);
            });
        }
    }
}

fn build_external_provider_args(
    provider: AcpProviderKind,
    base_args: &[String],
    prompt_text: &str,
) -> Result<Vec<String>, DaemonError> {
    if prompt_text.contains('\0') {
        return Err(DaemonError::BadRequest(
            "prompt cannot contain NUL bytes".to_string(),
        ));
    }
    match provider {
        AcpProviderKind::ClaudeCode => Ok(vec![
            "--output-format".to_string(),
            "text".to_string(),
            "-p".to_string(),
            "--".to_string(),
            prompt_text.to_string(),
        ]),
        AcpProviderKind::Codex => Ok(vec![
            "exec".to_string(),
            "--skip-git-repo-check".to_string(),
            "--".to_string(),
            prompt_text.to_string(),
        ]),
        AcpProviderKind::Pi => Ok(vec![
            "-p".to_string(),
            "--".to_string(),
            prompt_text.to_string(),
        ]),
        AcpProviderKind::OpenCode => Ok(vec![
            "run".to_string(),
            "--".to_string(),
            prompt_text.to_string(),
        ]),
        AcpProviderKind::Custom => {
            let mut args = base_args.to_vec();
            args.push(prompt_text.to_string());
            Ok(args)
        }
        AcpProviderKind::OpenAiCompat => Err(DaemonError::Internal(
            "openai-compat provider must execute via HTTP client".to_string(),
        )),
        AcpProviderKind::Antigravity => Err(DaemonError::Internal(
            "Antigravity provider must execute via AcpWarmPool".to_string(),
        )),
    }
}

pub async fn execute_session_prompt_turn(
    state: &Arc<DaemonState>,
    session_id: &str,
    turn: u32,
    cwd: &str,
    provider: AcpProviderKind,
    explicit_provider: Option<AcpProviderKind>,
    prompt_text: &str,
) -> Result<ExternalTurnOutcome, DaemonError> {
    execute_session_prompt_turn_with_options(
        state,
        session_id,
        turn,
        cwd,
        provider,
        explicit_provider,
        prompt_text,
        &OpenAiCompatTurnOptions::default(),
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn execute_session_prompt_turn_with_options(
    state: &Arc<DaemonState>,
    session_id: &str,
    turn: u32,
    cwd: &str,
    provider: AcpProviderKind,
    explicit_provider: Option<AcpProviderKind>,
    prompt_text: &str,
    openai_options: &OpenAiCompatTurnOptions,
) -> Result<ExternalTurnOutcome, DaemonError> {
    if provider == AcpProviderKind::Antigravity && state.acp_pool.is_none() {
        let fallback = format!(
            "Accepted prompt on channel '{}': {}",
            state.spec.channel, prompt_text
        );
        state.emit_event(DaemonStreamEvent::TextDelta {
            session_id: session_id.to_string(),
            turn,
            delta: fallback.clone(),
        });
        return Ok(ExternalTurnOutcome {
            response_text: fallback,
            stop_reason: "end_turn".to_string(),
        });
    }

    let turn_id = format!("{session_id}:turn-{turn}");
    state.emit_thinking_delta(
        session_id.to_string(),
        turn_id.clone(),
        Some(format!("Connecting to {provider}…")),
        "",
        0,
    );

    if provider == AcpProviderKind::Antigravity {
        match execute_live_acp_turn(state, session_id, turn, cwd, prompt_text).await {
            Ok(outcome) => Ok(ExternalTurnOutcome {
                response_text: outcome.response_text,
                stop_reason: outcome.stop_reason,
            }),
            Err(err) if is_acp_auth_required_error(&err) => {
                if explicit_provider != Some(AcpProviderKind::Antigravity) {
                    if let Some(fallback_provider) = state
                        .mesh
                        .find_ready_fallback_provider(&[
                            AcpProviderKind::OpenAiCompat,
                            AcpProviderKind::Pi,
                            AcpProviderKind::Codex,
                        ])
                        .await
                    {
                        tracing::warn!(
                            session_id = %session_id,
                            fallback = %fallback_provider,
                            "Antigravity ACP authentication required (-32000); falling back to ready local provider"
                        );
                        if let Some(sess) = state.sessions.write().await.get_mut(session_id) {
                            sess.provider = fallback_provider;
                        }
                        state.emit_thinking_delta(
                            session_id.to_string(),
                            turn_id,
                            Some(format!("Connecting to {fallback_provider}…")),
                            "",
                            0,
                        );
                        return execute_external_provider_turn_with_options(
                            state,
                            session_id,
                            turn,
                            cwd,
                            fallback_provider,
                            prompt_text,
                            openai_options,
                        )
                        .await
                        .inspect_err(|fb_err| {
                            state.emit_event(DaemonStreamEvent::Error {
                                session_id: Some(session_id.to_string()),
                                code: "external_provider_error".to_string(),
                                message: fb_err.to_string(),
                            });
                        });
                    }
                }
                state.emit_event(DaemonStreamEvent::Error {
                    session_id: Some(session_id.to_string()),
                    code: "acp_auth_required".to_string(),
                    message: "Antigravity ACP requires authentication. Run `animus acp login` or switch to a ready provider (such as openai-compat, pi, or codex).".to_string(),
                });
                Err(err)
            }
            Err(err) => {
                state.emit_event(DaemonStreamEvent::Error {
                    session_id: Some(session_id.to_string()),
                    code: "acp_turn_failed".to_string(),
                    message: err.to_string(),
                });
                Err(err)
            }
        }
    } else {
        execute_external_provider_turn_with_options(
            state,
            session_id,
            turn,
            cwd,
            provider,
            prompt_text,
            openai_options,
        )
        .await
        .inspect_err(|err| {
            state.emit_event(DaemonStreamEvent::Error {
                session_id: Some(session_id.to_string()),
                code: "external_provider_error".to_string(),
                message: err.to_string(),
            });
        })
    }
}

fn is_acp_auth_required_error(err: &DaemonError) -> bool {
    match err {
        DaemonError::Acp(AcpError::Rpc { code, message, .. }) => {
            *code == -32000
                || message
                    .to_ascii_lowercase()
                    .contains("authentication required")
        }
        other => {
            let lower = other.to_string().to_ascii_lowercase();
            lower.contains("-32000") || lower.contains("authentication required")
        }
    }
}

pub async fn execute_external_provider_prompt(
    state: &Arc<DaemonState>,
    session_id: &str,
    turn: u32,
    cwd: &str,
    provider: AcpProviderKind,
    prompt_text: &str,
) -> Result<String, DaemonError> {
    let outcome =
        execute_external_provider_turn(state, session_id, turn, cwd, provider, prompt_text).await?;
    Ok(outcome.response_text)
}

pub async fn execute_external_provider_turn(
    state: &Arc<DaemonState>,
    session_id: &str,
    turn: u32,
    cwd: &str,
    provider: AcpProviderKind,
    prompt_text: &str,
) -> Result<ExternalTurnOutcome, DaemonError> {
    execute_external_provider_turn_with_options(
        state,
        session_id,
        turn,
        cwd,
        provider,
        prompt_text,
        &OpenAiCompatTurnOptions::default(),
    )
    .await
}

pub async fn execute_external_provider_turn_with_options(
    state: &Arc<DaemonState>,
    session_id: &str,
    turn: u32,
    cwd: &str,
    provider: AcpProviderKind,
    prompt_text: &str,
    openai_options: &OpenAiCompatTurnOptions,
) -> Result<ExternalTurnOutcome, DaemonError> {
    if prompt_text.contains('\0') {
        return Err(DaemonError::BadRequest(
            "prompt cannot contain NUL bytes".to_string(),
        ));
    }
    if provider == AcpProviderKind::OpenAiCompat {
        return execute_openai_compat_turn(
            state,
            session_id,
            turn,
            cwd,
            prompt_text,
            openai_options,
        )
        .await;
    }

    let cfg = state.current_config();
    let registry = AcpProviderRegistry::from_config(&cfg.acp)?;
    let spec = registry.get_by_kind(provider).ok_or_else(|| {
        DaemonError::ServiceUnavailable(format!(
            "ACP provider '{provider}' is not registered on this host"
        ))
    })?;

    let Some(binary_path) = resolve_provider_binary(&spec.binary) else {
        return Err(DaemonError::ServiceUnavailable(format!(
            "ACP provider '{}' executable '{}' is not installed on PATH",
            spec.id, spec.binary
        )));
    };

    let args = build_external_provider_args(provider, &spec.base_args, prompt_text)?;

    let mut overrides = BTreeMap::new();
    overrides.insert(
        animus_protocol::ENV_ANIMUS_CHANNEL.to_string(),
        state.spec.channel.as_str().to_string(),
    );
    overrides.insert(
        animus_acp::ENV_ANIMUS_ACP_PROVIDER.to_string(),
        provider.as_str().to_string(),
    );
    let env_map = scrub_env(std::env::vars(), &[] as &[&str], &overrides);

    let mut cmd = Command::new(&binary_path);
    cmd.args(&args)
        .env_clear()
        .envs(env_map)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let trimmed_cwd = cwd.trim();
    if !trimmed_cwd.is_empty() && std::path::Path::new(trimmed_cwd).is_dir() {
        cmd.current_dir(trimmed_cwd);
    }

    let mut child = cmd.spawn().map_err(|err| {
        DaemonError::ServiceUnavailable(format!(
            "failed to spawn provider '{}' executable '{}': {err}",
            spec.id, spec.binary
        ))
    })?;

    let mut stdout = child.stdout.take().ok_or_else(|| {
        DaemonError::Internal(format!("provider '{}' missing piped stdout", spec.id))
    })?;
    let stderr_handle = child.stderr.take().map(|mut err_pipe| {
        tokio::spawn(async move {
            let mut buf = [0u8; 2048];
            let mut collected = Vec::new();
            while let Ok(n) = err_pipe.read(&mut buf).await {
                if n == 0 {
                    break;
                }
                let take_len = n.min(MAX_EXTERNAL_STDERR_BYTES.saturating_sub(collected.len()));
                if let Some(slice) = buf.get(..take_len).filter(|s| !s.is_empty()) {
                    collected.extend_from_slice(slice);
                }
            }
            collected
        })
    });
    let stderr_abort = stderr_handle
        .as_ref()
        .map(tokio::task::JoinHandle::abort_handle);

    let (cancel_tx, mut cancel_rx) = watch::channel(false);
    state
        .active_external_cancels
        .write()
        .await
        .insert(session_id.to_string(), cancel_tx);
    let mut process_guard =
        ExternalProcessGuard::new(Arc::clone(state), session_id.to_string(), stderr_abort);

    let started = Instant::now();
    let deadline = tokio::time::Instant::now() + EXTERNAL_PROVIDER_TIMEOUT;
    let turn_id = format!("{session_id}:turn-{turn}");
    let mut thinking_collapsed = false;
    let mut response_text = String::new();
    let mut response_truncated = false;
    let mut utf8_carry = Vec::new();
    let mut buf = [0u8; 4096];
    let mut cancelled = false;
    let mut timed_out = false;
    let mut read_error: Option<String> = None;

    loop {
        if *cancel_rx.borrow() {
            cancelled = true;
            break;
        }
        tokio::select! {
            biased;
            changed = cancel_rx.changed() => {
                if changed.is_ok() && *cancel_rx.borrow() {
                    cancelled = true;
                    break;
                }
            }
            _ = tokio::time::sleep_until(deadline) => {
                timed_out = true;
                break;
            }
            res = stdout.read(&mut buf) => {
                match res {
                    Ok(0) => break,
                    Ok(n) => {
                        let Some(raw_chunk) = buf.get(..n) else {
                            continue;
                        };
                        let chunk = decode_utf8_stream_chunk(&mut utf8_carry, raw_chunk);
                        if !chunk.is_empty() {
                            let remaining =
                                MAX_EXTERNAL_RESPONSE_BYTES.saturating_sub(response_text.len());
                            let bounded = truncate_utf8_prefix(&chunk, remaining);
                            if !bounded.is_empty() {
                                if !thinking_collapsed {
                                    thinking_collapsed = true;
                                    emit_external_thinking_summary(state, session_id, &turn_id, provider, started);
                                }
                                response_text.push_str(bounded);
                                state.emit_event(DaemonStreamEvent::TextDelta {
                                    session_id: session_id.to_string(),
                                    turn,
                                    delta: bounded.to_string(),
                                });
                            }
                            if bounded.len() < chunk.len() && !response_truncated {
                                response_truncated = true;
                                tracing::warn!(
                                    session_id = %session_id,
                                    provider = %provider,
                                    max_bytes = MAX_EXTERNAL_RESPONSE_BYTES,
                                    "external provider stdout exceeded response cap; truncating further output"
                                );
                            }
                        }
                    }
                    Err(err) => {
                        read_error = Some(err.to_string());
                        break;
                    }
                }
            }
        }
    }

    if !cancelled && !timed_out && read_error.is_none() && !utf8_carry.is_empty() {
        let tail = String::from_utf8_lossy(&utf8_carry).into_owned();
        utf8_carry.clear();
        let remaining = MAX_EXTERNAL_RESPONSE_BYTES.saturating_sub(response_text.len());
        let bounded = truncate_utf8_prefix(&tail, remaining);
        if !bounded.is_empty() {
            if !thinking_collapsed {
                thinking_collapsed = true;
                emit_external_thinking_summary(state, session_id, &turn_id, provider, started);
            }
            response_text.push_str(bounded);
            state.emit_event(DaemonStreamEvent::TextDelta {
                session_id: session_id.to_string(),
                turn,
                delta: bounded.to_string(),
            });
        }
    }

    let exit_status = if cancelled || timed_out || read_error.is_some() {
        let _ = child.kill().await;
        child.wait().await.ok()
    } else {
        tokio::select! {
            biased;
            changed = cancel_rx.changed() => {
                if changed.is_ok() && *cancel_rx.borrow() {
                    cancelled = true;
                    let _ = child.kill().await;
                    child.wait().await.ok()
                } else {
                    child.wait().await.ok()
                }
            }
            _ = tokio::time::sleep_until(deadline) => {
                timed_out = true;
                let _ = child.kill().await;
                child.wait().await.ok()
            }
            waited = child.wait() => {
                match waited {
                    Ok(st) => Some(st),
                    Err(err) => {
                        read_error = Some(err.to_string());
                        None
                    }
                }
            }
        }
    };

    state
        .active_external_cancels
        .write()
        .await
        .remove(session_id);

    let stderr_bytes = match stderr_handle {
        Some(h) => match tokio::time::timeout(Duration::from_secs(2), h).await {
            Ok(Ok(bytes)) => bytes,
            Ok(Err(_)) => Vec::new(),
            Err(_) => {
                process_guard.abort_stderr();
                Vec::new()
            }
        },
        None => Vec::new(),
    };
    process_guard.disarm();
    let stderr = String::from_utf8_lossy(&stderr_bytes).trim().to_string();

    if !thinking_collapsed {
        emit_external_thinking_summary(state, session_id, &turn_id, provider, started);
    }

    if timed_out {
        return Err(DaemonError::ServiceUnavailable(format!(
            "provider '{}' timed out after {}s",
            spec.id,
            EXTERNAL_PROVIDER_TIMEOUT.as_secs()
        )));
    }

    if let Some(err_msg) = read_error {
        return Err(DaemonError::Internal(format!(
            "provider '{}' I/O failed: {err_msg}",
            spec.id
        )));
    }

    if cancelled {
        let partial = response_text.trim().to_string();
        update_estimated_session_meter(state, session_id, turn, prompt_text, &partial).await;
        return Ok(ExternalTurnOutcome {
            response_text: partial,
            stop_reason: "cancelled".to_string(),
        });
    }

    let status = exit_status.ok_or_else(|| {
        DaemonError::Internal(format!("provider '{}' wait failed without status", spec.id))
    })?;

    let stdout_trimmed = response_text.trim().to_string();
    if !status.success() {
        return Err(DaemonError::Internal(format!(
            "provider '{}' exited with code {:?}: {}",
            spec.id,
            status.code(),
            if stderr.is_empty() {
                &stdout_trimmed
            } else {
                &stderr
            }
        )));
    }

    let reply = if stdout_trimmed.is_empty() && !stderr.is_empty() {
        state.emit_event(DaemonStreamEvent::TextDelta {
            session_id: session_id.to_string(),
            turn,
            delta: stderr.clone(),
        });
        stderr
    } else {
        stdout_trimmed
    };

    update_estimated_session_meter(state, session_id, turn, prompt_text, &reply).await;
    Ok(ExternalTurnOutcome {
        response_text: reply,
        stop_reason: "end_turn".to_string(),
    })
}

fn emit_external_thinking_summary(
    state: &DaemonState,
    session_id: &str,
    turn_id: &str,
    provider: AcpProviderKind,
    started: Instant,
) {
    let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    state.emit_thinking_summary(
        session_id.to_string(),
        turn_id.to_string(),
        format!("Connected to {provider}"),
        elapsed_ms,
        0,
    );
}

async fn update_estimated_session_meter(
    state: &DaemonState,
    session_id: &str,
    turn: u32,
    prompt_text: &str,
    reply_text: &str,
) {
    let est_input = ((prompt_text.len() as u64).saturating_add(3) / 4).max(1);
    let est_output = if reply_text.is_empty() {
        0
    } else {
        ((reply_text.len() as u64).saturating_add(3) / 4).max(1)
    };
    let mut sessions = state.sessions.write().await;
    if let Some(sess) = sessions.get_mut(session_id) {
        sess.meter.turn = turn;
        sess.meter.input_tokens = sess.meter.input_tokens.saturating_add(est_input);
        sess.meter.output_tokens = sess.meter.output_tokens.saturating_add(est_output);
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

fn decode_utf8_stream_chunk(carry: &mut Vec<u8>, incoming: &[u8]) -> String {
    carry.extend_from_slice(incoming);
    let mut out = String::new();
    loop {
        match std::str::from_utf8(carry) {
            Ok(valid) => {
                out.push_str(valid);
                carry.clear();
                break;
            }
            Err(err) => {
                let valid_up_to = err.valid_up_to();
                if valid_up_to > 0 {
                    if let Some(valid) = carry
                        .get(..valid_up_to)
                        .and_then(|bytes| std::str::from_utf8(bytes).ok())
                    {
                        out.push_str(valid);
                    }
                    carry.drain(..valid_up_to);
                }
                match err.error_len() {
                    Some(bad_len) => {
                        out.push('\u{FFFD}');
                        let drain_len = bad_len.min(carry.len());
                        carry.drain(..drain_len);
                    }
                    None => break,
                }
            }
        }
    }
    out
}

fn truncate_utf8_prefix(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text.get(..end).unwrap_or("")
}

#[cfg(test)]
mod tests {
    use animus_protocol::{Channel, ChannelSpec, ProfileConfig};
    use tempfile::tempdir;

    use super::*;

    #[test]
    fn decode_utf8_stream_chunk_handles_split_multibyte_cjk_boundaries() {
        let full = "你好Animus世界";
        let bytes = full.as_bytes();
        let mut carry = Vec::new();
        let mut out = String::new();
        for chunk in bytes.chunks(2) {
            out.push_str(&decode_utf8_stream_chunk(&mut carry, chunk));
        }
        assert!(carry.is_empty());
        assert_eq!(out, full);
    }

    #[test]
    fn decode_utf8_stream_chunk_handles_malformed_and_truncated_sequences() {
        let mut carry = Vec::new();
        let part1 = decode_utf8_stream_chunk(&mut carry, &[b'o', b'k', 0xFF, 0xE4, 0xBD]);
        assert_eq!(part1, "ok\u{FFFD}");
        assert_eq!(carry, vec![0xE4, 0xBD]);

        let part2 = decode_utf8_stream_chunk(&mut carry, &[0xA0, 0x80, b'!']);
        assert_eq!(part2, "你\u{FFFD}!");
        assert!(carry.is_empty());
    }

    #[test]
    fn truncate_utf8_prefix_respects_multibyte_cjk_boundaries() {
        let text = "你好世界";
        assert_eq!(truncate_utf8_prefix(text, 0), "");
        assert_eq!(truncate_utf8_prefix(text, 1), "");
        assert_eq!(truncate_utf8_prefix(text, 2), "");
        assert_eq!(truncate_utf8_prefix(text, 3), "你");
        assert_eq!(truncate_utf8_prefix(text, 4), "你");
        assert_eq!(truncate_utf8_prefix(text, 5), "你");
        assert_eq!(truncate_utf8_prefix(text, 6), "你好");
        assert_eq!(truncate_utf8_prefix(text, 12), "你好世界");
        assert_eq!(truncate_utf8_prefix(text, 100), "你好世界");
    }

    #[test]
    fn build_external_provider_args_guards_flags_and_rejects_nul() {
        let flag_prompt = "--dangerously-skip-permissions";
        assert_eq!(
            build_external_provider_args(AcpProviderKind::ClaudeCode, &[], flag_prompt).unwrap(),
            vec!["--output-format", "text", "-p", "--", flag_prompt]
        );
        assert_eq!(
            build_external_provider_args(AcpProviderKind::Codex, &[], flag_prompt).unwrap(),
            vec!["exec", "--skip-git-repo-check", "--", flag_prompt]
        );
        assert_eq!(
            build_external_provider_args(AcpProviderKind::Pi, &[], flag_prompt).unwrap(),
            vec!["-p", "--", flag_prompt]
        );
        assert_eq!(
            build_external_provider_args(AcpProviderKind::OpenCode, &[], flag_prompt).unwrap(),
            vec!["run", "--", flag_prompt]
        );
        assert_eq!(
            build_external_provider_args(
                AcpProviderKind::Custom,
                &["-c".to_string(), "echo $1".to_string(), "sh".to_string()],
                flag_prompt
            )
            .unwrap(),
            vec!["-c", "echo $1", "sh", flag_prompt]
        );

        let nul_err =
            build_external_provider_args(AcpProviderKind::Codex, &[], "hello\0world").unwrap_err();
        assert!(matches!(nul_err, DaemonError::BadRequest(_)));
    }

    #[tokio::test]
    async fn dropping_external_process_guard_cleans_cancel_map_and_aborts_stderr() {
        let tmp = tempdir().unwrap();
        let spec = ChannelSpec::from_profile_dir(Channel::Dev, tmp.path().join(".animus-dev"));
        let state = DaemonState::new(spec, ProfileConfig::default(), None).unwrap();

        let (tx, _rx) = watch::channel(false);
        state
            .active_external_cancels
            .write()
            .await
            .insert("sess-ext-drop".to_string(), tx);

        let stderr_task = tokio::spawn(async {
            tokio::time::sleep(Duration::from_secs(30)).await;
        });
        let guard = ExternalProcessGuard::new(
            Arc::clone(&state),
            "sess-ext-drop".to_string(),
            Some(stderr_task.abort_handle()),
        );
        drop(guard);

        assert!(!state
            .active_external_cancels
            .read()
            .await
            .contains_key("sess-ext-drop"));
        let join_res = stderr_task.await;
        assert!(join_res.is_err());
        assert!(join_res.unwrap_err().is_cancelled());
    }
}
