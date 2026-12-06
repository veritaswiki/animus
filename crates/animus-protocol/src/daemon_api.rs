//! Canonical cross-client Daemon HTTP/UDS Control API DTOs (`/api/v1/...`).
//!
//! Shared SSOT across Rust (`animus-daemon`, `animus-cli`), GPUI Desktop (`animus-ui-gpui`),
//! and TypeScript (`web/app`), eliminating wire field divergence (e.g. `actionId`,
//! `diffSha256`, `nonce`, `oldSessionId`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::a2a::HubApprovalAttestation;
use crate::ai_memory::{CausalMemoryEdge, SkillIndexEntry};
use crate::channel::Channel;
use crate::config::AcpPermissionPolicy;
pub use crate::harness::{DaemonStreamEvent, ToolActivityStep};
use crate::mesh::{AcpProviderKind, MeshAgentDescriptor, MeshHostSummary};
use crate::self_improve::SelfPrRun;

/// Response body returned by `GET /api/v1/health`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthResponse {
    pub status: String,
    pub channel: Channel,
    pub version: String,
    pub harness_id: String,
    pub bind_addr: String,
    pub uds_socket_path: String,
    pub acp_pool_ready: usize,
    pub active_sessions: usize,
    pub active_tasks: usize,
    pub pending_approvals: usize,
    pub relay_connected: bool,
    pub relay_epoch: u64,
    pub uptime_secs: i64,
}

/// Operational status snapshot returned by `GET /api/v1/ops/status` and A2A `ops.status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsStatusResponse {
    pub channel: Channel,
    pub daemon_version: String,
    pub harness_id: String,
    pub bind_addr: String,
    pub uds_socket_path: String,
    pub systemd_service: String,
    pub launchd_plist: String,
    pub daemon_binary_name: String,
    pub acp_pool_ready: usize,
    pub active_sessions: usize,
    pub active_tasks: usize,
    pub pending_approvals: usize,
    pub relay_connected: bool,
    pub relay_epoch: u64,
    pub rollback_backups: Vec<String>,
    pub uptime_secs: i64,
}

/// Request body for `POST /api/v1/ops/action` and A2A `ops-control/v1` skill invocations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsActionRequest {
    /// `"ops.status"` | `"ops.restart"` | `"ops.deploy"` | `"ops.rollback"`
    pub op: String,
    /// Optional explicit target channel; MUST match the running daemon's channel.
    #[serde(default, alias = "channel", skip_serializing_if = "Option::is_none")]
    pub target_channel: Option<Channel>,
    /// Release tag for `ops.deploy` (on `stable`, MUST be strict SemVer `vX.Y.Z`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_tag: Option<String>,
    /// Git branch (allowed on `dev` only; strictly forbidden on `stable`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// Release artifact SHA-256 checksum (`SHA256SUMS` entry, required on `stable`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256_sums: Option<String>,
    /// Cryptographic release signature / provenance attestation (required on `stable`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_signature: Option<String>,
    /// Whether the target build originates from a signed GitHub Release.
    #[serde(default)]
    pub signed_release: bool,
    /// Whether the source tree was dirty (always rejected on `stable`).
    #[serde(default)]
    pub dirty_worktree: bool,
    /// Optional approved Guarded approval ID authorizing high-risk ops.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_id: Option<String>,
    /// Optional rollback target backup identifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rollback_target: Option<String>,
}

/// Response body returned by `POST /api/v1/ops/action`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsActionResponse {
    pub accepted: bool,
    pub op: String,
    pub channel: Channel,
    pub service_unit: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<OpsStatusResponse>,
}

/// Request body for `POST /api/v1/sessions/{id}/rollover`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RolloverRequest {
    #[serde(
        default,
        alias = "handoff_summary",
        skip_serializing_if = "Option::is_none"
    )]
    pub handoff_summary: Option<String>,
}

/// Response body returned by `POST /api/v1/sessions/{id}/rollover`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RolloverResponse {
    pub old_session_id: String,
    pub new_session_id: String,
    pub handoff_summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<serde_json::Value>,
}

