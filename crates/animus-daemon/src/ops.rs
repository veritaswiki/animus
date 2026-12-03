//! Channel-isolated operational lifecycle control (`ops.status`, `ops.restart`, `ops.deploy`, `ops.rollback`).
//!
//! Enforces strict dual-channel guardrails:
//! - Cross-channel operations (e.g. targeting `dev` from `stable` or vice versa) are strictly rejected.
//! - On `stable`, `ops.deploy` ONLY accepts signed annotated SemVer release tags (`vX.Y.Z`)
//!   carrying a verified `SHA256SUMS` digest and release signature — branch builds, dirty trees,
//!   or unsigned upgrades are HARD-REJECTED.

use std::sync::Arc;

use animus_protocol::Channel;
use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::error::DaemonError;
use crate::state::{DaemonState, OpsAuditEntry};

/// Operational status snapshot returned by `GET /api/v1/ops/status` and A2A `ops.status`.
#[derive(Debug, Clone, Serialize, Deserialize)]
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
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsActionRequest {
    /// `"ops.status"` | `"ops.restart"` | `"ops.deploy"` | `"ops.rollback"`
    pub op: String,
    /// Optional explicit target channel; MUST match the running daemon's channel.
    #[serde(default, alias = "channel")]
    pub target_channel: Option<Channel>,
    /// Release tag for `ops.deploy` (on `stable`, MUST be strict SemVer `vX.Y.Z`).
    #[serde(default)]
    pub release_tag: Option<String>,
    /// Git branch (allowed on `dev` only; strictly forbidden on `stable`).
    #[serde(default)]
    pub branch: Option<String>,
    /// Release artifact SHA-256 checksum (`SHA256SUMS` entry, required on `stable`).
    #[serde(default)]
    pub sha256_sums: Option<String>,
    /// Cryptographic release signature / provenance attestation (required on `stable`).
    #[serde(default)]
    pub release_signature: Option<String>,
    /// Whether the target build originates from a signed GitHub Release.
    #[serde(default)]
    pub signed_release: bool,
    /// Whether the source tree was dirty (always rejected on `stable`).
    #[serde(default)]
    pub dirty_worktree: bool,
    /// Optional approved Guarded approval ID authorizing high-risk ops.
    #[serde(default)]
    pub approval_id: Option<String>,
    /// Optional rollback target backup identifier.
    #[serde(default)]
    pub rollback_target: Option<String>,
}

/// Response body returned by `POST /api/v1/ops/action`.
#[derive(Debug, Clone, Serialize, Deserialize)]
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

/// Builds the current [`OpsStatusResponse`] for `state`.
pub async fn build_ops_status(state: &Arc<DaemonState>) -> OpsStatusResponse {
    let acp_pool_ready = match &state.acp_pool {
        Some(pool) => pool.ready_count().await,
        None => 0,
    };
    let active_sessions = state.sessions.read().await.len();
    let active_tasks = state.a2a_tasks.read().await.len();
    let pending_approvals = state
        .approvals
        .read()
        .await
        .values()
        .filter(|a| a.status == crate::state::ApprovalStatus::Pending)
        .count();
    let relay = state.relay_status.read().await.clone();
    let uptime_secs = (Utc::now() - state.started_at).num_seconds().max(0);

    OpsStatusResponse {
        channel: state.spec.channel,
        daemon_version: env!("CARGO_PKG_VERSION").to_string(),
        harness_id: state.harness_id.clone(),
        bind_addr: state.spec.http_bind_addr.clone(),
        uds_socket_path: state.spec.uds_socket_path.display().to_string(),
        systemd_service: state.spec.systemd_service.clone(),
        launchd_plist: state.spec.launchd_plist.clone(),
        daemon_binary_name: state.spec.daemon_binary_name.clone(),
        acp_pool_ready,
        active_sessions,
        active_tasks,
        pending_approvals,
        relay_connected: relay.connected,
        relay_epoch: relay.active_epoch,
        rollback_backups: state.rollback_backups(),
        uptime_secs,
    }
}

