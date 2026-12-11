use animus_core::evolution::ProposalStatus;
use animus_daemon::server::build_router;
use animus_daemon::DaemonState;
use animus_protocol::sidecar::{
    AnimusCockpitProjection, FrictionRecordResult, KillDateSweepReport, COCKPIT_EXTENSION_ID,
    DEFAULT_MIN_PREFIX_CACHE_RATIO,
};
use animus_protocol::{ChannelSpec, ProfileConfig};
use axum::body::{to_bytes, Body};
use axum::http::{Method, Request, StatusCode};
use chrono::Duration as ChronoDuration;
use chrono::Utc;
use serde_json::json;
use tempfile::tempdir;
use tower::ServiceExt;

fn test_daemon_state() -> (tempfile::TempDir, std::sync::Arc<DaemonState>) {
    let dir = tempdir().expect("tempdir");
    let spec = ChannelSpec::resolve_isolated(dir.path(), Some("dev"), None).expect("spec");
    let mut cfg = ProfileConfig::default();
    cfg.channel.mode = spec.channel;
    let state = DaemonState::new(spec, cfg, None).expect("daemon state");
    (dir, state)
}

fn authed_req(method: Method, uri: &str, token: &str, body: Body) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "127.0.0.1")
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(body)
        .expect("req")
}

#[tokio::test]
async fn daemon_cockpit_projects_friction_promotion_and_kill_date_sweep() {
    let (_dir, state) = test_daemon_state();
    let token = state.local_auth_token.clone();
    let app = build_router(state.clone());

    let resp = app
        .clone()
        .oneshot(authed_req(
            Method::GET,
            "/api/v1/cockpit",
            &token,
            Body::empty(),
        ))
        .await
        .expect("get cockpit");
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = to_bytes(resp.into_body(), usize::MAX).await.expect("body");
    let initial: AnimusCockpitProjection = serde_json::from_slice(&bytes).expect("parse cockpit");
    assert_eq!(
        initial.extension_manifest.extension_id,
        COCKPIT_EXTENSION_ID
    );
    assert!(initial.extension_manifest.zero_fork);
    assert!((initial.prefix_cache_gauge.threshold - DEFAULT_MIN_PREFIX_CACHE_RATIO).abs() < 1e-6);
    assert_eq!(initial.evolution_draft_queue.queued_count, 0);

    let friction_body = json!({
        "frictionKey": "gate:arch_check:god_file",
        "kind": "gate_failure",
        "sourceComponent": "arch-check",
        "summary": "file exceeded 750 LOC limit",
        "targetPath": "crates/animus-daemon/src/cockpit.rs"
    });

    let r1 = app
        .clone()
        .oneshot(authed_req(
            Method::POST,
            "/api/v1/cockpit/friction",
            &token,
            Body::from(friction_body.to_string()),
        ))
        .await
        .expect("post friction 1");
    assert_eq!(r1.status(), StatusCode::OK);
    let b1 = to_bytes(r1.into_body(), usize::MAX).await.expect("b1");
    let res1: FrictionRecordResult = serde_json::from_slice(&b1).expect("parse r1");
    assert_eq!(res1.occurrence_count, 1);
    assert!(!res1.promoted);
    assert!(res1.draft.is_none());

    let r2 = app
        .clone()
        .oneshot(authed_req(
            Method::POST,
            "/api/v1/cockpit/friction",
            &token,
            Body::from(friction_body.to_string()),
        ))
        .await
        .expect("post friction 2");
    assert_eq!(r2.status(), StatusCode::OK);
    let b2 = to_bytes(r2.into_body(), usize::MAX).await.expect("b2");
    let res2: FrictionRecordResult = serde_json::from_slice(&b2).expect("parse r2");
    assert_eq!(res2.occurrence_count, 2);
    assert!(res2.promoted);
    let draft = res2.draft.expect("auto-promoted draft");
    assert_eq!(draft.rule_sha256.len(), 64);

    let persisted = state
        .evolution
        .list_proposals(Some(ProposalStatus::Pending))
        .expect("list proposals");
    assert_eq!(persisted.len(), 1);
    assert!(persisted[0].proposal.kill_date > Utc::now());

    let pruned = state
        .evolution
        .polish_and_prune(Utc::now() + ChronoDuration::days(30))
        .expect("prune");
    assert_eq!(pruned.pruned_ids.len(), 1);

    let sweep_resp = app
        .clone()
        .oneshot(authed_req(
            Method::POST,
            "/api/v1/cockpit/sweep",
            &token,
            Body::empty(),
        ))
        .await
        .expect("post sweep");
    assert_eq!(sweep_resp.status(), StatusCode::OK);
    let bs = to_bytes(sweep_resp.into_body(), usize::MAX)
        .await
        .expect("bs");
    let sweep: KillDateSweepReport = serde_json::from_slice(&bs).expect("parse sweep");
    assert_eq!(sweep.active_draft_count, 1);

    let after_resp = app
        .oneshot(authed_req(
            Method::GET,
            "/api/v1/cockpit",
            &token,
            Body::empty(),
        ))
        .await
        .expect("get cockpit after");
    let ba = to_bytes(after_resp.into_body(), usize::MAX)
        .await
        .expect("ba");
    let after: AnimusCockpitProjection = serde_json::from_slice(&ba).expect("parse after");
    assert_eq!(after.evolution_draft_queue.queued_count, 1);
    assert_eq!(after.flywheel.auto_promoted_drafts, 1);
    assert!(after.flywheel.last_sweep_at_ms.is_some());
}
