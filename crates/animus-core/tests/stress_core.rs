#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::hint::black_box;
use std::sync::Arc;
use std::time::{Duration, Instant};

use animus_core::ai_memory::{is_protected_invariant, CausalGraphStore};
use animus_core::dag::{
    BlastRadiusSpec, DagExecutionOptions, DagExecutor, DagNodeRunner, DagNodeSpec,
    GateCheckResult, HeterogeneousDag, NodeRunOutcome,
};
use animus_core::noema::{
    delegate_child_locus, verify_lineage_chain, ChildDelegationRequest, HandshakeAcceptConfig,
    HandshakeInitConfig, NoemaKeypair, NoemaSessionInitiator, NoemaSessionResponder,
};
use animus_core::secret_proxy::{SecretStore, SecretValue, VarlockProxy};
use animus_protocol::ai_memory::{
    CausalMemoryEdge, MemoryDecayRequest, DEFAULT_MEMORY_DECAY_HALF_LIFE_DAYS,
    DEFAULT_MEMORY_DECAY_PRUNE_THRESHOLD,
};
use animus_protocol::genui::validate_tier2_html;
use animus_protocol::harness::{AttributionVerdict, DagNodeKind, DagNodeState, UnitReworkTicket};
use animus_protocol::noema::{LocusCapabilityMask, NoemaSealedEnvelope, NOEMA_CIPHER_PROTOCOL};
use animus_protocol::security::RedactionPipeline;
use animus_protocol::VarlockProxyConfig;
use async_trait::async_trait;
use chrono::{Duration as ChronoDuration, Utc};
use tempfile::TempDir;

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
    let total_edges = stress_scale(10_000, 1_000);
    let query_iters = stress_scale(200, 20);
    let tmp = TempDir::new()?;
    let now = Utc::now();
    let old_ts = (now - ChronoDuration::days(90)).to_rfc3339();
    let fresh_ts = (now - ChronoDuration::hours(2)).to_rfc3339();

    let mut edges = Vec::with_capacity(total_edges);
    let mut expected_invariants = 0usize;
    let mut expected_confounded = 0usize;

    for i in 0..total_edges {
        let is_inv = i % 50 == 0;
        let is_confounded = !is_inv && i % 10 == 0;
        let is_stale = !is_inv && !is_confounded && i % 5 == 0;
        if is_inv {
            expected_invariants += 1;
        }
        if is_confounded {
            expected_confounded += 1;
        }
        let edge_id = if is_inv {
            format!("inv-guard-{i:05}")
        } else {
            format!("edge-{i:05}")
        };
        let topic = match i % 4 {
            0 => "relay websocket backpressure reconnect",
            1 => "noema ratchet fencing epoch cipher",
            2 => "gpui viewport diff virtualized rendering",
            _ => "varlock secret proxy redaction scrub",
        };
        edges.push(CausalMemoryEdge {
            edge_id,
            symptom: format!("symptom #{i} on {topic}"),
            root_cause: format!("root cause #{i} in subsystem {}", i % 16),
            invariant: format!("invariant #{i}: enforce bounded {topic}"),
            verification: format!("verify #{i}"),
            blast_radius: "local".to_string(),
            utility_score: if is_stale { 0.30 } else { 0.85 },
            surprise_weight: 0.4,
            hit_count: (i % 7) as u32,
            prevented_failures: if is_inv { 3 } else { 0 },
            attribution_verdict: if is_confounded {
                AttributionVerdict::Confounded
            } else {
                AttributionVerdict::Attributed
            },
            created_at: old_ts.clone(),
            last_used_at: if is_stale {
                old_ts.clone()
            } else {
                fresh_ts.clone()
            },
            promoted_to_federated: false,
        });
    }

    let t_build = Instant::now();
    let mut store = CausalGraphStore::open(tmp.path())?;
    store.replace_edges(edges)?;
    let build_ms = t_build.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(store.list_edges().len(), total_edges);

    let queries = [
        "relay websocket backpressure",
        "noema ratchet fencing epoch",
        "gpui viewport diff",
        "varlock secret proxy",
    ];
    let t_query = Instant::now();
    let mut total_hits = 0usize;
    for q_idx in 0..query_iters {
        let q = queries[q_idx % queries.len()];
        let hits = store.recall_by_query(q, 20);
        assert!(
            !hits.is_empty(),
            "vacuous truth guard: recall_by_query must return matches for '{q}'"
        );
        for edge in &hits {
            assert_eq!(
                edge.attribution_verdict,
                AttributionVerdict::Attributed,
                "Confounded/NoEntry edge leaked into recall"
            );
        }
        total_hits += hits.len();
        black_box(&hits);
    }
    let query_ms = t_query.elapsed().as_secs_f64() * 1000.0;
    assert!(total_hits >= query_iters);

    let req = MemoryDecayRequest {
        half_life_days: DEFAULT_MEMORY_DECAY_HALF_LIFE_DAYS,
        prune_threshold: DEFAULT_MEMORY_DECAY_PRUNE_THRESHOLD,
        dry_run: true,
    };
    let t_decay_dry = Instant::now();
    let dry_report = store.run_decay_and_prune_at(&req, now)?;
    let decay_dry_ms = t_decay_dry.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(dry_report.evaluated_edges, total_edges);
    assert!(dry_report.pruned_edges >= expected_confounded);
    assert_eq!(dry_report.preserved_invariants, expected_invariants);

    let apply_req = MemoryDecayRequest {
        dry_run: false,
        ..req
    };
    let t_decay_apply = Instant::now();
    let apply_report = store.run_decay_and_prune_at(&apply_req, now)?;
    let decay_apply_ms = t_decay_apply.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(apply_report.evaluated_edges, total_edges);
    assert_eq!(apply_report.pruned_edges, dry_report.pruned_edges);
    let remaining_invariants = store
        .list_edges()
        .iter()
        .filter(|e| is_protected_invariant(e))
        .count();
    assert_eq!(remaining_invariants, expected_invariants);

    println!(
        "[STRESS][causal_memory_10k] mode={} edges={} build_ms={:.2} query_iters={} query_ms={:.2} query_ops_sec={:.1} decay_dry_ms={:.2} decay_apply_ms={:.2} pruned={} invariants={}",
        mode_label(),
        total_edges,
        build_ms,
        query_iters,
        query_ms,
        (query_iters as f64) / (query_ms / 1000.0).max(1e-6),
        decay_dry_ms,
        decay_apply_ms,
        apply_report.pruned_edges,
        remaining_invariants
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
    let root_cert =
        root_kp.issue_root_cert("locus-root-stress", 1, 1, &issued_at, &expires_at)?;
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
    let fake_openai = [ "sk", "-live-secret-token-9876543210abcdef" ].concat();
    let fake_gh = [ "ghp", "_0123456789abcdef0123456789abcdef" ].concat();
    let fake_home = [ "/Us", "ers/alice/project" ].concat();
    let mut secrets_map = BTreeMap::new();
    secrets_map.insert("OPENAI_KEY".to_string(), fake_openai.clone());
    secrets_map.insert("GH_TOKEN".to_string(), fake_gh.clone());
    let store = SecretStore::from_map(secrets_map, false);
    let proxy = VarlockProxy::new(VarlockProxyConfig::default(), store)?;
    let injected = vec![
        SecretValue::new("OPENAI_KEY".to_string(), fake_openai.clone()),
        SecretValue::new("GH_TOKEN".to_string(), fake_gh.clone()),
    ];

    let sample_body = format!(
        "user alice@example.com at {fake_home} leaked {fake_openai} and {fake_gh}"
    );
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