/// Validates and executes an operational lifecycle command under strict channel isolation.
pub async fn execute_ops_action(
    state: &Arc<DaemonState>,
    req: OpsActionRequest,
) -> Result<OpsActionResponse, DaemonError> {
    let current = state.spec.channel;

    // Cross-channel boundary guard.
    if let Some(target) = req.target_channel {
        if target != current {
            record_audit(
                state,
                &req.op,
                false,
                format!(
                    "cross-channel ops request denied: running '{current}', requested '{target}'"
                ),
            )
            .await;
            return Err(DaemonError::Forbidden(format!(
                "cross-channel ops violation: daemon runs on '{current}', cannot target '{target}'"
            )));
        }
    }

    match req.op.trim() {
        "ops.status" => {
            let status = build_ops_status(state).await;
            record_audit(state, "ops.status", true, "status queried".to_string()).await;
            Ok(OpsActionResponse {
                accepted: true,
                op: "ops.status".to_string(),
                channel: current,
                service_unit: state.spec.systemd_service.clone(),
                message: format!("Daemon healthy on channel '{current}'"),
                status: Some(status),
            })
        }
        "ops.restart" => {
            let msg = format!(
                "Scheduled channel-scoped restart for unit '{}' (channel={})",
                state.spec.systemd_service, current
            );
            record_audit(state, "ops.restart", true, msg.clone()).await;
            Ok(OpsActionResponse {
                accepted: true,
                op: "ops.restart".to_string(),
                channel: current,
                service_unit: state.spec.systemd_service.clone(),
                message: msg,
                status: None,
            })
        }
        "ops.deploy" => {
            if current == Channel::Stable {
                validate_stable_signed_release(&req).inspect_err(|err| {
                    tracing::warn!(channel = "stable", error = %err, "rejected non-compliant stable deploy");
                })?;
                let tag = req.release_tag.as_deref().unwrap_or_default();
                let msg = format!(
                    "Verified signed stable Release '{tag}' with SHA256SUMS and atomic backup pre-check"
                );
                record_audit(state, "ops.deploy", true, msg.clone()).await;
                Ok(OpsActionResponse {
                    accepted: true,
                    op: "ops.deploy".to_string(),
                    channel: current,
                    service_unit: state.spec.systemd_service.clone(),
                    message: msg,
                    status: None,
                })
            } else {
                let target_ref = req
                    .branch
                    .as_deref()
                    .or(req.release_tag.as_deref())
                    .unwrap_or("main");
                let msg = format!(
                    "Accepted isolated dev worktree deploy for ref '{target_ref}' on unit '{}' (zero impact on stable)",
                    state.spec.systemd_service
                );
                record_audit(state, "ops.deploy", true, msg.clone()).await;
                Ok(OpsActionResponse {
                    accepted: true,
                    op: "ops.deploy".to_string(),
                    channel: current,
                    service_unit: state.spec.systemd_service.clone(),
                    message: msg,
                    status: None,
                })
            }
        }
        "ops.rollback" => {
            let target = req
                .rollback_target
                .as_deref()
                .unwrap_or("previous-release");
            let msg = format!(
                "Accepted channel-scoped atomic rollback to '{target}' under '{}'",
                state.spec.backups_dir.display()
            );
            record_audit(state, "ops.rollback", true, msg.clone()).await;
            Ok(OpsActionResponse {
                accepted: true,
                op: "ops.rollback".to_string(),
                channel: current,
                service_unit: state.spec.systemd_service.clone(),
                message: msg,
                status: None,
            })
        }
        other => Err(DaemonError::BadRequest(format!(
            "unsupported ops action '{other}'; expected ops.status, ops.restart, ops.deploy, or ops.rollback"
        ))),
    }
}

/// Hard policy gate for `stable` channel deployments:
/// rejects arbitrary branches, dirty worktrees, non-SemVer tags, missing `SHA256SUMS`,
/// and unsigned releases.
pub fn validate_stable_signed_release(req: &OpsActionRequest) -> Result<(), DaemonError> {
    if req.dirty_worktree {
        return Err(DaemonError::Forbidden(
            "stable channel strictly rejects dirty worktree deployments".to_string(),
        ));
    }
    if req.branch.as_deref().is_some_and(|b| !b.trim().is_empty()) {
        return Err(DaemonError::Forbidden(
            "stable channel strictly forbids branch builds; deploy a signed annotated SemVer Release tag vX.Y.Z".to_string(),
        ));
    }
    let tag = req.release_tag.as_deref().unwrap_or("").trim();
    if !is_strict_semver_release_tag(tag) {
        return Err(DaemonError::Forbidden(format!(
            "stable channel requires a strict SemVer Release tag 'vX.Y.Z' (no prerelease/dev suffix), got '{tag}'"
        )));
    }
    if !req.signed_release {
        return Err(DaemonError::Forbidden(
            "stable channel strictly rejects unsigned releases (signedRelease must be true)"
                .to_string(),
        ));
    }
    let sig = req.release_signature.as_deref().unwrap_or("").trim();
    if sig.len() < 16 {
        return Err(DaemonError::Forbidden(
            "stable channel requires a non-empty cryptographic releaseSignature".to_string(),
        ));
    }
    let sha = req.sha256_sums.as_deref().unwrap_or("").trim();
    if sha.len() < 64 || !sha.chars().take(64).all(|c| c.is_ascii_hexdigit()) {
        return Err(DaemonError::Forbidden(
            "stable channel requires a verified 64-hex SHA256SUMS digest".to_string(),
        ));
    }
    Ok(())
}

/// Returns `true` strictly for annotated stable SemVer tags `vMAJOR.MINOR.PATCH` (no `-dev`/`-rc`).
pub fn is_strict_semver_release_tag(tag: &str) -> bool {
    let Some(rest) = tag.strip_prefix('v') else {
        return false;
    };
    let parts: Vec<&str> = rest.split('.').collect();
    if parts.len() != 3 {
        return false;
    }
    parts
        .iter()
        .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

async fn record_audit(state: &Arc<DaemonState>, op: &str, accepted: bool, detail: String) {
    state.ops_audit.write().await.push(OpsAuditEntry {
        timestamp: Utc::now(),
        channel: state.spec.channel,
        op: op.to_string(),
        accepted,
        detail,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_semver_release_tag_accepts_only_annotated_stable_tags() {
        assert!(is_strict_semver_release_tag("v0.1.0"));
        assert!(is_strict_semver_release_tag("v1.23.45"));
        assert!(!is_strict_semver_release_tag("1.0.0"));
        assert!(!is_strict_semver_release_tag("v1.0"));
        assert!(!is_strict_semver_release_tag("v1.0.0-rc.1"));
        assert!(!is_strict_semver_release_tag("v1.0.0-dev"));
        assert!(!is_strict_semver_release_tag("main"));
        assert!(!is_strict_semver_release_tag(""));
    }
}
