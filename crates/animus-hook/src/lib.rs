#![forbid(unsafe_code)]

use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use animus_protocol::hook::{fail_safe_local_response, HookEvent, HookInput};
use animus_protocol::{ensure_path_outside_repo, AcpProviderKind, ChannelSpec, ProfileConfig};
use serde::{Deserialize, Serialize};

pub const DEFAULT_UDS_TIMEOUT_MS: u64 = 250;

pub const MAX_HOOK_STDIN_BYTES: usize = 256 * 1024;

pub const MAX_UDS_RESPONSE_BYTES: usize = 256 * 1024;

pub const MAX_HOOK_CONFIG_BYTES: usize = 1024 * 1024;

pub const ENV_ANIMUS_ACP_PROVIDER: &str = "ANIMUS_ACP_PROVIDER";

pub const HEADER_ANIMUS_ACP_PROVIDER: &str = "X-Animus-Acp-Provider";

pub const ENV_ANIMUS_NOEMA_LOCUS_ID: &str = "ANIMUS_NOEMA_LOCUS_ID";

pub const HEADER_ANIMUS_NOEMA_LOCUS: &str = "X-Animus-Noema-Locus";

pub const DEFAULT_AXIOM_MAX_NET_PROD_LOC_DELTA: i64 = 500;

const MAX_REPORTED_COMMENT_VIOLATIONS: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AxiomCalibrationPolicy {
    pub ratchet_enabled: bool,
    pub max_net_prod_loc_delta: i64,
    pub ternary_sloc_enabled: bool,
    pub zero_human_comments: bool,
}

