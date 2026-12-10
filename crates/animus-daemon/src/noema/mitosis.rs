use std::sync::Arc;
use std::time::Instant;

use animus_protocol::{MitosisStage, MitosisUpgradeRequest, MitosisUpgradeRun};

use crate::error::DaemonError;
use crate::state::DaemonState;

mod handover;
mod http;
mod prepare;

#[cfg(test)]
mod mitosis_test;

pub use http::MAX_NOEMA_HTTP_RESPONSE_BYTES;

pub struct MitosisHotUpgradeOrchestrator;

impl MitosisHotUpgradeOrchestrator {
    pub async fn execute(
        state: &Arc<DaemonState>,
        req: MitosisUpgradeRequest,
    ) -> Result<MitosisUpgradeRun, DaemonError> {
        let _mitosis_guard = state.noema.mitosis_lock().lock().await;
        let prepared = prepare::prepare_upgrade(state).await?;
        let mut run = prepared.run;
        let primary_locus_id = prepared.primary_locus_id;
        let primary_node = prepared.primary_node;
        let start_epoch = prepared.start_epoch;
        let initial_prefix_hash = prepared.initial_prefix_hash;

        let shadow = prepare::spawn_shadow(
            state,
            &mut run,
            &primary_locus_id,
            start_epoch,
            req.target_host_id.clone(),
        )
        .await?;

        let http = http::build_mitosis_http_client()?;
        let session_id = prepare::stream_checkpoint_and_verify_shadow(
            state,
            &http,
            &mut run,
            &primary_locus_id,
            &primary_node,
            &shadow.locus_id,
            &shadow.bind_addr,
            start_epoch,
            &initial_prefix_hash,
        )
        .await?;

        let acting_epoch = handover::promote_shadow_acting_prime(
            state,
            &mut run,
            &primary_locus_id,
            &shadow.locus_id,
        )
        .await?;

        let s6 = Instant::now();
        let prev_version = primary_node.state.read().await.version.clone();
        let candidate_upgrade_result =
            handover::upgrade_primary_candidate(state, &primary_node, &req, &run.run_id).await;

        if req.simulate_candidate_failure || candidate_upgrade_result.is_err() {
            handover::rollback_to_shadow(
                state,
                &mut run,
                &primary_locus_id,
                &primary_node,
                &shadow.locus_id,
                acting_epoch,
                prev_version,
                s6,
                req.simulate_candidate_failure,
                candidate_upgrade_result.err(),
            )
            .await;
            return Ok(run);
        }

        let upgrade_detail = candidate_upgrade_result.unwrap_or_default();
        prepare::push_step(
            &mut run,
            MitosisStage::PrimaryUpgrading,
            acting_epoch,
            s6,
            upgrade_detail,
        );
        state.noema.record_mitosis_run(run.clone()).await;

        handover::sync_delta_and_reclaim_primary(
            state,
            &mut run,
            &primary_locus_id,
            &primary_node,
            &shadow.locus_id,
            &shadow.node,
            &session_id,
            acting_epoch,
            req.keep_shadow_standby,
        )
        .await?;

        Ok(run)
    }
}

pub async fn execute_mitosis_upgrade(
    state: &Arc<DaemonState>,
    req: MitosisUpgradeRequest,
) -> Result<MitosisUpgradeRun, DaemonError> {
    MitosisHotUpgradeOrchestrator::execute(state, req).await
}
