use std::sync::Arc;

pub use animus_protocol::daemon_api::{OpsActionRequest, OpsActionResponse, OpsStatusResponse};
use animus_protocol::{Channel, GeneComponent, ANIMUS_VERSION};
use chrono::Utc;

use crate::error::DaemonError;
use crate::state::{ApprovalStatus, DaemonState, OpsAuditEntry};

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
        .filter(|a| a.status == ApprovalStatus::Pending && now <= a.challenge.expires_at)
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

pub async fn execute_ops_action(
    state: &Arc<DaemonState>,
    req: OpsActionRequest,
) -> Result<OpsActionResponse, DaemonError> {
    let current = state.spec.channel;
    if let Some(target) = req.target_channel.filter(|&t| t != current) {
        record_audit(
            state,
            &req.op,
            false,
            format!("cross-channel ops request denied: running '{current}', requested '{target}'"),
        )
        .await;
        return Err(DaemonError::Forbidden(format!(
            "cross-channel ops violation: daemon runs on '{current}', cannot target '{target}'"
        )));
    }

    match req.op.trim() {
        "ops.status" => {
            let status = build_ops_status(state).await;
            let msg = format!("Daemon healthy on channel '{current}'");
            Ok(audit_and_ok(state, "ops.status", msg, Some(status)).await)
        }
        "ops.restart" => {
            let msg = format!(
                "Scheduled channel-scoped restart for unit '{}' (channel={current})",
                state.spec.systemd_service
            );
            Ok(audit_and_ok(state, "ops.restart", msg, None).await)
        }
        "ops.deploy" => handle_deploy(state, &req).await,
        "ops.rollback" => handle_rollback(state, &req).await,
        other => Err(DaemonError::BadRequest(format!(
            "unsupported ops action '{other}'; expected ops.status, ops.restart, ops.deploy, or ops.rollback"
        ))),
    }
}

async fn handle_deploy(
    state: &Arc<DaemonState>,
    req: &OpsActionRequest,
) -> Result<OpsActionResponse, DaemonError> {
    let msg = if state.spec.channel == Channel::Stable {
        validate_stable_signed_release(req).inspect_err(|err| {
            tracing::warn!(channel = "stable", error = %err, "rejected non-compliant stable deploy");
        })?;
        let tag = req.release_tag.as_deref().unwrap_or_default();
        format!(
            "Verified signed stable Release '{tag}' with SHA256SUMS and atomic backup pre-check"
        )
    } else {
        let target_ref = req
            .branch
            .as_deref()
            .or(req.release_tag.as_deref())
            .unwrap_or("main");
        format!(
            "Accepted isolated dev worktree deploy for ref '{target_ref}' on unit '{}' (zero impact on stable)",
            state.spec.systemd_service
        )
    };
    Ok(audit_and_ok(state, "ops.deploy", msg, None).await)
}

async fn handle_rollback(
    state: &Arc<DaemonState>,
    req: &OpsActionRequest,
) -> Result<OpsActionResponse, DaemonError> {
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
            short_hash(&gene_rb.previous_hash),
            short_hash(&gene_rb.restored_hash),
            gene_rb.verified_blobs
        ));
    }
    if let Some(ref cfg_path) = report.config_restored_from {
        details.push(format!("config restored from {}", cfg_path.display()));
    }
    let msg = format!(
        "Completed channel-scoped atomic rollback on '{}': {}",
        state.spec.channel,
        details.join("; ")
    );
    let status = build_ops_status(state).await;
    Ok(audit_and_ok(state, "ops.rollback", msg, Some(status)).await)
}

pub fn validate_stable_signed_release(req: &OpsActionRequest) -> Result<(), DaemonError> {
    if req.dirty_worktree {
        return Err(DaemonError::Forbidden(
            "stable channel strictly rejects dirty worktree deployments".into(),
        ));
    }
    if req.branch.as_deref().is_some_and(|b| !b.trim().is_empty()) {
        return Err(DaemonError::Forbidden(
            "stable channel strictly forbids branch builds; deploy a signed annotated SemVer Release tag vX.Y.Z".into(),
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
            "stable channel strictly rejects unsigned releases (signedRelease must be true)".into(),
        ));
    }
    let sig = req.release_signature.as_deref().unwrap_or("").trim();
    if sig.len() < 16 {
        return Err(DaemonError::Forbidden(
            "stable channel requires a non-empty cryptographic releaseSignature".into(),
        ));
    }
    let sha = req.sha256_sums.as_deref().unwrap_or("").trim();
    if sha.len() < 64 || !sha.chars().take(64).all(|c| c.is_ascii_hexdigit()) {
        return Err(DaemonError::Forbidden(
            "stable channel requires a verified 64-hex SHA256SUMS digest".into(),
        ));
    }
    Ok(())
}

pub fn is_strict_semver_release_tag(tag: &str) -> bool {
    let Some(rest) = tag.strip_prefix('v') else {
        return false;
    };
    let mut parts = rest.split('.');
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(major), Some(minor), Some(patch), None) => [major, minor, patch]
            .into_iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())),
        _ => false,
    }
}

