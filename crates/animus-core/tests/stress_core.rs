#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::hint::black_box;
use std::sync::Arc;
use std::time::{Duration, Instant};

use animus_core::ai_memory::{build_identity_slot, compile_attention_frame};
use animus_core::dag::{
    BlastRadiusSpec, DagExecutionOptions, DagExecutor, DagNodeRunner, DagNodeSpec, GateCheckResult,
    HeterogeneousDag, NodeRunOutcome,
};
use animus_core::memory::{
    MemoryCompileInput, MemoryRouter, SessionFrameProvider, DEFAULT_SESSION_FRAME_MAX_BYTES,
};
use animus_core::noema::{
    delegate_child_locus, verify_lineage_chain, ChildDelegationRequest, HandshakeAcceptConfig,
    HandshakeInitConfig, NoemaKeypair, NoemaSessionInitiator, NoemaSessionResponder,
};
use animus_core::secret_proxy::{SecretStore, SecretValue, VarlockProxy};
use animus_protocol::ai_memory::{AttentionFrameSlot, MemorySlotKind};
use animus_protocol::genui::validate_tier2_html;
use animus_protocol::harness::{DagNodeKind, DagNodeState, UnitReworkTicket};
use animus_protocol::noema::{LocusCapabilityMask, NoemaSealedEnvelope, NOEMA_CIPHER_PROTOCOL};
use animus_protocol::security::RedactionPipeline;
use animus_protocol::VarlockProxyConfig;
use async_trait::async_trait;
use chrono::{Duration as ChronoDuration, Utc};

fn stress_scale(release_n: usize, debug_n: usize) -> usize {
    if let Ok(raw) = std::env::var("ANIMUS_STRESS_SCALE") {
        if let Ok(pct) = raw.parse::<usize>() {
            return (release_n.saturating_mul(pct.max(1)) / 100).max(1);
        }
    }
    if cfg!(debug_assertions) {
        debug_n
    } else {
        release_n
    }
}

fn mode_label() -> &'static str {
    if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    }
}

#[test]
fn stress_causal_memory_10k_build_query_decay() -> Result<(), Box<dyn std::error::Error>> {
    let total_slots = stress_scale(4_000, 500);
    let iters = stress_scale(200, 40);

    let mut slots = Vec::with_capacity(total_slots + 2);
    slots.push(build_identity_slot(
        "id-stress-0",
        "Zero-dependency Layer 1 invariant.",
        100,
        None,
    ));
    for i in 0..total_slots {
        slots.push(AttentionFrameSlot {
            slot_id: format!("dyn-{i:05}"),
            kind: MemorySlotKind::FederatedRecall,
            priority: ((i % 80) + 1) as u8,
            utility_score: 0.5 + ((i % 50) as f64) * 0.01,
            byte_len: 0,
            stable_prefix: false,
            content: format!("stress memory slot #{i} verifying deterministic 3KiB budget ceiling"),
            source_ref: Some(format!("memory://stress/{i}")),
        });
    }

    let t0 = Instant::now();
    let baseline = compile_attention_frame(slots.clone(), DEFAULT_SESSION_FRAME_MAX_BYTES);
    assert!(baseline.validate_budget());
    assert!(baseline.used_bytes <= DEFAULT_SESSION_FRAME_MAX_BYTES);
    for _ in 0..iters {
        let frame = compile_attention_frame(slots.clone(), DEFAULT_SESSION_FRAME_MAX_BYTES);
        assert!(frame.validate_budget());
        assert_eq!(frame.prefix_hash, baseline.prefix_hash);
        black_box(&frame);
    }
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    rt.block_on(async {
        let fallback = Arc::new(SessionFrameProvider::new(
            vec![build_identity_slot(
                "id-rt",
                "Router stress invariant",
                100,
                None,
            )],
            None,
        ));
        let router = MemoryRouter::fallback_only(fallback);
        let compiled = router
            .compile_context(&MemoryCompileInput {
                active_goal: Some("Stress test lock-free MemoryRouter".to_string()),
                ..MemoryCompileInput::default()
            })
            .await
            .unwrap();
        assert!(compiled.frame.validate_budget());
    });

    println!(
        "[STRESS][session_frame_router] mode={} slots={} iters={} elapsed_ms={:.2}",
        mode_label(),
        total_slots,
        iters,
        elapsed_ms
    );
    Ok(())
}

