use std::collections::HashSet;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use animus_core::noema::{
    verify_lineage_chain, verify_sovereignty_lease, HandshakeInitConfig, LeaseVerificationPolicy,
    NoemaSessionInitiator,
};
use animus_core::profile::init_profile;
use animus_daemon::noema::LocusHealthSnapshot;
use animus_daemon::{
    start_dual_server, DaemonState, RelayConnector, RelayConnectorConfig, RunningDaemonServer,
};
use animus_protocol::a2a::{RelayCaller, RelayEnvelope, RelayFrame};
use animus_protocol::security::sha256_hex;
use animus_protocol::{
    is_hex_64, AttributionVerdict, CausalMemoryEdge, Channel, ChannelSpec, LocusCapabilityMask,
    LocusPromoteRequest, LocusPromoteResponse, LocusRetireRequest, LocusRetireResponse, LocusRole,
    LocusSpawnRequest, LocusSpawnResponse, MitosisStage, MitosisUpgradeRequest, MitosisUpgradeRun,
    NoemaEnvelopeAck, NoemaHandshakeAck, NoemaSealedEnvelope, NoemaTopologyResponse,
    ANIMUS_CIPHER_PROTOCOL, ANIMUS_ENTITY_SPECIES, NOEMA_CIPHER_PROTOCOL, NOEMA_ENTITY_SPECIES,
};
use axum::extract::ws::{Message as AxumWsMessage, WebSocket, WebSocketUpgrade};
use axum::routing::get;
use axum::Router;
use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, UnixStream};
use tokio::sync::{mpsc, watch};

async fn boot_noema_daemon(
    channel: Channel,
) -> (
    tempfile::TempDir,
    Arc<DaemonState>,
    RunningDaemonServer,
    String,
) {
    let dir = tempfile::Builder::new()
        .prefix("av3-")
        .tempdir_in("/tmp")
        .unwrap();
    let spec = ChannelSpec::from_profile_dir(channel, dir.path().join(channel.profile_dir_name()));
    init_profile(&spec, false).unwrap();
    let config = animus_core::profile::load_profile(&spec).unwrap().config;

    let state = DaemonState::new(spec, config, None).unwrap();
    let server = start_dual_server(Arc::clone(&state), "127.0.0.1:0")
        .await
        .unwrap();
    let base_url = format!("http://{}", server.http_addr);
    (dir, state, server, base_url)
}