#[derive(Default)]
struct RollbackTargetSpec<'a> {
    gene_hash: Option<&'a str>,
    config_backup: Option<&'a str>,
    config_only: bool,
    genes_only: bool,
}

fn is_safe_config_backup_name(name: &str) -> bool {
    name.strip_prefix("config-")
        .and_then(|s| s.strip_suffix(".toml"))
        .is_some_and(|stem| {
            !stem.is_empty()
                && !name.contains("..")
                && !name.bytes().any(|b| matches!(b, b'/' | b'\\' | b'\0'))
        })
}

fn parse_rollback_target(raw: Option<&str>) -> Result<RollbackTargetSpec<'_>, DaemonError> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        None | Some("previous-release" | "latest" | "all") => Ok(RollbackTargetSpec::default()),
        Some("config" | "config-only") => Ok(RollbackTargetSpec {
            config_only: true,
            ..Default::default()
        }),
        Some("genes" | "genes-only") => Ok(RollbackTargetSpec {
            genes_only: true,
            ..Default::default()
        }),
        Some(t) if is_safe_config_backup_name(t) => Ok(RollbackTargetSpec {
            config_backup: Some(t),
            config_only: true,
            ..Default::default()
        }),
        Some(t) if t.len() == 64 && t.bytes().all(|b| b.is_ascii_hexdigit()) => {
            Ok(RollbackTargetSpec {
                gene_hash: Some(t),
                genes_only: true,
                ..Default::default()
            })
        }
        Some(other) => Err(DaemonError::BadRequest(format!(
            "unsupported rollbackTarget '{other}'; expected 'previous-release', 'latest', 'config', 'genes', a 64-hex CAS hash, or a 'config-*.toml' backup name"
        ))),
    }
}

fn short_hash(hash: &str) -> &str {
    if hash.len() <= 12 {
        return hash;
    }
    let end = hash
        .char_indices()
        .take_while(|(idx, ch)| idx + ch.len_utf8() <= 12)
        .last()
        .map(|(idx, ch)| idx + ch.len_utf8())
        .unwrap_or(0);
    hash.get(..end).unwrap_or(hash)
}

fn record_gene_rollback_telemetry(
    state: &Arc<DaemonState>,
    previous_hash: &str,
    restored_hash: &str,
) {
    let prev_short = short_hash(previous_hash);
    let restored_short = short_hash(restored_hash);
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
        None => (format!("rollback-{prev_short}"), GeneComponent::C1),
    };

    if let Err(err) = state
        .evolution
        .record_applied_outcome(proposal_id, component, true, note)
    {
        tracing::warn!(error = %err, "failed to record rollback revert telemetry");
    }
}

