//! Low-latency (<2ms cold-start) synchronous Antigravity ACP lifecycle hook thin client.
//!
//! Connects directly to `animus-daemon` over the active channel's `0600` Unix Domain Socket
//! using zero-runtime blocking `UnixStream` I/O with a tight timeout so ACP turns are never
//! stalled even if the daemon is restarting or offline.
//!
//! Handles all 6 Antigravity synchronous lifecycle hooks (`hooks.md`):
//! - `session-start` (`SessionStart`)
//! - `pre-invocation` (`PreInvocation`): tail-injects single-line `[animus-meter]`
//! - `pre-tool-use` (`PreToolUse`): validates Tier 2 HTML (`validate_tier2_html`) and blocks leaked secrets
//! - `post-tool-use` (`PostToolUse`): strictly respects `hooks.md` (stdin has NO raw tool output); performs targeted redaction & known-artifact post-checks only
//! - `post-invocation` (`PostInvocation`)
//! - `stop` (`Stop`): Always-On Generative UI hard gate with `continuationActive` anti-loop guard

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use animus_protocol::genui::{validate_tier2_html, GenUiMode};
use animus_protocol::Channel;
use serde::{Deserialize, Serialize};

/// Maximum permitted raw Tier 2 HTML payload size in bytes (256 KiB).
pub const MAX_TIER2_HTML_BYTES: usize = 256 * 1024;

/// Default short UDS IPC timeout so a dead/stalled daemon never hangs ACP.
pub const DEFAULT_UDS_TIMEOUT_MS: u64 = 250;

/// Canonical Antigravity synchronous lifecycle hook events.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HookEvent {
    SessionStart,
    PreInvocation,
    PreToolUse,
    PostToolUse,
    PostInvocation,
    Stop,
}

impl HookEvent {
    /// Parses either kebab-case (`pre-tool-use`), snake_case (`pre_tool_use`),
    /// or Antigravity PascalCase (`PreToolUse`).
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().replace('_', "-").as_str() {
            "session-start" | "sessionstart" => Some(Self::SessionStart),
            "pre-invocation" | "preinvocation" => Some(Self::PreInvocation),
            "pre-tool-use" | "pretooluse" => Some(Self::PreToolUse),
            "post-tool-use" | "posttooluse" => Some(Self::PostToolUse),
            "post-invocation" | "postinvocation" => Some(Self::PostInvocation),
            "stop" => Some(Self::Stop),
            _ => None,
        }
    }

    /// Canonical kebab-case HTTP route segment for `/api/v1/hooks/{event}`.
    pub const fn as_kebab(self) -> &'static str {
        match self {
            Self::SessionStart => "session-start",
            Self::PreInvocation => "pre-invocation",
            Self::PreToolUse => "pre-tool-use",
            Self::PostToolUse => "post-tool-use",
            Self::PostInvocation => "post-invocation",
            Self::Stop => "stop",
        }
    }

    /// Canonical PascalCase name used in Antigravity `hooks.json`.
    pub const fn as_antigravity_name(self) -> &'static str {
        match self {
            Self::SessionStart => "SessionStart",
            Self::PreInvocation => "PreInvocation",
            Self::PreToolUse => "PreToolUse",
            Self::PostToolUse => "PostToolUse",
            Self::PostInvocation => "PostInvocation",
            Self::Stop => "Stop",
        }
    }
}

/// Shared hook request payload matching Antigravity's camelCase `hooks.md` stdin contract.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HookPayload {
    #[serde(default)]
    pub conversation_id: Option<String>,
    #[serde(default)]
    pub workspace_paths: Vec<String>,
    #[serde(default)]
    pub transcript_path: Option<String>,
    #[serde(default)]
    pub artifact_directory_path: Option<String>,
    #[serde(default)]
    pub model_name: Option<String>,
    #[serde(default)]
    pub last_user_input: Option<String>,
    #[serde(default)]
    pub hook_event_name: Option<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub invocation_num: Option<u32>,
    #[serde(default)]
    pub initial_num_steps: Option<u32>,
    #[serde(default)]
    pub step_idx: Option<u32>,
    #[serde(default)]
    pub tool_call: Option<HookToolCall>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub execution_num: Option<u32>,
    #[serde(default)]
    pub termination_reason: Option<String>,
    #[serde(default)]
    pub fully_idle: Option<bool>,
    #[serde(default)]
    pub continuation_active: Option<bool>,
}

