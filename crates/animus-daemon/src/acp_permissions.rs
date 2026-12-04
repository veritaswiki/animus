//! Interactive ACP `session/request_permission` policy engine & Animus HITL approval bridge.
//!
//! Strictly obeys the Antigravity official ACP security contract:
//! - Never injects `--dangerously-skip-permissions`.
//! - Routes all agent-to-client `session/request_permission` JSON-RPC callbacks through an
//!   asynchronous policy evaluator (`ApprovalRequired` default, `AutoAcceptEdits`, or explicit
//!   `FullAccess`) bridged to `/api/v1/approvals` and `/api/v1/events` SSE.

use std::path::Path;
use std::sync::{Arc, Weak};

use animus_acp::{AcpPermissionDecision, AsyncPermissionHandler};
use animus_protocol::security::truncate_utf8_bytes;
use animus_protocol::{AcpPermissionPolicy, ApprovalLane, DaemonStreamEvent, ToolActivityStep};
use chrono::Utc;

use crate::state::{classify_tool_category, ApprovalStatus, DaemonState, OpsAuditEntry};

/// Default wall-clock wait duration (seconds) for an operator HITL approval decision before
/// fail-closed cancellation.
pub const DEFAULT_ACP_PERMISSION_WAIT_SECS: u64 = 300;

/// Extracted ACP permission options from a `session/request_permission` RPC params object.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PermissionOptions {
    pub allow_once: Option<String>,
    pub allow_always: Option<String>,
    pub reject_once: Option<String>,
    pub reject_always: Option<String>,
}

impl PermissionOptions {
    /// Returns the preferred allow `optionId` (`allow_once` preferred over `allow_always`).
    pub fn preferred_allow(&self) -> Option<String> {
        self.allow_once
            .clone()
            .or_else(|| self.allow_always.clone())
    }
}

/// Normalized summary of a `session/request_permission` payload for policy evaluation & auditing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedPermissionRequest {
    pub acp_session_id: Option<String>,
    pub tool_name: String,
    pub tool_kind: String,
    pub target_paths: Vec<String>,
    pub command_text: Option<String>,
    pub options: PermissionOptions,
}

/// High-risk shell command or tool markers that MUST escalate to HITL approval under
/// [`AcpPermissionPolicy::AutoAcceptEdits`].
const HIGH_RISK_COMMAND_PATTERNS: &[&str] = &[
    "rm -rf",
    "rm -fr",
    "sudo ",
    "su -",
    "chmod ",
    "chown ",
    "mkfs",
    "dd if=",
    "shutdown",
    "reboot",
    "kill -9",
    "killall",
    "pkill",
    "git push --force",
    "git push -f",
    "git reset --hard",
    "drop table",
    "drop database",
    "| sh",
    "| bash",
    "curl ",
    "wget ",
];

/// Sensitive path prefixes that MUST escalate to HITL approval under `AutoAcceptEdits`.
const SENSITIVE_PATH_PREFIXES: &[&str] = &[
    "/etc/", "/usr/", "/bin/", "/sbin/", "/var/", "/root/", "/boot/", "/sys/", "/proc/",
];

/// Sensitive path fragments (credentials, SSH keys, cloud tokens) that always escalate to HITL.
const SENSITIVE_PATH_FRAGMENTS: &[&str] = &[
    "/.ssh/",
    "/.aws/",
    "/.gnupg/",
    "/.kube/",
    "/.config/",
    "/.env",
    "id_rsa",
    "id_ed25519",
    "credentials",
    "secrets",
];

/// Builds the daemon-wide [`AsyncPermissionHandler`] injected into [`animus_acp::AcpWarmPool`].
///
/// Uses a [`Weak`] handle to [`DaemonState`] so no `Arc` reference cycle exists between
/// `DaemonState` and `AcpWarmPool`.
pub fn build_daemon_permission_handler(weak_state: Weak<DaemonState>) -> AsyncPermissionHandler {
    Arc::new(move |params: serde_json::Value| {
        let weak = Weak::clone(&weak_state);
        Box::pin(async move {
            let Some(state) = weak.upgrade() else {
                return cancelled_decision();
            };
            evaluate_acp_permission(&state, params).await
        })
    })
}

