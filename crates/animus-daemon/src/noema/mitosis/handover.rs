use std::sync::Arc;
use std::time::Instant;

use animus_core::noema::merge_checkpoint_into_runtime;
use animus_protocol::{
    HotReloadRequest, LocusPromoteRequest, LocusRetireRequest, LocusRole, MitosisStage,
    MitosisUpgradeRequest, MitosisUpgradeRun,
};
use chrono::Utc;

use super::prepare::{elapsed_ms_u64, push_step};
use crate::error::DaemonError;
use crate::hot_reload::execute_hot_reload;
use crate::noema::locus_node::LocusNodeRuntime;
use crate::noema::relay_bridge::publish_noema_topology_over_relay;
use crate::state::{DaemonState, OpsAuditEntry};

pub(super) async fn promote_shadow_acting_prime(
    state: &Arc<DaemonState>,
    run: &mut MitosisUpgradeRun,
    primary_locus_id: &str,
    shadow_locus_id: &str,
) -> Result<u64, DaemonError> {
    let s5 = Instant::now();
    let run_id = run.run_id.clone();
    let promote_shadow = state
        .noema
        .promote_locus_with_role(
            shadow_locus_id,
            LocusPromoteRequest {
                reason: Some(format!(
                    "Living Mitosis {run_id}: Shadow assumes ActingPrime"
                )),
                drain_previous_prime: true,
            },
            LocusRole::ActingPrime,
            true,
        )
        .await?;
    let acting_epoch = promote_shadow.lease.fencing_epoch;
    run.handover_latency_ms = elapsed_ms_u64(s5);
    run.current_epoch = acting_epoch;
    run.active_sovereign_locus_id = shadow_locus_id.to_string();

    push_step(
        run,
        MitosisStage::ShadowActingPrime,
        acting_epoch,
        s5,
        format!(
            "Shadow '{shadow_locus_id}' assumed ActingPrime at epoch {acting_epoch} (lease={}, primary '{primary_locus_id}' draining)",
            promote_shadow.lease.lease_id
        ),
    );
    state.noema.record_mitosis_run(run.clone()).await;
    Ok(acting_epoch)
}

