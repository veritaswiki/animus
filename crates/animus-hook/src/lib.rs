//! Low-latency (<2ms cold-start) synchronous Antigravity ACP lifecycle hook thin client.
#![forbid(unsafe_code)]
//!
//! Connects directly to `animus-daemon` over the active channel's `0600` Unix Domain Socket
//! using zero-runtime blocking `UnixStream` I/O with a tight timeout so ACP turns are never
//! stalled even if the daemon is restarting or offline.
//!
//! All hook wire DTOs and stateless security evaluators (`PreToolUse`, `PostToolUse`, `Stop`)
//! live canonically in [`animus_protocol::hook`].

use std::fs;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use animus_protocol::hook::{fail_safe_local_response, HookEvent, HookInput};
use animus_protocol::{ensure_path_outside_repo, AcpProviderKind, ChannelSpec, ProfileConfig};

/// Default short UDS IPC timeout so a dead/stalled daemon never hangs ACP.
pub const DEFAULT_UDS_TIMEOUT_MS: u64 = 250;

/// Maximum hook stdin payload accepted by `animus-hook` (256 KiB) to prevent unbounded allocation.
pub const MAX_HOOK_STDIN_BYTES: usize = 256 * 1024;

/// Maximum UDS HTTP response size accepted from `animus-daemon` (256 KiB) to prevent OOM DoS.
pub const MAX_UDS_RESPONSE_BYTES: usize = 256 * 1024;

/// Environment variable identifying the calling ACP engine provider (e.g. `antigravity`, `claude-code`).
pub const ENV_ANIMUS_ACP_PROVIDER: &str = "ANIMUS_ACP_PROVIDER";

/// HTTP header forwarded over `0600` UDS to inform `animus-daemon` of the calling ACP provider.
pub const HEADER_ANIMUS_ACP_PROVIDER: &str = "X-Animus-Acp-Provider";

/// Environment variable identifying the active Project NOEMA locus (e.g. `locus-prime-01`).
pub const ENV_ANIMUS_NOEMA_LOCUS_ID: &str = "ANIMUS_NOEMA_LOCUS_ID";

/// HTTP header forwarded over `0600` UDS to bind hook telemetry to a specific NOEMA locus.
pub const HEADER_ANIMUS_NOEMA_LOCUS: &str = "X-Animus-Noema-Locus";

/// Parses an optional `ANIMUS_ACP_PROVIDER` context string fail-safely (returns `None` on empty/unknown).
pub fn parse_acp_provider_hint(raw: Option<&str>) -> Option<AcpProviderKind> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() {
        return None;
    }
    AcpProviderKind::parse(trimmed).ok()
}

/// Reads the optional `ANIMUS_ACP_PROVIDER` context variable from the current process environment.
pub fn resolve_acp_provider_from_env() -> Option<AcpProviderKind> {
    let raw = std::env::var(ENV_ANIMUS_ACP_PROVIDER).ok();
    parse_acp_provider_hint(raw.as_deref())
}

/// Sanitizes an optional `ANIMUS_NOEMA_LOCUS_ID` value for safe HTTP/1.1 header forwarding
/// (rejecting empty values, whitespace, control characters, or oversized IDs).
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

/// Reads the optional `ANIMUS_NOEMA_LOCUS_ID` context variable from the current process environment.
pub fn resolve_noema_locus_from_env() -> Option<String> {
    let raw = std::env::var(ENV_ANIMUS_NOEMA_LOCUS_ID).ok();
    parse_noema_locus_hint(raw.as_deref())
}

/// Validates that a resolved [`ChannelSpec`] obeys out-of-repo isolation (including symlink
/// escape protection) and, if `config.toml` exists on disk, enforces strict
/// `config.channel.mode == spec.channel` matching.
pub fn validate_hook_channel_spec(spec: &ChannelSpec) -> Result<(), String> {
    ensure_path_outside_repo(&spec.profile_dir, None).map_err(|e| e.to_string())?;
    if spec.config_file.exists() {
        let raw = fs::read_to_string(&spec.config_file)
            .map_err(|e| format!("failed to read '{}': {e}", spec.config_file.display()))?;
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
    Ok(())
}

/// Resolves and validates the active hook [`ChannelSpec`] strictly via
/// [`ChannelSpec::resolve_isolated`], out-of-repo checks, and `config.toml` channel matching.
///
/// Never silently falls back to `Channel::Stable` on invalid channel input.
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

/// Executes a hook event by calling `animus-daemon` over UDS with a short timeout,
/// gracefully falling back to canonical fail-safe local handling in [`animus_protocol::hook`]
/// if the daemon cannot be reached.
pub fn dispatch_hook(
    event: HookEvent,
    socket_path: &Path,
    timeout: Duration,
    stdin_json: &str,
) -> serde_json::Value {
    let payload_value = if stdin_json.trim().is_empty() {
        serde_json::json!({})
    } else {
        serde_json::from_str::<serde_json::Value>(stdin_json)
            .unwrap_or_else(|_| serde_json::json!({}))
    };

    // Fast path: forward to running animus-daemon over 0600 UDS.
    if let Ok(daemon_reply) = post_hook_over_uds(socket_path, event, &payload_value, timeout) {
        return daemon_reply;
    }

    // Fail-safe path: never hang or crash ACP if daemon is down/restarting,
    // while keeping deterministic static security gates active locally!
    let input: HookInput = serde_json::from_value(payload_value).unwrap_or_default();
    fail_safe_local_response(event, &input).to_json_value()
}

/// Sends a lightweight HTTP/1.1 `POST /api/v1/hooks/{event}` request directly over a Unix Domain Socket,
/// forwarding `X-Animus-Acp-Provider` and `X-Animus-Noema-Locus` whenever set in the environment.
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

/// Deterministic variant of [`post_hook_over_uds`] accepting an explicit optional [`AcpProviderKind`].
pub fn post_hook_over_uds_with_provider(
    socket_path: &Path,
    event: HookEvent,
    body: &serde_json::Value,
    timeout: Duration,
    provider: Option<AcpProviderKind>,
) -> Result<serde_json::Value, String> {
    post_hook_over_uds_with_context(socket_path, event, body, timeout, provider, None)
}

/// Deterministic variant of [`post_hook_over_uds`] accepting explicit ACP provider and NOEMA locus headers.
pub fn post_hook_over_uds_with_context(
    socket_path: &Path,
    event: HookEvent,
    body: &serde_json::Value,
    timeout: Duration,
    provider: Option<AcpProviderKind>,
    noema_locus_id: Option<&str>,
) -> Result<serde_json::Value, String> {
    let mut stream = UnixStream::connect(socket_path).map_err(|e| format!("uds connect: {e}"))?;
    stream
        .set_read_timeout(Some(timeout))
        .map_err(|e| format!("set read timeout: {e}"))?;
    stream
        .set_write_timeout(Some(timeout))
        .map_err(|e| format!("set write timeout: {e}"))?;

    let body_bytes = serde_json::to_vec(body).map_err(|e| format!("encode body: {e}"))?;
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
