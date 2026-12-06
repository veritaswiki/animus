//! Canonical Antigravity synchronous lifecycle hook wire DTOs and stateless security gates.
//!
//! Shared by both `animus-daemon` (server-side `/api/v1/hooks/{event}`) and `animus-hook`
//! (`<2ms` zero-async UDS thin client fail-safe path), eliminating the inverted
//! `animus-daemon -> animus-hook` crate dependency.

use serde::{Deserialize, Serialize};

use crate::channel::Channel;
use crate::genui::{validate_tier2_html, GenUiMode, MAX_TIER2_HTML_BYTES};
use crate::security::DEFAULT_VARLOCK_PLACEHOLDER_PREFIX;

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
    /// Parses kebab-case (`pre-tool-use`), snake_case (`pre_tool_use`),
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

/// Tool call block sent to `PreToolUse` and `PostToolUse` hooks (`hooks.md`).
///
/// NOTE: Per `hooks.md` empirical boundary, `PostToolUse` stdin does NOT contain the
/// original tool stdout/result.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HookToolCall {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub args: serde_json::Value,
}

/// Shared hook request payload matching Antigravity's camelCase `hooks.md` stdin contract.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HookInput {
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

/// Backwards-compatible alias for [`HookInput`].
pub type HookPayload = HookInput;

/// Gate verdict emitted by synchronous hook evaluators (`PreToolUse`, `Stop`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HookDecision {
    Allow,
    Deny,
    Continue,
}

/// Typed hook response envelope serialized back to Antigravity ACP stdout / daemon HTTP.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HookOutput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<HookDecision>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overwrite_result: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub termination_behavior: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inject_steps: Option<Vec<serde_json::Value>>,
}

impl HookOutput {
    /// Empty `{}` pass-through output (e.g. `SessionStart` / benign `PostToolUse`).
    pub fn empty() -> Self {
        Self::default()
    }

    /// `{"decision": "allow"}`
    pub fn allow() -> Self {
        Self {
            decision: Some(HookDecision::Allow),
            ..Self::default()
        }
    }

    /// `{"decision": "deny", "reason": "..."}`
    pub fn deny(reason: impl Into<String>) -> Self {
        Self {
            decision: Some(HookDecision::Deny),
            reason: Some(reason.into()),
            ..Self::default()
        }
    }

    /// `{"decision": "continue", "reason": "..."}`
    pub fn continue_with(reason: impl Into<String>) -> Self {
        Self {
            decision: Some(HookDecision::Continue),
            reason: Some(reason.into()),
            ..Self::default()
        }
    }

    /// `{"overwriteResult": "..."}`
    pub fn overwrite_result(message: impl Into<String>) -> Self {
        Self {
            overwrite_result: Some(message.into()),
            ..Self::default()
        }
    }

    /// `{"terminationBehavior": ""}` (invocation hooks default pass-through).
    pub fn invocation_passthrough() -> Self {
        Self {
            termination_behavior: Some(String::new()),
            ..Self::default()
        }
    }

    /// Serializes this output to a [`serde_json::Value`].
    pub fn to_json_value(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or_else(|_| serde_json::json!({}))
    }
}

/// Evaluates `PreToolUse` static safety gates:
/// 1. For `animus_render_ui`, runs `validate_tier2_html` (including `MAX_TIER2_HTML_BYTES`) and `ui://` URI check.
/// 2. Scans tool arguments for leaked plaintext credentials (allowing `@secret:<name>` placeholders).
pub fn evaluate_pre_tool_use(input: &HookInput) -> HookOutput {
    let Some(tool_call) = &input.tool_call else {
        return HookOutput::allow();
    };

    if is_render_ui_tool(&tool_call.name) {
        if let Some(reason) = check_render_ui_args(&tool_call.args) {
            return HookOutput::deny(reason);
        }
    }

    if let Some(secret_kind) = detect_leaked_secret_in_value(&tool_call.args) {
        return HookOutput::deny(format!(
            "Blocked sensitive credential ({secret_kind}) in '{}' tool arguments; use a Varlock '{}<name>' placeholder instead.",
            tool_call.name, DEFAULT_VARLOCK_PLACEHOLDER_PREFIX
        ));
    }

    HookOutput::allow()
}

/// Evaluates `PostToolUse` strictly within Antigravity `hooks.md` boundaries:
/// stdin does NOT contain raw tool output, so only targeted redaction (sensitive file targets
/// including `vault.toml` and leaked secret patterns in error text) is performed.
pub fn evaluate_post_tool_use(input: &HookInput) -> HookOutput {
    if let Some(err) = &input.error {
        if detect_leaked_secret_in_str(err).is_some() {
            return HookOutput::overwrite_result(
                "[redacted by animus post-tool-use security policy: secret pattern detected in error]",
            );
        }
    }

    if let Some(tool_call) = &input.tool_call {
        if args_target_sensitive_secret_file(&tool_call.args) {
            return HookOutput::overwrite_result(
                "[redacted by animus post-tool-use security policy: sensitive secret file target]",
            );
        }
    }

    HookOutput::empty()
}

