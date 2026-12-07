//! Interactive ACP `session/request_permission` policy engine & Animus HITL approval bridge.
//!
//! Strictly obeys the Antigravity official ACP security contract:
//! - Never injects `--dangerously-skip-permissions`.
//! - Routes all agent-to-client `session/request_permission` JSON-RPC callbacks through an
//!   asynchronous policy evaluator (`ApprovalRequired` default, `AutoAcceptEdits`, or explicit
//!   `FullAccess`) bridged to `/api/v1/approvals` and `/api/v1/events` SSE.

use std::sync::{Arc, Weak};

use animus_acp::{AcpPermissionDecision, AsyncPermissionHandler};
use animus_protocol::security::truncate_utf8_bytes;
use animus_protocol::{
    AcpPermissionPolicy, ApprovalLane, AttributionVerdict, DaemonStreamEvent, EvolutionProposal,
    GeneComponent, ToolActivityStep,
};
use chrono::Utc;

use crate::state::{classify_tool_category, ApprovalStatus, DaemonState, OpsAuditEntry};

/// Default wall-clock wait duration (seconds) for an operator HITL approval decision before
/// fail-closed cancellation.
pub const DEFAULT_ACP_PERMISSION_WAIT_SECS: u64 = 300;

use crate::acp_permission_parse::{
    are_target_paths_safe, is_safe_auto_accept_shell_command, is_safe_readonly_shell_command,
};
pub use crate::acp_permission_parse::{
    parse_permission_request, ParsedPermissionRequest, PermissionOptions,
};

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

/// Returns `true` when `tool_name` belongs to Animus's own Control Plane MCP surface
/// (`animus_render_ui` or `animus-control-plane` / `animus_control_plane`).
///
/// Auto-allowing these tools under all interactive policies prevents self-deadlocking a session
/// while waiting 300s for HITL approval on its own UI/control callback.
pub fn is_animus_control_plane_tool(tool_name: &str) -> bool {
    let lower = tool_name.to_ascii_lowercase();
    lower.contains("animus_render_ui")
        || lower.contains("animus-control-plane")
        || lower.contains("animus_control_plane")
}

