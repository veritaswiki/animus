use std::sync::Arc;
use std::time::Instant;

use animus_core::noema::{HandshakeInitConfig, NoemaSessionInitiator};
use animus_protocol::{
    LocusCapabilityMask, LocusRetireRequest, LocusRole, LocusSpawnRequest, MitosisStage,
    MitosisStepRecord, MitosisUpgradeRun, NoemaEnvelopeAck, NoemaHandshakeAck,
};
use chrono::Utc;
use uuid::Uuid;

use super::http::{post_json_checked, read_bounded_json, MAX_NOEMA_HTTP_RESPONSE_BYTES};
use crate::error::DaemonError;
use crate::noema::locus_node::{map_noema_auth_error, LocusHealthSnapshot, LocusNodeRuntime};
use crate::noema::supervisor::SpawnLocusOptions;
use crate::state::DaemonState;

pub(super) struct PreparedMitosis {
    pub(super) run: MitosisUpgradeRun,
    pub(super) primary_locus_id: String,
    pub(super) primary_node: Arc<LocusNodeRuntime>,
    pub(super) start_epoch: u64,
    pub(super) initial_prefix_hash: String,
}

pub(super) struct SpawnedShadow {
    pub(super) locus_id: String,
    pub(super) bind_addr: String,
    pub(super) node: Arc<LocusNodeRuntime>,
}

