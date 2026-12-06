//! Monotonic Fencing Epoch sovereignty transitions (`promote_locus`), graceful locus retirement
//! (`retire_locus`), persisted Living Mitosis history, and adaptive host concurrency ceilings
//! for [`NoemaFieldSupervisor`].

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::Path;
use std::sync::Arc;

use animus_core::fs_util::{ensure_private_dir, write_private_file};
use animus_core::noema::{
    sign_sovereignty_lease, verify_lineage_chain, verify_sovereignty_lease,
    LeaseVerificationPolicy, SovereigntyLeaseParams,
};
use animus_protocol::{
    LocusCapabilityMask, LocusPromoteRequest, LocusPromoteResponse, LocusRetireRequest,
    LocusRetireResponse, LocusRole, MitosisUpgradeRun,
};
use chrono::{Duration, Utc};
use uuid::Uuid;

use crate::error::DaemonError;
use crate::noema::locus_node::{map_noema_auth_error, LocusNodeRuntime};
use crate::noema::supervisor::NoemaFieldSupervisor;
use crate::noema::{
    DEFAULT_MAX_ACTIVE_LOCI, DEFAULT_SOVEREIGNTY_LEASE_TTL_SECS, ENV_ANIMUS_NOEMA_MAX_LOCI,
    HARD_MAX_ACTIVE_LOCI, MAX_MITOSIS_RUN_HISTORY, MITOSIS_RUNS_FILENAME,
};

impl NoemaFieldSupervisor {
    /// Promotes any eligible active locus (at any lineage depth!) to `LocusRole::Prime` under a
    /// strictly monotonic Fencing Epoch [`animus_protocol::SovereigntyLease`].
    pub async fn promote_locus(
        &self,
        locus_id: &str,
        req: LocusPromoteRequest,
    ) -> Result<LocusPromoteResponse, DaemonError> {
        self.promote_locus_with_role(locus_id, req, LocusRole::Prime, false)
            .await
    }

