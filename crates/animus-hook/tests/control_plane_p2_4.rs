use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use animus_hook::{
    serve_uds_with_control_plane, SidecarControlPlane, SidecarPolicyConfig, UdsServerConfig,
    UdsSidecarClient, DENY_DRAFT_EXPIRED, DENY_WRITE_DOMAIN_CONFLICT,
};
use animus_protocol::sidecar::{
    ControlPlaneOp, DraftKind, DraftStatus, FrictionEvent, FrictionEvolutionEngine, FrictionKind,
    PrefixGaugeState, SidecarRequest, COCKPIT_EXTENSION_ID,
};
use serde_json::json;

#[test]
fn friction_engine_promotes_on_second_occurrence_and_sweeps_kill_date() {
    let mut engine = FrictionEvolutionEngine::with_config(2, 10_000);
    let ev = FrictionEvent {
        friction_key: Some("gate:rust_l1:unwrap".to_string()),
        kind: FrictionKind::GateFailure,
        source_component: "check-rust-l1".to_string(),
        summary: "production unwrap detected".to_string(),
        target_path: Some("crates/animus-hook/src/control_plane.rs".to_string()),
        evidence_hash: Some("ev-hash-1".to_string()),
        observed_at_ms: Some(1_000),
        session_id: Some("sess-1".to_string()),
        worker_id: Some("w-1".to_string()),
    };

    let r1 = engine.record_friction(ev.clone(), 1_000);
    assert_eq!(r1.occurrence_count, 1);
    assert!(!r1.promoted);
    assert!(r1.draft.is_none());

    let mut ev2 = ev.clone();
    ev2.evidence_hash = Some("ev-hash-2".to_string());
    let r2 = engine.record_friction(ev2, 2_000);
    assert_eq!(r2.occurrence_count, 2);
    assert!(r2.promoted);
    let draft = r2.draft.expect("second friction event must auto-promote");
    assert_eq!(draft.status, DraftStatus::Queued);
    assert_eq!(draft.kind, DraftKind::GuardrailRule);
    assert_eq!(draft.rule_sha256.len(), 64);
    assert_eq!(draft.kill_date_ms, 11_000);
    assert_eq!(draft.evidence_hashes.len(), 2);

    let r3 = engine.record_friction(ev, 3_000);
    assert_eq!(r3.occurrence_count, 3);
    assert!(!r3.promoted);
    assert_eq!(engine.drafts().len(), 1);

    let before_sweep = engine.sweep_kill_dates(10_999);
    assert!(before_sweep.pruned_draft_ids.is_empty());
    assert_eq!(before_sweep.retained_draft_ids.len(), 1);

    let after_sweep = engine.sweep_kill_dates(11_000);
    assert_eq!(after_sweep.expired_draft_ids, vec![draft.draft_id.clone()]);
    assert_eq!(after_sweep.pruned_draft_ids, vec![draft.draft_id.clone()]);
    assert_eq!(after_sweep.active_draft_count, 0);
}

#[test]
fn decide_draft_rejects_and_prunes_expired_draft_fail_closed() {
    let mut plane =
        SidecarControlPlane::new(SidecarPolicyConfig::default()).with_evolution_config(2, 500);
    let ev = FrictionEvent {
        friction_key: Some("policy:ban_carbon".to_string()),
        kind: FrictionKind::PolicyDeny,
        source_component: "policy_guard".to_string(),
        summary: "banned model requested".to_string(),
        target_path: Some("policies/model.toml".to_string()),
        evidence_hash: None,
        observed_at_ms: Some(1_000),
        session_id: None,
        worker_id: None,
    };
    let _ = plane.evaluate_request(SidecarRequest {
        op: Some(ControlPlaneOp::FrictionRecord),
        friction: Some(ev.clone()),
        ..SidecarRequest::default()
    });
    let r2 = plane.evaluate_request(SidecarRequest {
        op: Some(ControlPlaneOp::FrictionRecord),
        friction: Some(ev),
        ..SidecarRequest::default()
    });
    let draft_id = r2
        .friction_result
        .and_then(|f| f.draft)
        .expect("promoted draft")
        .draft_id;

    let decide = plane.evaluate_request(SidecarRequest {
        op: Some(ControlPlaneOp::EvolutionDecide),
        draft_id: Some(draft_id),
        approve: Some(true),
        ..SidecarRequest::default()
    });
    assert_eq!(decide.decision, "deny");
    assert_eq!(decide.code.as_deref(), Some(DENY_DRAFT_EXPIRED));
}