struct FastMockDagRunner;

#[async_trait]
impl DagNodeRunner for FastMockDagRunner {
    async fn run_code_node(
        &self,
        node: &DagNodeSpec,
        _rework: Option<&UnitReworkTicket>,
    ) -> NodeRunOutcome {
        NodeRunOutcome {
            output: serde_json::json!({ "ok": true, "id": node.id }),
            execution_error: None,
        }
    }

    async fn run_agent_node(
        &self,
        node: &DagNodeSpec,
        _rework: Option<&UnitReworkTicket>,
        _learning_brief: &str,
    ) -> NodeRunOutcome {
        NodeRunOutcome {
            output: serde_json::json!({ "ok": true, "id": node.id }),
            execution_error: None,
        }
    }

    async fn verify_gate(&self, _node: &DagNodeSpec, _outcome: &NodeRunOutcome) -> GateCheckResult {
        GateCheckResult::Pass
    }
}

#[tokio::test]
async fn stress_dag_1k_topological_and_concurrent_loci() -> Result<(), Box<dyn std::error::Error>> {
    let node_count = stress_scale(1_024, 128);
    let mut nodes = Vec::with_capacity(node_count);
    for i in 0..node_count {
        let mut deps = Vec::new();
        if i >= 16 {
            deps.push(format!("node-{:04}", i - 16));
            if i % 4 == 0 && i >= 17 {
                deps.push(format!("node-{:04}", i - 17));
            }
        }
        nodes.push(DagNodeSpec {
            id: format!("node-{i:04}"),
            kind: if i % 8 == 0 {
                DagNodeKind::Agent
            } else {
                DagNodeKind::Code
            },
            label: format!("Stage node {i}"),
            dependencies: deps,
            blast_radius: BlastRadiusSpec::default(),
            gate_name: "unit-gate".to_string(),
            payload: serde_json::Value::Null,
        });
    }
    let dag = HeterogeneousDag {
        dag_id: "stress-dag-1k".to_string(),
        nodes,
    };

    let t_topo = Instant::now();
    let waves = dag.topological_waves()?;
    let topo_ms = t_topo.elapsed().as_secs_f64() * 1000.0;
    let wave_total: usize = waves.iter().map(Vec::len).sum();
    assert_eq!(wave_total, node_count);
    assert!(!waves.is_empty());

    // Anti-deadlock cycle detection check (node-0016 depends on node-0000, so adding node-0016 to node-0000 forms a true cycle).
    let mut cyclic = dag.clone();
    if let Some(first) = cyclic.nodes.first_mut() {
        first.dependencies.push("node-0016".to_string());
    }
    assert!(
        cyclic.topological_waves().is_err(),
        "cyclic DAG must be rejected"
    );

    let opts = DagExecutionOptions::default();
    let t_exec = Instant::now();
    let report = tokio::time::timeout(
        Duration::from_secs(30),
        DagExecutor::execute(&dag, &FastMockDagRunner, &opts),
    )
    .await??;
    let exec_ms = t_exec.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(
        report.code_nodes_executed + report.agent_nodes_executed,
        node_count
    );
    assert!(report
        .node_records
        .values()
        .all(|r| r.state == DagNodeState::Succeeded));

    // Concurrent 1,024-locus offline lineage delegation + verification (zero FD bottleneck).
    let locus_count = stress_scale(1_024, 128);
    let root_kp = Arc::new(NoemaKeypair::generate()?);
    let now = Utc::now();
    let issued_at = now.to_rfc3339();
    let expires_at = (now + ChronoDuration::hours(24)).to_rfc3339();
    let root_cert = root_kp.issue_root_cert("locus-root-stress", 1, 1, &issued_at, &expires_at)?;
    let root_pk = root_kp.ed25519_public_key_bytes();
    let field_root_id = root_kp.field_root_id();

    let t_loci = Instant::now();
    let mut join_set = tokio::task::JoinSet::new();
    let workers = 8usize;
    let per_worker = locus_count / workers;
    for w in 0..workers {
        let root_cert_cl = root_cert.clone();
        let parent_kp = Arc::clone(&root_kp);
        let field_root_cl = field_root_id.clone();
        let issued_cl = issued_at.clone();
        let expires_cl = expires_at.clone();
        join_set.spawn_blocking(move || -> Result<usize, String> {
            let mut ok_count = 0usize;
            for j in 0..per_worker {
                let idx = w * per_worker + j;
                let child_kp = NoemaKeypair::generate().map_err(|e| e.to_string())?;
                let child_id = format!("locus-child-{idx:04}");
                let ed_b64 = child_kp.ed25519_public_key_b64();
                let x_b64 = child_kp.x25519_public_key_b64();
                let child_cert = delegate_child_locus(
                    &parent_kp,
                    &root_cert_cl,
                    &ChildDelegationRequest {
                        cert_id: None,
                        child_locus_id: &child_id,
                        child_ed25519_public_key_b64: &ed_b64,
                        child_x25519_public_key_b64: &x_b64,
                        requested_capabilities: LocusCapabilityMask::shadow_standby(),
                        fencing_epoch: 1,
                        revocation_epoch: 1,
                        issued_at: &issued_cl,
                        expires_at: &expires_cl,
                    },
                )
                .map_err(|e| e.to_string())?;
                let verified = verify_lineage_chain(
                    &[root_cert_cl.clone(), child_cert],
                    &field_root_cl,
                    &root_pk,
                    1,
                    &issued_cl,
                )
                .map_err(|e| e.to_string())?;
                if verified.leaf_locus_id.starts_with("locus-child-") {
                    ok_count += 1;
                }
            }
            Ok(ok_count)
        });
    }
    let mut verified_total = 0usize;
    while let Some(res) =
        tokio::time::timeout(Duration::from_secs(30), join_set.join_next()).await?
    {
        verified_total += res??;
    }
    let loci_ms = t_loci.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(verified_total, per_worker * workers);

    println!(
        "[STRESS][dag_and_loci_1k] mode={} dag_nodes={} topo_ms={:.2} exec_ms={:.2} loci_verified={} loci_ms={:.2} loci_ops_sec={:.1}",
        mode_label(),
        node_count,
        topo_ms,
        exec_ms,
        verified_total,
        loci_ms,
        (verified_total as f64) / (loci_ms / 1000.0).max(1e-6)
    );
    Ok(())
}