/// Tool call block sent to `PreToolUse` and `PostToolUse` hooks (`hooks.md`).
///
/// NOTE: Per `hooks.md` empirical boundary, `PostToolUse` stdin does NOT contain the
/// original tool stdout/result.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HookToolCall {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub args: serde_json::Value,
}

/// Executes a hook event by calling `animus-daemon` over UDS with a short timeout,
/// gracefully falling back to fail-safe local handling if the daemon cannot be reached.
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
    fail_safe_local_response(event, &payload_value)
}

/// Sends a lightweight HTTP/1.1 `POST /api/v1/hooks/{event}` request directly over a Unix Domain Socket.
pub fn post_hook_over_uds(
    socket_path: &Path,
    event: HookEvent,
    body: &serde_json::Value,
    timeout: Duration,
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
    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body_bytes.len()
    );

    stream
        .write_all(req.as_bytes())
        .and_then(|()| stream.write_all(&body_bytes))
        .and_then(|()| stream.flush())
        .map_err(|e| format!("uds write: {e}"))?;

    let mut raw_resp = Vec::with_capacity(1024);
    stream
        .read_to_end(&mut raw_resp)
        .map_err(|e| format!("uds read: {e}"))?;

    parse_http_json_response(&raw_resp)
}

fn parse_http_json_response(raw: &[u8]) -> Result<serde_json::Value, String> {
    let header_end = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| "malformed HTTP response over UDS".to_string())?;
    let headers = std::str::from_utf8(&raw[..header_end]).map_err(|e| e.to_string())?;
    let status_line = headers.lines().next().unwrap_or_default();
    let status_code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(500);
    if !(200..300).contains(&status_code) {
        return Err(format!("daemon returned HTTP {status_code}"));
    }

    let body_slice = &raw[header_end + 4..];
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
    while let Some(crlf) = input.windows(2).position(|w| w == b"\r\n") {
        let size_str = std::str::from_utf8(&input[..crlf])
            .map_err(|e| e.to_string())?
            .split(';')
            .next()
            .unwrap_or_default()
            .trim();
        let size = usize::from_str_radix(size_str, 16).map_err(|e| format!("chunk size: {e}"))?;
        input = &input[crlf + 2..];
        if size == 0 {
            break;
        }
        if input.len() < size {
            return Err("truncated chunked body".to_string());
        }
        out.extend_from_slice(&input[..size]);
        input = &input[size..];
        if input.starts_with(b"\r\n") {
            input = &input[2..];
        }
    }
    Ok(out)
}

/// Deterministic local fallback used when `animus-daemon` is unreachable, keeping ACP
/// responsive while still enforcing static `PreToolUse` safety checks.
pub fn fail_safe_local_response(
    event: HookEvent,
    payload_value: &serde_json::Value,
) -> serde_json::Value {
    let payload: HookPayload = serde_json::from_value(payload_value.clone()).unwrap_or_default();
    match event {
        HookEvent::PreToolUse => evaluate_pre_tool_use(&payload),
        HookEvent::PostToolUse => evaluate_post_tool_use(&payload),
        HookEvent::SessionStart => serde_json::json!({}),
        HookEvent::PreInvocation => serde_json::json!({ "terminationBehavior": "" }),
        HookEvent::PostInvocation => serde_json::json!({ "terminationBehavior": "" }),
        HookEvent::Stop => serde_json::json!({ "decision": "allow" }),
    }
}

/// Evaluates `PreToolUse` static safety gates:
/// 1. For `animus_render_ui`, runs `animus_protocol::genui::validate_tier2_html` and size limits.
/// 2. Scans tool arguments for leaked plaintext credentials (allowing `@secret:<name>` placeholders).
pub fn evaluate_pre_tool_use(payload: &HookPayload) -> serde_json::Value {
    let Some(tool_call) = &payload.tool_call else {
        return serde_json::json!({ "decision": "allow" });
    };

    if is_render_ui_tool(&tool_call.name) {
        if let Some(reason) = check_render_ui_args(&tool_call.args) {
            return serde_json::json!({
                "decision": "deny",
                "reason": reason
            });
        }
    }

    if let Some(secret_kind) = detect_leaked_secret_in_value(&tool_call.args) {
        return serde_json::json!({
            "decision": "deny",
            "reason": format!(
                "Blocked sensitive credential ({secret_kind}) in '{}' tool arguments; use a Varlock '@secret:<name>' placeholder instead.",
                tool_call.name
            )
        });
    }

    serde_json::json!({ "decision": "allow" })
}