    /// Internal sovereignty handover supporting both `Prime` and Mitosis `ActingPrime` promotions.
    pub(crate) async fn promote_locus_with_role(
        &self,
        locus_id: &str,
        req: LocusPromoteRequest,
        target_role: LocusRole,
        keep_previous_draining: bool,
    ) -> Result<LocusPromoteResponse, DaemonError> {
        if !target_role.is_sovereign() {
            return Err(DaemonError::BadRequest(format!(
                "promote target role '{}' must be sovereign (prime or acting_prime)",
                target_role
            )));
        }

        let _sov_guard = self.sovereignty_lock.lock().await;
        let clean_id = locus_id.trim();
        if clean_id.is_empty() {
            return Err(DaemonError::BadRequest(
                "locus_id must not be empty".to_string(),
            ));
        }

        let (
            target_node,
            prev_prime_node,
            issuer_node,
            prev_lease,
            prev_epoch,
            min_rev_epoch,
            all_nodes,
        ) = {
            let ctrl = self.control.read().await;
            let target = ctrl.loci.get(clean_id).cloned().ok_or_else(|| {
                DaemonError::NotFound(format!("NOEMA locus '{clean_id}' not found"))
            })?;
            let prev = ctrl.loci.get(&ctrl.prime_locus_id).cloned();
            let issuer = prev
                .as_ref()
                .filter(|p| p.capabilities.can_promote_prime)
                .cloned()
                .or_else(|| ctrl.loci.get(self.root_keystore.prime_locus_id()).cloned())
                .ok_or_else(|| {
                    DaemonError::Internal(
                        "no sovereign issuer locus available for SovereigntyLease".to_string(),
                    )
                })?;
            let all_nodes: Vec<Arc<LocusNodeRuntime>> = ctrl.loci.values().cloned().collect();
            (
                target,
                prev,
                issuer,
                ctrl.active_lease.clone(),
                ctrl.current_fencing_epoch,
                ctrl.min_revocation_epoch,
                all_nodes,
            )
        };

        let target_role_before = target_node.state.read().await.role;
        if !target_role_before.is_active() {
            return Err(DaemonError::Conflict(format!(
                "cannot promote retired locus '{}'",
                target_node.locus_id
            )));
        }

        let now = Utc::now();
        let issued_at = now.to_rfc3339();
        let expires_at = (now + Duration::seconds(DEFAULT_SOVEREIGNTY_LEASE_TTL_SECS)).to_rfc3339();
        let root_pk = self.root_ed25519_public_key();

        let verified_target = verify_lineage_chain(
            &target_node.lineage_chain,
            self.field_root_id(),
            &root_pk,
            min_rev_epoch,
            &issued_at,
        )
        .map_err(map_noema_auth_error)?;

        if !verified_target.effective_capabilities.can_promote_prime {
            return Err(DaemonError::Forbidden(format!(
                "locus '{}' lacks canPromotePrime capability and cannot assume sovereignty",
                target_node.locus_id
            )));
        }

        let next_epoch = prev_epoch.checked_add(1).ok_or_else(|| {
            DaemonError::Internal("NOEMA fencing epoch counter overflow".to_string())
        })?;
        let lease_uuid = Uuid::new_v4().simple().to_string();
        let lease_id = format!(
            "lease-e{next_epoch}-{}",
            lease_uuid.get(..12).unwrap_or(lease_uuid.as_str())
        );
        let reason = req
            .reason
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("operator sovereignty promotion");

        let previous_prime_id = prev_prime_node
            .as_ref()
            .filter(|p| p.locus_id != target_node.locus_id)
            .map(|p| p.locus_id.as_str());

        let lease = sign_sovereignty_lease(
            &issuer_node.keypair,
            &issuer_node.lineage_chain,
            &target_node.lineage_chain,
            &root_pk,
            min_rev_epoch,
            prev_lease.as_ref(),
            &SovereigntyLeaseParams {
                lease_id: &lease_id,
                previous_prime_id,
                fencing_epoch: next_epoch,
                issued_at: &issued_at,
                expires_at: &expires_at,
                reason,
            },
        )
        .map_err(map_noema_auth_error)?;

        // Fail-closed self-verification of the freshly signed monotonic lease.
        verify_sovereignty_lease(
            &lease,
            &issuer_node.lineage_chain,
            &target_node.lineage_chain,
            self.field_root_id(),
            &root_pk,
            &LeaseVerificationPolicy {
                min_revocation_epoch: min_rev_epoch,
                min_fencing_epoch: next_epoch,
                previous_lease: prev_lease.as_ref(),
                now_rfc3339: &issued_at,
            },
        )
        .map_err(map_noema_auth_error)?;

        // Smooth drain & demote previous Prime (zero dropped requests).
        let previous_prime_desc = if let Some(prev) = prev_prime_node {
            if prev.locus_id != target_node.locus_id {
                if req.drain_previous_prime {
                    {
                        let mut st = prev.state.write().await;
                        st.role = LocusRole::Draining;
                        st.last_heartbeat_at = Utc::now().to_rfc3339();
                    }
                    tokio::task::yield_now().await;
                    if !keep_previous_draining {
                        let mut st = prev.state.write().await;
                        st.role = LocusRole::Standby;
                        st.last_heartbeat_at = Utc::now().to_rfc3339();
                    }
                } else {
                    let mut st = prev.state.write().await;
                    st.role = LocusRole::Standby;
                    st.last_heartbeat_at = Utc::now().to_rfc3339();
                }
                Some(prev.descriptor().await)
            } else {
                None
            }
        } else {
            None
        };

        // Elevate target locus to sovereign role at `next_epoch`.
        {
            let mut st = target_node.state.write().await;
            st.role = target_role;
            st.fencing_epoch = next_epoch;
            st.min_accepted_epoch = next_epoch;
            st.healthy = true;
            st.last_heartbeat_at = Utc::now().to_rfc3339();
        }

        // Advance fencing watermark across all other active local loci so stale epochs fail closed.
        for node in all_nodes {
            if node.locus_id != target_node.locus_id {
                let mut st = node.state.write().await;
                if st.role.is_active() {
                    st.min_accepted_epoch = st.min_accepted_epoch.max(next_epoch);
                }
            }
        }

        {
            let mut ctrl = self.control.write().await;
            ctrl.current_fencing_epoch = next_epoch;
            ctrl.prime_locus_id = target_node.locus_id.clone();
            ctrl.active_lease = Some(lease.clone());
        }

        let new_prime = target_node.descriptor().await;
        Ok(LocusPromoteResponse {
            lease,
            new_prime,
            previous_prime: previous_prime_desc,
        })
    }

    /// Gracefully drains and retires a non-sovereign NOEMA locus, stopping its TCP listener or
    /// OS child process cleanly. Refuses (`409 Conflict`) to retire the active sovereign Prime.
    pub async fn retire_locus(
        &self,
        locus_id: &str,
        req: LocusRetireRequest,
    ) -> Result<LocusRetireResponse, DaemonError> {
        let _sov_guard = self.sovereignty_lock.lock().await;
        let clean_id = locus_id.trim();
        let (target_node, current_epoch) = {
            let ctrl = self.control.read().await;
            let node = ctrl.loci.get(clean_id).cloned().ok_or_else(|| {
                DaemonError::NotFound(format!("NOEMA locus '{clean_id}' not found"))
            })?;
            if ctrl.prime_locus_id == clean_id {
                return Err(DaemonError::Conflict(format!(
                    "cannot retire active sovereign Prime locus '{clean_id}'; promote a successor first"
                )));
            }
            (node, ctrl.current_fencing_epoch)
        };

        let role_before = target_node.state.read().await.role;
        if role_before.is_sovereign() {
            return Err(DaemonError::Conflict(format!(
                "cannot retire sovereign locus '{clean_id}' ({role_before}); promote a successor first"
            )));
        }

        if role_before.is_active() {
            if req.drain_active_sessions {
                {
                    let mut st = target_node.state.write().await;
                    st.role = LocusRole::Draining;
                    st.last_heartbeat_at = Utc::now().to_rfc3339();
                }
                tokio::task::yield_now().await;
            }
            target_node.shutdown().await;
        }

        let retired = target_node.descriptor().await;
        let remaining_active_loci = {
            let ctrl = self.control.read().await;
            count_active_loci(&ctrl.loci).await
        };

        Ok(LocusRetireResponse {
            retired,
            fencing_epoch: current_epoch,
            remaining_active_loci,
        })
    }

