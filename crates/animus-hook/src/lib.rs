#![forbid(unsafe_code)]

pub mod policy_envelope;

use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use animus_protocol::hook::{
    evaluate_pre_tool_use, fail_safe_local_response, HookDecision, HookEvent, HookInput, HookOutput,
};
use animus_protocol::kguard::{DENY_MALFORMED_INPUT, DENY_OVERSIZED_INPUT};
use animus_protocol::{ensure_path_outside_repo, AcpProviderKind, ChannelSpec, ProfileConfig};

pub use policy_envelope::{
    clear_policy_envelope_cache, dispatch_before_start, dispatch_lifecycle_phase,
    dispatch_post_tool_result, dispatch_pre_settle, dispatch_pre_tool_call,
    load_policy_envelope_bounded, load_policy_envelope_cached, HookLifecyclePhase,
    MAX_POLICY_ENVELOPE_BYTES,
};

pub const DEFAULT_UDS_TIMEOUT_MS: u64 = 250;

pub const MAX_HOOK_STDIN_BYTES: usize = 256 * 1024;

pub const MAX_UDS_RESPONSE_BYTES: usize = 256 * 1024;

pub const MAX_HOOK_CONFIG_BYTES: usize = 1024 * 1024;

pub const ENV_ANIMUS_ACP_PROVIDER: &str = "ANIMUS_ACP_PROVIDER";

pub const HEADER_ANIMUS_ACP_PROVIDER: &str = "X-Animus-Acp-Provider";

pub const ENV_ANIMUS_NOEMA_LOCUS_ID: &str = "ANIMUS_NOEMA_LOCUS_ID";

pub const HEADER_ANIMUS_NOEMA_LOCUS: &str = "X-Animus-Noema-Locus";

pub fn parse_acp_provider_hint(raw: Option<&str>) -> Option<AcpProviderKind> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() {
        return None;
    }
    AcpProviderKind::parse(trimmed).ok()
}

pub fn resolve_acp_provider_from_env() -> Option<AcpProviderKind> {
    let raw = std::env::var(ENV_ANIMUS_ACP_PROVIDER).ok();
    parse_acp_provider_hint(raw.as_deref())
}