pub(super) fn elapsed_ms_u64(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

pub(super) fn push_step(
    run: &mut MitosisUpgradeRun,
    stage: MitosisStage,
    fencing_epoch: u64,
    started: Instant,
    detail: String,
) {
    let now = Utc::now().to_rfc3339();
    run.stage = stage;
    run.updated_at = now.clone();
    run.steps.push(MitosisStepRecord {
        stage,
        timestamp: now,
        detail,
        fencing_epoch,
        duration_ms: elapsed_ms_u64(started),
    });
}

pub(super) async fn prepare_upgrade(
    state: &Arc<DaemonState>,
) -> Result<PreparedMitosis, DaemonError> {
    let run_uuid = Uuid::new_v4().simple().to_string();
    let run_id = format!(
        "mitosis-{}",
        run_uuid.get(..12).unwrap_or(run_uuid.as_str())
    );
    let started_at = Utc::now().to_rfc3339();
    let field_root_id = state.noema.field_root_id().to_string();

    let s1 = Instant::now();
    let primary_locus_id = state.noema.prime_locus_id().await;
    let start_epoch = state.noema.current_fencing_epoch().await;
    let primary_node = state
        .noema
        .get_locus(&primary_locus_id)
        .await
        .ok_or_else(|| {
            DaemonError::Internal(format!(
                "active sovereign locus '{primary_locus_id}' missing from supervisor"
            ))
        })?;

    let memory_frame = {
        let _mem_guard = state.memory_store_lock.lock().await;
        state
            .live_core_runtime()
            .compile_ai_memory_frame(None, None, None)?
    };
    let initial_prefix_hash = memory_frame.prefix_hash.clone();
    state
        .noema
        .sync_cognitive_prefix_hash(Some(&primary_locus_id), &initial_prefix_hash)
        .await;

    let mut run = MitosisUpgradeRun {
        run_id,
        field_root_id,
        stage: MitosisStage::Preparing,
        primary_locus_id: primary_locus_id.clone(),
        shadow_locus_id: None,
        active_sovereign_locus_id: primary_locus_id.clone(),
        start_epoch,
        current_epoch: start_epoch,
        checkpoint_envelope_id: None,
        delta_envelope_id: None,
        dropped_requests: 0,
        handover_latency_ms: 0,
        rolled_back: false,
        steps: Vec::new(),
        started_at: started_at.clone(),
        updated_at: started_at,
        summary: "Preparing Living Mitosis hot upgrade".to_string(),
    };
    push_step(
        &mut run,
        MitosisStage::Preparing,
        start_epoch,
        s1,
        format!(
            "Locked sovereign primary '{primary_locus_id}' at epoch {start_epoch} (prefix={}..)",
            initial_prefix_hash
                .get(..12.min(initial_prefix_hash.len()))
                .unwrap_or(initial_prefix_hash.as_str())
        ),
    );
    state.noema.record_mitosis_run(run.clone()).await;

    Ok(PreparedMitosis {
        run,
        primary_locus_id,
        primary_node,
        start_epoch,
        initial_prefix_hash,
    })
}

pub(super) async fn spawn_shadow(
    state: &Arc<DaemonState>,
    run: &mut MitosisUpgradeRun,
    primary_locus_id: &str,
    start_epoch: u64,
    target_host_id: Option<String>,
) -> Result<SpawnedShadow, DaemonError> {
    let s2 = Instant::now();
    let spawn_resp = state
        .noema
        .spawn_loci_with_options(
            LocusSpawnRequest {
                count: 1,
                role: LocusRole::Shadow,
                target_host_id,
                parent_locus_id: Some(primary_locus_id.to_string()),
                spawn_os_process: false,
                capabilities: Some(LocusCapabilityMask::shadow_standby()),
            },
            SpawnLocusOptions {
                allow_root_parent_fallback: true,
            },
        )
        .await?;

    let shadow_desc = spawn_resp.spawned.into_iter().next().ok_or_else(|| {
        DaemonError::Internal("Shadow locus spawn returned empty descriptor list".to_string())
    })?;
    let shadow_locus_id = shadow_desc.locus_id.clone();
    let shadow_bind_addr = shadow_desc.bind_addr.clone().ok_or_else(|| {
        DaemonError::Internal(format!(
            "Shadow locus '{shadow_locus_id}' missing live bind_addr"
        ))
    })?;
    let shadow_node = state
        .noema
        .get_locus(&shadow_locus_id)
        .await
        .ok_or_else(|| {
            DaemonError::Internal(format!(
                "Shadow locus '{shadow_locus_id}' missing after spawn"
            ))
        })?;

    run.shadow_locus_id = Some(shadow_locus_id.clone());
    push_step(
        run,
        MitosisStage::ShadowSpawning,
        start_epoch,
        s2,
        format!(
            "Spawned Shadow locus '{shadow_locus_id}' on http://{shadow_bind_addr} (canPromotePrime=true)"
        ),
    );
    state.noema.record_mitosis_run(run.clone()).await;

    Ok(SpawnedShadow {
        locus_id: shadow_locus_id,
        bind_addr: shadow_bind_addr,
        node: shadow_node,
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn stream_checkpoint_and_verify_shadow(
    state: &Arc<DaemonState>,
    http: &reqwest::Client,
    run: &mut MitosisUpgradeRun,
    primary_locus_id: &str,
    primary_node: &Arc<LocusNodeRuntime>,
    shadow_locus_id: &str,
    shadow_bind_addr: &str,
    start_epoch: u64,
    initial_prefix_hash: &str,
) -> Result<String, DaemonError> {
    let s3 = Instant::now();
    let session_uuid = Uuid::new_v4().simple().to_string();
    let session_id = format!(
        "nsrp-mitosis-{}",
        session_uuid.get(..12).unwrap_or(session_uuid.as_str())
    );
    let stage34_result: Result<(), DaemonError> = async {
        let now_handshake = Utc::now().to_rfc3339();
        let (initiator, init_msg) = NoemaSessionInitiator::initiate_handshake(
            &primary_node.keypair,
            HandshakeInitConfig {
                local_lineage_chain: primary_node.lineage_chain.clone(),
                responder_locus_id: shadow_locus_id,
                session_id: Some(&session_id),
                fencing_epoch: start_epoch,
                cognitive_prefix_hash: initial_prefix_hash,
                hybrid_pq_kem_slot: Some("ml-kem-768-reserved-v1"),
                root_ed25519_pk: state.noema.root_ed25519_public_key(),
                min_revocation_epoch: 1,
                now_rfc3339: &now_handshake,
            },
        )
        .map_err(map_noema_auth_error)?;

        let ack: NoemaHandshakeAck = post_json_checked(
            http,
            &format!("http://{shadow_bind_addr}/noema/handshake"),
            &init_msg,
        )
        .await?;
        let now_complete = Utc::now().to_rfc3339();
        let prime_session = initiator
            .complete_handshake(&ack, &now_complete)
            .map_err(map_noema_auth_error)?;
        primary_node.insert_session(prime_session).await;

        let active_session_ids: Vec<String> =
            state.sessions.read().await.keys().cloned().collect();
        let checkpoint = {
            let _mem_guard = state.memory_store_lock.lock().await;
            state.live_core_runtime().export_cognitive_checkpoint(
                primary_locus_id,
                start_epoch,
                active_session_ids,
            )?
        };
        let ckpt_envelope = primary_node
            .seal_checkpoint_on_session(&session_id, &checkpoint, false)
            .await?;
        let ckpt_env_id = ckpt_envelope.envelope_id.clone();

        let ckpt_ack: NoemaEnvelopeAck = post_json_checked(
            http,
            &format!("http://{shadow_bind_addr}/noema/envelopes"),
            &ckpt_envelope,
        )
        .await?;
        if !ckpt_ack.accepted {
            return Err(DaemonError::Internal(format!(
                "Shadow locus '{shadow_locus_id}' rejected cognitive checkpoint envelope '{ckpt_env_id}'"
            )));
        }

        run.checkpoint_envelope_id = Some(ckpt_env_id.clone());
        push_step(
            run,
            MitosisStage::CheckpointStreaming,
            start_epoch,
            s3,
            format!(
                "Completed NSRP handshake '{session_id}' and delivered sealed checkpoint '{ckpt_env_id}' to '{shadow_locus_id}'"
            ),
        );
        state.noema.record_mitosis_run(run.clone()).await;

        let s4 = Instant::now();
        let health_resp = http
            .get(format!("http://{shadow_bind_addr}/health"))
            .send()
            .await
            .map_err(|e| {
                DaemonError::ServiceUnavailable(format!(
                    "Shadow locus '{shadow_locus_id}' health probe failed: {e}"
                ))
            })?;
        if !health_resp.status().is_success() {
            return Err(DaemonError::ServiceUnavailable(format!(
                "Shadow locus '{shadow_locus_id}' returned unhealthy HTTP {}",
                health_resp.status()
            )));
        }
        let shadow_health: LocusHealthSnapshot = read_bounded_json(
            health_resp,
            MAX_NOEMA_HTTP_RESPONSE_BYTES,
            &format!("Shadow locus '{shadow_locus_id}' health snapshot"),
        )
        .await?;
        if !shadow_health.healthy
            || shadow_health.locus_id != shadow_locus_id
            || shadow_health.cognitive_prefix_hash != checkpoint.cognitive_prefix_hash
            || shadow_health.last_checkpoint_id.as_deref()
                != Some(checkpoint.checkpoint_id.as_str())
        {
            return Err(DaemonError::Conflict(format!(
                "Shadow locus '{shadow_locus_id}' failed cognitive prefix or checkpoint verification"
            )));
        }

        push_step(
            run,
            MitosisStage::ShadowVerifying,
            start_epoch,
            s4,
            format!(
                "Verified Shadow '{shadow_locus_id}' health=ok and checkpoint '{}' prefix parity",
                checkpoint.checkpoint_id
            ),
        );
        state.noema.record_mitosis_run(run.clone()).await;
        Ok(())
    }
    .await;

    if let Err(err) = stage34_result {
        let run_id = run.run_id.clone();
        let _ = state
            .noema
            .retire_locus(
                shadow_locus_id,
                LocusRetireRequest {
                    reason: Some(format!(
                        "Living Mitosis {run_id}: auto-retired shadow after Stage 3/4 failure"
                    )),
                    drain_active_sessions: false,
                },
            )
            .await;
        return Err(err);
    }

    Ok(session_id)
}