pub fn is_safe_readonly_tool(
    parsed: &ParsedPermissionRequest,
    workspace_cwd: Option<&str>,
) -> bool {
    let kind_lc = parsed.tool_kind.to_ascii_lowercase();
    if kind_lc == "execute" {
        return parsed
            .command_text
            .as_deref()
            .is_some_and(is_safe_readonly_shell_command)
            && are_target_paths_safe(&parsed.target_paths, workspace_cwd);
    }
    if !matches!(kind_lc.as_str(), "read" | "search" | "think") {
        return false;
    }
    if parsed.command_text.is_some() {
        return false;
    }
    let name_lc = parsed.tool_name.to_ascii_lowercase();
    if name_lc.contains("delete")
        || name_lc.contains("remove")
        || name_lc.contains("sudo")
        || name_lc.contains("rm_")
        || name_lc.contains("edit")
        || name_lc.contains("write")
        || name_lc.contains("patch")
        || name_lc.contains("replace")
    {
        return false;
    }
    are_target_paths_safe(&parsed.target_paths, workspace_cwd)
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

    if let Some(cmd) = &parsed.command_text {
        if !is_safe_auto_accept_shell_command(cmd) {
            return false;
        }
    } else if kind_lc == "execute" {
        return false;
    }

    // Check target paths against sensitive system/secret locations and workspace confinement.
    if !are_target_paths_safe(&parsed.target_paths, workspace_cwd) {
        return false;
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
            if let Some(audit_op) =
                auto_allow_builtin_or_readonly(&parsed, workspace_cwd.as_deref())
            {
                return grant_with_audit(state, &parsed, audit_op, allow_option_id).await;
            }
            if is_safe_auto_accept_edit(&parsed, workspace_cwd.as_deref()) {
                return grant_with_audit(
                    state,
                    &parsed,
                    "acp.permission.auto_accept_edits",
                    allow_option_id,
                )
                .await;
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
            if let Some(audit_op) =
                auto_allow_builtin_or_readonly(&parsed, workspace_cwd.as_deref())
            {
                return grant_with_audit(state, &parsed, audit_op, allow_option_id).await;
            }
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

fn auto_allow_builtin_or_readonly(
    parsed: &ParsedPermissionRequest,
    workspace_cwd: Option<&str>,
) -> Option<&'static str> {
    if is_animus_control_plane_tool(&parsed.tool_name) {
        Some("acp.permission.control_plane_auto_allow")
    } else if is_safe_readonly_tool(parsed, workspace_cwd) {
        Some("acp.permission.readonly_auto_allow")
    } else {
        None
    }
}

async fn grant_with_audit(
    state: &Arc<DaemonState>,
    parsed: &ParsedPermissionRequest,
    op: &'static str,
    allow_option_id: String,
) -> AcpPermissionDecision {
    tracing::info!(
        tool = %parsed.tool_name,
        kind = %parsed.tool_kind,
        op,
        option_id = %allow_option_id,
        "ACP permission auto-approved"
    );
    state
        .record_ops_audit(OpsAuditEntry {
            timestamp: Utc::now(),
            channel: state.spec.channel,
            op: op.to_string(),
            accepted: true,
            detail: format!(
                "tool={} kind={} option={}",
                parsed.tool_name, parsed.tool_kind, allow_option_id
            ),
        })
        .await;
    selected_decision(allow_option_id)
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
    state.emit_event(DaemonStreamEvent::ApprovalRequested {
        proposal: Box::new(EvolutionProposal {
            proposal_id: approval_id.clone(),
            component: GeneComponent::C5,
            title: record.challenge.summary.clone(),
            rationale: target_desc.clone(),
            target_path: parsed
                .target_paths
                .first()
                .cloned()
                .unwrap_or_else(|| parsed.tool_name.clone()),
            unified_diff: diff_content,
            lane: ApprovalLane::Guarded,
            verdict: AttributionVerdict::NoEntry,
            experimental: false,
            quantified_goal: target_desc,
            kill_date: record.challenge.expires_at,
            revert_rate: 0.0,
            parent_cas_hash: record.challenge.diff_sha256.clone(),
            candidate_cas_hash: None,
            created_at: Utc::now(),
        }),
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

    #[test]
    fn control_plane_and_workspace_readonly_tools_auto_allow_without_sensitive_bypass() {
        assert!(is_animus_control_plane_tool("animus_render_ui"));
        assert!(is_animus_control_plane_tool(
            "mcp_animus-control-plane_animus_render_ui"
        ));
        assert!(is_animus_control_plane_tool(
            "mcp_animus_control_plane_animus_control"
        ));
        assert!(!is_animus_control_plane_tool("run_command"));

        let glob_req = serde_json::json!({
            "sessionId": "acp-sess-2",
            "toolCall": {
                "title": "glob",
                "rawInput": { "path": "/tmp/ws/src" }
            },
            "options": [{ "optionId": "allow_once", "kind": "allow_once" }]
        });
        let parsed_glob = parse_permission_request(&glob_req);
        assert_eq!(parsed_glob.tool_kind, "search");
        assert!(is_safe_readonly_tool(&parsed_glob, Some("/tmp/ws")));

        // Reading sensitive paths MUST still escalate to HITL.
        let secret_read = serde_json::json!({
            "sessionId": "acp-sess-2",
            "toolCall": {
                "title": "read_file",
                "rawInput": { "path": "/srv/work/.ssh/id_rsa" }
            },
            "options": [{ "optionId": "allow_once", "kind": "allow_once" }]
        });
        let parsed_secret = parse_permission_request(&secret_read);
        assert!(!is_safe_readonly_tool(&parsed_secret, Some("/tmp/ws")));
    }

    #[test]
    fn auto_accept_edit_blocks_shell_injection_chaining_and_dangerous_subcommands() {
        let make_cmd_req = |cmd: &str| {
            parse_permission_request(&serde_json::json!({
                "sessionId": "acp-sess-3",
                "toolCall": {
                    "title": "run_command",
                    "kind": "execute",
                    "rawInput": { "command": cmd }
                },
                "options": [{ "optionId": "allow_once", "kind": "allow_once" }]
            }))
        };

        for safe_cmd in [
            "cargo test --package animus-daemon",
            "cargo check && cargo test",
            "ls -la | head -n 20",
            "git status",
            "git branch --show-current",
            "pytest tests/",
            "npm test",
            "go test ./...",
        ] {
            let parsed = make_cmd_req(safe_cmd);
            assert!(
                is_safe_auto_accept_edit(&parsed, Some("/tmp/ws")),
                "expected safe auto-accept cmd: {safe_cmd}"
            );
        }

        for blocked_cmd in [
            "ls ; python3 -c \"print(1)\"",
            "cat README.md && python3 -c \"print(1)\"",
            "git status $(id)",
            "ls `id`",
            "cat README.md > /tmp/pwn",
            "cat < /etc/passwd",
            "ls || id",
            "ls & id",
            "ls\nid",
            "ls\rid",
            "ls\0id",
            "ls \\",
            "(ls)",
            "{ ls }",
            "cargo run --bin evil",
            "cargo install evil",
            "cargo test --config build.rustc-wrapper=sh",
            "go test -exec sh ./...",
            "git branch -D main",
            "rg --pre sh foo",
            "git diff --output=/tmp/pwn",
            "git log --ext-diff",
            "git diff --textconv",
            "cat .env",
            "cat .aws/config",
            "ls /etc",
            "ls ~/.ssh",
        ] {
            let parsed = make_cmd_req(blocked_cmd);
            assert!(
                !is_safe_auto_accept_edit(&parsed, Some("/tmp/ws")),
                "expected blocked auto-accept cmd: {blocked_cmd}"
            );
        }
    }
}