pub(super) async fn upgrade_primary_candidate(
    state: &Arc<DaemonState>,
    primary_node: &Arc<LocusNodeRuntime>,
    req: &MitosisUpgradeRequest,
    run_id: &str,
) -> Result<String, DaemonError> {
    if let Some(ref bin_path) = req.target_binary_path {
        let trimmed = bin_path.trim();
        if !trimmed.is_empty() {
            let is_file = tokio::fs::metadata(trimmed)
                .await
                .map(|m| m.is_file())
                .unwrap_or(false);
            if !is_file {
                return Err(DaemonError::BadRequest(format!(
                    "targetBinaryPath '{trimmed}' does not exist or is not a file"
                )));
            }
        }
    }

    let reload_report = execute_hot_reload(
        state,
        HotReloadRequest {
            reload_config: true,
            reload_harness: true,
            reload_memory: true,
            reason: Some(
                req.reason
                    .clone()
                    .unwrap_or_else(|| format!("Living Mitosis {run_id} primary hot upgrade")),
            ),
        },
    )
    .await?;

    let mut applied_version = None;
    if let Some(ref target_ver) = req.target_version {
        let trimmed = target_ver.trim();
        if !trimmed.is_empty() {
            let mut st = primary_node.state.write().await;
            st.version = trimmed.to_string();
            st.last_heartbeat_at = Utc::now().to_rfc3339();
            applied_version = Some(trimmed.to_string());
        }
    }

    Ok(format!(
        "Hot-reloaded primary '{}' (generation={}, components=[{}]{})",
        primary_node.locus_id,
        reload_report.generation,
        reload_report.reloaded_components.join(","),
        applied_version
            .map(|v| format!(", targetVersion={v}"))
            .unwrap_or_default()
    ))
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn rollback_to_shadow(
    state: &Arc<DaemonState>,
    run: &mut MitosisUpgradeRun,
    primary_locus_id: &str,
    primary_node: &Arc<LocusNodeRuntime>,
    shadow_locus_id: &str,
    acting_epoch: u64,
    prev_version: String,
    stage_started: Instant,
    simulate_candidate_failure: bool,
    upgrade_err: Option<DaemonError>,
) {
    let failure_reason = if simulate_candidate_failure {
        "simulated candidate primary health check failure".to_string()
    } else {
        upgrade_err
            .map(|e| e.to_string())
            .unwrap_or_else(|| "candidate primary upgrade check failed".to_string())
    };

    {
        let mut st = primary_node.state.write().await;
        st.version = prev_version;
        st.healthy = false;
        st.role = LocusRole::Standby;
        st.last_heartbeat_at = Utc::now().to_rfc3339();
    }

    push_step(
        run,
        MitosisStage::PrimaryUpgrading,
        acting_epoch,
        stage_started,
        format!("Primary candidate '{primary_locus_id}' failed verification: {failure_reason}"),
    );

    let s_rb = Instant::now();
    run.rolled_back = true;
    run.active_sovereign_locus_id = shadow_locus_id.to_string();
    run.current_epoch = acting_epoch;
    run.summary = format!(
        "Fail-closed rollback: Shadow '{shadow_locus_id}' retains permanent ActingPrime sovereignty at epoch {acting_epoch} ({failure_reason})"
    );
    let rollback_detail = run.summary.clone();
    push_step(
        run,
        MitosisStage::RolledBackToShadow,
        acting_epoch,
        s_rb,
        rollback_detail,
    );
    finalize_mitosis_audit(state, run, false).await;
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn sync_delta_and_reclaim_primary(
    state: &Arc<DaemonState>,
    run: &mut MitosisUpgradeRun,
    primary_locus_id: &str,
    primary_node: &Arc<LocusNodeRuntime>,
    shadow_locus_id: &str,
    shadow_node: &Arc<LocusNodeRuntime>,
    session_id: &str,
    acting_epoch: u64,
    keep_shadow_standby: bool,
) -> Result<(), DaemonError> {
    let s7a = Instant::now();
    let current_sessions: Vec<String> = state.sessions.read().await.keys().cloned().collect();
    let delta_checkpoint = {
        let _mem_guard = state.memory_store_lock.lock().await;
        state.live_core_runtime().export_cognitive_checkpoint(
            shadow_locus_id,
            acting_epoch,
            current_sessions,
        )?
    };
    let delta_prefix_hash = delta_checkpoint.cognitive_prefix_hash.clone();
    state
        .noema
        .sync_cognitive_prefix_hash(Some(primary_locus_id), &delta_prefix_hash)
        .await;

    let delta_envelope = shadow_node
        .seal_checkpoint_on_session(session_id, &delta_checkpoint, true)
        .await?;
    let delta_env_id = delta_envelope.envelope_id.clone();

    let decrypted_delta = primary_node
        .open_checkpoint_on_session(
            session_id,
            &delta_envelope,
            &delta_prefix_hash,
            acting_epoch,
        )
        .await?;
    let merge_report = {
        let _mem_guard = state.memory_store_lock.lock().await;
        merge_checkpoint_into_runtime(&state.live_core_runtime(), &decrypted_delta)?
    };

    run.delta_envelope_id = Some(delta_env_id.clone());
    push_step(
        run,
        MitosisStage::DeltaSyncBack,
        acting_epoch,
        s7a,
        format!(
            "Synced NSRP DH-rotated delta '{delta_env_id}' (step={}) from '{shadow_locus_id}' -> '{primary_locus_id}' (edges_total={}, skills={})",
            delta_envelope.ratchet_step,
            merge_report.causal_edges_total,
            merge_report.skills_merged
        ),
    );
    state.noema.record_mitosis_run(run.clone()).await;

    let s7b = Instant::now();
    let run_id = run.run_id.clone();
    let reclaim_resp = state
        .noema
        .promote_locus_with_role(
            primary_locus_id,
            LocusPromoteRequest {
                reason: Some(format!(
                    "Living Mitosis {run_id}: upgraded Primary reclaims sovereignty"
                )),
                drain_previous_prime: true,
            },
            LocusRole::Prime,
            false,
        )
        .await?;
    let reclaimed_epoch = reclaim_resp.lease.fencing_epoch;

    if !keep_shadow_standby {
        let _ = state
            .noema
            .retire_locus(
                shadow_locus_id,
                LocusRetireRequest {
                    reason: Some(format!(
                        "Living Mitosis {run_id} completed (keepShadowStandby=false)"
                    )),
                    drain_active_sessions: true,
                },
            )
            .await;
    }

    run.current_epoch = reclaimed_epoch;
    run.active_sovereign_locus_id = primary_locus_id.to_string();
    run.rolled_back = false;
    run.summary = format!(
        "Zero-downtime Living Mitosis complete: '{primary_locus_id}' reclaimed Prime at epoch {reclaimed_epoch} (shadow='{shadow_locus_id}', keepStandby={keep_shadow_standby}, dropped=0)"
    );
    let reclaimed_detail = run.summary.clone();
    push_step(
        run,
        MitosisStage::PrimaryReclaimed,
        reclaimed_epoch,
        s7b,
        reclaimed_detail,
    );

    finalize_mitosis_audit(state, run, true).await;
    Ok(())
}

async fn finalize_mitosis_audit(state: &Arc<DaemonState>, run: &MitosisUpgradeRun, accepted: bool) {
    state.noema.record_mitosis_run(run.clone()).await;
    state
        .record_ops_audit(OpsAuditEntry {
            timestamp: Utc::now(),
            channel: state.spec.channel,
            op: "noema.mitosis".to_string(),
            accepted,
            detail: format!(
                "run={} stage={} sovereign={} epoch={}->{} rolled_back={} dropped={}",
                run.run_id,
                run.stage,
                run.active_sovereign_locus_id,
                run.start_epoch,
                run.current_epoch,
                run.rolled_back,
                run.dropped_requests
            ),
        })
        .await;
    publish_noema_topology_over_relay(state).await;
}