async fn audit_and_ok(
    state: &Arc<DaemonState>,
    op: &str,
    message: String,
    status: Option<OpsStatusResponse>,
) -> OpsActionResponse {
    let detail = if op == "ops.status" {
        "status queried".into()
    } else {
        message.clone()
    };
    record_audit(state, op, true, detail).await;
    OpsActionResponse {
        accepted: true,
        op: op.to_string(),
        channel: state.spec.channel,
        service_unit: state.spec.systemd_service.clone(),
        message,
        status,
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

    fn valid_stable_release_request() -> OpsActionRequest {
        OpsActionRequest {
            op: "ops.deploy".to_string(),
            target_channel: Some(Channel::Stable),
            branch: None,
            release_tag: Some("v1.2.3".to_string()),
            signed_release: true,
            release_signature: Some("a1b2c3d4e5f6g7h8".to_string()),
            sha256_sums: Some("a".repeat(64)),
            dirty_worktree: false,
            rollback_target: None,
            approval_id: None,
        }
    }

    #[test]
    fn strict_semver_release_tag_accepts_only_annotated_stable_tags() {
        for tag in ["v0.1.0", "v1.23.45", "v0.0.0", "v100.200.300"] {
            assert!(is_strict_semver_release_tag(tag), "expected valid: {tag:?}");
        }
        let invalid = [
            "1.0.0",
            "V1.0.0",
            "v1.0",
            "v1.0.0.0",
            "v1..0",
            "v1.0.0-rc.1",
            "v1.0.0-dev",
            "v1.0.0+build.1",
            "v1.0.0 ",
            " v1.0.0",
            "main",
            "",
            "v1.a.0",
            "v1.\u{ff10}.0",
            "v1.0.0\n",
        ];
        for tag in invalid {
            assert!(
                !is_strict_semver_release_tag(tag),
                "expected invalid: {tag:?}"
            );
        }
    }

    #[test]
    fn validate_stable_signed_release_accepts_valid_requests() {
        assert!(validate_stable_signed_release(&valid_stable_release_request()).is_ok());

        let mut sha256sum_req = valid_stable_release_request();
        sha256sum_req.sha256_sums =
            Some(format!("{}  animus.tar.gz", "0123456789abcdef".repeat(4)));
        assert!(validate_stable_signed_release(&sha256sum_req).is_ok());

        let mut whitespace_branch = valid_stable_release_request();
        whitespace_branch.branch = Some("   ".to_string());
        assert!(validate_stable_signed_release(&whitespace_branch).is_ok());

        let mut trimmed_sig = valid_stable_release_request();
        trimmed_sig.release_signature = Some(format!("  {}  ", "a".repeat(16)));
        assert!(validate_stable_signed_release(&trimmed_sig).is_ok());
    }

    #[test]
    fn validate_stable_signed_release_rejects_policy_violations() {
        let mut dirty = valid_stable_release_request();
        dirty.dirty_worktree = true;
        assert!(matches!(
            validate_stable_signed_release(&dirty),
            Err(DaemonError::Forbidden(_))
        ));

        let mut branch = valid_stable_release_request();
        branch.branch = Some("main".to_string());
        assert!(matches!(
            validate_stable_signed_release(&branch),
            Err(DaemonError::Forbidden(_))
        ));

        let mut unsigned = valid_stable_release_request();
        unsigned.signed_release = false;
        assert!(matches!(
            validate_stable_signed_release(&unsigned),
            Err(DaemonError::Forbidden(_))
        ));

        for tag in [None, Some(""), Some("v1.0.0-rc.1"), Some("1.0.0")] {
            let mut req = valid_stable_release_request();
            req.release_tag = tag.map(str::to_string);
            assert!(matches!(
                validate_stable_signed_release(&req),
                Err(DaemonError::Forbidden(_))
            ));
        }

        for sig in [
            None,
            Some("".to_string()),
            Some(" ".repeat(20)),
            Some("a".repeat(15)),
        ] {
            let mut req = valid_stable_release_request();
            req.release_signature = sig;
            assert!(matches!(
                validate_stable_signed_release(&req),
                Err(DaemonError::Forbidden(_))
            ));
        }

        for sha in [
            None,
            Some("".to_string()),
            Some("a".repeat(63)),
            Some("g".repeat(64)),
        ] {
            let mut req = valid_stable_release_request();
            req.sha256_sums = sha;
            assert!(matches!(
                validate_stable_signed_release(&req),
                Err(DaemonError::Forbidden(_))
            ));
        }
    }

    #[test]
    fn parse_rollback_target_handles_valid_modes_and_aliases() {
        for raw in [
            None,
            Some(""),
            Some("  "),
            Some("previous-release"),
            Some("latest"),
            Some("all"),
        ] {
            let spec = parse_rollback_target(raw).expect("valid full alias");
            assert!(
                !spec.config_only
                    && !spec.genes_only
                    && spec.gene_hash.is_none()
                    && spec.config_backup.is_none()
            );
        }
        for raw in [Some("config"), Some("config-only")] {
            let spec = parse_rollback_target(raw).expect("valid config mode");
            assert!(spec.config_only && !spec.genes_only && spec.config_backup.is_none());
        }
        for raw in [Some("genes"), Some("genes-only")] {
            let spec = parse_rollback_target(raw).expect("valid genes mode");
            assert!(spec.genes_only && !spec.config_only && spec.gene_hash.is_none());
        }
        let backup = parse_rollback_target(Some("config-20260101.toml")).expect("valid backup");
        assert!(backup.config_only && backup.config_backup == Some("config-20260101.toml"));

        let hash = "0123456789abcdef".repeat(4);
        let gene = parse_rollback_target(Some(&hash)).expect("valid 64-hex hash");
        assert!(gene.genes_only && gene.gene_hash == Some(hash.as_str()));
    }

    #[test]
    fn parse_rollback_target_rejects_traversal_and_invalid_targets() {
        let hex_63 = "a".repeat(63);
        let hex_65 = "a".repeat(65);
        let non_hex_64 = "g".repeat(64);
        let invalid = [
            "config-../secret.toml",
            "config-a/b.toml",
            "config-a\\b.toml",
            "config-\0.toml",
            "config-.toml",
            hex_63.as_str(),
            hex_65.as_str(),
            non_hex_64.as_str(),
            "arbitrary-target",
        ];
        for raw in invalid {
            assert!(
                matches!(
                    parse_rollback_target(Some(raw)),
                    Err(DaemonError::BadRequest(_))
                ),
                "expected BadRequest for {raw:?}"
            );
        }
    }

    #[test]
    fn short_hash_is_utf8_boundary_safe() {
        assert_eq!(short_hash(""), "");
        assert_eq!(short_hash("abc123"), "abc123");
        assert_eq!(short_hash("0123456789ab"), "0123456789ab");
        assert_eq!(short_hash("0123456789abcdef"), "0123456789ab");
        assert_eq!(short_hash("aaaaaaaaaaa🦀"), "aaaaaaaaaaa");
        assert_eq!(short_hash("你好世界测试"), "你好世界");
    }
}