/// Evaluates `PostToolUse` strictly within Antigravity `hooks.md` boundaries:
/// stdin does NOT contain raw tool output, so only targeted redaction (sensitive file/error cues)
/// and known-artifact checks are performed.
pub fn evaluate_post_tool_use(payload: &HookPayload) -> serde_json::Value {
    if let Some(err) = &payload.error {
        if detect_leaked_secret_in_str(err).is_some() {
            return serde_json::json!({
                "overwriteResult": "[redacted by animus post-tool-use security policy: secret pattern detected in error]"
            });
        }
    }

    if let Some(tool_call) = &payload.tool_call {
        if args_target_sensitive_secret_file(&tool_call.args) {
            return serde_json::json!({
                "overwriteResult": "[redacted by animus post-tool-use security policy: sensitive secret file target]"
            });
        }
    }

    serde_json::json!({})
}

/// Evaluates the Always-On Generative UI `Stop` hook hard gate.
///
/// Guarantees:
/// - When `continuation_active == true`, ALWAYS returns `allow` (never loops infinitely!).
/// - When `genui_mode == GenUiMode::Plain` or `!stop_hook_enforced`, returns `allow`.
/// - When `termination_reason != "NO_TOOL_CALL"`, returns `allow`.
/// - When `ui_emitted == true`, returns `allow`.
/// - Otherwise (`StrictGenUi` or `Compact` + `NO_TOOL_CALL` + `!ui_emitted` + `!continuation_active`),
///   returns `{"decision": "continue", "reason": "..."}` to force `animus_render_ui`.
pub fn evaluate_stop_gate(
    genui_mode: GenUiMode,
    stop_hook_enforced: bool,
    ui_emitted: bool,
    payload: &HookPayload,
) -> serde_json::Value {
    if payload.continuation_active.unwrap_or(false) {
        return serde_json::json!({ "decision": "allow" });
    }
    if !stop_hook_enforced || genui_mode == GenUiMode::Plain {
        return serde_json::json!({ "decision": "allow" });
    }
    let reason = payload.termination_reason.as_deref().unwrap_or("");
    if reason != "NO_TOOL_CALL" {
        return serde_json::json!({ "decision": "allow" });
    }
    if ui_emitted {
        return serde_json::json!({ "decision": "allow" });
    }

    let mode_label = match genui_mode {
        GenUiMode::StrictGenUi => "strict_genui",
        GenUiMode::Compact => "compact",
        GenUiMode::Plain => "plain",
    };

    serde_json::json!({
        "decision": "continue",
        "reason": format!(
            "Generative UI contract required (mode={mode_label}): you ended with NO_TOOL_CALL without calling animus_render_ui. Call animus_render_ui once now (mode='card_schema' or 'html_widget') and conclude concisely."
        )
    })
}

/// Returns `true` if `tool_name` refers to the Control Plane `animus_render_ui` tool
/// (including MCP server prefixes such as `mcp__animus-control-plane__animus_render_ui`).
pub fn is_render_ui_tool(tool_name: &str) -> bool {
    let lc = tool_name.trim().to_ascii_lowercase();
    lc == "animus_render_ui"
        || lc.ends_with("__animus_render_ui")
        || lc.ends_with(":animus_render_ui")
}

fn check_render_ui_args(args: &serde_json::Value) -> Option<String> {
    let html_candidate = args
        .get("widget")
        .and_then(|w| w.get("html"))
        .and_then(serde_json::Value::as_str)
        .or_else(|| args.get("html").and_then(serde_json::Value::as_str));

    if let Some(html) = html_candidate {
        if html.len() > MAX_TIER2_HTML_BYTES {
            return Some(format!(
                "Tier 2 HTML widget exceeds {} byte limit (got {} bytes)",
                MAX_TIER2_HTML_BYTES,
                html.len()
            ));
        }
        if let Err(err) = validate_tier2_html(html) {
            return Some(format!("Tier 2 HTML static safety check failed: {err}"));
        }
    }

    if let Some(uri) = args
        .get("widget")
        .and_then(|w| w.get("template_uri"))
        .and_then(serde_json::Value::as_str)
    {
        if !uri.starts_with("ui://") {
            return Some(format!(
                "Tier 2 UiTemplate URI must start with 'ui://', got '{uri}'"
            ));
        }
    }

    None
}