/// Parses an incoming ACP `session/request_permission` params payload into structured options
/// and tool metadata.
pub fn parse_permission_request(params: &serde_json::Value) -> ParsedPermissionRequest {
    let acp_session_id = params
        .get("sessionId")
        .or_else(|| params.get("session_id"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    let tool_call = params.get("toolCall").or_else(|| params.get("tool_call"));
    let tool_name = extract_str_from(tool_call, &["name", "toolName", "tool_name", "title"])
        .or_else(|| extract_str_from(Some(params), &["toolName", "tool_name", "name", "title"]))
        .unwrap_or_else(|| "unknown_tool".to_string());
    let tool_kind = extract_str_from(tool_call, &["kind", "type"])
        .or_else(|| extract_str_from(Some(params), &["kind", "type"]))
        .unwrap_or_else(|| infer_tool_kind(&tool_name).to_string())
        .to_ascii_lowercase();

    let raw_input = tool_call
        .and_then(|tc| {
            tc.get("rawInput")
                .or_else(|| tc.get("raw_input"))
                .or_else(|| tc.get("input"))
        })
        .or_else(|| params.get("rawInput"))
        .or_else(|| params.get("raw_input"))
        .or_else(|| params.get("input"));

    let mut target_paths = Vec::new();
    if let Some(locs) = tool_call
        .and_then(|tc| tc.get("locations"))
        .and_then(serde_json::Value::as_array)
    {
        for loc in locs {
            if let Some(p) = loc.get("path").and_then(serde_json::Value::as_str) {
                let trimmed = p.trim();
                if !trimmed.is_empty() {
                    target_paths.push(trimmed.to_string());
                }
            }
        }
    }
    if let Some(inp) = raw_input {
        for key in [
            "path",
            "file",
            "filePath",
            "file_path",
            "TargetFile",
            "target",
            "AbsolutePath",
            "DirectoryPath",
        ] {
            if let Some(p) = inp.get(key).and_then(serde_json::Value::as_str) {
                let trimmed = p.trim();
                if !trimmed.is_empty() && !target_paths.iter().any(|x| x == trimmed) {
                    target_paths.push(trimmed.to_string());
                }
            }
        }
    }

    let command_text = extract_str_from(raw_input, &["command", "CommandLine", "cmd", "script"])
        .or_else(|| extract_str_from(Some(params), &["command", "CommandLine"]));

    let options = parse_permission_options(params);

    ParsedPermissionRequest {
        acp_session_id,
        tool_name,
        tool_kind,
        target_paths,
        command_text,
        options,
    }
}

/// Evaluates whether a parsed permission request is safe for automatic approval under
/// [`AcpPermissionPolicy::AutoAcceptEdits`].
///
/// Allows read/search/think/workspace-edit tools inside `workspace_cwd`; escalates deletes,
/// destructive/privileged shell commands, sensitive paths, and writes outside `workspace_cwd`.
pub fn is_safe_auto_accept_edit(
    parsed: &ParsedPermissionRequest,
    workspace_cwd: Option<&str>,
) -> bool {
    let name_lc = parsed.tool_name.to_ascii_lowercase();
    let kind_lc = parsed.tool_kind.to_ascii_lowercase();

    // High-risk delete or privilege escalation tools always require HITL approval.
    if kind_lc.contains("delete")
        || kind_lc.contains("remove")
        || kind_lc.contains("privilege")
        || name_lc.contains("delete")
        || name_lc.contains("remove")
        || name_lc.contains("sudo")
        || name_lc.contains("rm_")
    {
        return false;
    }

    // Check command text for destructive or privileged operations.
    if let Some(cmd) = &parsed.command_text {
        let cmd_lc = cmd.to_ascii_lowercase();
        if HIGH_RISK_COMMAND_PATTERNS
            .iter()
            .any(|pat| cmd_lc.contains(pat))
        {
            return false;
        }
        // Shell execution tools with arbitrary commands escalate unless explicitly safe read/test.
        if kind_lc == "execute" || name_lc.contains("command") || name_lc.contains("shell") {
            let safe_cmd = cmd_lc.starts_with("cargo ")
                || cmd_lc.starts_with("git status")
                || cmd_lc.starts_with("git diff")
                || cmd_lc.starts_with("git log")
                || cmd_lc.starts_with("ls ")
                || cmd_lc == "ls"
                || cmd_lc.starts_with("cat ")
                || cmd_lc.starts_with("grep ")
                || cmd_lc.starts_with("rg ")
                || cmd_lc.starts_with("pytest")
                || cmd_lc.starts_with("npm test")
                || cmd_lc.starts_with("go test");
            if !safe_cmd {
                return false;
            }
        }
    } else if kind_lc == "execute" {
        return false;
    }

    // Check target paths against sensitive system/secret locations and workspace confinement.
    let workspace_path = workspace_cwd
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != ".")
        .map(Path::new);
    for raw_path in &parsed.target_paths {
        let lower = raw_path.to_ascii_lowercase();
        if SENSITIVE_PATH_PREFIXES
            .iter()
            .any(|pref| lower.starts_with(pref))
            || SENSITIVE_PATH_FRAGMENTS
                .iter()
                .any(|frag| lower.contains(frag))
        {
            return false;
        }
        if raw_path.split('/').any(|seg| seg == "..") {
            return false;
        }
        if let Some(ws) = workspace_path {
            let p = Path::new(raw_path);
            if p.is_absolute() && ws.is_absolute() && !p.starts_with(ws) {
                return false;
            }
        }
    }

    matches!(
        kind_lc.as_str(),
        "read" | "search" | "think" | "edit" | "write" | "patch" | "move" | "fetch" | "execute"
    )
}

/// Evaluates an incoming ACP `session/request_permission` request against the effective
/// [`AcpPermissionPolicy`] and bridges HITL challenges to `/api/v1/approvals`.
pub async fn evaluate_acp_permission(
    state: &Arc<DaemonState>,
    params: serde_json::Value,
) -> AcpPermissionDecision {
    let parsed = parse_permission_request(&params);
    let animus_session_id = match parsed.acp_session_id.as_deref() {
        Some(acp_sid) => state
            .acp_to_animus_session
            .read()
            .await
            .get(acp_sid)
            .cloned(),
        None => None,
    };
    let workspace_cwd = match animus_session_id.as_deref() {
        Some(sid) => state.sessions.read().await.get(sid).map(|s| s.cwd.clone()),
        None => None,
    };

    let policy = state
        .resolve_session_permission_policy(animus_session_id.as_deref())
        .await;

    let Some(allow_option_id) = parsed.options.preferred_allow() else {
        tracing::warn!(
            tool = %parsed.tool_name,
            policy = %policy,
            "ACP permission request had no allow optionId; cancelling fail-closed"
        );
        return cancelled_decision();
    };

    match policy {
        AcpPermissionPolicy::FullAccess => {
            tracing::info!(
                tool = %parsed.tool_name,
                option_id = %allow_option_id,
                session_id = ?animus_session_id,
                "ACP permission granted under explicit full_access policy"
            );
            state
                .record_ops_audit(OpsAuditEntry {
                    timestamp: Utc::now(),
                    channel: state.spec.channel,
                    op: "acp.permission.full_access".to_string(),
                    accepted: true,
                    detail: format!(
                        "tool={} kind={} option={}",
                        parsed.tool_name, parsed.tool_kind, allow_option_id
                    ),
                })
                .await;
            selected_decision(allow_option_id)
        }
        AcpPermissionPolicy::AutoAcceptEdits => {
            if is_safe_auto_accept_edit(&parsed, workspace_cwd.as_deref()) {
                tracing::info!(
                    tool = %parsed.tool_name,
                    kind = %parsed.tool_kind,
                    option_id = %allow_option_id,
                    "ACP permission auto-approved under auto_accept_edits policy"
                );
                state
                    .record_ops_audit(OpsAuditEntry {
                        timestamp: Utc::now(),
                        channel: state.spec.channel,
                        op: "acp.permission.auto_accept_edits".to_string(),
                        accepted: true,
                        detail: format!(
                            "tool={} kind={} option={}",
                            parsed.tool_name, parsed.tool_kind, allow_option_id
                        ),
                    })
                    .await;
                return selected_decision(allow_option_id);
            }
            tracing::info!(
                tool = %parsed.tool_name,
                kind = %parsed.tool_kind,
                "ACP high-risk operation escalated from auto_accept_edits to HITL approval queue"
            );
            await_hitl_approval(
                state,
                &parsed,
                animus_session_id.as_deref(),
                &params,
                allow_option_id,
            )
            .await
        }
        AcpPermissionPolicy::ApprovalRequired => {
            await_hitl_approval(
                state,
                &parsed,
                animus_session_id.as_deref(),
                &params,
                allow_option_id,
            )
            .await
        }
    }
}

async fn await_hitl_approval(
    state: &Arc<DaemonState>,
    parsed: &ParsedPermissionRequest,
    animus_session_id: Option<&str>,
    params: &serde_json::Value,
    allow_option_id: String,
) -> AcpPermissionDecision {
    let task_id = animus_session_id
        .or(parsed.acp_session_id.as_deref())
        .unwrap_or("acp-permission")
        .to_string();
    let target_desc = if let Some(cmd) = &parsed.command_text {
        format!("command: {}", truncate_utf8_bytes(cmd, 160))
    } else if !parsed.target_paths.is_empty() {
        format!(
            "paths: {}",
            truncate_utf8_bytes(&parsed.target_paths.join(", "), 160)
        )
    } else {
        format!("kind: {}", parsed.tool_kind)
    };
    let summary = format!(
        "ACP tool permission request '{}' ({})",
        parsed.tool_name, target_desc
    );
    let diff_content = serde_json::to_string_pretty(params).unwrap_or_else(|_| params.to_string());
    let wait_timeout = state.acp_permission_wait_timeout();
    let ttl_secs = i64::try_from(wait_timeout.as_secs().max(30)).unwrap_or(300);

    let record = match state
        .create_approval(
            task_id,
            ApprovalLane::Guarded,
            format!(
                "acp.permission.{}",
                sanitize_action_token(&parsed.tool_name)
            ),
            summary,
            &diff_content,
            ttl_secs,
        )
        .await
    {
        Ok(rec) => rec,
        Err(err) => {
            tracing::warn!(error = %err, "failed to create HITL approval challenge for ACP permission; cancelling fail-closed");
            return cancelled_decision();
        }
    };

    let approval_id = record.challenge.approval_id.clone();
    let event_session_id = animus_session_id
        .or(parsed.acp_session_id.as_deref())
        .unwrap_or("acp-permission")
        .to_string();
    state.emit_event(DaemonStreamEvent::ToolActivityGroup {
        session_id: event_session_id.clone(),
        turn_id: format!("{event_session_id}:approval"),
        group_id: approval_id.clone(),
        status: "awaiting_approval".to_string(),
        semantic_label: format!("Awaiting approval: {}", parsed.tool_name),
        completed_count: 0,
        total_count: 1,
        duration_ms: 0,
        steps: vec![ToolActivityStep {
            step_id: approval_id.clone(),
            category: classify_tool_category(&parsed.tool_name).to_string(),
            title: parsed.tool_name.clone(),
            target: parsed
                .target_paths
                .first()
                .cloned()
                .or_else(|| parsed.command_text.clone()),
            status: "awaiting_approval".to_string(),
            exit_code: None,
            diff_summary: None,
            duration_ms: 0,
        }],
    });

    let final_status = state.wait_for_approval(&approval_id, wait_timeout).await;
    let accepted = final_status == ApprovalStatus::Approved;
    state
        .record_ops_audit(OpsAuditEntry {
            timestamp: Utc::now(),
            channel: state.spec.channel,
            op: "acp.permission.hitl".to_string(),
            accepted,
            detail: format!(
                "approval_id={} tool={} status={:?}",
                approval_id, parsed.tool_name, final_status
            ),
        })
        .await;

    if accepted {
        selected_decision(allow_option_id)
    } else {
        cancelled_decision()
    }
}

fn selected_decision(option_id: String) -> AcpPermissionDecision {
    AcpPermissionDecision {
        outcome: "selected".to_string(),
        option_id: Some(option_id),
        meta: Default::default(),
    }
}

fn cancelled_decision() -> AcpPermissionDecision {
    AcpPermissionDecision {
        outcome: "cancelled".to_string(),
        option_id: None,
        meta: Default::default(),
    }
}

fn parse_permission_options(params: &serde_json::Value) -> PermissionOptions {
    let mut out = PermissionOptions::default();
    let Some(arr) = params.get("options").and_then(serde_json::Value::as_array) else {
        return out;
    };
    for opt in arr {
        let Some(opt_id) = opt
            .get("optionId")
            .or_else(|| opt.get("option_id"))
            .or_else(|| opt.get("id"))
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let kind = opt
            .get("kind")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_ascii_lowercase();
        let id_lc = opt_id.to_ascii_lowercase();

        if kind == "allow_once" || (kind.is_empty() && id_lc.contains("allow_once")) {
            out.allow_once.get_or_insert_with(|| opt_id.to_string());
        } else if kind == "allow_always" || (kind.is_empty() && id_lc.contains("allow")) {
            out.allow_always.get_or_insert_with(|| opt_id.to_string());
        } else if kind == "reject_once" || (kind.is_empty() && id_lc.contains("reject_once")) {
            out.reject_once.get_or_insert_with(|| opt_id.to_string());
        } else if kind == "reject_always" || (kind.is_empty() && id_lc.contains("reject")) {
            out.reject_always.get_or_insert_with(|| opt_id.to_string());
        }
    }
    out
}

fn extract_str_from(val: Option<&serde_json::Value>, keys: &[&str]) -> Option<String> {
    let obj = val?.as_object()?;
    keys.iter()
        .find_map(|k| obj.get(*k).and_then(serde_json::Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn infer_tool_kind(tool_name: &str) -> &'static str {
    let lower = tool_name.to_ascii_lowercase();
    if lower.contains("delete") || lower.contains("remove") {
        "delete"
    } else if lower.contains("edit")
        || lower.contains("write")
        || lower.contains("patch")
        || lower.contains("replace")
    {
        "edit"
    } else if lower.contains("read") || lower.contains("view") || lower.contains("list") {
        "read"
    } else if lower.contains("search") || lower.contains("grep") || lower.contains("find") {
        "search"
    } else {
        "execute"
    }
}

fn sanitize_action_token(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.') {
                c
            } else {
                '_'
            }
        })
        .take(48)
        .collect();
    if cleaned.is_empty() {
        "tool".to_string()
    } else {
        cleaned
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_options_and_classifies_safe_edits_vs_high_risk_operations() {
        let edit_req = serde_json::json!({
            "sessionId": "acp-sess-1",
            "toolCall": {
                "toolCallId": "tc-1",
                "title": "edit_file",
                "kind": "edit",
                "locations": [{ "path": "/tmp/ws/src/main.rs" }]
            },
            "options": [
                { "optionId": "allow_once", "kind": "allow_once", "name": "Allow once" },
                { "optionId": "reject_once", "kind": "reject_once", "name": "Reject" }
            ]
        });
        let parsed_edit = parse_permission_request(&edit_req);
        assert_eq!(
            parsed_edit.options.preferred_allow().as_deref(),
            Some("allow_once")
        );
        assert!(is_safe_auto_accept_edit(&parsed_edit, Some("/tmp/ws")));
        assert!(!is_safe_auto_accept_edit(&parsed_edit, Some("/tmp/other")));

        let rm_req = serde_json::json!({
            "sessionId": "acp-sess-1",
            "toolCall": {
                "toolCallId": "tc-2",
                "title": "run_command",
                "kind": "execute",
                "rawInput": { "command": "rm -rf /tmp/important" }
            },
            "options": [
                { "optionId": "allow_once", "kind": "allow_once" }
            ]
        });
        let parsed_rm = parse_permission_request(&rm_req);
        assert!(!is_safe_auto_accept_edit(&parsed_rm, Some("/tmp/ws")));

        let etc_req = serde_json::json!({
            "sessionId": "acp-sess-1",
            "toolCall": {
                "toolCallId": "tc-3",
                "title": "write_file",
                "kind": "edit",
                "rawInput": { "path": "/etc/passwd" }
            },
            "options": [
                { "optionId": "allow_once", "kind": "allow_once" }
            ]
        });
        let parsed_etc = parse_permission_request(&etc_req);
        assert!(!is_safe_auto_accept_edit(&parsed_etc, Some("/tmp/ws")));
    }
}