#[test]
fn stress_varlock_pii_redaction_and_protocol_hotpaths() -> Result<(), Box<dyn std::error::Error>> {
    let iters = stress_scale(100_000, 2_000);
    let fake_openai = ["sk", "-live-secret-token-9876543210abcdef"].concat();
    let fake_gh = ["ghp", "_0123456789abcdef0123456789abcdef"].concat();
    let fake_home = ["/Us", "ers/alice/project"].concat();
    let mut secrets_map = BTreeMap::new();
    secrets_map.insert("OPENAI_KEY".to_string(), fake_openai.clone());
    secrets_map.insert("GH_TOKEN".to_string(), fake_gh.clone());
    let store = SecretStore::from_map(secrets_map, false);
    let proxy = VarlockProxy::new(VarlockProxyConfig::default(), store)?;
    let injected = vec![
        SecretValue::new("OPENAI_KEY".to_string(), fake_openai.clone()),
        SecretValue::new("GH_TOKEN".to_string(), fake_gh.clone()),
    ];

    let sample_body =
        format!("user alice@example.com at {fake_home} leaked {fake_openai} and {fake_gh}");
    let mut headers = BTreeMap::new();
    headers.insert("x-debug".to_string(), format!("token={fake_openai}"));

    let t_redact = Instant::now();
    let mut total_redactions = 0usize;
    for _ in 0..iters {
        let (pii_clean, pii_hits) = RedactionPipeline::redact_text(&sample_body);
        let mut h = headers.clone();
        let (varlock_clean, v_hits) = proxy.redact_response(&sample_body, &mut h, &injected);
        assert!(!pii_clean.contains("alice@example.com"));
        assert!(!pii_clean.contains(&fake_home));
        assert!(!varlock_clean.contains(&fake_openai));
        total_redactions += pii_hits + v_hits;
        black_box((pii_clean, varlock_clean));
    }
    let redact_ms = t_redact.elapsed().as_secs_f64() * 1000.0;
    assert!(total_redactions >= iters * 4);

    // Protocol JCS AAD + Tier 2 HTML validation throughput
    let jcs_iters = stress_scale(50_000, 2_000);
    let env = NoemaSealedEnvelope {
        protocol: NOEMA_CIPHER_PROTOCOL.to_string(),
        envelope_id: "env-stress-0001".to_string(),
        session_id: "sess-stress-0001".to_string(),
        field_root_id: "root-stress-0001".to_string(),
        sender_locus_id: "locus-a".to_string(),
        receiver_locus_id: "locus-b".to_string(),
        fencing_epoch: 42,
        ratchet_step: 108,
        dh_ratchet_pk_b64: Some("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".to_string()),
        task_lineage_hash: "a".repeat(64),
        cognitive_prefix_hash: "b".repeat(64),
        nonce_b64: "AAAAAAAAAAAAAAAA".to_string(),
        ciphertext_b64: "Y2lwaGVydGV4dA==".to_string(),
        aad_digest_hex: "c".repeat(64),
        sent_at: "2026-12-04T00:00:00Z".to_string(),
    };
    let html_32k = format!(
        "<div class=\"card\">{}</div>",
        "<p>Animus safe telemetry</p>".repeat(1000)
    );
    let t_proto = Instant::now();
    for _ in 0..jcs_iters {
        let aad = env.compute_aad_canonical();
        black_box(&aad);
    }
    let jcs_ms = t_proto.elapsed().as_secs_f64() * 1000.0;

    let html_iters = stress_scale(10_000, 500);
    let t_html = Instant::now();
    for _ in 0..html_iters {
        validate_tier2_html(&html_32k)?;
    }
    let html_ms = t_html.elapsed().as_secs_f64() * 1000.0;

    println!(
        "[STRESS][redaction_and_protocol] mode={} redact_iters={} redact_ms={:.2} redact_ops_sec={:.1} jcs_iters={} jcs_ms={:.2} jcs_ops_sec={:.1} html32k_iters={} html_ms={:.2} html_ops_sec={:.1}",
        mode_label(),
        iters,
        redact_ms,
        (iters as f64) / (redact_ms / 1000.0).max(1e-6),
        jcs_iters,
        jcs_ms,
        (jcs_iters as f64) / (jcs_ms / 1000.0).max(1e-6),
        html_iters,
        html_ms,
        (html_iters as f64) / (html_ms / 1000.0).max(1e-6)
    );
    Ok(())
}