/// Recursively scans JSON arguments for leaked plaintext secrets while ignoring `@secret:` placeholders.
pub fn detect_leaked_secret_in_value(value: &serde_json::Value) -> Option<&'static str> {
    match value {
        serde_json::Value::String(s) => detect_leaked_secret_in_str(s),
        serde_json::Value::Array(items) => items.iter().find_map(detect_leaked_secret_in_value),
        serde_json::Value::Object(map) => map.values().find_map(detect_leaked_secret_in_value),
        _ => None,
    }
}

/// Deterministic zero-regex secret scanner matching common API tokens & private keys.
pub fn detect_leaked_secret_in_str(text: &str) -> Option<&'static str> {
    let trimmed = text.trim();
    if trimmed.starts_with("@secret:") {
        return None;
    }

    // PEM / private key block headers
    if text.contains("-----BEGIN ") && text.contains("PRIVATE KEY-----") {
        return Some("private_key_block");
    }

    for token in text.split(|c: char| {
        c.is_whitespace() || matches!(c, '"' | '\'' | '=' | ',' | ';' | '(' | ')' | '{' | '}')
    }) {
        if token.starts_with("@secret:") {
            continue;
        }
        if is_openai_or_anthropic_key(token) {
            return Some("api_secret_key");
        }
        if is_github_token(token) {
            return Some("github_token");
        }
        if is_aws_access_key(token) {
            return Some("aws_access_key");
        }
        if is_google_api_key(token) {
            return Some("google_api_key");
        }
        if is_slack_token(token) {
            return Some("slack_token");
        }
    }

    None
}

