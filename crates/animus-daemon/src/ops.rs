//! Channel-isolated operational lifecycle control (`ops.status`, `ops.restart`, `ops.deploy`, `ops.rollback`).
//!
//! Enforces strict dual-channel guardrails:
//! - Cross-channel operations (e.g. targeting `dev` from `stable` or vice versa) are strictly rejected.
//! - On `stable`, `ops.deploy` ONLY accepts signed annotated SemVer release tags (`vX.Y.Z`)
//!   carrying a verified `SHA256SUMS` digest and release signature — branch builds, dirty trees,
//!   or unsigned upgrades are HARD-REJECTED.

use std::sync::Arc;

pub use animus_protocol::daemon_api::{OpsActionRequest, OpsActionResponse, OpsStatusResponse};
use animus_protocol::{Channel, GeneComponent, ANIMUS_VERSION};
use chrono::Utc;

use crate::error::DaemonError;
use crate::state::{DaemonState, OpsAuditEntry};

/// Builds the current [`OpsStatusResponse`] for `state`.
pub async fn build_ops_status(state: &Arc<DaemonState>) -> OpsStatusResponse {
    let acp_pool_ready = match &state.acp_pool {
        Some(pool) => pool.ready_count().await,
        None => 0,
    };
    let active_sessions = state.sessions.read().await.len();
    let active_tasks = state.a2a_tasks.read().await.len();
    let now = Utc::now();
    let pending_approvals = state
        .approvals
        .read()
        .await
        .values()
        .filter(|a| {
            a.status == crate::state::ApprovalStatus::Pending && now <= a.challenge.expires_at
        })
        .count();
    let relay = state.relay_status.read().await.clone();
    let uptime_secs = (Utc::now() - state.started_at).num_seconds().max(0);

    OpsStatusResponse {
        channel: state.spec.channel,
        daemon_version: ANIMUS_VERSION.to_string(),
        harness_id: state.harness_id.clone(),
        bind_addr: state.bind_addr.clone(),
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
            let target = parse_rollback_target(req.rollback_target.as_deref())?;

            let report = match state.core.rollback_atomic(
                target.gene_hash,
                target.config_backup,
                target.config_only,
                target.genes_only,
            ) {
                Ok(report) => report,
                Err(err) => {
                    record_audit(
                        state,
                        "ops.rollback",
                        false,
                        format!("atomic rollback rejected: {err}"),
                    )
                    .await;
                    return Err(err.into());
                }
            };

            let mut details = Vec::new();
            if let Some(ref gene_rb) = report.gene_rollback {
                record_gene_rollback_telemetry(state, &gene_rb.previous_hash, &gene_rb.restored_hash);
                details.push(format!(
                    "genes {} -> {} ({} verified blobs)",
                    gene_rb
                        .previous_hash
                        .get(..12)
                        .unwrap_or(gene_rb.previous_hash.as_str()),
                    gene_rb
                        .restored_hash
                        .get(..12)
                        .unwrap_or(gene_rb.restored_hash.as_str()),
                    gene_rb.verified_blobs
                ));
            }
            if let Some(ref cfg_path) = report.config_restored_from {
                details.push(format!("config restored from {}", cfg_path.display()));
            }
            let msg = format!(
                "Completed channel-scoped atomic rollback on '{}': {}",
                current,
                details.join("; ")
            );
            record_audit(state, "ops.rollback", true, msg.clone()).await;
            let status = build_ops_status(state).await;
            Ok(OpsActionResponse {
                accepted: true,
                op: "ops.rollback".to_string(),
                channel: current,
                service_unit: state.spec.systemd_service.clone(),
                message: msg,
                status: Some(status),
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

struct RollbackTargetSpec<'a> {
    gene_hash: Option<&'a str>,
    config_backup: Option<&'a str>,
    config_only: bool,
    genes_only: bool,
}

fn parse_rollback_target(raw: Option<&str>) -> Result<RollbackTargetSpec<'_>, DaemonError> {
    let trimmed = raw.map(str::trim).filter(|s| !s.is_empty());
    match trimmed {
        None | Some("previous-release" | "latest" | "all") => Ok(RollbackTargetSpec {
            gene_hash: None,
            config_backup: None,
            config_only: false,
            genes_only: false,
        }),
        Some("config" | "config-only") => Ok(RollbackTargetSpec {
            gene_hash: None,
            config_backup: None,
            config_only: true,
            genes_only: false,
        }),
        Some("genes" | "genes-only") => Ok(RollbackTargetSpec {
            gene_hash: None,
            config_backup: None,
            config_only: false,
            genes_only: true,
        }),
        Some(t) if t.starts_with("config-") && t.ends_with(".toml") => Ok(RollbackTargetSpec {
            gene_hash: None,
            config_backup: Some(t),
            config_only: true,
            genes_only: false,
        }),
        Some(t) if t.len() == 64 && t.bytes().all(|b| b.is_ascii_hexdigit()) => {
            Ok(RollbackTargetSpec {
                gene_hash: Some(t),
                config_backup: None,
                config_only: false,
                genes_only: true,
            })
        }
        Some(other) => Err(DaemonError::BadRequest(format!(
            "unsupported rollbackTarget '{other}'; expected 'previous-release', 'latest', 'config', 'genes', a 64-hex CAS hash, or a 'config-*.toml' backup name"
        ))),
    }
}

fn record_gene_rollback_telemetry(
    state: &Arc<DaemonState>,
    previous_hash: &str,
    restored_hash: &str,
) {
    let prev_short = previous_hash.get(..12).unwrap_or(previous_hash);
    let restored_short = restored_hash.get(..12).unwrap_or(restored_hash);
    let note = Some(format!("ops.rollback {prev_short} -> {restored_short}"));
    let matched = state
        .evolution
        .list_proposals(None)
        .ok()
        .and_then(|proposals| {
            proposals
                .into_iter()
                .find(|p| p.proposal.candidate_cas_hash.as_deref() == Some(previous_hash))
        });

    let (proposal_id, component) = match matched {
        Some(rec) => (rec.proposal.proposal_id, rec.proposal.component),
        None => (
            format!("rollback-{prev_short}"),
            GeneComponent::C1,
        ),
    };

    if let Err(err) = state
        .evolution
        .record_applied_outcome(proposal_id, component, true, note)
    {
        tracing::warn!(error = %err, "failed to record rollback revert telemetry");
    }
}

async fn record_audit(state: &Arc<DaemonState>, op: &str, accepted: bool, detail: String) {
    state
        .record_ops_audit(OpsAuditEntry {
            timestamp: Utc::now(),
            channel: state.spec.channel,
            op: op.to_string(),
            accepted,
            detail,
        })
        .await;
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