#[test]
fn uds_sidecar_auto_promotes_repeated_conflicts_and_projects_cockpit() {
    let dir = tempfile::Builder::new()
        .prefix("ah-p24-")
        .tempdir_in("/tmp")
        .expect("tempdir");
    let sock = dir.path().join("p24.sock");
    let cfg = UdsServerConfig::default();
    let plane = Arc::new(Mutex::new(SidecarControlPlane::new(cfg.policy.clone())));
    let shutdown = Arc::new(AtomicBool::new(false));
    let sock_srv = sock.clone();
    let plane_srv = Arc::clone(&plane);
    let stop_srv = Arc::clone(&shutdown);
    let handle = thread::spawn(move || {
        let _ = serve_uds_with_control_plane(&sock_srv, cfg, plane_srv, stop_srv);
    });

    let mut client = None;
    for _ in 0..50 {
        if let Ok(c) = UdsSidecarClient::connect(&sock, Duration::from_millis(500), 256 * 1024) {
            client = Some(c);
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    let mut client = client.expect("connect uds sidecar");

    let acq = client
        .evaluate(&json!({
            "op": "lock_acquire",
            "worker_id": "worker-a",
            "write_paths": ["crates/animus-protocol/src/sidecar/evolution.rs"],
            "lock_ttl_ms": 60000
        }))
        .expect("acquire");
    assert_eq!(acq.decision, "allow");

    for attempt in 1..=2 {
        let conflict = client
            .evaluate(&json!({
                "op": "lock_acquire",
                "worker_id": "worker-b",
                "write_paths": ["crates/animus-protocol/src/sidecar/evolution.rs"]
            }))
            .expect("conflict");
        assert_eq!(conflict.decision, "deny");
        assert_eq!(conflict.code.as_deref(), Some(DENY_WRITE_DOMAIN_CONFLICT));
        let fr = conflict.friction_result.expect("auto friction result");
        assert_eq!(fr.occurrence_count, attempt);
        assert_eq!(fr.promoted, attempt == 2);
    }

    let pin = client
        .evaluate(&json!({
            "op": "prefix_pin",
            "session_id": "sess-cockpit",
            "model": "gemini-4-neon",
            "effort": "high",
            "prompt_prefix_hash": "sha256-base"
        }))
        .expect("pin");
    assert_eq!(pin.decision, "allow");

    let drift = client
        .evaluate(&json!({
            "op": "prefix_check",
            "session_id": "sess-cockpit",
            "model": "gemini-4-neon",
            "effort": "low",
            "prompt_prefix_hash": "sha256-base"
        }))
        .expect("drift");
    assert_eq!(drift.decision, "deny");

    let snap = client
        .evaluate(&json!({ "op": "cockpit_snapshot" }))
        .expect("cockpit snapshot");
    assert_eq!(snap.decision, "allow");
    let cockpit = snap.cockpit.expect("cockpit projection");
    assert_eq!(
        cockpit.extension_manifest.extension_id,
        COCKPIT_EXTENSION_ID
    );
    assert!(cockpit.extension_manifest.zero_fork);
    assert_eq!(cockpit.write_domain_locks.active_count, 1);
    assert_eq!(cockpit.write_domain_locks.conflict_count, 2);
    assert_eq!(cockpit.prefix_cache_gauge.state, PrefixGaugeState::Breach);
    assert!(cockpit.guardrail_receipts.len() >= 3);
    assert_eq!(cockpit.evolution_draft_queue.queued_count, 1);
    assert_eq!(cockpit.flywheel.auto_promoted_drafts, 1);

    let sweep = client
        .evaluate(&json!({ "op": "evolution_sweep" }))
        .expect("sweep");
    assert_eq!(sweep.decision, "allow");
    assert_eq!(
        sweep.sweep_report.expect("sweep report").active_draft_count,
        1
    );

    shutdown.store(true, Ordering::Release);
    let _ = handle.join();
}