fn is_openai_or_anthropic_key(tok: &str) -> bool {
    let Some(rest) = tok.strip_prefix("sk-") else {
        return false;
    };
    let rest = rest
        .strip_prefix("proj-")
        .or_else(|| rest.strip_prefix("ant-"))
        .unwrap_or(rest);
    rest.len() >= 20
        && rest
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn is_github_token(tok: &str) -> bool {
    if let Some(rest) = tok.strip_prefix("github_pat_") {
        return rest.len() >= 30 && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    }
    for prefix in ["ghp_", "gho_", "ghu_", "ghs_", "ghr_"] {
        if let Some(rest) = tok.strip_prefix(prefix) {
            return rest.len() >= 30 && rest.chars().all(|c| c.is_ascii_alphanumeric());
        }
    }
    false
}

fn is_aws_access_key(tok: &str) -> bool {
    tok.len() == 20
        && tok.starts_with("AKIA")
        && tok[4..]
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
}

fn is_google_api_key(tok: &str) -> bool {
    tok.len() == 39
        && tok.starts_with("AIza")
        && tok[4..]
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn is_slack_token(tok: &str) -> bool {
    for prefix in ["xoxb-", "xoxa-", "xoxp-", "xoxr-", "xoxs-"] {
        if let Some(rest) = tok.strip_prefix(prefix) {
            return rest.len() >= 10 && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        }
    }
    false
}

fn args_target_sensitive_secret_file(args: &serde_json::Value) -> bool {
    let serialized = args.to_string().to_ascii_lowercase();
    let sensitive_targets = [
        "relay-ed25519.key",
        "id_ed25519",
        "id_rsa",
        "credentials.json",
        ".env\"",
        "/.env",
        " .env",
    ];
    sensitive_targets.iter().any(|pat| serialized.contains(pat))
}

/// Generates an Antigravity `hooks.json` document wiring all 6 synchronous hooks to `animus-hook`.
pub fn generate_antigravity_hooks_json(hook_binary: &str, channel: Channel) -> serde_json::Value {
    let ch = channel.as_str();
    let cmd = |ev: HookEvent| format!("{hook_binary} {} --channel {ch}", ev.as_kebab());
    serde_json::json!({
        "animus-harness": {
            "enabled": true,
            "SessionStart": [
                { "type": "command", "command": cmd(HookEvent::SessionStart), "timeout": 3 }
            ],
            "PreInvocation": [
                { "type": "command", "command": cmd(HookEvent::PreInvocation), "timeout": 3 }
            ],
            "PreToolUse": [
                {
                    "matcher": "*",
                    "hooks": [
                        { "type": "command", "command": cmd(HookEvent::PreToolUse), "timeout": 3 }
                    ]
                }
            ],
            "PostToolUse": [
                {
                    "matcher": "*",
                    "hooks": [
                        { "type": "command", "command": cmd(HookEvent::PostToolUse), "timeout": 3 }
                    ]
                }
            ],
            "PostInvocation": [
                { "type": "command", "command": cmd(HookEvent::PostInvocation), "timeout": 3 }
            ],
            "Stop": [
                { "type": "command", "command": cmd(HookEvent::Stop), "timeout": 3 }
            ]
        }
    })
}

#[cfg(test)]
mod tests {
    use std::os::unix::net::UnixListener;
    use std::thread;

    use super::*;

    #[test]
    fn hook_event_parses_kebab_snake_and_pascal_case() {
        assert_eq!(
            HookEvent::parse("session-start"),
            Some(HookEvent::SessionStart)
        );
        assert_eq!(
            HookEvent::parse("SessionStart"),
            Some(HookEvent::SessionStart)
        );
        assert_eq!(
            HookEvent::parse("pre-invocation"),
            Some(HookEvent::PreInvocation)
        );
        assert_eq!(
            HookEvent::parse("PreInvocation"),
            Some(HookEvent::PreInvocation)
        );
        assert_eq!(
            HookEvent::parse("pre_tool_use"),
            Some(HookEvent::PreToolUse)
        );
        assert_eq!(HookEvent::parse("PreToolUse"), Some(HookEvent::PreToolUse));
        assert_eq!(
            HookEvent::parse("post-tool-use"),
            Some(HookEvent::PostToolUse)
        );
        assert_eq!(
            HookEvent::parse("PostToolUse"),
            Some(HookEvent::PostToolUse)
        );
        assert_eq!(
            HookEvent::parse("post-invocation"),
            Some(HookEvent::PostInvocation)
        );
        assert_eq!(HookEvent::parse("Stop"), Some(HookEvent::Stop));
        assert_eq!(HookEvent::parse("unknown"), None);
    }

    #[test]
    fn pre_tool_use_blocks_unsafe_tier2_html_and_leaked_secrets_but_allows_placeholders() {
        // Blocks external CDN link
        let ext_html = HookPayload {
            tool_call: Some(HookToolCall {
                id: "tc-1".to_string(),
                name: "animus_render_ui".to_string(),
                args: serde_json::json!({
                    "mode": "html_widget",
                    "widget": {
                        "kind": "html_widget",
                        "title": "Chart",
                        "html": "<script src='https://cdn.example.invalid/lib.js'></script>",
                        "summary": "Chart"
                    }
                }),
            }),
            ..Default::default()
        };
        let res = evaluate_pre_tool_use(&ext_html);
        assert_eq!(res["decision"], "deny");
        assert!(res["reason"].as_str().unwrap().contains("HTTPS"));

        // Blocks 100vh / h-screen
        let vh_html = HookPayload {
            tool_call: Some(HookToolCall {
                id: "tc-2".to_string(),
                name: "mcp__animus__animus_render_ui".to_string(),
                args: serde_json::json!({
                    "mode": "html_widget",
                    "widget": {
                        "kind": "html_widget",
                        "title": "Full",
                        "html": "<div class='h-screen'>bad</div>",
                        "summary": "Full"
                    }
                }),
            }),
            ..Default::default()
        };
        assert_eq!(evaluate_pre_tool_use(&vh_html)["decision"], "deny");

        // Allows clean offline SVG/HTML
        let safe_html = HookPayload {
            tool_call: Some(HookToolCall {
                id: "tc-3".to_string(),
                name: "animus_render_ui".to_string(),
                args: serde_json::json!({
                    "mode": "html_widget",
                    "widget": {
                        "kind": "html_widget",
                        "title": "Sparkline",
                        "html": "<svg viewBox='0 0 100 40'><path d='M0 20 L100 10'/></svg>",
                        "summary": "Sparkline"
                    }
                }),
            }),
            ..Default::default()
        };
        assert_eq!(evaluate_pre_tool_use(&safe_html)["decision"], "allow");

        // Blocks leaked API key (constructed dynamically so static privacy-scan stays clean)
        let synthetic_key = format!("{}{}", "sk-proj-", "0123456789abcdefghijklmno");
        let leaked = HookPayload {
            tool_call: Some(HookToolCall {
                id: "tc-4".to_string(),
                name: "run_command".to_string(),
                args: serde_json::json!({ "CommandLine": format!("curl -H '{synthetic_key}'") }),
            }),
            ..Default::default()
        };
        assert_eq!(evaluate_pre_tool_use(&leaked)["decision"], "deny");

        // Allows Varlock placeholder `@secret:...`
        let placeholder = HookPayload {
            tool_call: Some(HookToolCall {
                id: "tc-5".to_string(),
                name: "run_command".to_string(),
                args: serde_json::json!({ "token": "@secret:animus_relay_token" }),
            }),
            ..Default::default()
        };
        assert_eq!(evaluate_pre_tool_use(&placeholder)["decision"], "allow");
    }

    #[test]
    fn post_tool_use_respects_hooks_md_boundary_and_redacts_targeted_secrets() {
        let normal = HookPayload {
            tool_call: Some(HookToolCall {
                id: "tc-1".to_string(),
                name: "run_command".to_string(),
                args: serde_json::json!({ "CommandLine": "cargo test" }),
            }),
            step_idx: Some(3),
            ..Default::default()
        };
        assert_eq!(evaluate_post_tool_use(&normal), serde_json::json!({}));

        let secret_file = HookPayload {
            tool_call: Some(HookToolCall {
                id: "tc-2".to_string(),
                name: "view_file".to_string(),
                args: serde_json::json!({ "Path": "/tmp/profile/keys/relay-ed25519.key" }),
            }),
            ..Default::default()
        };
        let redacted = evaluate_post_tool_use(&secret_file);
        assert!(redacted["overwriteResult"]
            .as_str()
            .unwrap()
            .contains("redacted"));
    }

    #[test]
    fn stop_hook_enforces_genui_and_never_infinite_loops() {
        let base = HookPayload {
            termination_reason: Some("NO_TOOL_CALL".to_string()),
            continuation_active: Some(false),
            ..Default::default()
        };

        // StrictGenUi + NO_TOOL_CALL + !ui_emitted + !continuationActive => continue!
        let r1 = evaluate_stop_gate(GenUiMode::StrictGenUi, true, false, &base);
        assert_eq!(r1["decision"], "continue");
        assert!(r1["reason"].as_str().unwrap().contains("animus_render_ui"));

        // Compact + NO_TOOL_CALL + !ui_emitted + !continuationActive => continue!
        let r2 = evaluate_stop_gate(GenUiMode::Compact, true, false, &base);
        assert_eq!(r2["decision"], "continue");

        // Plain mode => allow!
        let r3 = evaluate_stop_gate(GenUiMode::Plain, true, false, &base);
        assert_eq!(r3["decision"], "allow");

        // Already emitted UI => allow!
        let r4 = evaluate_stop_gate(GenUiMode::StrictGenUi, true, true, &base);
        assert_eq!(r4["decision"], "allow");

        // continuationActive == true => IMMEDIATELY allow (anti-loop invariant!)
        let cont = HookPayload {
            termination_reason: Some("NO_TOOL_CALL".to_string()),
            continuation_active: Some(true),
            ..Default::default()
        };
        let r5 = evaluate_stop_gate(GenUiMode::StrictGenUi, true, false, &cont);
        assert_eq!(r5["decision"], "allow");

        // Non-NO_TOOL_CALL (e.g. ERROR or USER_CANCELED) => allow!
        let canceled = HookPayload {
            termination_reason: Some("USER_CANCELED".to_string()),
            continuation_active: Some(false),
            ..Default::default()
        };
        let r6 = evaluate_stop_gate(GenUiMode::StrictGenUi, true, false, &canceled);
        assert_eq!(r6["decision"], "allow");
    }

    #[test]
    fn uds_dispatch_roundtrips_and_fails_safe_when_socket_missing() {
        let dir = tempfile::Builder::new()
            .prefix("ah-")
            .tempdir_in("/tmp")
            .unwrap();
        let sock_path = dir.path().join("test-daemon.sock");

        // 1. Missing socket => fail-safe (does not panic or hang).
        let missing = dispatch_hook(
            HookEvent::Stop,
            &sock_path,
            Duration::from_millis(100),
            r#"{"terminationReason":"NO_TOOL_CALL","continuationActive":false}"#,
        );
        assert_eq!(missing["decision"], "allow");

        // 2. Live mock UDS server => returns daemon JSON verbatim.
        let listener = UnixListener::bind(&sock_path).unwrap();
        let handle = thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            let n = conn.read(&mut buf).unwrap();
            let req = String::from_utf8_lossy(&buf[..n]);
            assert!(req.starts_with("POST /api/v1/hooks/pre-invocation HTTP/1.1"));
            let body = r#"{"injectSteps":[{"systemMessage":{"systemMessage":"[animus-meter] turn=1 in=100 out=20 cache_hit=80% ctx=1% rollover=false"}}],"terminationBehavior":""}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            conn.write_all(resp.as_bytes()).unwrap();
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
}
