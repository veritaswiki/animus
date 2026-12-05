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
mod tests {
    use std::os::unix::net::UnixListener;
    use std::thread;

    use animus_protocol::hook::generate_antigravity_hooks_json;
    use animus_protocol::Channel;

    use super::*;

    fn read_full_http_request(conn: &mut UnixStream) -> String {
        let mut data = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let n = conn.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            data.extend_from_slice(&buf[..n]);
            if let Some(pos) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&data[..pos]);
                let content_len = headers
                    .lines()
                    .find_map(|line| {
                        let (k, v) = line.split_once(':')?;
                        k.eq_ignore_ascii_case("content-length")
                            .then(|| v.trim().parse::<usize>().ok())
                            .flatten()
                    })
                    .unwrap_or(0);
                if data.len() >= pos + 4 + content_len {
                    break;
                }
            }
        }
        String::from_utf8_lossy(&data).into_owned()
    }

    #[test]
    fn uds_dispatch_roundtrips_and_fails_safe_with_vault_redaction() {
        let dir = tempfile::Builder::new()
            .prefix("ah-")
            .tempdir_in("/tmp")
            .unwrap();
        let sock_path = dir.path().join("test-daemon.sock");

        // 1. Missing socket => fail-safe allow on Stop (does not panic or hang).
        let missing = dispatch_hook(
            HookEvent::Stop,
            &sock_path,
            Duration::from_millis(100),
            r#"{"terminationReason":"NO_TOOL_CALL","continuationActive":false}"#,
        );
        assert_eq!(missing["decision"], "allow");

        // 1b. Missing socket => fail-safe PostToolUse STILL redacts vault.toml!
        let vault_redact = dispatch_hook(
            HookEvent::PostToolUse,
            &sock_path,
            Duration::from_millis(100),
            r#"{"toolCall":{"id":"tc-v","name":"read_file","args":{"Path":"/tmp/profile/secrets/vault.toml"}}}"#,
        );
        assert!(vault_redact["overwriteResult"]
            .as_str()
            .unwrap_or("")
            .contains("redacted"));

        // 2. Live mock UDS server => returns daemon JSON verbatim.
        let listener = UnixListener::bind(&sock_path).unwrap();
        let handle = thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let req = read_full_http_request(&mut conn);
            assert!(req.starts_with("POST /api/v1/hooks/pre-invocation HTTP/1.1"));
            let body = r#"{"injectSteps":[{"systemMessage":{"systemMessage":"[animus-meter] turn=1 in=100 out=20 cache_hit=80% ctx=1% rollover=false"}}],"terminationBehavior":""}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            conn.write_all(resp.as_bytes()).unwrap();
            conn.flush().unwrap();
        });

        let out = dispatch_hook(
            HookEvent::PreInvocation,
            &sock_path,
            Duration::from_millis(500),
            r#"{"conversationId":"c-1","invocationNum":1}"#,
        );
        handle.join().unwrap();

        let injected = out["injectSteps"][0]["systemMessage"]["systemMessage"]
            .as_str()
            .unwrap();
        assert!(injected.starts_with("[animus-meter]"));
    }

    #[test]
    fn generates_all_six_hooks_in_antigravity_config() {
        let cfg = generate_antigravity_hooks_json("animus-hook", Channel::Dev);
        let root = &cfg["animus-harness"];
        for key in [
            "SessionStart",
            "PreInvocation",
            "PreToolUse",
            "PostToolUse",
            "PostInvocation",
            "Stop",
        ] {
            assert!(root.get(key).is_some(), "missing {key}");
        }
    }

    #[test]
    fn hook_channel_resolution_enforces_strict_channel_repo_and_config_guards() {
        let tmp = tempfile::Builder::new()
            .prefix("ah-iso-")
            .tempdir_in("/tmp")
            .unwrap();
        let home = tmp.path();

        // 1. Invalid channel name must NEVER silently fall back to stable.
        let invalid = resolve_hook_channel_spec(home, Some("staging"), None)
            .expect_err("invalid channel must fail closed");
        assert!(invalid.contains("invalid channel"));

        // 2. Cross-channel profile dir must be rejected (dev targeting <home>/.animus).
        let cross = resolve_hook_channel_spec(
            home,
            Some("dev"),
            Some(home.join(".animus").to_str().unwrap()),
        )
        .expect_err("cross-channel profile dir must be rejected");
        assert!(cross.contains("cross-channel"));

        // 3. Repo-local profile dir (and symlink escape pointing into a repo) must be rejected.
        let fake_repo = home.join("repo");
        fs::create_dir_all(fake_repo.join(".git")).unwrap();
        let in_repo = resolve_hook_channel_spec(
            home,
            Some("dev"),
            Some(fake_repo.join("profile").to_str().unwrap()),
        )
        .expect_err("in-repo profile dir must be rejected");
        assert!(in_repo.contains("outside any git repository"));

        #[cfg(unix)]
        {
            let symlink_escape = home.join("symlink-to-repo");
            std::os::unix::fs::symlink(&fake_repo, &symlink_escape).unwrap();
            let via_symlink = resolve_hook_channel_spec(
                home,
                Some("dev"),
                Some(symlink_escape.join("nested").to_str().unwrap()),
            )
            .expect_err("symlink pointing into git repo must be rejected");
            assert!(via_symlink.contains("outside any git repository"));
        }

        // 4. Tampered config.toml declaring mismatched channel.mode must be rejected.
        let dev_dir = home.join(".animus-dev");
        fs::create_dir_all(&dev_dir).unwrap();
        fs::write(
            dev_dir.join("config.toml"),
            "[channel]\nmode = \"stable\"\n",
        )
        .unwrap();
        let mismatch =
            resolve_hook_channel_spec(home, Some("dev"), Some(dev_dir.to_str().unwrap()))
                .expect_err("channel.mode mismatch in config.toml must be rejected");
        assert!(mismatch.contains("cross-channel config violation"));

        // 5. Matching config.toml succeeds and resolves isolated UDS path.
        fs::write(dev_dir.join("config.toml"), "[channel]\nmode = \"dev\"\n").unwrap();
        let ok_spec = resolve_hook_channel_spec(home, Some("dev"), Some(dev_dir.to_str().unwrap()))
            .expect("matching dev profile should resolve");
        assert_eq!(ok_spec.channel, Channel::Dev);
        assert_eq!(
            ok_spec.uds_socket_path,
            dev_dir.join("run").join("animus-daemon.sock")
        );
    }

    #[test]
    fn acp_provider_context_hint_parses_and_forwards_over_uds() {
        assert_eq!(
            parse_acp_provider_hint(Some("antigravity")),
            Some(AcpProviderKind::Antigravity)
        );
        assert_eq!(
            parse_acp_provider_hint(Some("claude-code")),
            Some(AcpProviderKind::ClaudeCode)
        );
        assert_eq!(
            parse_acp_provider_hint(Some("codex")),
            Some(AcpProviderKind::Codex)
        );
        assert_eq!(parse_acp_provider_hint(Some("unknown-engine")), None);
        assert_eq!(parse_acp_provider_hint(None), None);

        let dir = tempfile::Builder::new()
            .prefix("ah-prov-")
            .tempdir_in("/tmp")
            .unwrap();
        let sock_path = dir.path().join("provider-test.sock");
        let listener = UnixListener::bind(&sock_path).unwrap();
        let handle = thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let req = read_full_http_request(&mut conn);
            assert!(
                req.contains("X-Animus-Acp-Provider: claude-code\r\n"),
                "expected provider header in UDS request: {req}"
            );
            let body = r#"{"decision":"allow"}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            conn.write_all(resp.as_bytes()).unwrap();
            conn.flush().unwrap();
        });

        let out = post_hook_over_uds_with_provider(
            &sock_path,
            HookEvent::PreToolUse,
            &serde_json::json!({"conversationId": "c-prov"}),
            Duration::from_millis(500),
            Some(AcpProviderKind::ClaudeCode),
        )
        .expect("UDS hook with provider header should succeed");
        handle.join().unwrap();
        assert_eq!(out["decision"], "allow");
    }

    #[test]
    fn noema_locus_hint_sanitizes_crlf_and_forwards_over_uds() {
        assert_eq!(
            parse_noema_locus_hint(Some("locus-shadow-d1-01")),
            Some("locus-shadow-d1-01".to_string())
        );
        assert_eq!(parse_noema_locus_hint(Some("")), None);
        assert_eq!(parse_noema_locus_hint(Some("bad\r\nX-Injected: 1")), None);
        assert_eq!(parse_noema_locus_hint(Some("locus with space")), None);

        let dir = tempfile::Builder::new()
            .prefix("ah-noema-")
            .tempdir_in("/tmp")
            .unwrap();
        let sock_path = dir.path().join("noema-locus.sock");
        let listener = UnixListener::bind(&sock_path).unwrap();
        let handle = thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let req = read_full_http_request(&mut conn);
            assert!(
                req.contains("X-Animus-Noema-Locus: locus-fork-d2-07\r\n"),
                "expected NOEMA locus header in UDS request: {req}"
            );
            let body = r#"{"decision":"allow"}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            conn.write_all(resp.as_bytes()).unwrap();
            conn.flush().unwrap();
        });

        let out = post_hook_over_uds_with_context(
            &sock_path,
            HookEvent::SessionStart,
            &serde_json::json!({"conversationId": "c-noema"}),
            Duration::from_millis(500),
            Some(AcpProviderKind::Antigravity),
            Some("locus-fork-d2-07"),
        )
        .expect("UDS hook with NOEMA locus header should succeed");
        handle.join().unwrap();
        assert_eq!(out["decision"], "allow");
    }

    #[test]
    fn oversized_uds_response_falls_back_fail_safely() {
        let dir = tempfile::Builder::new()
            .prefix("ah-oversize-")
            .tempdir_in("/tmp")
            .unwrap();
        let sock_path = dir.path().join("oversize.sock");
        let listener = UnixListener::bind(&sock_path).unwrap();

        let handle = thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let _ = read_full_http_request(&mut conn);
            let big_body = "x".repeat(MAX_UDS_RESPONSE_BYTES + 1024);
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                big_body.len(),
                big_body
            );
            let _ = conn.write_all(resp.as_bytes());
            let _ = conn.flush();
        });

        let out = dispatch_hook(
            HookEvent::Stop,
            &sock_path,
            Duration::from_millis(500),
            r#"{"terminationReason":"NO_TOOL_CALL","continuationActive":false}"#,
        );
        handle.join().unwrap();
        assert_eq!(out["decision"], "allow");
    }

    #[test]
    fn decode_chunked_body_rejects_malformed_and_oversized_frames() {
        // Valid chunked payload succeeds.
        let valid = b"5\r\n{\"a\":\r\n2\r\n1}\r\n0\r\n\r\n";
        let decoded = decode_chunked_body(valid).expect("valid chunked stream should decode");
        assert_eq!(decoded, br#"{"a":1}"#);

        // Truncated chunked body without 0\r\n terminator must fail.
        let missing_term = b"5\r\nhello\r\n";
        let err = decode_chunked_body(missing_term)
            .expect_err("missing 0-size terminator must be rejected");
        assert!(err.contains("missing terminating 0-size chunk"));

        // Missing \r\n after chunk payload must fail.
        let missing_crlf = b"5\r\nhello0\r\n\r\n";
        let err = decode_chunked_body(missing_crlf)
            .expect_err("missing CRLF after chunk payload must be rejected");
        assert!(err.contains("missing CRLF"));

        // Invalid hex chunk size must fail.
        let bad_hex = b"ZZZ\r\nhello\r\n0\r\n\r\n";
        let err = decode_chunked_body(bad_hex).expect_err("invalid hex size must be rejected");
        assert!(err.contains("chunk size"));

        // Oversized chunked output exceeding MAX_UDS_RESPONSE_BYTES must fail.
        let oversized_hex = format!("{:x}\r\n", MAX_UDS_RESPONSE_BYTES + 1);
        let err = decode_chunked_body(oversized_hex.as_bytes())
            .expect_err("oversized chunked output must be rejected");
        assert!(err.contains("exceeded maximum allowed size"));
    }

    #[test]
    fn hook_hot_path_parsing_and_local_uds_stay_within_latency_budget() {
        let sample_body = r#"{"decision":"allow","injectSteps":[{"systemMessage":{"systemMessage":"[animus-meter] turn=2 in=512 out=64"}}]}"#;
        let sample_raw = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            sample_body.len(),
            sample_body
        );

        // Warm up allocator / JSON parser once, then assert hot-path parse is well under 2ms.
        let _ = parse_http_json_response(sample_raw.as_bytes()).unwrap();
        let start = std::time::Instant::now();
        let parsed = parse_http_json_response(sample_raw.as_bytes()).unwrap();
        let elapsed = start.elapsed();
        assert_eq!(parsed["decision"], "allow");
        assert!(
            elapsed < Duration::from_millis(2),
            "in-memory HTTP JSON hot-path took {:?}, exceeding <2ms budget",
            elapsed
        );

        // Also exercise real local UDS round-trip deterministically.
        let dir = tempfile::Builder::new()
            .prefix("ah-lat-")
            .tempdir_in("/tmp")
            .unwrap();
        let sock_path = dir.path().join("latency.sock");
        let listener = UnixListener::bind(&sock_path).unwrap();
        let resp_bytes = sample_raw.into_bytes();
        let handle = thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let _ = read_full_http_request(&mut conn);
            conn.write_all(&resp_bytes).unwrap();
            conn.flush().unwrap();
        });

        let reply = dispatch_hook(
            HookEvent::PreInvocation,
            &sock_path,
            Duration::from_millis(500),
            r#"{"conversationId":"c-lat","invocationNum":2}"#,
        );
        handle.join().unwrap();
        assert_eq!(reply["decision"], "allow");
    }
}