impl Default for AxiomCalibrationPolicy {
    fn default() -> Self {
        Self {
            ratchet_enabled: true,
            max_net_prod_loc_delta: DEFAULT_AXIOM_MAX_NET_PROD_LOC_DELTA,
            ternary_sloc_enabled: true,
            zero_human_comments: true,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TernarySlocDelta {
    pub total_prod_loc_delta: i64,
    pub pure_prod_sloc_delta: i64,
    pub test_sloc_delta: i64,
    pub added_prod_lines: usize,
    pub removed_prod_lines: usize,
    pub added_test_lines: usize,
    pub removed_test_lines: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommentViolation {
    pub file_path: String,
    pub line_number: usize,
    pub snippet: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AxiomGateDecision {
    Allow,
    Block,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AxiomCalibrationVerdict {
    pub decision: AxiomGateDecision,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sloc_delta: Option<TernarySlocDelta>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub comment_violations: Vec<CommentViolation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reasons: Vec<String>,
}

impl AxiomCalibrationVerdict {
    pub fn to_json_value(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or_else(|_| serde_json::json!({"decision": "block"}))
    }
}

pub fn is_test_file_path(path: &str) -> bool {
    let lower = path.trim().replace('\\', "/").to_ascii_lowercase();
    lower.starts_with("tests/")
        || lower.contains("/tests/")
        || lower.contains("/__tests__/")
        || lower.ends_with("_test.rs")
        || lower.ends_with("_tests.rs")
        || lower.ends_with("_test.go")
        || lower.ends_with(".test.ts")
        || lower.ends_with(".test.tsx")
        || lower.ends_with(".test.js")
        || lower.ends_with(".spec.ts")
        || lower.ends_with(".spec.tsx")
        || lower.ends_with(".spec.js")
        || lower.ends_with("_test.py")
        || lower
            .rsplit('/')
            .next()
            .is_some_and(|name| name.starts_with("test_") && name.ends_with(".py"))
}

fn is_hash_comment_file(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".py")
        || lower.ends_with(".sh")
        || lower.ends_with(".bash")
        || lower.ends_with(".zsh")
        || lower.ends_with(".yml")
        || lower.ends_with(".yaml")
        || lower.ends_with(".toml")
        || lower.ends_with(".rb")
}

pub fn is_machine_directive_comment(comment_text: &str) -> bool {
    let trimmed = comment_text.trim();
    if trimmed.starts_with("#!") {
        return true;
    }
    let body = trimmed
        .strip_prefix("///")
        .or_else(|| trimmed.strip_prefix("//!"))
        .or_else(|| trimmed.strip_prefix("//"))
        .or_else(|| trimmed.strip_prefix("/*"))
        .or_else(|| trimmed.strip_prefix('#'))
        .unwrap_or(trimmed)
        .trim_start();
    let lower = body.to_ascii_lowercase();
    const DIRECTIVE_PREFIXES: &[&str] = &[
        "spdx-license-identifier:",
        "spdx-filecopyrighttext:",
        "safety:",
        "clippy::",
        "rustfmt::",
        "async-sync-ok:",
        "l1-allow:",
        "nolint",
        "noqa",
        "type: ignore",
        "pragma:",
        "eslint-",
        "@ts-",
        "prettier-ignore",
        "biome-ignore",
        "clang-format",
        "go:generate",
        "go:build",
        "+build",
        "cspell:",
        "istanbul ",
        "coverage:",
        "pylint:",
        "mypy:",
        "fmt:",
        "isort:",
        "bandit:",
    ];
    DIRECTIVE_PREFIXES.iter().any(|p| lower.starts_with(p))
}

fn find_inline_slash_comment(line: &str) -> Option<&str> {
    let bytes = line.as_bytes();
    let mut i = 0usize;
    let mut in_double = false;
    let mut escaped = false;
    while i < bytes.len() {
        let Some(&b) = bytes.get(i) else {
            break;
        };
        if in_double {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_double = false;
            }
            i += 1;
            continue;
        }
        if b == b'"' {
            in_double = true;
            i += 1;
            continue;
        }
        if b == b'/' {
            let next = bytes.get(i + 1).copied();
            if matches!(next, Some(b'/') | Some(b'*')) {
                return line.get(i..);
            }
        }
        i += 1;
    }
    None
}

fn is_comment_only_line(file_path: &str, line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.starts_with("//")
        || trimmed.starts_with("/*")
        || trimmed.starts_with("*/")
        || (trimmed.starts_with('*') && !trimmed.starts_with("*="))
    {
        return true;
    }
    if is_hash_comment_file(file_path) && trimmed.starts_with('#') {
        return true;
    }
    false
}

pub fn is_human_prose_comment_line(file_path: &str, line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.starts_with("#!") {
        return false;
    }
    if trimmed.starts_with("//") || trimmed.starts_with("/*") {
        return !is_machine_directive_comment(trimmed);
    }
    if is_hash_comment_file(file_path) && trimmed.starts_with('#') {
        return !is_machine_directive_comment(trimmed);
    }
    if let Some(inline) = find_inline_slash_comment(line) {
        return !is_machine_directive_comment(inline);
    }
    false
}

fn parse_hunk_new_start(header: &str) -> Option<usize> {
    let plus_pos = header.find('+')?;
    let rest = header.get(plus_pos + 1..)?;
    let num_end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    rest.get(..num_end)?.parse::<usize>().ok()
}

pub fn evaluate_unified_diff_calibration(
    unified_diff: &str,
    policy: &AxiomCalibrationPolicy,
) -> AxiomCalibrationVerdict {
    let mut delta = TernarySlocDelta::default();
    let mut comment_violations = Vec::new();
    let mut current_file = String::new();
    let mut current_is_test_file = false;
    let mut in_cfg_test = false;
    let mut new_line_no: usize = 0;

    for raw_line in unified_diff.lines() {
        if let Some(rest) = raw_line.strip_prefix("+++ ") {
            let normalized = rest.trim().strip_prefix("b/").unwrap_or(rest.trim());
            current_file = if normalized == "/dev/null" {
                String::new()
            } else {
                normalized.to_string()
            };
            current_is_test_file = is_test_file_path(&current_file);
            in_cfg_test = false;
            new_line_no = 0;
            continue;
        }
        if raw_line.starts_with("--- ") || raw_line.starts_with("diff --git ") {
            continue;
        }
        if raw_line.starts_with("@@ ") {
            if let Some(start) = parse_hunk_new_start(raw_line) {
                new_line_no = start;
            }
            continue;
        }
        if current_file.is_empty() {
            continue;
        }

        let (kind, content) = if let Some(added) = raw_line.strip_prefix('+') {
            (1i8, added)
        } else if let Some(removed) = raw_line.strip_prefix('-') {
            (-1i8, removed)
        } else if let Some(ctx) = raw_line.strip_prefix(' ') {
            (0i8, ctx)
        } else {
            continue;
        };

        let trimmed = content.trim();
        if current_file.ends_with(".rs")
            && (trimmed == "#[cfg(test)]" || trimmed.starts_with("#[cfg(test)]"))
        {
            in_cfg_test = true;
        }

        let is_test_line = current_is_test_file || in_cfg_test;
        let is_code_sloc = !trimmed.is_empty() && !is_comment_only_line(&current_file, content);

        if kind == 1 {
            if is_test_line {
                if is_code_sloc {
                    delta.added_test_lines = delta.added_test_lines.saturating_add(1);
                    delta.test_sloc_delta = delta.test_sloc_delta.saturating_add(1);
                }
            } else {
                delta.added_prod_lines = delta.added_prod_lines.saturating_add(1);
                delta.total_prod_loc_delta = delta.total_prod_loc_delta.saturating_add(1);
                if is_code_sloc {
                    delta.pure_prod_sloc_delta = delta.pure_prod_sloc_delta.saturating_add(1);
                }
                if policy.zero_human_comments
                    && is_human_prose_comment_line(&current_file, content)
                    && comment_violations.len() < MAX_REPORTED_COMMENT_VIOLATIONS
                {
                    let snippet = trimmed.chars().take(120).collect::<String>();
                    comment_violations.push(CommentViolation {
                        file_path: current_file.clone(),
                        line_number: new_line_no,
                        snippet,
                    });
                }
            }
            new_line_no = new_line_no.saturating_add(1);
        } else if kind == -1 {
            if is_test_line {
                if is_code_sloc {
                    delta.removed_test_lines = delta.removed_test_lines.saturating_add(1);
                    delta.test_sloc_delta = delta.test_sloc_delta.saturating_sub(1);
                }
            } else {
                delta.removed_prod_lines = delta.removed_prod_lines.saturating_add(1);
                delta.total_prod_loc_delta = delta.total_prod_loc_delta.saturating_sub(1);
                if is_code_sloc {
                    delta.pure_prod_sloc_delta = delta.pure_prod_sloc_delta.saturating_sub(1);
                }
            }
        } else {
            new_line_no = new_line_no.saturating_add(1);
        }
    }

    let mut reasons = Vec::new();
    if policy.ratchet_enabled && delta.total_prod_loc_delta > policy.max_net_prod_loc_delta {
        reasons.push(format!(
            "net production LOC delta ({}) exceeds ratchet limit ({})",
            delta.total_prod_loc_delta, policy.max_net_prod_loc_delta
        ));
    }
    if policy.zero_human_comments && !comment_violations.is_empty() {
        reasons.push(format!(
            "detected {} added human prose comment(s) in production code",
            comment_violations.len()
        ));
    }

    let decision = if reasons.is_empty() {
        AxiomGateDecision::Allow
    } else {
        AxiomGateDecision::Block
    };

    AxiomCalibrationVerdict {
        decision,
        sloc_delta: policy.ternary_sloc_enabled.then_some(delta),
        comment_violations,
        reasons,
    }
}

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
    let payload_value = if stdin_json.trim().is_empty() {
        serde_json::json!({})
    } else {
        serde_json::from_str::<serde_json::Value>(stdin_json)
            .unwrap_or_else(|_| serde_json::json!({}))
    };

    if let Ok(daemon_reply) = post_hook_over_uds(socket_path, event, &payload_value, timeout) {
        return daemon_reply;
    }

    let input: HookInput = serde_json::from_value(payload_value).unwrap_or_default();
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