    /// Persists a Living Mitosis execution record in bounded memory and `0600` disk storage.
    pub async fn record_mitosis_run(&self, run: MitosisUpgradeRun) {
        let snapshot: Vec<MitosisUpgradeRun> = {
            let mut ctrl = self.control.write().await;
            if let Some(existing) = ctrl
                .mitosis_runs
                .iter_mut()
                .find(|r| r.run_id == run.run_id)
            {
                *existing = run;
            } else {
                ctrl.mitosis_runs.push_front(run);
            }
            while ctrl.mitosis_runs.len() > MAX_MITOSIS_RUN_HISTORY {
                ctrl.mitosis_runs.pop_back();
            }
            ctrl.mitosis_runs.iter().cloned().collect()
        };

        let noema_dir = self.profile_dir.join("noema");
        if ensure_private_dir(&noema_dir).is_ok() {
            if let Ok(encoded) = serde_json::to_string_pretty(&snapshot) {
                let _ = write_private_file(&noema_dir.join(MITOSIS_RUNS_FILENAME), &encoded);
            }
        }
    }
}

pub(crate) async fn count_active_loci(loci: &HashMap<String, Arc<LocusNodeRuntime>>) -> usize {
    let mut active = 0usize;
    for node in loci.values() {
        if node.state.read().await.role.is_active() {
            active += 1;
        }
    }
    active
}

pub(crate) fn resolve_child_capabilities(
    role: LocusRole,
    requested: Option<LocusCapabilityMask>,
    parent_caps: &LocusCapabilityMask,
    parent_locus_id: &str,
) -> Result<LocusCapabilityMask, DaemonError> {
    if let Some(explicit) = requested {
        if !explicit.is_subset_of(parent_caps) {
            return Err(DaemonError::BadRequest(format!(
                "capability escalation rejected: requested child capabilities exceed parent '{parent_locus_id}'"
            )));
        }
        return Ok(explicit.intersect(parent_caps));
    }

    let default_role_mask = match role {
        LocusRole::Shadow => LocusCapabilityMask::shadow_standby(),
        LocusRole::Standby => LocusCapabilityMask {
            can_spawn: true,
            can_promote_prime: true,
            can_read_memory: true,
            can_mutate_code: false,
            can_hot_upgrade: false,
        },
        _ => LocusCapabilityMask {
            can_spawn: true,
            can_promote_prime: true,
            can_read_memory: true,
            can_mutate_code: true,
            can_hot_upgrade: false,
        },
    };
    Ok(default_role_mask.intersect(parent_caps))
}

/// Computes the adaptive safety ceiling for active local loci (preventing single-host OOM
/// without imposing an artificial small cap like 4 or 8).
pub fn resolve_max_active_loci() -> usize {
    if let Ok(raw) = std::env::var(ENV_ANIMUS_NOEMA_MAX_LOCI) {
        if let Ok(parsed) = raw.trim().parse::<usize>() {
            return parsed.clamp(1, HARD_MAX_ACTIVE_LOCI);
        }
    }
    if let Some(avail_mb) = read_available_memory_mb() {
        let adaptive = (avail_mb / 8).clamp(16, DEFAULT_MAX_ACTIVE_LOCI as u64);
        return adaptive as usize;
    }
    DEFAULT_MAX_ACTIVE_LOCI
}

fn read_available_memory_mb() -> Option<u64> {
    let text = fs::read_to_string("/proc/meminfo").ok()?;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("MemAvailable:") {
            let kb = rest.split_whitespace().next()?.parse::<u64>().ok()?;
            return Some(kb / 1024);
        }
    }
    None
}

pub(crate) fn load_persisted_mitosis_runs(profile_dir: &Path) -> VecDeque<MitosisUpgradeRun> {
    let path = profile_dir.join("noema").join(MITOSIS_RUNS_FILENAME);
    let Ok(raw) = fs::read_to_string(&path) else {
        return VecDeque::new();
    };
    let Ok(mut runs) = serde_json::from_str::<Vec<MitosisUpgradeRun>>(&raw) else {
        return VecDeque::new();
    };
    runs.truncate(MAX_MITOSIS_RUN_HISTORY);
    runs.into_iter().collect()
}