pub fn parse_noema_locus_hint(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() || trimmed.len() > 128 {
        return None;
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
    {
        return None;
    }
    Some(trimmed.to_string())
}

pub fn resolve_noema_locus_from_env() -> Option<String> {
    let raw = std::env::var(ENV_ANIMUS_NOEMA_LOCUS_ID).ok();
    parse_noema_locus_hint(raw.as_deref())
}

fn read_regular_config_bounded(path: &Path) -> Result<String, String> {
    let meta = fs::symlink_metadata(path)
        .map_err(|e| format!("failed to inspect '{}': {e}", path.display()))?;
    let file_type = meta.file_type();
    if file_type.is_symlink() {
        return Err(format!(
            "refusing to read symlink config '{}'",
            path.display()
        ));
    }
    if !file_type.is_file() {
        return Err(format!(
            "refusing to read non-regular config '{}'",
            path.display()
        ));
    }
    let file =
        fs::File::open(path).map_err(|e| format!("failed to open '{}': {e}", path.display()))?;
    let mut raw = Vec::new();
    let max_bytes = (MAX_HOOK_CONFIG_BYTES as u64)
        .checked_add(1)
        .ok_or_else(|| "config size limit overflow".to_string())?;
    file.take(max_bytes)
        .read_to_end(&mut raw)
        .map_err(|e| format!("failed to read '{}': {e}", path.display()))?;
    if raw.len() > MAX_HOOK_CONFIG_BYTES {
        return Err(format!(
            "config '{}' exceeded maximum allowed size of {MAX_HOOK_CONFIG_BYTES} bytes",
            path.display()
        ));
    }
    String::from_utf8(raw)
        .map_err(|e| format!("config '{}' is not valid UTF-8: {e}", path.display()))
}

pub fn validate_hook_channel_spec(spec: &ChannelSpec) -> Result<(), String> {
    ensure_path_outside_repo(&spec.profile_dir, None).map_err(|e| e.to_string())?;
    match fs::symlink_metadata(&spec.profile_dir) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(format!(
                "refusing to use symlink profile directory '{}'",
                spec.profile_dir.display()
            ));
        }
        Ok(_) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => {
            return Err(format!(
                "failed to inspect profile directory '{}': {e}",
                spec.profile_dir.display()
            ));
        }
    }
    match fs::symlink_metadata(&spec.config_file) {
        Ok(_) => {
            let raw = read_regular_config_bounded(&spec.config_file)?;
            let cfg = ProfileConfig::parse_toml(&raw).map_err(|e| {
                format!(
                    "invalid profile config '{}': {e}",
                    spec.config_file.display()
                )
            })?;
            if cfg.channel.mode != spec.channel {
                return Err(format!(
                    "cross-channel config violation: resolved channel '{}' but '{}' declares channel.mode = '{}'",
                    spec.channel,
                    spec.config_file.display(),
                    cfg.channel.mode
                ));
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => {
            return Err(format!(
                "failed to inspect '{}': {e}",
                spec.config_file.display()
            ));
        }
    }
    Ok(())
}

pub fn resolve_hook_channel_spec(
    home_dir: &Path,
    channel_override: Option<&str>,
    profile_dir_override: Option<&str>,
) -> Result<ChannelSpec, String> {
    let spec = ChannelSpec::resolve_isolated(home_dir, channel_override, profile_dir_override)
        .map_err(|e| e.to_string())?;
    validate_hook_channel_spec(&spec)?;
    Ok(spec)
}

pub fn dispatch_hook(
    event: HookEvent,
    socket_path: &Path,
    timeout: Duration,
    stdin_json: &str,
) -> serde_json::Value {
    if stdin_json.len() > MAX_HOOK_STDIN_BYTES {
        return HookOutput::deny(format!(
            "{DENY_OVERSIZED_INPUT}: hook stdin exceeded maximum allowed size of {MAX_HOOK_STDIN_BYTES} bytes"
        ))
        .to_json_value();
    }

    if stdin_json.trim().is_empty() {
        return HookOutput::deny(format!(
            "{DENY_MALFORMED_INPUT}: hook stdin payload must not be empty"
        ))
        .to_json_value();
    }

    let payload_value = match serde_json::from_str::<serde_json::Value>(stdin_json) {
        Ok(val) if val.is_object() => val,
        Ok(_) => {
            return HookOutput::deny(format!(
                "{DENY_MALFORMED_INPUT}: hook stdin root payload must be a JSON object"
            ))
            .to_json_value();
        }
        Err(err) => {
            return HookOutput::deny(format!(
                "{DENY_MALFORMED_INPUT}: malformed JSON on hook stdin: {err}"
            ))
            .to_json_value();
        }
    };

    let input: HookInput = match serde_json::from_value(payload_value.clone()) {
        Ok(parsed) => parsed,
        Err(err) => {
            return HookOutput::deny(format!(
                "{DENY_MALFORMED_INPUT}: invalid hook payload schema: {err}"
            ))
            .to_json_value();
        }
    };

    if event == HookEvent::PreToolUse {
        let local_gate = evaluate_pre_tool_use(&input);
        if matches!(
            local_gate.decision,
            Some(HookDecision::Deny | HookDecision::Halt | HookDecision::RequireApproval)
        ) {
            return local_gate.to_json_value();
        }
    }

    if let Ok(daemon_reply) = post_hook_over_uds(socket_path, event, &payload_value, timeout) {
        return daemon_reply;
    }

    fail_safe_local_response(event, &input).to_json_value()
}

pub fn post_hook_over_uds(
    socket_path: &Path,
    event: HookEvent,
    body: &serde_json::Value,
    timeout: Duration,
) -> Result<serde_json::Value, String> {
    let provider = resolve_acp_provider_from_env();
    let noema_locus = resolve_noema_locus_from_env();
    post_hook_over_uds_with_context(
        socket_path,
        event,
        body,
        timeout,
        provider,
        noema_locus.as_deref(),
    )
}

pub fn post_hook_over_uds_with_provider(
    socket_path: &Path,
    event: HookEvent,
    body: &serde_json::Value,
    timeout: Duration,
    provider: Option<AcpProviderKind>,
) -> Result<serde_json::Value, String> {
    post_hook_over_uds_with_context(socket_path, event, body, timeout, provider, None)
}

pub fn post_hook_over_uds_with_context(
    socket_path: &Path,
    event: HookEvent,
    body: &serde_json::Value,
    timeout: Duration,
    provider: Option<AcpProviderKind>,
    noema_locus_id: Option<&str>,
) -> Result<serde_json::Value, String> {
    let body_bytes = serde_json::to_vec(body).map_err(|e| format!("encode body: {e}"))?;
    if body_bytes.len() > MAX_HOOK_STDIN_BYTES {
        return Err(format!(
            "uds request body exceeded maximum allowed size of {MAX_HOOK_STDIN_BYTES} bytes"
        ));
    }

    let socket_meta = fs::symlink_metadata(socket_path).map_err(|e| format!("uds inspect: {e}"))?;
    if socket_meta.file_type().is_symlink() {
        return Err(format!(
            "refusing to connect to symlink UDS socket '{}'",
            socket_path.display()
        ));
    }

    let mut stream = UnixStream::connect(socket_path).map_err(|e| format!("uds connect: {e}"))?;
    stream
        .set_read_timeout(Some(timeout))
        .map_err(|e| format!("set read timeout: {e}"))?;
    stream
        .set_write_timeout(Some(timeout))
        .map_err(|e| format!("set write timeout: {e}"))?;

    let path = format!("/api/v1/hooks/{}", event.as_kebab());
    let provider_header = provider
        .map(|p| format!("{HEADER_ANIMUS_ACP_PROVIDER}: {}\r\n", p.as_str()))
        .unwrap_or_default();
    let locus_header = parse_noema_locus_hint(noema_locus_id)
        .map(|id| format!("{HEADER_ANIMUS_NOEMA_LOCUS}: {id}\r\n"))
        .unwrap_or_default();
    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\n{provider_header}{locus_header}Content-Length: {}\r\nConnection: close\r\n\r\n",
        body_bytes.len()
    );

    let mut wire = Vec::with_capacity(req.len() + body_bytes.len());
    wire.extend_from_slice(req.as_bytes());
    wire.extend_from_slice(&body_bytes);

    stream
        .write_all(&wire)
        .and_then(|()| stream.flush())
        .map_err(|e| format!("uds write: {e}"))?;

    let mut raw_resp = Vec::with_capacity(1024);
    stream
        .take((MAX_UDS_RESPONSE_BYTES + 1) as u64)
        .read_to_end(&mut raw_resp)
        .map_err(|e| format!("uds read: {e}"))?;
    if raw_resp.len() > MAX_UDS_RESPONSE_BYTES {
        return Err(format!(
            "uds response exceeded maximum allowed size of {MAX_UDS_RESPONSE_BYTES} bytes"
        ));
    }

    parse_http_json_response(&raw_resp)
}

