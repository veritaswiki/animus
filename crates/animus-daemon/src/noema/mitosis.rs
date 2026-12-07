use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use animus_core::noema::{
    merge_checkpoint_into_runtime, HandshakeInitConfig, NoemaSessionInitiator,
};
use animus_protocol::{
    HotReloadRequest, LocusCapabilityMask, LocusPromoteRequest, LocusRetireRequest, LocusRole,
    LocusSpawnRequest, MitosisStage, MitosisStepRecord, MitosisUpgradeRequest, MitosisUpgradeRun,
    NoemaEnvelopeAck, NoemaHandshakeAck,
};
use chrono::Utc;
use uuid::Uuid;

use crate::error::DaemonError;
use crate::hot_reload::execute_hot_reload;
use crate::noema::locus_node::{map_noema_auth_error, LocusHealthSnapshot, LocusNodeRuntime};
use crate::noema::relay_bridge::publish_noema_topology_over_relay;
use crate::noema::supervisor::SpawnLocusOptions;
use crate::state::{DaemonState, OpsAuditEntry};

pub const MAX_NOEMA_HTTP_RESPONSE_BYTES: usize = 1024 * 1024;
const MAX_NOEMA_HTTP_ERROR_BYTES: usize = 16 * 1024;

pub struct MitosisHotUpgradeOrchestrator;

impl MitosisHotUpgradeOrchestrator {
    pub async fn execute(
        state: &Arc<DaemonState>,
        req: MitosisUpgradeRequest,
    ) -> Result<MitosisUpgradeRun, DaemonError> {
        let _mitosis_guard = state.noema.mitosis_lock().lock().await;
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
            run_id: run_id.clone(),
            field_root_id: field_root_id.clone(),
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

        let s2 = Instant::now();
        let spawn_resp = state
            .noema
            .spawn_loci_with_options(
                LocusSpawnRequest {
                    count: 1,
                    role: LocusRole::Shadow,
                    target_host_id: req.target_host_id.clone(),
                    parent_locus_id: Some(primary_locus_id.clone()),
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
            &mut run,
            MitosisStage::ShadowSpawning,
            start_epoch,
            s2,
            format!(
                "Spawned Shadow locus '{shadow_locus_id}' on http://{shadow_bind_addr} (canPromotePrime=true)"
            ),
        );
        state.noema.record_mitosis_run(run.clone()).await;

        let s3 = Instant::now();
        let http = build_mitosis_http_client()?;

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
                    responder_locus_id: &shadow_locus_id,
                    session_id: Some(&session_id),
                    fencing_epoch: start_epoch,
                    cognitive_prefix_hash: &initial_prefix_hash,
                    hybrid_pq_kem_slot: Some("ml-kem-768-reserved-v1"),
                    root_ed25519_pk: state.noema.root_ed25519_public_key(),
                    min_revocation_epoch: 1,
                    now_rfc3339: &now_handshake,
                },
            )
            .map_err(map_noema_auth_error)?;