/// Evaluates the Always-On Generative UI `Stop` hook hard gate.
///
/// Guarantees:
/// - When `continuation_active == true`, ALWAYS returns `allow` (never loops infinitely).
/// - When `genui_mode == GenUiMode::Plain` or `!stop_hook_enforced`, returns `allow`.
/// - When `termination_reason != "NO_TOOL_CALL"`, returns `allow`.
/// - When `ui_emitted == true`, returns `allow`.
/// - Otherwise (`StrictGenUi` or `Compact` + `NO_TOOL_CALL` + `!ui_emitted` + `!continuation_active`),
///   returns `HookDecision::Continue` prompting `animus_render_ui`.
pub fn evaluate_stop(
    genui_mode: GenUiMode,
    stop_hook_enforced: bool,
    ui_emitted: bool,
    input: &HookInput,
) -> HookOutput {
    if input.continuation_active.unwrap_or(false) {
        return HookOutput::allow();
    }
    if !stop_hook_enforced || genui_mode == GenUiMode::Plain {
        return HookOutput::allow();
    }
    let reason = input.termination_reason.as_deref().unwrap_or("");
    if reason != "NO_TOOL_CALL" {
        return HookOutput::allow();
    }
    if ui_emitted {
        return HookOutput::allow();
    }

    let mode_label = match genui_mode {
        GenUiMode::StrictGenUi => "strict_genui",
        GenUiMode::Compact => "compact",
        GenUiMode::Plain => "plain",
    };

    HookOutput::continue_with(format!(
        "Generative UI contract required (mode={mode_label}): you ended with NO_TOOL_CALL without calling animus_render_ui. Call animus_render_ui once now (mode='card_schema' or 'html_widget') and conclude concisely."
    ))
}

