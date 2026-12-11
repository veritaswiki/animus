#![forbid(unsafe_code)]

pub mod control_plane;
mod control_plane_spi;
pub mod policy_envelope;
pub mod policy_guard;
pub mod redaction;
pub mod uds_server;

use std::fmt::Display;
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

pub use animus_protocol::sidecar::{DENY_DRAFT_EXPIRED, DENY_DRAFT_NOT_FOUND};
pub use control_plane::{
    InMemoryDualMemory, InMemorySecretProvider, SidecarControlPlane, MAX_FACT_ENTRIES,
    MAX_SECRET_ALIASES, MAX_STATE_ENTRIES,
};
pub use policy_envelope::{
    clear_policy_envelope_cache, dispatch_before_start, dispatch_lifecycle_phase,
    dispatch_post_tool_result, dispatch_pre_settle, dispatch_pre_tool_call,
    load_policy_envelope_bounded, load_policy_envelope_cached, HookLifecyclePhase,
    MAX_POLICY_ENVELOPE_BYTES,
};
pub use policy_guard::{
    evaluate_sidecar_json, evaluate_sidecar_request, SidecarPolicyConfig, SidecarRequest,
    SidecarResponse, WriteDomainLock, DENY_BANNED_MODEL, DENY_CACHE_PREFIX_DRIFT,
    DENY_EFFORT_DRIFT, DENY_MALFORMED_REQUEST, DENY_MODEL_DRIFT, DENY_PREFIX_RATIO_BREACH,
    DENY_PROSE_COMMENT, DENY_TOOL_DRIFT, DENY_WRITE_DOMAIN_CONFLICT,
};
pub use redaction::{redact_json_value, redact_text, RedactionReport};
pub use uds_server::{
    bind_uds_listener, read_frame, serve_uds, serve_uds_with_control_plane,
    serve_uds_with_shutdown, write_frame, UdsServerConfig, UdsSidecarClient,
    DEFAULT_SERVER_IO_TIMEOUT_MS, MAX_CONCURRENT_UDS_CLIENTS, MAX_UDS_FRAME_BYTES,
};

pub const DEFAULT_UDS_TIMEOUT_MS: u64 = 250;
pub const MAX_HOOK_STDIN_BYTES: usize = 256 * 1024;
pub const MAX_UDS_RESPONSE_BYTES: usize = 256 * 1024;
pub const MAX_HOOK_CONFIG_BYTES: usize = 1024 * 1024;
pub const ENV_ANIMUS_ACP_PROVIDER: &str = "ANIMUS_ACP_PROVIDER";
pub const HEADER_ANIMUS_ACP_PROVIDER: &str = "X-Animus-Acp-Provider";
pub const ENV_ANIMUS_NOEMA_LOCUS_ID: &str = "ANIMUS_NOEMA_LOCUS_ID";
pub const HEADER_ANIMUS_NOEMA_LOCUS: &str = "X-Animus-Noema-Locus";

fn deny_json(code: &str, msg: impl Display) -> serde_json::Value {
    HookOutput::deny(format!("{code}: {msg}")).to_json_value()
}

pub fn parse_acp_provider_hint(raw: Option<&str>) -> Option<AcpProviderKind> {
    let trimmed = raw?.trim();
    (!trimmed.is_empty())
        .then(|| AcpProviderKind::parse(trimmed).ok())
        .flatten()
}

pub fn resolve_acp_provider_from_env() -> Option<AcpProviderKind> {
    parse_acp_provider_hint(std::env::var(ENV_ANIMUS_ACP_PROVIDER).ok().as_deref())
}

pub fn parse_noema_locus_hint(raw: Option<&str>) -> Option<String> {
    let t = raw?.trim();
    if t.is_empty() || t.len() > 128 {
        return None;
    }
    let ok = t
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'));
    ok.then(|| t.to_string())
}

pub fn resolve_noema_locus_from_env() -> Option<String> {
    parse_noema_locus_hint(std::env::var(ENV_ANIMUS_NOEMA_LOCUS_ID).ok().as_deref())
}

pub(crate) fn read_regular_utf8_bounded(
    path: &Path,
    max_bytes: usize,
    label: &str,
) -> Result<String, String> {
    let p = path.display();
    let meta =
        fs::symlink_metadata(path).map_err(|e| format!("failed to inspect {label} '{p}': {e}"))?;
    let ft = meta.file_type();
    if ft.is_symlink() {
        return Err(format!("refusing to read symlink {label} '{p}'"));
    }
    if !ft.is_file() {
        return Err(format!("refusing to read non-regular {label} '{p}'"));
    }
    let file = fs::File::open(path).map_err(|e| format!("failed to open {label} '{p}': {e}"))?;
    let cap = (max_bytes as u64)
        .checked_add(1)
        .ok_or_else(|| "size limit overflow".to_string())?;
    let mut raw = Vec::new();
    file.take(cap)
        .read_to_end(&mut raw)
        .map_err(|e| format!("failed to read {label} '{p}': {e}"))?;
    if raw.len() > max_bytes {
        return Err(format!(
            "{label} '{p}' exceeded maximum allowed size of {max_bytes} bytes"
        ));
    }
    String::from_utf8(raw).map_err(|e| format!("{label} '{p}' is not valid UTF-8: {e}"))
}