#[test]
fn stress_nsrp_ratchet_fault_injection() -> Result<(), Box<dyn std::error::Error>> {
    let now = Utc::now();
    let issued_at = now.to_rfc3339();
    let expires_at = (now + ChronoDuration::hours(24)).to_rfc3339();
    let root_kp = NoemaKeypair::generate()?;
    let root_pk = root_kp.ed25519_public_key_bytes();
    let field_root_id = root_kp.field_root_id();
    let root_cert = root_kp.issue_root_cert("locus-root", 1, 1, &issued_at, &expires_at)?;

    let init_kp = NoemaKeypair::generate()?;
    let resp_kp = NoemaKeypair::generate()?;
    let init_ed = init_kp.ed25519_public_key_b64();
    let init_x = init_kp.x25519_public_key_b64();
    let init_cert = delegate_child_locus(
        &root_kp,
        &root_cert,
        &ChildDelegationRequest {
            cert_id: None,
            child_locus_id: "locus-init",
            child_ed25519_public_key_b64: &init_ed,
            child_x25519_public_key_b64: &init_x,
            requested_capabilities: LocusCapabilityMask::shadow_standby(),
            fencing_epoch: 1,
            revocation_epoch: 1,
            issued_at: &issued_at,
            expires_at: &expires_at,
        },
    )?;
    let resp_ed = resp_kp.ed25519_public_key_b64();
    let resp_x = resp_kp.x25519_public_key_b64();
    let resp_cert = delegate_child_locus(
        &root_kp,
        &root_cert,
        &ChildDelegationRequest {
            cert_id: None,
            child_locus_id: "locus-resp",
            child_ed25519_public_key_b64: &resp_ed,
            child_x25519_public_key_b64: &resp_x,
            requested_capabilities: LocusCapabilityMask::shadow_standby(),
            fencing_epoch: 1,
            revocation_epoch: 1,
            issued_at: &issued_at,
            expires_at: &expires_at,
        },
    )?;
    let prefix_hash = "d".repeat(64);
    let task_hash = "e".repeat(64);

    let (initiator, init_msg) = NoemaSessionInitiator::initiate_handshake(
        &init_kp,
        HandshakeInitConfig {
            local_lineage_chain: vec![root_cert.clone(), init_cert],
            responder_locus_id: "locus-resp",
            session_id: Some("sess-fault-1"),
            fencing_epoch: 1,
            cognitive_prefix_hash: &prefix_hash,
            hybrid_pq_kem_slot: Some("reserved-ml-kem-768-slot/v1"),
            root_ed25519_pk: root_pk,
            min_revocation_epoch: 1,
            now_rfc3339: &issued_at,
        },
    )?;
    let (mut resp_sess, ack_msg) = NoemaSessionResponder::accept_handshake(
        &init_msg,
        &resp_kp,
        HandshakeAcceptConfig {
            local_lineage_chain: vec![root_cert, resp_cert],
            expected_field_root_id: &field_root_id,
            root_ed25519_pk: root_pk,
            min_revocation_epoch: 1,
            min_fencing_epoch: 1,
            expected_cognitive_prefix_hash: &prefix_hash,
            hybrid_pq_kem_slot: Some("reserved-ml-kem-768-slot/v1"),
            now_rfc3339: &issued_at,
        },
    )?;
    let mut init_sess = initiator.complete_handshake(&ack_msg, &issued_at)?;

    // 1. Valid seal + open
    let env0 = init_sess.seal(b"frame-0", &prefix_hash, &task_hash, 1)?;
    assert_eq!(resp_sess.open(&env0, &prefix_hash, 1)?, b"frame-0");

    // 2. Replay attack must be rejected
    assert!(resp_sess.open(&env0, &prefix_hash, 1).is_err());

    // 3. Bit-flip tamper must be rejected without corrupting ratchet state
    let env1 = init_sess.seal(b"frame-1", &prefix_hash, &task_hash, 1)?;
    let mut tampered = env1.clone();
    tampered.ciphertext_b64.push('A');
    assert!(resp_sess.open(&tampered, &prefix_hash, 1).is_err());

    // 4. Stale fencing epoch / drifted cognitive prefix must be rejected
    assert!(resp_sess.open(&env1, &prefix_hash, 2).is_err());
    assert!(resp_sess.open(&env1, &"f".repeat(64), 1).is_err());

    // 5. Genuine frame-1 still opens cleanly after all injected faults (state non-corruption!)
    assert_eq!(resp_sess.open(&env1, &prefix_hash, 1)?, b"frame-1");

    Ok(())
}