/// Request body for `POST /api/v1/artifacts/{id}/action` (Tier 2 widget bidirectional action).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WidgetActionRequest {
    #[serde(default, alias = "action_id", skip_serializing_if = "Option::is_none")]
    pub action_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<serde_json::Value>,
}

/// Response body returned by `POST /api/v1/artifacts/{id}/action`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WidgetActionResponse {
    pub accepted: bool,
    pub artifact_id: String,
}

/// Request body for `POST /api/v1/approvals/{id}/decide`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalDecideRequest {
    /// `"approve"` | `"reject"`
    pub decision: String,
    #[serde(alias = "diff_sha256")]
    pub diff_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nonce: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approver: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attestation: Option<HubApprovalAttestation>,
}

/// Response body returned by `GET /api/v1/mesh/hosts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshHostsResponse {
    pub local_host_id: String,
    #[serde(default)]
    pub hosts: Vec<MeshHostSummary>,
    pub total_agents: usize,
    pub online_hosts: usize,
}

/// Response body returned by `GET /api/v1/mesh/hosts/{hostId}/agents`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshAgentsResponse {
    pub host_id: String,
    #[serde(default)]
    pub agents: Vec<MeshAgentDescriptor>,
}

/// Optional request body for `POST /api/v1/mesh/sessions/{hostId}/{sessionId}/{action}`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshSessionControlRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_provider: Option<AcpProviderKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_agent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, serde_json::Value>,
}

/// Response body returned by `GET /api/v1/memory/graph`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryGraphResponse {
    #[serde(default)]
    pub edges: Vec<CausalMemoryEdge>,
    #[serde(default)]
    pub skills: Vec<SkillIndexEntry>,
    pub total_edges: usize,
    pub federated_edges: usize,
    pub avg_utility: f64,
}

/// Response body returned by `GET /api/v1/evolve/self-improve` and `POST /api/v1/evolve/self-improve`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelfImproveResponse {
    #[serde(default)]
    pub runs: Vec<SelfPrRun>,
    pub diagnosed_defects: usize,
    pub dry_run: bool,
}

/// Preferred UI locale persisted per isolated channel profile (`<profile>/preferences.json`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum UiLanguage {
    #[default]
    #[serde(rename = "system")]
    System,
    #[serde(rename = "zh-CN")]
    ZhCn,
    #[serde(rename = "en")]
    En,
}

/// Controls progressive disclosure of model thinking / reasoning streams in Animus UI clients.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThinkingDisplayMode {
    #[default]
    AutoCollapse,
    AlwaysHide,
    AlwaysExpand,
}

/// Preferred color theme persisted per isolated channel profile (`<profile>/preferences.json`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiThemeMode {
    #[default]
    System,
    Dark,
    Light,
}

const fn default_inspector_visible() -> bool {
    true
}

/// Channel-isolated user UI preferences returned by `GET /api/v1/preferences` and
/// updated via `PATCH /api/v1/preferences`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiPreferences {
    #[serde(default)]
    pub language: UiLanguage,
    #[serde(default)]
    pub thinking_display: ThinkingDisplayMode,
    #[serde(default)]
    pub theme: UiThemeMode,
    #[serde(default = "default_inspector_visible")]
    pub inspector_visible: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
}

impl Default for UiPreferences {
    fn default() -> Self {
        Self {
            language: UiLanguage::System,
            thinking_display: ThinkingDisplayMode::AutoCollapse,
            theme: UiThemeMode::System,
            inspector_visible: true,
            updated_at: None,
        }
    }
}

impl UiPreferences {
    /// Applies a partial [`UiPreferencesPatch`] in place and stamps `updated_at`.
    pub fn apply_patch(&mut self, patch: &UiPreferencesPatch, updated_at: String) {
        if let Some(language) = patch.language {
            self.language = language;
        }
        if let Some(thinking_display) = patch.thinking_display {
            self.thinking_display = thinking_display;
        }
        if let Some(theme) = patch.theme {
            self.theme = theme;
        }
        if let Some(inspector_visible) = patch.inspector_visible {
            self.inspector_visible = inspector_visible;
        }
        self.updated_at = Some(updated_at);
    }
}

