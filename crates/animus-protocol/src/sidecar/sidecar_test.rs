use super::*;

fn must_ok<T, E: std::fmt::Debug>(res: Result<T, E>, ctx: &str) -> T {
    res.unwrap_or_else(|e| panic!("{ctx}: {e:?}"))
}

fn fp(model: &str, effort: &str, tools: &str, prefix: &str) -> PrefixFingerprint {
    PrefixFingerprint {
        model: Some(model.to_string()),
        effort: Some(effort.to_string()),
        tool_set_hash: Some(tools.to_string()),
        prompt_prefix_hash: Some(prefix.to_string()),
    }
}

#[test]
fn normalize_write_path_handles_canonical_and_rejects_invalid() {
    assert_eq!(
        normalize_write_path("crates/foo/src/lib.rs").as_deref(),
        Some("crates/foo/src/lib.rs")
    );
    assert_eq!(normalize_write_path("/").as_deref(), Some("/"));
    assert_eq!(
        normalize_write_path("./crates//foo///bar").as_deref(),
        Some("crates/foo/bar")
    );
    assert_eq!(
        normalize_write_path("crates\\foo\\bar\\baz.rs").as_deref(),
        Some("crates/foo/bar/baz.rs")
    );
    for invalid in [
        "",
        "   ",
        "..",
        "../secret",
        "crates/../etc/passwd",
        "crates/foo/..",
        "\0",
        "crates/foo\0bar",
    ] {
        assert!(
            normalize_write_path(invalid).is_none(),
            "expected None for {invalid:?}"
        );
    }
}

#[test]
fn write_paths_overlap_respects_directory_boundaries() {
    assert!(write_paths_overlap("crates/foo", "crates/foo"));
    assert!(write_paths_overlap("crates/foo", "crates/foo/src/lib.rs"));
    assert!(write_paths_overlap("crates/foo/src/lib.rs", "crates/foo"));
    assert!(!write_paths_overlap("crates/foo", "crates/foobar"));
    assert!(!write_paths_overlap("crates/foobar", "crates/foo"));
    assert!(write_paths_overlap("/", "/crates/foo"));
    assert!(write_paths_overlap("/crates/foo", "/"));
    assert!(write_paths_overlap("/", "/"));
}

#[test]
fn write_domain_arbiter_enforces_conflicts_fencing_and_ttl() {
    let mut arbiter = WriteDomainArbiter::new();
    let p_foo = vec!["crates/foo".to_string()];
    let lease_a = must_ok(
        arbiter.acquire("agent-a", &p_foo, 1_000, 5_000),
        "acquire a",
    );
    assert_eq!(lease_a.fence_token, 1);

    for bad in ["crates/foo", "crates/foo/src/lib.rs", "crates"] {
        let Err(conflict) = arbiter.acquire("agent-b", &[bad.to_string()], 1_500, 5_000) else {
            panic!("expected conflict for {bad}");
        };
        assert_eq!(conflict.conflicting_owner, "agent-a");
        assert_eq!(conflict.conflicting_path, "crates/foo");
        assert_eq!(conflict.conflicting_fence_token, lease_a.fence_token);
    }

    let lease_b = must_ok(
        arbiter.acquire("agent-b", &["crates/foobar".to_string()], 1_600, 5_000),
        "disjoint sibling",
    );
    assert!(lease_b.fence_token > lease_a.fence_token);

    let upgraded = must_ok(
        arbiter.acquire("agent-a", &p_foo, 2_000, 5_000),
        "re-acquire a",
    );
    assert!(upgraded.fence_token > lease_b.fence_token);

    assert!(arbiter
        .renew("agent-a", upgraded.fence_token + 1, 3_000, 5_000)
        .is_err());
    let renewed = must_ok(
        arbiter.renew("agent-a", upgraded.fence_token, 3_000, 5_000),
        "valid renew",
    );
    assert_eq!(renewed.expires_at_ms, 8_000);

    assert!(!arbiter.release("agent-a", Some(upgraded.fence_token + 1)));
    assert!(arbiter.release("agent-a", Some(upgraded.fence_token)));

    let lease_c = must_ok(
        arbiter.acquire("agent-c", &p_foo, 3_100, 1_000),
        "acquire after release",
    );
    assert!(arbiter.acquire("agent-d", &p_foo, 4_099, 1_000).is_err());
    let lease_d = must_ok(
        arbiter.acquire("agent-d", &p_foo, 4_100, 1_000),
        "acquire after ttl",
    );
    assert!(lease_d.fence_token > lease_c.fence_token);
}

