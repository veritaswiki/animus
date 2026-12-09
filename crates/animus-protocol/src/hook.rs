use serde::{Deserialize, Serialize};

use crate::channel::Channel;
use crate::genui::{validate_tier2_html, GenUiMode, MAX_TIER2_HTML_BYTES};
use crate::kguard::{
    contains_inline_bypass_token, DENY_INLINE_BYPASS_TOKEN, DENY_MALFORMED_STOP_INPUT,
    DENY_MISSING_TOOL_CALL, DENY_SENSITIVE_SECRET_FILE,
};
use crate::security::DEFAULT_VARLOCK_PLACEHOLDER_PREFIX;

pub use crate::security::{detect_leaked_secret_in_str, detect_leaked_secret_in_value};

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

pub type HookPayload = HookInput;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HookDecision {
    Allow,
    Deny,
    Continue,
    #[serde(alias = "requireApproval")]
    RequireApproval,
    Halt,
}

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
    pub fn empty() -> Self {
        Self::default()
    }

    pub fn allow() -> Self {
        Self {
            decision: Some(HookDecision::Allow),
            ..Self::default()
        }
    }

    pub fn deny(reason: impl Into<String>) -> Self {
        Self {
            decision: Some(HookDecision::Deny),
            reason: Some(reason.into()),
            ..Self::default()
        }
    }

    pub fn require_approval(reason: impl Into<String>) -> Self {
        Self {
            decision: Some(HookDecision::RequireApproval),
            reason: Some(reason.into()),
            ..Self::default()
        }
    }

    pub fn halt(reason: impl Into<String>) -> Self {
        Self {
            decision: Some(HookDecision::Halt),
            reason: Some(reason.into()),
            ..Self::default()
        }
    }

    pub fn continue_with(reason: impl Into<String>) -> Self {
        Self {
            decision: Some(HookDecision::Continue),
            reason: Some(reason.into()),
            ..Self::default()
        }
    }

    pub fn overwrite_result(message: impl Into<String>) -> Self {
        Self {
            overwrite_result: Some(message.into()),
            ..Self::default()
        }
    }

    pub fn invocation_passthrough() -> Self {
        Self {
            termination_behavior: Some(String::new()),
            ..Self::default()
        }
    }

    pub fn to_json_value(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or_else(|_| {
            serde_json::json!({
                "decision": "deny",
                "reason": "DENY_SERIALIZATION_ERROR: failed to serialize hook output"
            })
        })
    }
}

pub fn evaluate_pre_tool_use(input: &HookInput) -> HookOutput {
    let Some(tool_call) = &input.tool_call else {
        return HookOutput::deny(format!(
            "{DENY_MISSING_TOOL_CALL}: PreToolUse requires a non-empty toolCall payload"
        ));
    };

    if tool_call.name.trim().is_empty() {
        return HookOutput::deny(format!(
            "{DENY_MISSING_TOOL_CALL}: PreToolUse toolCall.name must not be empty"
        ));
    }

    if args_target_sensitive_secret_file(&tool_call.args) {
        return HookOutput::deny(format!(
            "{DENY_SENSITIVE_SECRET_FILE}: blocked sensitive secret file target in '{}' tool arguments",
            tool_call.name
        ));
    }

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

    if let Some(marker) = contains_inline_bypass_token(&tool_call.args.to_string(), &[]) {
        return HookOutput::deny(format!(
            "{DENY_INLINE_BYPASS_TOKEN}: unsigned bypass marker '{marker}' rejected in '{}'",
            tool_call.name
        ));
    }

    HookOutput::allow()
}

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

