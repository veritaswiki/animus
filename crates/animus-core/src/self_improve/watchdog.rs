//! Post-reload revert-rate watchdog evaluation and deterministic rollback command emission.

use std::path::Path;

use animus_protocol::{SelfPrRun, SelfPrStage};
use chrono::Utc;
use serde::{Deserialize, Serialize};

use super::run_store::SelfPrRunStore;
use crate::error::CoreError;

/// Result returned by [`super::SelfImproveOrchestrator::evaluate_post_reload_watchdog`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchdogEvaluation {
    pub run: SelfPrRun,
    pub auto_reverted: bool,
    pub threshold: f64,
    pub revert_rate_before: f64,
    pub revert_rate_after: f64,
    #[serde(default)]
    pub rollback_commands: Vec<String>,
}

/// Evaluates post-reload revert telemetry against `revert_rate_before + threshold`.
pub(super) fn evaluate_post_reload_watchdog(
    evolution_dir: &Path,
    run_id: &str,
    revert_rate_after: f64,
    threshold: f64,
    channel_name: &str,
) -> Result<WatchdogEvaluation, CoreError> {
    if !revert_rate_after.is_finite() || !(0.0..=1.0).contains(&revert_rate_after) {
        return Err(CoreError::MemoryError(
            "revert_rate_after must be within 0.0..=1.0".to_string(),
        ));
    }
    if !threshold.is_finite() || threshold < 0.0 {
        return Err(CoreError::MemoryError(
            "watchdog threshold must be a finite non-negative number".to_string(),
        ));
    }

    let mut store = SelfPrRunStore::open(evolution_dir)?;
    let mut run = store
        .get_run(run_id)
        .ok_or_else(|| CoreError::ProposalNotFound(format!("self-PR run '{run_id}'")))?
        .clone();

    if !matches!(
        run.stage,
        SelfPrStage::AwaitingApproval
            | SelfPrStage::PrOpened
            | SelfPrStage::HotReloaded
            | SelfPrStage::AutoReverted
    ) {
        return Err(CoreError::ProposalBlocked {
            proposal_id: run.run_id.clone(),
            reason: format!(
                "post-reload watchdog cannot evaluate run in stage {:?}",
                run.stage
            ),
        });
    }

    run.revert_rate_after = Some(revert_rate_after);
    run.updated_at = Utc::now().to_rfc3339();

    let auto_reverted = revert_rate_after > run.revert_rate_before + threshold;
    let mut rollback_commands = Vec::new();

    if auto_reverted {
        run.stage = SelfPrStage::AutoReverted;
        rollback_commands.push(format!("animus rollback --channel {channel_name}"));
        if let Some(ref branch) = run.worktree_branch {
            rollback_commands.push(format!("git revert --no-edit {branch}"));
        }
        rollback_commands.push(format!(
            "animus hot-reload --channel {channel_name} --reason \"auto-revert {}\"",
            run.run_id
        ));
        run.summary = format!(
            "WATCHDOG AUTO-REVERT: revert_rate {:.1}% > baseline {:.1}% + {:.1}% threshold",
            revert_rate_after * 100.0,
            run.revert_rate_before * 100.0,
            threshold * 100.0
        );
    } else {
        if matches!(
            run.stage,
            SelfPrStage::AwaitingApproval | SelfPrStage::PrOpened
        ) {
            run.stage = SelfPrStage::HotReloaded;
        }
        run.summary = format!(
            "Watchdog healthy: revert_rate {:.1}% <= baseline {:.1}% + {:.1}% threshold",
            revert_rate_after * 100.0,
            run.revert_rate_before * 100.0,
            threshold * 100.0
        );
    }

    store.upsert_run(run.clone())?;
    Ok(WatchdogEvaluation {
        revert_rate_before: run.revert_rate_before,
        revert_rate_after,
        auto_reverted,
        threshold,
        rollback_commands,
        run,
    })
}