#[tokio::test]
async fn scenario_1_spawn_10_parallel_loci_and_nsrp_ratchet_security() {
    let (_dir, state, srv, base_url) = boot_noema_daemon(Channel::Dev).await;
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let traceparent = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";

    // 1. Spawn 10 real-port parallel Fork loci in a single call.
    let spawn_http = http
        .post(format!("{base_url}/api/v1/noema/loci/spawn"))
        .header("traceparent", traceparent)
        .json(&LocusSpawnRequest {
            count: 10,
            role: LocusRole::Fork,
            target_host_id: None,
            parent_locus_id: None,
            spawn_os_process: false,
            capabilities: None,
        })
        .send()
        .await
        .unwrap();
    assert_eq!(spawn_http.status(), 200);
    assert_eq!(
        spawn_http
            .headers()
            .get("traceparent")
            .and_then(|v| v.to_str().ok()),
        Some(traceparent)
    );
    let spawn_resp: LocusSpawnResponse = spawn_http.json().await.unwrap();
    assert_eq!(spawn_resp.spawned.len(), 10);
    assert_eq!(spawn_resp.total_active_loci, 11);
    assert_eq!(spawn_resp.fencing_epoch, 1);

    // 2. Verify every single spawned locus has an independent real TCP port, unique keys,
    //    live /health endpoint, and offline cryptographically verified lineage chain.
    let prime_id = state.noema.prime_locus_id().await;
    let root_pk = state.noema.root_ed25519_public_key();
    let now = Utc::now().to_rfc3339();
    let mut ports = HashSet::new();
    let mut ed_keys = HashSet::new();

    for locus in &spawn_resp.spawned {
        assert_eq!(locus.lineage_depth, 1);
        assert_eq!(locus.parent_locus_id.as_deref(), Some(prime_id.as_str()));
        assert_eq!(locus.role, LocusRole::Fork);
        assert!(locus.healthy);
        let addr = locus
            .bind_addr
            .as_deref()
            .expect("each spawned locus must bind a real loopback port");
        assert!(ports.insert(addr.to_string()), "duplicate bind_addr {addr}");
        assert!(
            ed_keys.insert(locus.ed25519_public_key_b64.clone()),
            "duplicate Ed25519 key"
        );

        let health_resp = http
            .get(format!("http://{addr}/health"))
            .send()
            .await
            .unwrap();
        assert_eq!(health_resp.status(), 200);
        let snap: LocusHealthSnapshot = health_resp.json().await.unwrap();
        assert_eq!(snap.locus_id, locus.locus_id);
        assert!(snap.healthy);
        assert_eq!(snap.cognitive_prefix_hash, locus.cognitive_prefix_hash);

        let chain = state
            .noema
            .lineage_chain_for(&locus.locus_id)
            .await
            .expect("lineage chain must exist");
        assert_eq!(chain.len(), 2);
        let verified =
            verify_lineage_chain(&chain, state.noema.field_root_id(), &root_pk, 1, &now).unwrap();
        assert_eq!(verified.leaf_locus_id, locus.locus_id);
        assert_eq!(verified.lineage_depth, 1);
    }

    // 3. Perform real NSRP mutual ephemeral X25519 + Ed25519 handshake between Prime and child #5.
    let target = &spawn_resp.spawned[4];
    let prime_kp = state.noema.keypair_for(&prime_id).await.unwrap();
    let prime_chain = state.noema.lineage_chain_for(&prime_id).await.unwrap();

    let (initiator, init_msg) = NoemaSessionInitiator::initiate_handshake(
        &prime_kp,
        HandshakeInitConfig {
            local_lineage_chain: prime_chain,
            responder_locus_id: &target.locus_id,
            session_id: None,
            fencing_epoch: 1,
            cognitive_prefix_hash: &target.cognitive_prefix_hash,
            hybrid_pq_kem_slot: Some("ml-kem-768-slot"),
            root_ed25519_pk: root_pk,
            min_revocation_epoch: 1,
            now_rfc3339: &now,
        },
    )
    .unwrap();

    let hs_resp = http
        .post(format!("{base_url}/api/v1/noema/handshake"))
        .json(&init_msg)
        .send()
        .await
        .unwrap();
    assert_eq!(hs_resp.status(), 200);
    let ack: NoemaHandshakeAck = hs_resp.json().await.unwrap();
    assert_eq!(ack.responder_locus_id, target.locus_id);
    assert_eq!(ack.initiator_locus_id, prime_id);

    let mut prime_session = initiator
        .complete_handshake(&ack, &Utc::now().to_rfc3339())
        .unwrap();

    // 4. Send real ChaCha20-Poly1305 encrypted cognitive envelopes (round 1 via daemon API,
    //    round 2 directly to the child locus's own independent TCP port!).
    let task_hash = sha256_hex(b"task-parallel-10-loci");
    let env1 = prime_session
        .seal(
            br#"{"task":"audit","slot":1}"#,
            &target.cognitive_prefix_hash,
            &task_hash,
            1,
        )
        .unwrap();

    let env1_resp = http
        .post(format!("{base_url}/api/v1/noema/envelopes"))
        .json(&env1)
        .send()
        .await
        .unwrap();
    assert_eq!(env1_resp.status(), 200);
    let env1_ack: NoemaEnvelopeAck = env1_resp.json().await.unwrap();
    assert!(env1_ack.accepted);
    assert!(!env1_ack.relay_blind);
    assert_eq!(env1_ack.ratchet_step, 1);

    // Round 2 with forced X25519 DH ratchet rotation delivered directly to child's own port.
    prime_session.trigger_dh_ratchet();
    let env2 = prime_session
        .seal(
            br#"{"task":"audit","slot":2}"#,
            &target.cognitive_prefix_hash,
            &task_hash,
            1,
        )
        .unwrap();
    assert!(env2.dh_ratchet_pk_b64.is_some());
    let child_addr = target.bind_addr.as_deref().unwrap();
    let env2_resp = http
        .post(format!("http://{child_addr}/noema/envelopes"))
        .json(&env2)
        .send()
        .await
        .unwrap();
    assert_eq!(env2_resp.status(), 200);
    let env2_ack: NoemaEnvelopeAck = env2_resp.json().await.unwrap();
    assert!(env2_ack.accepted);
    assert_eq!(env2_ack.ratchet_step, 2);

    // 5. Adversarial Replay MUST be rejected (403 Forbidden, application/problem+json).
    let replay_resp = http
        .post(format!("{base_url}/api/v1/noema/envelopes"))
        .json(&env1)
        .send()
        .await
        .unwrap();
    assert_eq!(replay_resp.status(), 403);
    assert_eq!(
        replay_resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("application/problem+json")
    );

    // 6. Adversarial Forged cognitive_prefix_hash MUST be rejected by ChaCha20-Poly1305 AEAD (403).
    let forged_prefix = sha256_hex(b"forged-adversarial-cognitive-prefix");
    let forged_env = prime_session
        .seal(br#"{"poison":"prefix"}"#, &forged_prefix, &task_hash, 1)
        .unwrap();
    let forged_resp = http
        .post(format!("{base_url}/api/v1/noema/envelopes"))
        .json(&forged_env)
        .send()
        .await
        .unwrap();
    assert_eq!(forged_resp.status(), 403);

    // 7. Malformed envelope header MUST return 400 Bad Request.
    let mut bad_proto_env = env2.clone();
    bad_proto_env.protocol = "legacy-tls/v0".to_string();
    let bad_proto_resp = http
        .post(format!("{base_url}/api/v1/noema/envelopes"))
        .json(&bad_proto_env)
        .send()
        .await
        .unwrap();
    assert_eq!(bad_proto_resp.status(), 400);

    // 8. Cannot retire sole active sovereign Prime (409 Conflict), but retiring a Fork succeeds!
    let retire_prime = http
        .post(format!("{base_url}/api/v1/noema/loci/{prime_id}/retire"))
        .json(&LocusRetireRequest::default())
        .send()
        .await
        .unwrap();
    assert_eq!(retire_prime.status(), 409);

    let retire_child = http
        .post(format!(
            "{base_url}/api/v1/noema/loci/{}/retire",
            target.locus_id
        ))
        .json(&LocusRetireRequest {
            reason: Some("scale down test".to_string()),
            drain_active_sessions: true,
        })
        .send()
        .await
        .unwrap();
    assert_eq!(retire_child.status(), 200);
    let retired_body: LocusRetireResponse = retire_child.json().await.unwrap();
    assert_eq!(retired_body.retired.role, LocusRole::Retired);
    assert_eq!(retired_body.remaining_active_loci, 10);

    srv.shutdown().await;
}

#[tokio::test]
async fn scenario_2_recursive_depth2_grandchild_promotes_to_prime() {
    let (_dir, state, srv, base_url) = boot_noema_daemon(Channel::Dev).await;
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let initial_prime = state.noema.prime_locus_id().await;

    // 1. Spawn depth-1 child from Prime.
    let d1_resp: LocusSpawnResponse = http
        .post(format!("{base_url}/api/v1/noema/loci/spawn"))
        .json(&LocusSpawnRequest {
            count: 1,
            role: LocusRole::Fork,
            parent_locus_id: Some(initial_prime.clone()),
            ..LocusSpawnRequest::default()
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let d1 = &d1_resp.spawned[0];
    assert_eq!(d1.lineage_depth, 1);
    assert!(d1.capabilities.can_spawn);
    assert!(d1.capabilities.can_promote_prime);

    // 2. Spawn depth-2 grandchild from depth-1 child.
    let d2_resp: LocusSpawnResponse = http
        .post(format!("{base_url}/api/v1/noema/loci/spawn"))
        .json(&LocusSpawnRequest {
            count: 1,
            role: LocusRole::Fork,
            parent_locus_id: Some(d1.locus_id.clone()),
            ..LocusSpawnRequest::default()
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let d2 = &d2_resp.spawned[0];
    assert_eq!(d2.lineage_depth, 2);
    assert_eq!(d2.parent_locus_id.as_deref(), Some(d1.locus_id.as_str()));

    // Verify 3-link offline lineage chain (depth 0 -> 1 -> 2).
    let root_pk = state.noema.root_ed25519_public_key();
    let d2_chain = state.noema.lineage_chain_for(&d2.locus_id).await.unwrap();
    assert_eq!(d2_chain.len(), 3);
    let now = Utc::now().to_rfc3339();
    let verified =
        verify_lineage_chain(&d2_chain, state.noema.field_root_id(), &root_pk, 1, &now).unwrap();
    assert_eq!(verified.lineage_depth, 2);

    // 3. Spawn a non-promotable worker (`can_promote_prime: false`) and confirm promotion is 403.
    let restricted_resp: LocusSpawnResponse = http
        .post(format!("{base_url}/api/v1/noema/loci/spawn"))
        .json(&LocusSpawnRequest {
            count: 1,
            role: LocusRole::Fork,
            parent_locus_id: Some(d1.locus_id.clone()),
            capabilities: Some(LocusCapabilityMask {
                can_spawn: false,
                can_promote_prime: false,
                can_read_memory: true,
                can_mutate_code: false,
                can_hot_upgrade: false,
            }),
            ..LocusSpawnRequest::default()
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let restricted = &restricted_resp.spawned[0];

    let denied_promote = http
        .post(format!(
            "{base_url}/api/v1/noema/loci/{}/promote",
            restricted.locus_id
        ))
        .json(&LocusPromoteRequest::default())
        .send()
        .await
        .unwrap();
    assert_eq!(denied_promote.status(), 403);

    // Also confirm privilege escalation attempt from restricted child is rejected (400/403).
    let escalated_spawn = http
        .post(format!("{base_url}/api/v1/noema/loci/spawn"))
        .json(&LocusSpawnRequest {
            count: 1,
            role: LocusRole::Fork,
            parent_locus_id: Some(d1.locus_id.clone()),
            capabilities: Some(LocusCapabilityMask::sovereign_full()),
            ..LocusSpawnRequest::default()
        })
        .send()
        .await
        .unwrap();
    assert_eq!(escalated_spawn.status(), 400);

    // 4. Directly promote depth-2 grandchild to Prime!
    let promote_http = http
        .post(format!(
            "{base_url}/api/v1/noema/loci/{}/promote",
            d2.locus_id
        ))
        .json(&LocusPromoteRequest {
            reason: Some("depth-2 sovereignty handover".to_string()),
            drain_previous_prime: true,
        })
        .send()
        .await
        .unwrap();
    assert_eq!(promote_http.status(), 200);
    let promote: LocusPromoteResponse = promote_http.json().await.unwrap();

    assert_eq!(promote.new_prime.locus_id, d2.locus_id);
    assert_eq!(promote.new_prime.role, LocusRole::Prime);
    assert_eq!(promote.new_prime.lineage_depth, 2);
    assert_eq!(promote.lease.fencing_epoch, 2);
    assert_eq!(promote.lease.holder_locus_id, d2.locus_id);
    assert_eq!(
        promote.lease.previous_prime_id.as_deref(),
        Some(initial_prime.as_str())
    );
    let prev_prime = promote
        .previous_prime
        .expect("previous Prime descriptor should be returned");
    assert_eq!(prev_prime.locus_id, initial_prime);
    assert_eq!(prev_prime.role, LocusRole::Standby);

    // Offline cryptographic verification of SovereigntyLease signature & monotonic epoch!
    let issuer_chain = state.noema.lineage_chain_for(&initial_prime).await.unwrap();
    let verified_lease = verify_sovereignty_lease(
        &promote.lease,
        &issuer_chain,
        &d2_chain,
        state.noema.field_root_id(),
        &root_pk,
        &LeaseVerificationPolicy {
            min_revocation_epoch: 1,
            min_fencing_epoch: 2,
            previous_lease: None,
            now_rfc3339: &Utc::now().to_rfc3339(),
        },
    )
    .expect("SovereigntyLease Ed25519 signature must verify offline");
    assert_eq!(verified_lease.holder_locus_id, d2.locus_id);
    assert_eq!(verified_lease.fencing_epoch, 2);

    // Topology reflects new Prime & depth 2.
    let topo: NoemaTopologyResponse = http
        .get(format!("{base_url}/api/v1/noema/topology"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(topo.entity_name, ANIMUS_ENTITY_SPECIES);
    assert_eq!(topo.entity_name, "Animus");
    assert_eq!(topo.prime_locus_id, d2.locus_id);
    assert_eq!(topo.current_fencing_epoch, 2);
    assert_eq!(topo.max_lineage_depth, 2);
    assert_eq!(topo.active_lease, Some(promote.lease));

    // Verify canonical `/api/v1/field/topology` alias returns identical Animus topology.
    let field_alias_topo: NoemaTopologyResponse = http
        .get(format!("{base_url}/api/v1/field/topology"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(field_alias_topo.entity_name, "Animus");
    assert_eq!(field_alias_topo.field_root_id, topo.field_root_id);
    assert_eq!(field_alias_topo.prime_locus_id, topo.prime_locus_id);
    assert_eq!(field_alias_topo.protocol, ANIMUS_CIPHER_PROTOCOL);

    srv.shutdown().await;
}

#[tokio::test]
async fn scenario_3_living_mitosis_zero_downtime_primary_reclaimed() {
    let (_dir, state, srv, base_url) = boot_noema_daemon(Channel::Dev).await;
    let http = reqwest::Client::builder().no_proxy().build().unwrap();

    // Seed cognitive state (causal edge + active session) to verify real encrypted checkpoint sync.
    state
        .core
        .record_causal_edge(CausalMemoryEdge {
            edge_id: "edge-mitosis-01".to_string(),
            symptom: "daemon restart drops active SSE stream".to_string(),
            root_cause: "in-place restart without acting shadow".to_string(),
            invariant: "spawn shadow locus and hand off sovereignty before primary upgrade"
                .to_string(),
            verification: "assert dropped_requests == 0 during concurrent probes".to_string(),
            blast_radius: "crates/animus-daemon/src/noema/mitosis.rs".to_string(),
            attribution_verdict: AttributionVerdict::Attributed,
            surprise_weight: 0.92,
            utility_score: 0.95,
            prevented_failures: 3,
            hit_count: 5,
            created_at: Utc::now().to_rfc3339(),
            last_used_at: Utc::now().to_rfc3339(),
            promoted_to_federated: false,
        })
        .unwrap();
    let _ = state
        .create_session(
            Some("sess-mitosis-live".to_string()),
            None,
            None,
            None,
            None,
        )
        .await;

    // Start continuous background traffic hitting /api/v1/health & /api/v1/noema/topology
    // throughout the entire Living Mitosis hot upgrade!
    let stop_flag = Arc::new(AtomicBool::new(false));
    let ok_count = Arc::new(AtomicU64::new(0));
    let err_count = Arc::new(AtomicU64::new(0));

    let bg_stop = Arc::clone(&stop_flag);
    let bg_ok = Arc::clone(&ok_count);
    let bg_err = Arc::clone(&err_count);
    let bg_url = base_url.clone();
    let bg_client = reqwest::Client::builder().no_proxy().build().unwrap();
    let probe_task = tokio::spawn(async move {
        let mut iter = 0u64;
        while !bg_stop.load(Ordering::Relaxed) {
            let endpoint = if iter % 2 == 0 {
                format!("{bg_url}/api/v1/health")
            } else {
                format!("{bg_url}/api/v1/noema/topology")
            };
            match bg_client.get(&endpoint).send().await {
                Ok(r) if r.status().is_success() => {
                    bg_ok.fetch_add(1, Ordering::Relaxed);
                }
                _ => {
                    bg_err.fetch_add(1, Ordering::Relaxed);
                }
            }
            iter = iter.saturating_add(1);
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    });

    // Let background probes warm up briefly.
    tokio::time::sleep(Duration::from_millis(15)).await;

    let mitosis_http = http
        .post(format!("{base_url}/api/v1/noema/mitosis"))
        .json(&MitosisUpgradeRequest {
            target_version: Some("0.3.0-rc1".to_string()),
            target_host_id: None,
            target_binary_path: None,
            simulate_candidate_failure: false,
            keep_shadow_standby: true,
            reason: Some("zero-downtime mitosis e2e".to_string()),
        })
        .send()
        .await
        .unwrap();
    assert_eq!(mitosis_http.status(), 200);
    let run: MitosisUpgradeRun = mitosis_http.json().await.unwrap();

    // Continue probing briefly post-reclaim, then stop background traffic.
    tokio::time::sleep(Duration::from_millis(15)).await;
    stop_flag.store(true, Ordering::Relaxed);
    probe_task.await.unwrap();

    let total_ok = ok_count.load(Ordering::Relaxed);
    let total_err = err_count.load(Ordering::Relaxed);
    assert!(
        total_ok >= 5,
        "expected concurrent probes during mitosis, saw {total_ok}"
    );
    assert_eq!(total_err, 0, "zero concurrent HTTP requests may fail");

    assert_eq!(run.stage, MitosisStage::PrimaryReclaimed);
    assert_eq!(run.current_epoch, run.start_epoch + 2);
    assert_eq!(run.active_sovereign_locus_id, run.primary_locus_id);
    assert!(run.shadow_locus_id.is_some());
    assert!(run.checkpoint_envelope_id.is_some());
    assert!(run.delta_envelope_id.is_some());
    assert_eq!(run.dropped_requests, 0);
    assert!(!run.rolled_back);
    assert!(run.is_zero_downtime());

    let stages: Vec<MitosisStage> = run.steps.iter().map(|s| s.stage).collect();
    assert_eq!(
        stages,
        vec![
            MitosisStage::Preparing,
            MitosisStage::ShadowSpawning,
            MitosisStage::CheckpointStreaming,
            MitosisStage::ShadowVerifying,
            MitosisStage::ShadowActingPrime,
            MitosisStage::PrimaryUpgrading,
            MitosisStage::DeltaSyncBack,
            MitosisStage::PrimaryReclaimed,
        ]
    );

    // Verify topology reflects reclaimed Prime (upgraded version) and Standby Shadow.
    let topo: NoemaTopologyResponse = http
        .get(format!("{base_url}/api/v1/noema/topology"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(topo.current_fencing_epoch, run.start_epoch + 2);
    assert_eq!(topo.prime_locus_id, run.primary_locus_id);
    let prime_desc = topo
        .loci
        .iter()
        .find(|l| l.locus_id == run.primary_locus_id)
        .unwrap();
    assert_eq!(prime_desc.role, LocusRole::Prime);
    assert_eq!(prime_desc.version, "0.3.0-rc1");

    let shadow_id = run.shadow_locus_id.as_deref().unwrap();
    let shadow_desc = topo.loci.iter().find(|l| l.locus_id == shadow_id).unwrap();
    assert_eq!(shadow_desc.role, LocusRole::Standby);

    // Verify 0600 permissions on persisted root keystore and mitosis history.
    let root_key_path = state.spec.profile_dir.join("noema/root-identity.json");
    let runs_path = state.spec.profile_dir.join("noema/mitosis-runs.json");
    assert_eq!(
        std::fs::metadata(&root_key_path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    assert_eq!(
        std::fs::metadata(&runs_path).unwrap().permissions().mode() & 0o777,
        0o600
    );

    srv.shutdown().await;
}

#[tokio::test]
async fn scenario_4_living_mitosis_fail_closed_rollback_to_shadow() {
    let (_dir, _state, srv, base_url) = boot_noema_daemon(Channel::Dev).await;
    let http = reqwest::Client::builder().no_proxy().build().unwrap();

    let mitosis_http = http
        .post(format!("{base_url}/api/v1/noema/mitosis"))
        .json(&MitosisUpgradeRequest {
            target_version: Some("0.3.0-broken".to_string()),
            target_host_id: None,
            target_binary_path: None,
            simulate_candidate_failure: true,
            keep_shadow_standby: true,
            reason: Some("fail-closed candidate readiness rollback".to_string()),
        })
        .send()
        .await
        .unwrap();
    assert_eq!(mitosis_http.status(), 200);
    let run: MitosisUpgradeRun = mitosis_http.json().await.unwrap();

    let shadow_id = run
        .shadow_locus_id
        .clone()
        .expect("shadow_locus_id must be populated before rollback");
    assert_eq!(run.stage, MitosisStage::RolledBackToShadow);
    assert!(run.rolled_back);
    assert_eq!(run.current_epoch, run.start_epoch + 1);
    assert_eq!(run.active_sovereign_locus_id, shadow_id);
    assert!(run.checkpoint_envelope_id.is_some());
    assert!(run.delta_envelope_id.is_none());
    assert_eq!(run.dropped_requests, 0);
    assert!(run.is_zero_downtime());

    // Confirm Shadow permanently retains ActingPrime sovereignty at epoch E+1.
    let topo: NoemaTopologyResponse = http
        .get(format!("{base_url}/api/v1/noema/topology"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(topo.prime_locus_id, shadow_id);
    assert_eq!(topo.current_fencing_epoch, run.start_epoch + 1);
    let shadow_desc = topo.loci.iter().find(|l| l.locus_id == shadow_id).unwrap();
    assert_eq!(shadow_desc.role, LocusRole::ActingPrime);
    assert!(shadow_desc.healthy);

    let failed_primary = topo
        .loci
        .iter()
        .find(|l| l.locus_id == run.primary_locus_id)
        .unwrap();
    assert_eq!(failed_primary.role, LocusRole::Standby);
    assert!(!failed_primary.healthy);

    srv.shutdown().await;
}

#[tokio::test]
async fn scenario_5_schema_contract_security_mw_relay_blind_and_uds_hook() {
    let (_dir, state, srv, base_url) = boot_noema_daemon(Channel::Dev).await;
    let http = reqwest::Client::builder().no_proxy().build().unwrap();

    // 1. Run a spawn + mitosis so topology exercises loci, activeLease, and mitosisRuns.
    let _spawn: LocusSpawnResponse = http
        .post(format!("{base_url}/api/v1/noema/loci/spawn"))
        .json(&LocusSpawnRequest {
            count: 2,
            role: LocusRole::Fork,
            ..LocusSpawnRequest::default()
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let _mitosis: MitosisUpgradeRun = http
        .post(format!("{base_url}/api/v1/noema/mitosis"))
        .json(&MitosisUpgradeRequest::default())
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    // 2. Fetch raw JSON from GET /api/v1/noema/topology and validate against
    //    contracts/schemas/v03-noema-field-cipher.schema.json!
    let topo_val: serde_json::Value = http
        .get(format!("{base_url}/api/v1/noema/topology"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    let schema_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../contracts/schemas/v03-noema-field-cipher.schema.json");
    let schema_doc: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&schema_path).unwrap()).unwrap();
    validate_topology_against_schema(&topo_val, &schema_doc);

    // 3. Verify security_mw guards on NOEMA routes (DNS Rebinding, CSRF, per-boot Bearer auth).
    let dns_rebinding = http
        .get(format!("{base_url}/api/v1/noema/topology"))
        .header("Host", "attacker.example.com:17421")
        .send()
        .await
        .unwrap();
    assert_eq!(dns_rebinding.status(), 403);

    let csrf = http
        .get(format!("{base_url}/api/v1/noema/topology"))
        .header("Origin", "https://example.com")
        .send()
        .await
        .unwrap();
    assert_eq!(csrf.status(), 403);

    state.set_local_auth_required(true);
    let no_auth = http
        .get(format!("{base_url}/api/v1/noema/topology"))
        .send()
        .await
        .unwrap();
    assert_eq!(no_auth.status(), 401);

    let with_auth = http
        .get(format!("{base_url}/api/v1/noema/topology"))
        .header(
            "Authorization",
            format!("Bearer {}", state.local_auth_token),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(with_auth.status(), 200);
    state.set_local_auth_required(false);

    // 4. Verify X-Animus-Noema-Locus header over 0600 UDS hook endpoint.
    let prime_id = state.noema.prime_locus_id().await;
    let hook_json = raw_uds_hook_post(&srv.uds_path, &prime_id).await;
    let injected = hook_json["injectSteps"][0]["systemMessage"]["systemMessage"]
        .as_str()
        .unwrap_or_default();
    assert!(
        injected.contains(&format!("noema_locus={prime_id}")),
        "expected noema_locus tag in SessionStart hook output: {injected}"
    );

    // 5. Verify Cloudflare DO Relay WS bridge: `noema.update`, `noema.spawn`, A2A `SendMessage`
    //    (`noema.spawn`), and relay-blind forwarding (`relay_blind: true`) for remote envelopes!
    verify_relay_noema_bridge(&state, &http, &base_url).await;

    srv.shutdown().await;
}

#[tokio::test]
async fn scenario_6_real_os_subprocess_locus_spawn_health_and_graceful_retire() {
    let (_dir, _state, srv, base_url) = boot_noema_daemon(Channel::Dev).await;
    let http = reqwest::Client::builder().no_proxy().build().unwrap();

    // Ensure Cargo's compiled `animus-daemon` binary is discoverable by `spawn_os_process: true`.
    let bin_path = env!("CARGO_BIN_EXE_animus-daemon");
    assert!(std::path::Path::new(bin_path).is_file());

    let spawn_http = http
        .post(format!("{base_url}/api/v1/noema/loci/spawn"))
        .json(&LocusSpawnRequest {
            count: 1,
            role: LocusRole::Standby,
            target_host_id: None,
            parent_locus_id: None,
            spawn_os_process: true,
            capabilities: None,
        })
        .send()
        .await
        .unwrap();
    assert_eq!(spawn_http.status(), 200);
    let spawn_resp: LocusSpawnResponse = spawn_http.json().await.unwrap();
    assert_eq!(spawn_resp.spawned.len(), 1);

    let child = &spawn_resp.spawned[0];
    let child_pid = child.pid.expect("OS subprocess locus must record real PID");
    assert_ne!(child_pid, std::process::id());
    let child_addr = child
        .bind_addr
        .as_deref()
        .expect("OS subprocess locus must record bind_addr");
    assert!(child.uds_path.is_some());

    // Poll real OS child daemon's `/healthz` until ready (bounded 5s).
    let mut ready = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        if let Ok(resp) = http
            .get(format!("http://{child_addr}/healthz"))
            .send()
            .await
        {
            if resp.status() == 200 {
                ready = true;
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        ready,
        "OS subprocess locus '{child_pid}' did not respond healthy on http://{child_addr}/healthz"
    );

    // Gracefully retire the OS subprocess locus and confirm its port stops responding.
    let retire_resp: LocusRetireResponse = http
        .post(format!(
            "{base_url}/api/v1/noema/loci/{}/retire",
            child.locus_id
        ))
        .json(&LocusRetireRequest {
            reason: Some("reap OS subprocess test".to_string()),
            drain_active_sessions: true,
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(retire_resp.retired.role, LocusRole::Retired);
    assert_eq!(retire_resp.remaining_active_loci, 1);

    // Confirm child HTTP endpoint is cleanly shut down (no zombie daemon left listening).
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        http.get(format!("http://{child_addr}/healthz"))
            .timeout(Duration::from_millis(300))
            .send()
            .await
            .is_err(),
        "retired OS subprocess should no longer listen on {child_addr}"
    );

    srv.shutdown().await;
}

fn validate_topology_against_schema(topo: &serde_json::Value, schema: &serde_json::Value) {
    let defs = schema["$defs"].as_object().expect("$defs object");
    assert_required_keys(topo, &defs["NoemaTopologyResponse"]["required"]);
    assert_eq!(topo["entityName"].as_str(), Some(ANIMUS_ENTITY_SPECIES));
    assert_eq!(topo["entityName"].as_str(), Some(NOEMA_ENTITY_SPECIES));
    assert_eq!(topo["protocol"].as_str(), Some(NOEMA_CIPHER_PROTOCOL));
    assert!(!topo["fieldRootId"].as_str().unwrap_or("").is_empty());
    assert!(topo["currentFencingEpoch"].as_u64().unwrap_or(0) >= 1);

    let role_enum: HashSet<&str> = defs["LocusRole"]["enum"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(serde_json::Value::as_str)
        .collect();
    let stage_enum: HashSet<&str> = defs["MitosisStage"]["enum"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(serde_json::Value::as_str)
        .collect();

    let loci = topo["loci"].as_array().expect("loci array");
    assert!(!loci.is_empty());
    for locus in loci {
        assert_required_keys(locus, &defs["NoemaLocusDescriptor"]["required"]);
        assert_required_keys(
            &locus["capabilities"],
            &defs["LocusCapabilityMask"]["required"],
        );
        let role = locus["role"].as_str().unwrap();
        assert!(role_enum.contains(role), "unknown role {role}");
        let prefix = locus["cognitivePrefixHash"].as_str().unwrap();
        assert!(is_hex_64(prefix), "invalid cognitivePrefixHash {prefix}");
    }

    if let Some(lease) = topo.get("activeLease") {
        assert_required_keys(lease, &defs["SovereigntyLease"]["required"]);
    }

    let runs = topo["mitosisRuns"].as_array().expect("mitosisRuns array");
    assert!(!runs.is_empty());
    for run in runs {
        assert_required_keys(run, &defs["MitosisUpgradeRun"]["required"]);
        let stage = run["stage"].as_str().unwrap();
        assert!(stage_enum.contains(stage), "unknown mitosis stage {stage}");
        let steps = run["steps"].as_array().unwrap();
        assert!(
            !steps.is_empty(),
            "mitosis run steps must not be empty (vacuous truth guard)"
        );
        for step in steps {
            assert_required_keys(step, &defs["MitosisStepRecord"]["required"]);
            let s = step["stage"].as_str().unwrap();
            assert!(stage_enum.contains(s), "unknown step stage {s}");
        }
    }
}

fn assert_required_keys(obj: &serde_json::Value, required: &serde_json::Value) {
    let map = obj.as_object().expect("JSON value must be an object");
    let req_keys = required.as_array().expect("required array");
    assert!(
        !req_keys.is_empty(),
        "schema required keys list must not be empty (vacuous truth guard)"
    );
    for key in req_keys {
        let k = key.as_str().unwrap();
        assert!(
            map.contains_key(k),
            "missing required schema property '{k}' in {obj}"
        );
    }
}

async fn raw_uds_hook_post(socket_path: &std::path::Path, locus_id: &str) -> serde_json::Value {
    let mut stream = UnixStream::connect(socket_path).await.unwrap();
    let body = r#"{"conversationId":"conv-noema-hook"}"#;
    let req = format!(
        "POST /api/v1/hooks/session-start HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nX-Animus-Noema-Locus: {locus_id}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(req.as_bytes()).await.unwrap();
    stream.flush().await.unwrap();
    let mut raw = Vec::new();
    tokio::time::timeout(Duration::from_secs(2), stream.read_to_end(&mut raw))
        .await
        .unwrap()
        .unwrap();
    let sep = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    serde_json::from_slice(&raw[sep + 4..]).unwrap()
}

async fn verify_relay_noema_bridge(
    state: &Arc<DaemonState>,
    http: &reqwest::Client,
    base_url: &str,
) {
    let (seen_tx, mut seen_rx) = mpsc::unbounded_channel::<serde_json::Value>();
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel::<serde_json::Value>();
    let cmd_rx = Arc::new(tokio::sync::Mutex::new(Some(cmd_rx)));

    let ws_app = Router::new().route(
        "/relay/v1/connect",
        get(move |ws: WebSocketUpgrade| {
            let tx = seen_tx.clone();
            let rx_holder = Arc::clone(&cmd_rx);
            async move { ws.on_upgrade(move |socket| mock_cf_noema_do(socket, tx, rx_holder)) }
        }),
    );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let relay_addr = listener.local_addr().unwrap();
    let relay_server = tokio::spawn(async move {
        let _ = axum::serve(listener, ws_app).await;
    });

    let mut cfg = RelayConnectorConfig::from_state(state);
    cfg.relay_url = format!("ws://{relay_addr}/relay/v1/connect");
    cfg.heartbeat_override_ms = Some(60_000);
    let connector = RelayConnector::new(Arc::clone(state), cfg);
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let conn_task = tokio::spawn(async move {
        connector.run_until_shutdown(shutdown_rx).await;
    });

    // Wait for initial `noema.update` frame after auth.ok.
    let mut saw_noema_update = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        if let Ok(Some(msg)) =
            tokio::time::timeout(Duration::from_millis(500), seen_rx.recv()).await
        {
            if msg["type"] == "noema.update" && msg["noema"]["entityName"] == ANIMUS_ENTITY_SPECIES
            {
                saw_noema_update = true;
                break;
            }
        }
    }
    assert!(
        saw_noema_update,
        "expected initial noema.update frame over Relay WS"
    );

    // Test direct WS `noema.spawn` command from Relay.
    cmd_tx
        .send(serde_json::json!({
            "v": 1,
            "type": "noema.spawn",
            "requestId": "req-ws-spawn-1",
            "request": { "count": 1, "role": "fork" }
        }))
        .unwrap();

    let mut saw_ws_spawn_result = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        if let Ok(Some(msg)) =
            tokio::time::timeout(Duration::from_millis(500), seen_rx.recv()).await
        {
            if msg["type"] == "noema.control.result" && msg["requestId"] == "req-ws-spawn-1" {
                assert!(msg["error"].is_null());
                assert_eq!(msg["result"]["spawned"].as_array().unwrap().len(), 1);
                saw_ws_spawn_result = true;
                break;
            }
        }
    }
    assert!(
        saw_ws_spawn_result,
        "expected noema.control.result for WS spawn"
    );

    // Test Track 4 A2A `SendMessage` tunnel (`noema.spawn`) via RelayFrame::A2aRequest.
    let a2a_req = RelayEnvelope::v1(RelayFrame::A2aRequest {
        stream_id: "stream-a2a-noema-1".to_string(),
        caller: RelayCaller {
            kind: "human".to_string(),
            id: "operator@example.com".to_string(),
            scopes: vec!["ops:admin".to_string()],
            auth_iat: Some(Utc::now().timestamp()),
        },
        traceparent: None,
        a2a_version: "1.0".to_string(),
        a2a_extensions: vec![
            "https://animus.wiki/extensions/ops-control/v1".to_string(),
            "https://animus.wiki/extensions/noema-field/v1".to_string(),
        ],
        method: "SendMessage".to_string(),
        params: serde_json::json!({
            "tenant": state.harness_id,
            "metadata": { "op": "noema.spawn", "hostId": state.harness_id },
            "message": {
                "messageId": "msg-a2a-spawn-1",
                "role": "ROLE_USER",
                "parts": [
                    {
                        "data": { "op": "noema.spawn", "count": 1, "role": "standby" },
                        "mediaType": "application/vnd.animus.noema-control+json"
                    }
                ]
            }
        }),
        streaming: false,
    });
    cmd_tx
        .send(serde_json::to_value(&a2a_req).unwrap())
        .unwrap();

    let mut saw_a2a_spawn = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        if let Ok(Some(msg)) =
            tokio::time::timeout(Duration::from_millis(500), seen_rx.recv()).await
        {
            if msg["type"] == "a2a.response" && msg["streamId"] == "stream-a2a-noema-1" {
                let data = &msg["result"]["message"]["parts"][0]["data"];
                assert_eq!(data["spawned"].as_array().unwrap().len(), 1);
                assert_eq!(data["spawned"][0]["role"], "standby");
                saw_a2a_spawn = true;
                break;
            }
        }
    }
    assert!(
        saw_a2a_spawn,
        "expected A2A SendMessage noema.spawn response"
    );

    // Test relay-blind outbound envelope forwarding for a remote locus ID!
    let mut remote_env = NoemaSealedEnvelope {
        protocol: NOEMA_CIPHER_PROTOCOL.to_string(),
        envelope_id: "env-remote-blind-01".to_string(),
        field_root_id: state.noema.field_root_id().to_string(),
        session_id: "nsrp-remote-sess-01".to_string(),
        sender_locus_id: state.noema.prime_locus_id().await,
        receiver_locus_id: "locus-remote-host-b-01".to_string(),
        fencing_epoch: state.noema.current_fencing_epoch().await,
        ratchet_step: 1,
        dh_ratchet_pk_b64: None,
        cognitive_prefix_hash: sha256_hex(b"remote-prefix"),
        task_lineage_hash: sha256_hex(b"remote-task"),
        nonce_b64: "AAAAAAAAAAAAAAAA".to_string(),
        ciphertext_b64: "b3BhcXVlLWNpcGhlcnRleHQtYnl0ZXM".to_string(),
        aad_digest_hex: String::new(),
        sent_at: Utc::now().to_rfc3339(),
    };
    remote_env.aad_digest_hex = remote_env.compute_aad_digest_hex();

    let blind_resp = http
        .post(format!("{base_url}/api/v1/noema/envelopes"))
        .json(&remote_env)
        .send()
        .await
        .unwrap();
    assert_eq!(blind_resp.status(), 200);
    let blind_ack: NoemaEnvelopeAck = blind_resp.json().await.unwrap();
    assert!(blind_ack.accepted);
    assert!(blind_ack.relay_blind);
    assert!(blind_ack.decrypted_summary.is_none());

    let mut saw_blind_forward = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        if let Ok(Some(msg)) =
            tokio::time::timeout(Duration::from_millis(500), seen_rx.recv()).await
        {
            if msg["type"] == "noema.envelope"
                && msg["relayBlind"] == true
                && msg["envelope"]["ciphertextB64"] == remote_env.ciphertext_b64
            {
                saw_blind_forward = true;
                break;
            }
        }
    }
    assert!(
        saw_blind_forward,
        "expected opaque noema.envelope forwarded blindly over Relay WS"
    );

    let _ = shutdown_tx.send(true);
    let _ = tokio::time::timeout(Duration::from_secs(2), conn_task).await;
    relay_server.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn scenario_7_daemon_sigterm_gracefully_reaps_spawned_os_child_locus() {
    let dir = tempfile::Builder::new()
        .prefix("av3t-")
        .tempdir_in("/tmp")
        .unwrap();
    let profile_dir = dir.path().join(".animus-dev");
    let probe = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let bind_addr = probe.local_addr().unwrap();
    drop(probe);

    let bin = env!("CARGO_BIN_EXE_animus-daemon");
    let mut daemon = tokio::process::Command::new(bin)
        .arg("--channel")
        .arg("dev")
        .arg("--profile-dir")
        .arg(&profile_dir)
        .arg("--bind-addr")
        .arg(bind_addr.to_string())
        .env("ANIMUS_CHANNEL", "dev")
        .env("ANIMUS_LOCAL_AUTH_REQUIRED", "1")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .expect("spawn animus-daemon");
    let daemon_pid = daemon.id().expect("daemon pid");

    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()
        .unwrap();
    let token_path = profile_dir.join("run").join("daemon.token");
    let uds_path = profile_dir.join("run").join("animus-daemon.sock");

    let mut ready = false;
    for _ in 0..80 {
        if token_path.is_file()
            && uds_path.exists()
            && http
                .get(format!("http://{bind_addr}/healthz"))
                .send()
                .await
                .is_ok_and(|r| r.status() == 200)
        {
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(ready, "animus-daemon did not become ready on {bind_addr}");

    let token = std::fs::read_to_string(&token_path)
        .unwrap()
        .trim()
        .to_string();
    let spawn_resp: LocusSpawnResponse = http
        .post(format!("http://{bind_addr}/api/v1/noema/loci/spawn"))
        .bearer_auth(&token)
        .json(&LocusSpawnRequest {
            count: 1,
            role: LocusRole::Shadow,
            target_host_id: None,
            parent_locus_id: None,
            spawn_os_process: true,
            capabilities: None,
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();

    assert_eq!(spawn_resp.spawned.len(), 1);
    let child_locus = &spawn_resp.spawned[0];
    let child_pid = child_locus.pid.expect("child OS pid");
    assert_ne!(child_pid, daemon_pid);
    let child_addr = child_locus.bind_addr.as_deref().expect("child bindAddr");

    let mut child_ready = false;
    for _ in 0..80 {
        if http
            .get(format!("http://{child_addr}/healthz"))
            .send()
            .await
            .is_ok_and(|r| r.status() == 200)
        {
            child_ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        child_ready,
        "OS child locus {child_pid} did not answer /healthz on {child_addr}"
    );

    // Send SIGTERM to parent daemon and verify graceful shutdown reaps child OS locus & run files.
    let term_status = tokio::process::Command::new("kill")
        .arg("-TERM")
        .arg(daemon_pid.to_string())
        .status()
        .await
        .expect("send SIGTERM to daemon");
    assert!(term_status.success());

    let daemon_exit = tokio::time::timeout(Duration::from_secs(5), daemon.wait())
        .await
        .expect("daemon should exit gracefully within 5s on SIGTERM")
        .expect("wait on daemon");
    assert!(
        daemon_exit.success(),
        "expected clean exit code 0 on SIGTERM, got {daemon_exit}"
    );

    let mut child_reaped = false;
    for _ in 0..40 {
        let alive = tokio::process::Command::new("kill")
            .arg("-0")
            .arg(child_pid.to_string())
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .await
            .is_ok_and(|s| s.success());
        if !alive {
            child_reaped = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        child_reaped,
        "OS child locus pid={child_pid} survived parent SIGTERM"
    );
    assert!(
        !uds_path.exists(),
        "UDS socket should be removed on graceful SIGTERM shutdown"
    );
    assert!(
        !token_path.exists(),
        "daemon.token should be removed on graceful SIGTERM shutdown"
    );
}

async fn mock_cf_noema_do(
    socket: WebSocket,
    seen_tx: mpsc::UnboundedSender<serde_json::Value>,
    cmd_rx_holder: Arc<tokio::sync::Mutex<Option<mpsc::UnboundedReceiver<serde_json::Value>>>>,
) {
    let (mut sink, mut source) = socket.split();
    let challenge = RelayEnvelope::v1(RelayFrame::AuthChallenge {
        nonce: "nonce-noema-test".to_string(),
        hub_origin: "https://app.example.com".to_string(),
        ts: Utc::now().timestamp_millis(),
    });
    let _ = sink
        .send(AxumWsMessage::Text(
            serde_json::to_string(&challenge).unwrap().into(),
        ))
        .await;

    // Receive auth.verify
    if let Some(Ok(AxumWsMessage::Text(txt))) = source.next().await {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) {
            let _ = seen_tx.send(v);
        }
    }

    let ok_frame = RelayEnvelope::v1(RelayFrame::AuthOk {
        epoch: 1,
        hub_key_id: "hub-key-01".to_string(),
        hub_pub_key_b64: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".to_string(),
        server_time: Utc::now().timestamp_millis(),
        heartbeat_ms: 60_000,
    });
    let _ = sink
        .send(AxumWsMessage::Text(
            serde_json::to_string(&ok_frame).unwrap().into(),
        ))
        .await;

    let mut cmd_rx = cmd_rx_holder.lock().await.take().unwrap();
    loop {
        tokio::select! {
            Some(cmd) = cmd_rx.recv() => {
                if sink.send(AxumWsMessage::Text(serde_json::to_string(&cmd).unwrap().into())).await.is_err() {
                    break;
                }
            }
            incoming = source.next() => {
                match incoming {
                    Some(Ok(AxumWsMessage::Text(txt))) => {
                        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) {
                            let _ = seen_tx.send(v);
                        }
                    }
                    Some(Ok(AxumWsMessage::Close(_))) | None => break,
                    _ => {}
                }
            }
        }
    }
}