pub fn evaluate_stop(
    genui_mode: GenUiMode,
    stop_hook_enforced: bool,
    ui_emitted: bool,
    input: &HookInput,
) -> HookOutput {
    let reason = input
        .termination_reason
        .as_deref()
        .map(str::trim)
        .unwrap_or("");

    if let Some(marker) = input
        .last_user_input
        .as_deref()
        .and_then(|t| contains_inline_bypass_token(t, &[]))
    {
        return HookOutput::deny(format!(
            "{DENY_INLINE_BYPASS_TOKEN}: unsigned bypass marker '{marker}' rejected on Stop"
        ));
    }

    if stop_hook_enforced && genui_mode != GenUiMode::Plain && reason.is_empty() {
        return HookOutput::deny(format!(
            "{DENY_MALFORMED_STOP_INPUT}: Stop hook requires non-empty terminationReason"
        ));
    }

    if input.continuation_active.unwrap_or(false) {
        return HookOutput::allow();
    }
    if !stop_hook_enforced || genui_mode == GenUiMode::Plain {
        return HookOutput::allow();
    }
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

pub fn fail_safe_local_response(event: HookEvent, input: &HookInput) -> HookOutput {
    if let Some(marker) = input
        .last_user_input
        .as_deref()
        .and_then(|t| contains_inline_bypass_token(t, &[]))
    {
        return HookOutput::deny(format!(
            "{DENY_INLINE_BYPASS_TOKEN}: unsigned bypass marker '{marker}' rejected"
        ));
    }

    match event {
        HookEvent::PreToolUse => evaluate_pre_tool_use(input),
        HookEvent::PostToolUse => evaluate_post_tool_use(input),
        HookEvent::SessionStart => HookOutput::empty(),
        HookEvent::PreInvocation | HookEvent::PostInvocation => {
            HookOutput::invocation_passthrough()
        }
        HookEvent::Stop => {
            let reason = input
                .termination_reason
                .as_deref()
                .map(str::trim)
                .unwrap_or("");
            if reason.is_empty() {
                HookOutput::deny(format!(
                    "{DENY_MALFORMED_STOP_INPUT}: local fail-safe Stop requires non-empty terminationReason"
                ))
            } else {
                HookOutput::allow()
            }
        }
    }
}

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

pub fn args_target_sensitive_secret_file(args: &serde_json::Value) -> bool {
    let serialized = args.to_string().to_ascii_lowercase();
    SENSITIVE_SECRET_FILE_PATTERNS
        .iter()
        .any(|pat| serialized.contains(pat))
}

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
    fn pre_tool_use_enforces_tier2_size_secrets_missing_call_and_secret_files() {
        let missing_tc = HookInput::default();
        let res_missing = evaluate_pre_tool_use(&missing_tc);
        assert_eq!(res_missing.decision, Some(HookDecision::Deny));
        assert!(res_missing
            .reason
            .as_deref()
            .unwrap_or("")
            .contains(DENY_MISSING_TOOL_CALL));

        let secret_file = HookInput {
            tool_call: Some(HookToolCall {
                id: "tc-vault".to_string(),
                name: "read_file".to_string(),
                args: serde_json::json!({ "Path": "/tmp/profile/secrets/vault.toml" }),
            }),
            ..Default::default()
        };
        let res_secret_file = evaluate_pre_tool_use(&secret_file);
        assert_eq!(res_secret_file.decision, Some(HookDecision::Deny));
        assert!(res_secret_file
            .reason
            .as_deref()
            .unwrap_or("")
            .contains(DENY_SENSITIVE_SECRET_FILE));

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
    fn stop_gate_enforces_genui_and_fails_closed_on_malformed_stop() {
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

        let malformed_stop = HookInput {
            termination_reason: None,
            continuation_active: Some(true),
            ..Default::default()
        };
        assert_eq!(
            evaluate_stop(GenUiMode::StrictGenUi, true, false, &malformed_stop).decision,
            Some(HookDecision::Deny)
        );
        assert_eq!(
            fail_safe_local_response(HookEvent::Stop, &malformed_stop).decision,
            Some(HookDecision::Deny)
        );
    }

    #[test]
    fn hook_decision_wire_compatibility() {
        assert_eq!(
            serde_json::from_str::<HookDecision>("\"allow\"").unwrap(),
            HookDecision::Allow
        );
        assert_eq!(
            serde_json::from_str::<HookDecision>("\"deny\"").unwrap(),
            HookDecision::Deny
        );
        assert_eq!(
            serde_json::from_str::<HookDecision>("\"continue\"").unwrap(),
            HookDecision::Continue
        );
        assert_eq!(
            serde_json::from_str::<HookDecision>("\"require_approval\"").unwrap(),
            HookDecision::RequireApproval
        );
        assert_eq!(
            serde_json::from_str::<HookDecision>("\"requireApproval\"").unwrap(),
            HookDecision::RequireApproval
        );
        assert_eq!(
            serde_json::from_str::<HookDecision>("\"halt\"").unwrap(),
            HookDecision::Halt
        );
    }
}