/// Partial update request payload for `PATCH /api/v1/preferences`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiPreferencesPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<UiLanguage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_display: Option<ThinkingDisplayMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<UiThemeMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inspector_visible: Option<bool>,
}

/// Default maximum autonomous turns executed by `POST /api/v1/sessions/{id}/goal`.
pub const DEFAULT_GOAL_MAX_TURNS: u32 = 6;

const fn default_goal_max_turns() -> u32 {
    DEFAULT_GOAL_MAX_TURNS
}

/// Request body for `POST /api/v1/sessions/{id}/goal` and `POST /api/v1/field/loci/{id}/execute`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalRunRequest {
    /// Natural-language engineering goal or task specification.
    pub goal: String,
    /// Optional workspace working directory override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Optional verification shell command executed with `SCRUB_ENV` after each turn.
    #[serde(
        default,
        alias = "verify_command",
        skip_serializing_if = "Option::is_none"
    )]
    pub verify_command: Option<String>,
    /// Maximum autonomous retry/fix turns before tripping the safety breaker (default `6`).
    #[serde(default = "default_goal_max_turns", alias = "max_turns")]
    pub max_turns: u32,
    /// Optional per-run ACP permission policy override (defaults to daemon config policy).
    #[serde(
        default,
        alias = "permission_policy",
        skip_serializing_if = "Option::is_none"
    )]
    pub permission_policy: Option<AcpPermissionPolicy>,
    /// Optional target ACP provider override (defaults to session / daemon default provider).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<AcpProviderKind>,
}

/// Per-turn execution & verification audit log entry inside [`GoalRunResult`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalTurnLog {
    pub turn: u32,
    pub stop_reason: String,
    pub response_summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification_exit_code: Option<i32>,
    #[serde(default)]
    pub verification_passed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification_tail: Option<String>,
    pub duration_ms: u64,
}