fn parse_http_json_response(raw: &[u8]) -> Result<serde_json::Value, String> {
    let header_end = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| "malformed HTTP response over UDS".to_string())?;
    let header_bytes = raw
        .get(..header_end)
        .ok_or_else(|| "malformed HTTP headers over UDS".to_string())?;
    let headers = std::str::from_utf8(header_bytes).map_err(|e| e.to_string())?;
    let status_line = headers.lines().next().unwrap_or_default();
    let status_code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(500);
    if !(200..300).contains(&status_code) {
        return Err(format!("daemon returned HTTP {status_code}"));
    }

    let body_start = header_end
        .checked_add(4)
        .ok_or_else(|| "malformed HTTP header boundary".to_string())?;
    let body_slice = raw
        .get(body_start..)
        .ok_or_else(|| "malformed HTTP body boundary".to_string())?;
    let is_chunked = headers.lines().any(|line| {
        let lc = line.to_ascii_lowercase();
        lc.starts_with("transfer-encoding:") && lc.contains("chunked")
    });

    let decoded = if is_chunked {
        decode_chunked_body(body_slice)?
    } else {
        body_slice.to_vec()
    };

    if decoded.is_empty() {
        return Ok(serde_json::json!({}));
    }
    serde_json::from_slice(&decoded).map_err(|e| format!("parse daemon JSON: {e}"))
}

fn decode_chunked_body(mut input: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut saw_terminator = false;
    while let Some(crlf) = input.windows(2).position(|w| w == b"\r\n") {
        let size_bytes = input
            .get(..crlf)
            .ok_or_else(|| "malformed chunk size header".to_string())?;
        let size_str = std::str::from_utf8(size_bytes)
            .map_err(|e| e.to_string())?
            .split(';')
            .next()
            .unwrap_or_default()
            .trim();
        let size = usize::from_str_radix(size_str, 16).map_err(|e| format!("chunk size: {e}"))?;
        let after_crlf = crlf
            .checked_add(2)
            .ok_or_else(|| "chunk header offset overflow".to_string())?;
        input = input
            .get(after_crlf..)
            .ok_or_else(|| "truncated chunk header".to_string())?;
        if size == 0 {
            saw_terminator = true;
            break;
        }
        let next_len = out
            .len()
            .checked_add(size)
            .ok_or_else(|| "chunked body size overflow".to_string())?;
        if next_len > MAX_UDS_RESPONSE_BYTES {
            return Err(format!(
                "decoded chunked body exceeded maximum allowed size of {MAX_UDS_RESPONSE_BYTES} bytes"
            ));
        }
        let chunk = input
            .get(..size)
            .ok_or_else(|| "truncated chunked body".to_string())?;
        out.extend_from_slice(chunk);
        input = input
            .get(size..)
            .ok_or_else(|| "truncated chunked body".to_string())?;
        if !input.starts_with(b"\r\n") {
            return Err("missing CRLF after chunk payload".to_string());
        }
        input = input
            .get(2..)
            .ok_or_else(|| "truncated chunk CRLF".to_string())?;
    }
    if !saw_terminator {
        return Err("truncated chunked body: missing terminating 0-size chunk".to_string());
    }
    Ok(out)
}

#[cfg(test)]
mod hook_test;