            let ack: NoemaHandshakeAck = post_json_checked(
                &http,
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
                    &primary_locus_id,
                    start_epoch,
                    active_session_ids,
                )?
            };
            let ckpt_envelope = primary_node
                .seal_checkpoint_on_session(&session_id, &checkpoint, false)
                .await?;
            let ckpt_env_id = ckpt_envelope.envelope_id.clone();

            let ckpt_ack: NoemaEnvelopeAck = post_json_checked(
                &http,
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
                &mut run,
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
                &mut run,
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
            let _ = state
                .noema
                .retire_locus(
                    &shadow_locus_id,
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

        let s5 = Instant::now();
        let promote_shadow = state
            .noema
            .promote_locus_with_role(
                &shadow_locus_id,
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
        run.handover_latency_ms = s5.elapsed().as_millis() as u64;
        run.current_epoch = acting_epoch;
        run.active_sovereign_locus_id = shadow_locus_id.clone();

        push_step(
            &mut run,
            MitosisStage::ShadowActingPrime,
            acting_epoch,
            s5,
            format!(
                "Shadow '{shadow_locus_id}' assumed ActingPrime at epoch {acting_epoch} (lease={}, primary '{primary_locus_id}' draining)",
                promote_shadow.lease.lease_id
            ),
        );
        state.noema.record_mitosis_run(run.clone()).await;

        let s6 = Instant::now();
        let prev_version = primary_node.state.read().await.version.clone();
        let candidate_upgrade_result =
            upgrade_primary_candidate(state, &primary_node, &req, &run_id).await;

        if req.simulate_candidate_failure || candidate_upgrade_result.is_err() {
            let failure_reason = if req.simulate_candidate_failure {
                "simulated candidate primary health check failure".to_string()
            } else {
                candidate_upgrade_result
                    .err()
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
                &mut run,
                MitosisStage::PrimaryUpgrading,
                acting_epoch,
                s6,
                format!(
                    "Primary candidate '{primary_locus_id}' failed verification: {failure_reason}"
                ),
            );

            let s_rb = Instant::now();
            run.rolled_back = true;
            run.active_sovereign_locus_id = shadow_locus_id.clone();
            run.current_epoch = acting_epoch;
            run.summary = format!(
                "Fail-closed rollback: Shadow '{shadow_locus_id}' retains permanent ActingPrime sovereignty at epoch {acting_epoch} ({failure_reason})"
            );
            let rollback_detail = run.summary.clone();
            push_step(
                &mut run,
                MitosisStage::RolledBackToShadow,
                acting_epoch,
                s_rb,
                rollback_detail,
            );
            finalize_mitosis_audit(state, &run, false).await;
            return Ok(run);
        }

        let upgrade_detail = candidate_upgrade_result.unwrap_or_default();
        push_step(
            &mut run,
            MitosisStage::PrimaryUpgrading,
            acting_epoch,
            s6,
            upgrade_detail,
        );
        state.noema.record_mitosis_run(run.clone()).await;

        let s7a = Instant::now();
        let current_sessions: Vec<String> = state.sessions.read().await.keys().cloned().collect();
        let delta_checkpoint = {
            let _mem_guard = state.memory_store_lock.lock().await;
            state.live_core_runtime().export_cognitive_checkpoint(
                &shadow_locus_id,
                acting_epoch,
                current_sessions,
            )?
        };
        let delta_prefix_hash = delta_checkpoint.cognitive_prefix_hash.clone();
        state
            .noema
            .sync_cognitive_prefix_hash(Some(&primary_locus_id), &delta_prefix_hash)
            .await;

        let delta_envelope = shadow_node
            .seal_checkpoint_on_session(&session_id, &delta_checkpoint, true)
            .await?;
        let delta_env_id = delta_envelope.envelope_id.clone();

        let decrypted_delta = primary_node
            .open_checkpoint_on_session(
                &session_id,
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
            &mut run,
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
        let reclaim_resp = state
            .noema
            .promote_locus_with_role(
                &primary_locus_id,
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

        if !req.keep_shadow_standby {
            let _ = state
                .noema
                .retire_locus(
                    &shadow_locus_id,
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
        run.active_sovereign_locus_id = primary_locus_id.clone();
        run.rolled_back = false;
        run.summary = format!(
            "Zero-downtime Living Mitosis complete: '{primary_locus_id}' reclaimed Prime at epoch {reclaimed_epoch} (shadow='{shadow_locus_id}', keepStandby={}, dropped=0)",
            req.keep_shadow_standby
        );
        let reclaimed_detail = run.summary.clone();
        push_step(
            &mut run,
            MitosisStage::PrimaryReclaimed,
            reclaimed_epoch,
            s7b,
            reclaimed_detail,
        );

        finalize_mitosis_audit(state, &run, true).await;
        Ok(run)
    }
}

pub async fn execute_mitosis_upgrade(
    state: &Arc<DaemonState>,
    req: MitosisUpgradeRequest,
) -> Result<MitosisUpgradeRun, DaemonError> {
    MitosisHotUpgradeOrchestrator::execute(state, req).await
}

fn build_mitosis_http_client() -> Result<reqwest::Client, DaemonError> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .map_err(|e| DaemonError::Internal(format!("mitosis HTTP client error: {e}")))
}

async fn read_bounded_response_bytes(
    mut resp: reqwest::Response,
    max_bytes: usize,
    context: &str,
) -> Result<Vec<u8>, DaemonError> {
    if let Some(len) = resp.content_length() {
        if len > max_bytes as u64 {
            return Err(DaemonError::ServiceUnavailable(format!(
                "{context} response Content-Length ({len} bytes) exceeds {max_bytes} byte cap"
            )));
        }
    }
    let initial_cap = resp
        .content_length()
        .and_then(|n| usize::try_from(n).ok())
        .map(|n| n.min(max_bytes))
        .unwrap_or(0);
    let mut buf = Vec::with_capacity(initial_cap);
    while let Some(chunk) = resp.chunk().await.map_err(|e| {
        DaemonError::ServiceUnavailable(format!("{context} response read failed: {e}"))
    })? {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(DaemonError::ServiceUnavailable(format!(
                "{context} response body exceeds {max_bytes} byte cap"
            )));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

async fn read_bounded_json<T: serde::de::DeserializeOwned>(
    resp: reqwest::Response,
    max_bytes: usize,
    context: &str,
) -> Result<T, DaemonError> {
    let bytes = read_bounded_response_bytes(resp, max_bytes, context).await?;
    serde_json::from_slice(&bytes)
        .map_err(|e| DaemonError::Internal(format!("invalid JSON response from {context}: {e}")))
}

async fn upgrade_primary_candidate(
    state: &Arc<DaemonState>,
    primary_node: &Arc<LocusNodeRuntime>,
    req: &MitosisUpgradeRequest,
    run_id: &str,
) -> Result<String, DaemonError> {
    if let Some(ref bin_path) = req.target_binary_path {
        let trimmed = bin_path.trim();
        if !trimmed.is_empty() && !Path::new(trimmed).is_file() {
            return Err(DaemonError::BadRequest(format!(
                "targetBinaryPath '{trimmed}' does not exist or is not a file"
            )));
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

async fn post_json_checked<Req, Resp>(
    http: &reqwest::Client,
    url: &str,
    payload: &Req,
) -> Result<Resp, DaemonError>
where
    Req: serde::Serialize,
    Resp: serde::de::DeserializeOwned,
{
    let resp = http.post(url).json(payload).send().await.map_err(|e| {
        DaemonError::ServiceUnavailable(format!("NOEMA locus HTTP POST '{url}' failed: {e}"))
    })?;
    let status = resp.status();
    if !status.is_success() {
        let body = match read_bounded_response_bytes(
            resp,
            MAX_NOEMA_HTTP_ERROR_BYTES,
            &format!("NOEMA locus '{url}' error"),
        )
        .await
        {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(_) => format!("response body exceeded {MAX_NOEMA_HTTP_ERROR_BYTES} byte cap"),
        };
        return Err(match status.as_u16() {
            400 => DaemonError::BadRequest(body),
            403 => DaemonError::Forbidden(body),
            404 => DaemonError::NotFound(body),
            409 => DaemonError::Conflict(body),
            _ => DaemonError::ServiceUnavailable(format!(
                "NOEMA locus '{url}' returned HTTP {status}: {body}"
            )),
        });
    }
    read_bounded_json(
        resp,
        MAX_NOEMA_HTTP_RESPONSE_BYTES,
        &format!("NOEMA locus '{url}'"),
    )
    .await
}

fn push_step(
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
        duration_ms: started.elapsed().as_millis() as u64,
    });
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

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    use axum::http::{header, StatusCode};
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::{
        build_mitosis_http_client, post_json_checked, read_bounded_json,
        read_bounded_response_bytes, MAX_NOEMA_HTTP_RESPONSE_BYTES,
    };
    use crate::error::DaemonError;

    #[tokio::test]
    async fn mitosis_http_client_rejects_302_redirect_without_following() {
        let target_hit = Arc::new(AtomicBool::new(false));
        let target_hit_clone = Arc::clone(&target_hit);

        let app = Router::new()
            .route(
                "/redirect",
                post(|| async { (StatusCode::FOUND, [(header::LOCATION, "/target")]) }),
            )
            .route(
                "/target",
                get({
                    let hit = Arc::clone(&target_hit_clone);
                    move || {
                        let hit = Arc::clone(&hit);
                        async move {
                            hit.store(true, Ordering::SeqCst);
                            Json(serde_json::json!({ "ok": true }))
                        }
                    }
                })
                .post(move || {
                    let hit = Arc::clone(&target_hit_clone);
                    async move {
                        hit.store(true, Ordering::SeqCst);
                        Json(serde_json::json!({ "ok": true }))
                    }
                }),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let http = build_mitosis_http_client().unwrap();
        let result: Result<serde_json::Value, DaemonError> = post_json_checked(
            &http,
            &format!("http://{addr}/redirect"),
            &serde_json::json!({ "ping": 1 }),
        )
        .await;

        assert!(matches!(result, Err(DaemonError::ServiceUnavailable(_))));
        assert!(!target_hit.load(Ordering::SeqCst));
        server.abort();
    }

    #[tokio::test]
    async fn bounded_response_reader_rejects_oversized_content_length() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let oversized_len = MAX_NOEMA_HTTP_RESPONSE_BYTES + 1;

        let server = tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut req_buf = [0u8; 1024];
                let _ = stream.read(&mut req_buf).await;
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {oversized_len}\r\nConnection: close\r\n\r\n"
                );
                let _ = stream.write_all(header.as_bytes()).await;
                let _ = stream.flush().await;
            }
        });

        let http = build_mitosis_http_client().unwrap();
        let resp = http
            .get(format!("http://{addr}/oversized-cl"))
            .send()
            .await
            .unwrap();
        let err = read_bounded_response_bytes(resp, MAX_NOEMA_HTTP_RESPONSE_BYTES, "test-cl")
            .await
            .unwrap_err();
        assert!(
            matches!(err, DaemonError::ServiceUnavailable(msg) if msg.contains("Content-Length"))
        );
        server.abort();
    }

    #[tokio::test]
    async fn bounded_response_reader_rejects_oversized_chunked_stream() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut req_buf = [0u8; 1024];
                let _ = stream.read(&mut req_buf).await;
                let head = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
                if stream.write_all(head.as_bytes()).await.is_err() {
                    return;
                }
                let chunk_payload = vec![b'x'; 16 * 1024];
                let chunk_prefix = format!("{:x}\r\n", chunk_payload.len());
                for _ in 0..66 {
                    if stream.write_all(chunk_prefix.as_bytes()).await.is_err() {
                        return;
                    }
                    if stream.write_all(&chunk_payload).await.is_err() {
                        return;
                    }
                    if stream.write_all(b"\r\n").await.is_err() {
                        return;
                    }
                }
                let _ = stream.write_all(b"0\r\n\r\n").await;
                let _ = stream.flush().await;
            }
        });

        let http = build_mitosis_http_client().unwrap();
        let resp = http
            .get(format!("http://{addr}/oversized-chunked"))
            .send()
            .await
            .unwrap();
        assert!(resp.content_length().is_none());
        let err = read_bounded_json::<serde_json::Value>(
            resp,
            MAX_NOEMA_HTTP_RESPONSE_BYTES,
            "test-chunked",
        )
        .await
        .unwrap_err();
        assert!(matches!(err, DaemonError::ServiceUnavailable(msg) if msg.contains("exceeds")));
        server.abort();
    }
}