pub fn validate_hook_channel_spec(spec: &ChannelSpec) -> Result<(), String> {
    ensure_path_outside_repo(&spec.profile_dir, None).map_err(|e| e.to_string())?;
    let pd = spec.profile_dir.display();
    match fs::symlink_metadata(&spec.profile_dir) {
        Ok(m) if m.file_type().is_symlink() => {
            return Err(format!("refusing to use symlink profile directory '{pd}'"));
        }
        Ok(_) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(format!("failed to inspect profile directory '{pd}': {e}")),
    }
    let cf = spec.config_file.display();
    match fs::symlink_metadata(&spec.config_file) {
        Ok(_) => {
            let raw =
                read_regular_utf8_bounded(&spec.config_file, MAX_HOOK_CONFIG_BYTES, "config")?;
            let cfg = ProfileConfig::parse_toml(&raw)
                .map_err(|e| format!("invalid profile config '{cf}': {e}"))?;
            if cfg.channel.mode != spec.channel {
                return Err(format!(
                    "cross-channel config violation: resolved channel '{}' but '{cf}' declares channel.mode = '{}'",
                    spec.channel, cfg.channel.mode
                ));
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(format!("failed to inspect '{cf}': {e}")),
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
        return deny_json(
            DENY_OVERSIZED_INPUT,
            format!("hook stdin exceeded maximum allowed size of {MAX_HOOK_STDIN_BYTES} bytes"),
        );
    }
    if stdin_json.trim().is_empty() {
        return deny_json(DENY_MALFORMED_INPUT, "hook stdin payload must not be empty");
    }
    let payload_value = match serde_json::from_str::<serde_json::Value>(stdin_json) {
        Ok(val) if val.is_object() => val,
        Ok(_) => {
            return deny_json(
                DENY_MALFORMED_INPUT,
                "hook stdin root payload must be a JSON object",
            )
        }
        Err(err) => {
            return deny_json(
                DENY_MALFORMED_INPUT,
                format!("malformed JSON on hook stdin: {err}"),
            )
        }
    };
    let input: HookInput = match serde_json::from_value(payload_value.clone()) {
        Ok(parsed) => parsed,
        Err(err) => {
            return deny_json(
                DENY_MALFORMED_INPUT,
                format!("invalid hook payload schema: {err}"),
            )
        }
    };
    if event == HookEvent::PreToolUse {
        let local = evaluate_pre_tool_use(&input);
        if matches!(
            local.decision,
            Some(HookDecision::Deny | HookDecision::Halt | HookDecision::RequireApproval)
        ) {
            return local.to_json_value();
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
    let locus = resolve_noema_locus_from_env();
    post_hook_over_uds_with_context(
        socket_path,
        event,
        body,
        timeout,
        provider,
        locus.as_deref(),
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
    let meta = fs::symlink_metadata(socket_path).map_err(|e| format!("uds inspect: {e}"))?;
    if meta.file_type().is_symlink() {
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
    let prov = provider
        .map(|p| format!("{HEADER_ANIMUS_ACP_PROVIDER}: {}\r\n", p.as_str()))
        .unwrap_or_default();
    let locus = parse_noema_locus_hint(noema_locus_id)
        .map(|id| format!("{HEADER_ANIMUS_NOEMA_LOCUS}: {id}\r\n"))
        .unwrap_or_default();
    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\n{prov}{locus}Content-Length: {}\r\nConnection: close\r\n\r\n",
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
    let end = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or("malformed HTTP response over UDS")?;
    let hdr_bytes = raw.get(..end).ok_or("malformed HTTP headers over UDS")?;
    let headers = std::str::from_utf8(hdr_bytes).map_err(|e| e.to_string())?;
    let status = headers
        .lines()
        .next()
        .unwrap_or_default()
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(500);
    if !(200..300).contains(&status) {
        return Err(format!("daemon returned HTTP {status}"));
    }
    let body_start = end.checked_add(4).ok_or("malformed HTTP header boundary")?;
    let body_slice = raw
        .get(body_start..)
        .ok_or("malformed HTTP body boundary")?;
    let chunked = headers.lines().any(|l| {
        let lc = l.to_ascii_lowercase();
        lc.starts_with("transfer-encoding:") && lc.contains("chunked")
    });
    let decoded = if chunked {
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
    let (mut out, mut saw_term) = (Vec::new(), false);
    while let Some(crlf) = input.windows(2).position(|w| w == b"\r\n") {
        let sz_bytes = input.get(..crlf).ok_or("malformed chunk size header")?;
        let sz_str = std::str::from_utf8(sz_bytes)
            .map_err(|e| e.to_string())?
            .split(';')
            .next()
            .unwrap_or_default()
            .trim();
        let size = usize::from_str_radix(sz_str, 16).map_err(|e| format!("chunk size: {e}"))?;
        let after = crlf.checked_add(2).ok_or("chunk header offset overflow")?;
        input = input.get(after..).ok_or("truncated chunk header")?;
        if size == 0 {
            saw_term = true;
            break;
        }
        let next_len = out
            .len()
            .checked_add(size)
            .ok_or("chunked body size overflow")?;
        if next_len > MAX_UDS_RESPONSE_BYTES {
            return Err(format!("decoded chunked body exceeded maximum allowed size of {MAX_UDS_RESPONSE_BYTES} bytes"));
        }
        out.extend_from_slice(input.get(..size).ok_or("truncated chunked body")?);
        input = input.get(size..).ok_or("truncated chunked body")?;
        if !input.starts_with(b"\r\n") {
            return Err("missing CRLF after chunk payload".to_string());
        }
        input = input.get(2..).ok_or("truncated chunk CRLF")?;
    }
    if !saw_term {
        return Err("truncated chunked body: missing terminating 0-size chunk".to_string());
    }
    Ok(out)
}

#[cfg(test)]
mod hook_test;
