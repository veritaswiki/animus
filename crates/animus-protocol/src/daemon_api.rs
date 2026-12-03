//! Canonical cross-client Daemon HTTP/UDS Control API DTOs (`/api/v1/...`).
//!
//! Shared SSOT across Rust (`animus-daemon`, `animus-cli`), Go (`desktop/internal/daemon`),
//! and TypeScript (`web/app`), eliminating wire field divergence (e.g. `actionId`,
//! `diffSha256`, `nonce`, `oldSessionId`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::a2a::HubApprovalAttestation;
use crate::ai_memory::{CausalMemoryEdge, SkillIndexEntry};
use crate::channel::Channel;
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
}