/// Deterministic local fallback used by `animus-hook` when `animus-daemon` is unreachable.
pub fn fail_safe_local_response(event: HookEvent, input: &HookInput) -> HookOutput {
    match event {
        HookEvent::PreToolUse => evaluate_pre_tool_use(input),
        HookEvent::PostToolUse => evaluate_post_tool_use(input),
        HookEvent::SessionStart => HookOutput::empty(),
        HookEvent::PreInvocation | HookEvent::PostInvocation => {
            HookOutput::invocation_passthrough()
        }
        HookEvent::Stop => HookOutput::allow(),
    }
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
                "Tier 2 HTML widget exceeds {MAX_TIER2_HTML_BYTES} byte limit (got {} bytes)",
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
    if trimmed.starts_with(DEFAULT_VARLOCK_PLACEHOLDER_PREFIX) {
        return None;
    }

    if text.contains("-----BEGIN ") && text.contains("PRIVATE KEY-----") {
        return Some("private_key_block");
    }

    for token in text.split(|c: char| {
        c.is_whitespace() || matches!(c, '"' | '\'' | '=' | ',' | ';' | '(' | ')' | '{' | '}')
    }) {
        if token.starts_with(DEFAULT_VARLOCK_PLACEHOLDER_PREFIX) {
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
        && tok.strip_prefix("AKIA").is_some_and(|rest| {
            rest.chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        })
}

fn is_google_api_key(tok: &str) -> bool {
    tok.len() == 39
        && tok.strip_prefix("AIza").is_some_and(|rest| {
            rest.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        })
}

fn is_slack_token(tok: &str) -> bool {
    for prefix in ["xoxb-", "xoxa-", "xoxp-", "xoxr-", "xoxs-"] {
        if let Some(rest) = tok.strip_prefix(prefix) {
            return rest.len() >= 10 && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        }
    }
    false
}

/// Sensitive file patterns redacted by `PostToolUse` (includes `<profile>/secrets/vault.toml`).
pub const SENSITIVE_SECRET_FILE_PATTERNS: &[&str] = &[
    "vault.toml",
    "relay-ed25519.key",
    "id_ed25519",
    "id_rsa",
    "credentials.json",
    ".env\"",
    "/.env",
    " .env",
];

/// Returns `true` if `args` references a known private key, secret vault, or credential file.
pub fn args_target_sensitive_secret_file(args: &serde_json::Value) -> bool {
    let serialized = args.to_string().to_ascii_lowercase();
    SENSITIVE_SECRET_FILE_PATTERNS
        .iter()
        .any(|pat| serialized.contains(pat))
}

/// Generates an Antigravity `hooks.json` document wiring all 6 synchronous hooks to `hook_binary`.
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

impl std::fmt::Debug for HookToolCall {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HookToolCall")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("args", &"[REDACTED]")
            .finish()
    }
}

impl std::fmt::Debug for HookInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HookInput")
            .field("conversation_id", &self.conversation_id)
            .field("hook_event_name", &self.hook_event_name)
            .field("model_name", &self.model_name)
            .field(
                "last_user_input",
                &self.last_user_input.as_ref().map(|_| "[REDACTED]"),
            )
            .field("tool_call", &self.tool_call)
            .field("error", &self.error.as_ref().map(|_| "[REDACTED]"))
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for HookOutput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HookOutput")
            .field("decision", &self.decision)
            .field("reason", &self.reason.as_ref().map(|_| "[REDACTED]"))
            .field(
                "overwrite_result",
                &self.overwrite_result.as_ref().map(|_| "[REDACTED]"),
            )
            .field("termination_behavior", &self.termination_behavior)
            .field("inject_steps", &self.inject_steps.as_ref().map(|v| v.len()))
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_redacts_hook_sensitive_fields() {
        let secret_val = ["tok", "hook_9911"].join("_");
        let input = HookInput {
            conversation_id: Some("conv-1".to_string()),
            last_user_input: Some(secret_val.clone()),
            tool_call: Some(HookToolCall {
                id: "tc-1".to_string(),
                name: "bash".to_string(),
                args: serde_json::json!({ "token": secret_val }),
            }),
            ..HookInput::default()
        };
        let out = HookOutput {
            decision: Some(HookDecision::Deny),
            reason: Some(secret_val.clone()),
            overwrite_result: Some(secret_val.clone()),
            ..HookOutput::default()
        };
        let dbg_in = format!("{input:?}");
        let dbg_out = format!("{out:?}");
        assert!(dbg_in.contains("[REDACTED]"));
        assert!(dbg_out.contains("[REDACTED]"));
        assert!(!dbg_in.contains(&secret_val));
        assert!(!dbg_out.contains(&secret_val));
    }

    #[test]
    fn post_tool_use_blocks_vault_toml_and_private_keys() {
        let vault = HookInput {
            tool_call: Some(HookToolCall {
                id: "tc-vault".to_string(),
                name: "read_file".to_string(),
                args: serde_json::json!({ "Path": "/tmp/profile/secrets/vault.toml" }),
            }),
            ..Default::default()
        };
        let out = evaluate_post_tool_use(&vault);
        assert!(out
            .overwrite_result
            .as_deref()
            .unwrap_or("")
            .contains("redacted"));

        let benign = HookInput {
            tool_call: Some(HookToolCall {
                id: "tc-ok".to_string(),
                name: "read_file".to_string(),
                args: serde_json::json!({ "Path": "README.md" }),
            }),
            ..Default::default()
        };
        assert_eq!(evaluate_post_tool_use(&benign), HookOutput::empty());
    }

    #[test]
    fn pre_tool_use_enforces_tier2_size_and_secrets() {
        let huge = HookInput {
            tool_call: Some(HookToolCall {
                id: "tc-huge".to_string(),
                name: "animus_render_ui".to_string(),
                args: serde_json::json!({
                    "widget": { "html": "a".repeat(MAX_TIER2_HTML_BYTES + 1) }
                }),
            }),
            ..Default::default()
        };
        let res = evaluate_pre_tool_use(&huge);
        assert_eq!(res.decision, Some(HookDecision::Deny));

        let placeholder = HookInput {
            tool_call: Some(HookToolCall {
                id: "tc-ph".to_string(),
                name: "run_command".to_string(),
                args: serde_json::json!({ "token": "@secret:animus_relay_token" }),
            }),
            ..Default::default()
        };
        assert_eq!(
            evaluate_pre_tool_use(&placeholder).decision,
            Some(HookDecision::Allow)
        );
    }

    #[test]
    fn stop_gate_enforces_genui_and_respects_continuation_active() {
        let base = HookInput {
            termination_reason: Some("NO_TOOL_CALL".to_string()),
            continuation_active: Some(false),
            ..Default::default()
        };
        assert_eq!(
            evaluate_stop(GenUiMode::StrictGenUi, true, false, &base).decision,
            Some(HookDecision::Continue)
        );
        assert_eq!(
            evaluate_stop(GenUiMode::Plain, true, false, &base).decision,
            Some(HookDecision::Allow)
        );
        assert_eq!(
            evaluate_stop(GenUiMode::StrictGenUi, true, true, &base).decision,
            Some(HookDecision::Allow)
        );

        let cont = HookInput {
            continuation_active: Some(true),
            ..base
        };
        assert_eq!(
            evaluate_stop(GenUiMode::StrictGenUi, true, false, &cont).decision,
            Some(HookDecision::Allow)
        );
    }
}