#[test]
fn prefix_stability_guard_detects_all_drifts_and_enforces_95_percent_ratio() {
    let base = fp("gemini-4-neon", "high", "tools-v1", "sha256:p1");
    let mut guard = PrefixStabilityGuard::new();
    for _ in 0..20 {
        let st = must_ok(
            guard.evaluate_turn("s-ok", &base, DEFAULT_MIN_PREFIX_CACHE_RATIO),
            "stable turn",
        );
        assert!((st.cache_hit_ratio - 1.0).abs() < f64::EPSILON);
    }

    let drift_cases = [
        (
            fp("gemini-3", "high", "tools-v1", "sha256:p1"),
            PrefixDriftKind::ModelDrift,
            DENY_MODEL_DRIFT,
        ),
        (
            fp("gemini-4-neon", "low", "tools-v1", "sha256:p1"),
            PrefixDriftKind::EffortDrift,
            DENY_EFFORT_DRIFT,
        ),
        (
            fp("gemini-4-neon", "high", "tools-v2", "sha256:p1"),
            PrefixDriftKind::ToolSetDrift,
            DENY_TOOL_DRIFT,
        ),
        (
            fp("gemini-4-neon", "high", "tools-v1", "sha256:p2"),
            PrefixDriftKind::PrefixHashDrift,
            DENY_CACHE_PREFIX_DRIFT,
        ),
    ];
    for (idx, (obs, expected_kind, expected_code)) in drift_cases.into_iter().enumerate() {
        let sid = format!("s-drift-{idx}");
        let _ = must_ok(
            guard.evaluate_turn(&sid, &base, DEFAULT_MIN_PREFIX_CACHE_RATIO),
            "pin",
        );
        let Err(err) = guard.evaluate_turn(&sid, &obs, DEFAULT_MIN_PREFIX_CACHE_RATIO) else {
            panic!("expected drift {expected_code}");
        };
        let (kind, _, status) = *err;
        assert_eq!(kind, expected_kind);
        assert_eq!(kind.deny_code(), expected_code);
        assert_eq!(status.drift, Some(expected_kind));
    }

    let mut breach = PrefixStabilityGuard::new();
    for _ in 0..8 {
        let _ = must_ok(breach.evaluate_turn("s-breach", &base, 0.95), "stable");
    }
    let bad = fp("gemini-4-neon", "high", "tools-v1", "sha256:bad");
    assert!(breach.evaluate_turn("s-breach", &bad, 0.95).is_err());
    let Err(err) = breach.evaluate_turn("s-breach", &base, 0.95) else {
        panic!("expected ratio breach at 9/10");
    };
    let (kind, _, st) = *err;
    assert_eq!(kind, PrefixDriftKind::RatioBreach);
    assert_eq!(kind.deny_code(), DENY_PREFIX_RATIO_BREACH);
    assert!(st.cache_hit_ratio < 0.95);

    let mut healthy = PrefixStabilityGuard::new();
    for _ in 0..19 {
        let _ = must_ok(healthy.evaluate_turn("s-hi", &base, 0.95), "stable");
    }
    assert!(healthy.evaluate_turn("s-hi", &bad, 0.95).is_err());
    let st = must_ok(healthy.evaluate_turn("s-hi", &base, 0.95), "20/21 >= 0.95");
    assert!(st.cache_hit_ratio >= 0.95);
}

#[test]
fn secret_spi_debug_redacts_and_sidecar_wire_is_backward_compatible() {
    let raw = ["tok", "synthetic_998877"].join("_");
    let req = SecretSpiRequest {
        alias: Some("cordis_key".to_string()),
        raw_value: Some(raw.clone()),
        text: Some(format!("bearer {raw}")),
        payload: Some(serde_json::json!({ "secret": raw })),
        direction: Some("outbound".to_string()),
    };
    let dbg = format!("{req:?}");
    assert!(dbg.contains("[REDACTED]"));
    assert!(!dbg.contains(&raw));

    assert!(is_valid_secret_alias("cordis.api_key-1"));
    assert!(!is_valid_secret_alias(""));
    assert!(!is_valid_secret_alias("bad alias"));
    assert!(!is_valid_secret_alias("bad/alias"));
    assert!(!is_valid_secret_alias(&"a".repeat(65)));

    let legacy_req: SidecarRequest = must_ok(
        serde_json::from_str(r#"{"model":"gemini-4-neon","worker_id":"w1"}"#),
        "legacy request",
    );
    assert!(legacy_req.op.is_none());
    let legacy_resp = SidecarResponse::allow(false, 0, None);
    let wire = must_ok(serde_json::to_string(&legacy_resp), "serialize resp");
    assert!(!wire.contains("lock_result"));
    assert!(!wire.contains("prefix_status"));
}