/// Outcome returned by `POST /api/v1/sessions/{id}/goal` and `POST /api/v1/field/loci/{id}/execute`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalRunResult {
    pub goal_id: String,
    pub session_id: String,
    /// `"completed"` | `"failed"` | `"cancelled"` | `"max_turns_reached"`
    pub status: String,
    pub turns_executed: u32,
    pub verification_passed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification_exit_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification_tail: Option<String>,
    pub final_summary: String,
    pub duration_ms: u64,
    #[serde(default)]
    pub turn_logs: Vec<GoalTurnLog>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widget_action_uses_canonical_action_id_and_accepts_snake_alias() {
        let req = WidgetActionRequest {
            action_id: Some("approve:prop-001".to_string()),
            payload: Some(serde_json::json!({"confirm": true})),
        };
        let encoded = serde_json::to_string(&req).unwrap();
        assert!(encoded.contains("\"actionId\":\"approve:prop-001\""));
        let decoded: WidgetActionRequest = serde_json::from_str(&encoded).unwrap();
        assert_eq!(req, decoded);

        let snake: WidgetActionRequest =
            serde_json::from_str(r#"{"action_id":"refresh","payload":null}"#).unwrap();
        assert_eq!(snake.action_id.as_deref(), Some("refresh"));
    }

    #[test]
    fn approval_decide_request_uses_camel_case_and_accepts_diff_alias() {
        let req = ApprovalDecideRequest {
            decision: "approve".to_string(),
            diff_sha256: "a".repeat(64),
            nonce: Some("nonce-1".to_string()),
            approver: Some("operator@animus.wiki".to_string()),
            reason: Some("LGTM".to_string()),
            attestation: None,
        };
        let encoded = serde_json::to_string(&req).unwrap();
        assert!(encoded.contains("\"diffSha256\":"));
        let back: ApprovalDecideRequest = serde_json::from_str(&encoded).unwrap();
        assert_eq!(req, back);
    }

    #[test]
    fn ui_preferences_defaults_camel_case_and_partial_patch() {
        let mut prefs = UiPreferences::default();
        assert_eq!(prefs.language, UiLanguage::System);
        assert_eq!(prefs.thinking_display, ThinkingDisplayMode::AutoCollapse);
        assert_eq!(prefs.theme, UiThemeMode::System);
        assert!(prefs.inspector_visible);
        assert!(prefs.updated_at.is_none());

        let default_json = serde_json::to_string(&prefs).unwrap();
        assert!(default_json.contains("\"language\":\"system\""));
        assert!(default_json.contains("\"thinkingDisplay\":\"auto_collapse\""));
        assert!(default_json.contains("\"theme\":\"system\""));
        assert!(default_json.contains("\"inspectorVisible\":true"));
        assert!(!default_json.contains("\"updatedAt\""));

        let empty_decoded: UiPreferences = serde_json::from_str("{}").unwrap();
        assert_eq!(empty_decoded, UiPreferences::default());

        let patch: UiPreferencesPatch = serde_json::from_str(
            r#"{"language":"zh-CN","thinkingDisplay":"always_expand","theme":"dark","inspectorVisible":false}"#,
        )
        .unwrap();
        prefs.apply_patch(&patch, "2026-06-01T12:00:00.000Z".to_string());
        assert_eq!(prefs.language, UiLanguage::ZhCn);
        assert_eq!(prefs.thinking_display, ThinkingDisplayMode::AlwaysExpand);
        assert_eq!(prefs.theme, UiThemeMode::Dark);
        assert!(!prefs.inspector_visible);
        assert_eq!(
            prefs.updated_at.as_deref(),
            Some("2026-06-01T12:00:00.000Z")
        );

        let partial: UiPreferencesPatch =
            serde_json::from_str(r#"{"language":"en","thinkingDisplay":"always_hide"}"#).unwrap();
        prefs.apply_patch(&partial, "2026-06-01T12:05:00.000Z".to_string());
        assert_eq!(prefs.language, UiLanguage::En);
        assert_eq!(prefs.thinking_display, ThinkingDisplayMode::AlwaysHide);
        assert_eq!(prefs.theme, UiThemeMode::Dark);
        assert!(!prefs.inspector_visible);

        assert!(serde_json::from_str::<UiPreferencesPatch>(r#"{"language":"fr"}"#).is_err());
        assert!(serde_json::from_str::<UiPreferencesPatch>(r#"{"theme":"neon"}"#).is_err());
    }

    #[test]
    fn goal_run_request_and_result_wire_format_roundtrip() {
        let req: GoalRunRequest = serde_json::from_str(
            r#"{"goal":"Fix tests","verifyCommand":"cargo test","permissionPolicy":"auto_accept_edits"}"#,
        )
        .unwrap();
        assert_eq!(req.goal, "Fix tests");
        assert_eq!(req.max_turns, DEFAULT_GOAL_MAX_TURNS);
        assert_eq!(req.verify_command.as_deref(), Some("cargo test"));
        assert_eq!(
            req.permission_policy,
            Some(AcpPermissionPolicy::AutoAcceptEdits)
        );

        let res = GoalRunResult {
            goal_id: "goal-1".to_string(),
            session_id: "sess-1".to_string(),
            status: "completed".to_string(),
            turns_executed: 2,
            verification_passed: true,
            verification_exit_code: Some(0),
            verification_tail: Some("ok".to_string()),
            final_summary: "All tests pass".to_string(),
            duration_ms: 420,
            turn_logs: vec![GoalTurnLog {
                turn: 1,
                stop_reason: "end_turn".to_string(),
                response_summary: "Fixed".to_string(),
                verification_exit_code: Some(0),
                verification_passed: true,
                verification_tail: Some("ok".to_string()),
                duration_ms: 210,
            }],
        };
        let encoded = serde_json::to_string(&res).unwrap();
        assert!(encoded.contains("\"goalId\":\"goal-1\""));
        assert!(encoded.contains("\"turnsExecuted\":2"));
        assert!(encoded.contains("\"verificationPassed\":true"));
        let decoded: GoalRunResult = serde_json::from_str(&encoded).unwrap();
        assert_eq!(res, decoded);
    }
}
