#![forbid(unsafe_code)]

use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Barrier};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use animus_hook::uds_server::{
    serve_uds_with_shutdown, UdsServerConfig, UdsSidecarClient, MAX_UDS_FRAME_BYTES,
};
use animus_protocol::sidecar::{
    SidecarPolicyConfig, DENY_CACHE_PREFIX_DRIFT, DENY_EFFORT_DRIFT, DENY_LOCK_NOT_HELD,
    DENY_MODEL_DRIFT, DENY_PREFIX_RATIO_BREACH, DENY_TOOL_DRIFT, DENY_WRITE_DOMAIN_CONFLICT,
};
use serde_json::json;
use tempfile::TempDir;

struct RunningControlPlane {
    _temp_dir: TempDir,
    socket_path: PathBuf,
    shutdown: Arc<AtomicBool>,
    handle: Option<JoinHandle<Result<(), String>>>,
}

impl RunningControlPlane {
    fn start(policy: SidecarPolicyConfig) -> Self {
        let temp_dir = tempfile::Builder::new()
            .prefix("ah-p23-")
            .tempdir_in("/tmp")
            .unwrap_or_else(|e| panic!("tempdir failed: {e}"));
        let socket_path = temp_dir.path().join("control.sock");
        let shutdown = Arc::new(AtomicBool::new(false));
        let s_down = Arc::clone(&shutdown);
        let s_path = socket_path.clone();
        let cfg = UdsServerConfig {
            policy,
            ..UdsServerConfig::default()
        };
        let handle = thread::spawn(move || serve_uds_with_shutdown(&s_path, cfg, s_down));
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if socket_path.exists() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        assert!(socket_path.exists(), "socket did not appear");
        Self {
            _temp_dir: temp_dir,
            socket_path,
            shutdown,
            handle: Some(handle),
        }
    }

    fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    fn stop(mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        let _ = UnixStream::connect(&self.socket_path);
        if let Some(h) = self.handle.take() {
            match h.join() {
                Ok(Ok(())) => {}
                Ok(Err(e)) => panic!("server error: {e}"),
                Err(_) => panic!("server thread panicked"),
            }
        }
    }
}

impl Drop for RunningControlPlane {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        let _ = UnixStream::connect(&self.socket_path);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

#[test]
fn concurrent_write_domain_lock_arbitration_100_percent_conflict_rejection() {
    let sidecar = RunningControlPlane::start(SidecarPolicyConfig::default());
    let sock = sidecar.socket_path().to_path_buf();
    let barrier = Arc::new(Barrier::new(10));
    let overlapping = [
        "crates/animus-hook/src/lib.rs",
        "crates/animus-hook/src",
        "crates/animus-hook",
        "crates/animus-hook/src/lib.rs",
        "./crates/animus-hook/src/lib.rs",
        "crates/animus-hook/src/./lib.rs",
        "crates/animus-hook/src",
        "crates/animus-hook",
        "crates/animus-hook/src/lib.rs",
        "crates/animus-hook/src",
    ];

    let mut handles = Vec::new();
    for (idx, raw_path) in overlapping.iter().enumerate() {
        let s = sock.clone();
        let b = Arc::clone(&barrier);
        let path = (*raw_path).to_string();
        handles.push(thread::spawn(move || {
            let mut client =
                UdsSidecarClient::connect(&s, Duration::from_millis(500), MAX_UDS_FRAME_BYTES)
                    .unwrap_or_else(|e| panic!("worker {idx} connect: {e}"));
            b.wait();
            client
                .evaluate(&json!({
                    "op": "lock_acquire",
                    "worker_id": format!("worker-{idx}"),
                    "write_paths": [path],
                    "lock_ttl_ms": 15000
                }))
                .unwrap_or_else(|e| panic!("worker {idx} eval: {e}"))
        }));
    }

    let mut winners: Vec<(usize, u64)> = Vec::new();
    let mut conflicts = 0usize;
    for (idx, h) in handles.into_iter().enumerate() {
        let resp = h.join().unwrap_or_else(|_| panic!("worker {idx} panicked"));
        if resp.decision == "allow" {
            let lr = resp
                .lock_result
                .unwrap_or_else(|| panic!("missing lock_result on allow"));
            assert!(lr.granted);
            let token = lr.fence_token.unwrap_or(0);
            assert!(token >= 1);
            winners.push((idx, token));
        } else {
            assert_eq!(resp.code.as_deref(), Some(DENY_WRITE_DOMAIN_CONFLICT));
            conflicts += 1;
        }
    }
    assert_eq!(winners.len(), 1, "expected exactly 1 lock winner");
    assert_eq!(
        conflicts, 9,
        "expected 100% conflict rejection for 9 losers"
    );

    let (win_idx, win_token) = winners[0];
    let mut client = UdsSidecarClient::connect(
        sidecar.socket_path(),
        Duration::from_millis(500),
        MAX_UDS_FRAME_BYTES,
    )
    .unwrap_or_else(|e| panic!("client connect: {e}"));

    let disjoint = client
        .evaluate(&json!({
            "op": "lock_acquire",
            "worker_id": "worker-disjoint",
            "write_paths": ["crates/animus-protocol/src/lib.rs"]
        }))
        .unwrap_or_else(|e| panic!("disjoint acquire: {e}"));
    assert_eq!(disjoint.decision, "allow");

    let bad_renew = client
        .evaluate(&json!({
            "op": "lock_renew",
            "worker_id": format!("worker-{win_idx}"),
            "fence_token": win_token + 99
        }))
        .unwrap_or_else(|e| panic!("bad renew: {e}"));
    assert_eq!(bad_renew.decision, "deny");
    assert_eq!(bad_renew.code.as_deref(), Some(DENY_LOCK_NOT_HELD));

    let good_renew = client
        .evaluate(&json!({
            "op": "lock_renew",
            "worker_id": format!("worker-{win_idx}"),
            "fence_token": win_token,
            "lock_ttl_ms": 20000
        }))
        .unwrap_or_else(|e| panic!("good renew: {e}"));
    assert_eq!(good_renew.decision, "allow");

    let released = client
        .evaluate(&json!({
            "op": "lock_release",
            "worker_id": format!("worker-{win_idx}"),
            "fence_token": win_token
        }))
        .unwrap_or_else(|e| panic!("release: {e}"));
    assert_eq!(released.decision, "allow");

    let next_acquire = client
        .evaluate(&json!({
            "op": "lock_acquire",
            "worker_id": "worker-next",
            "write_paths": ["crates/animus-hook/src/lib.rs"]
        }))
        .unwrap_or_else(|e| panic!("next acquire: {e}"));
    assert_eq!(next_acquire.decision, "allow");

    sidecar.stop();
}

#[test]
fn prefix_cache_stability_guard_detects_model_effort_tool_and_prefix_drift() {
    let sidecar = RunningControlPlane::start(SidecarPolicyConfig::default());
    let mut client = UdsSidecarClient::connect(
        sidecar.socket_path(),
        Duration::from_millis(500),
        MAX_UDS_FRAME_BYTES,
    )
    .unwrap_or_else(|e| panic!("connect: {e}"));

    for _ in 0..19 {
        let r = client
            .evaluate(&json!({
                "session_id": "sess-p23",
                "model": "gemini-4-neon",
                "effort": "high",
                "tool_set_hash": "tools-v1",
                "prompt_prefix_hash": "sha256:aaa"
            }))
            .unwrap_or_else(|e| panic!("stable turn: {e}"));
        assert_eq!(r.decision, "allow");
        let ps = r
            .prefix_status
            .unwrap_or_else(|| panic!("missing prefix_status"));
        assert!((ps.cache_hit_ratio - 1.0).abs() < f64::EPSILON);
    }

    let drift_cases = [
        (
            json!({"session_id": "sess-p23", "model": "gemini-3", "effort": "high", "tool_set_hash": "tools-v1", "prompt_prefix_hash": "sha256:aaa"}),
            DENY_MODEL_DRIFT,
        ),
        (
            json!({"session_id": "sess-p23", "model": "gemini-4-neon", "effort": "low", "tool_set_hash": "tools-v1", "prompt_prefix_hash": "sha256:aaa"}),
            DENY_EFFORT_DRIFT,
        ),
        (
            json!({"session_id": "sess-p23", "model": "gemini-4-neon", "effort": "high", "tool_set_hash": "tools-v2", "prompt_prefix_hash": "sha256:aaa"}),
            DENY_TOOL_DRIFT,
        ),
        (
            json!({"session_id": "sess-p23", "model": "gemini-4-neon", "effort": "high", "tool_set_hash": "tools-v1", "prompt_prefix_hash": "sha256:bbb"}),
            DENY_CACHE_PREFIX_DRIFT,
        ),
    ];
    for (req, expected_code) in drift_cases {
        let r = client
            .evaluate(&req)
            .unwrap_or_else(|e| panic!("drift req: {e}"));
        assert_eq!(r.decision, "deny");
        assert_eq!(r.code.as_deref(), Some(expected_code));
    }

    let breach = client
        .evaluate(&json!({
            "session_id": "sess-p23",
            "model": "gemini-4-neon",
            "effort": "high",
            "tool_set_hash": "tools-v1",
            "prompt_prefix_hash": "sha256:aaa"
        }))
        .unwrap_or_else(|e| panic!("ratio breach check: {e}"));
    assert_eq!(breach.decision, "deny");
    assert_eq!(breach.code.as_deref(), Some(DENY_PREFIX_RATIO_BREACH));

    sidecar.stop();
}

#[test]
fn dual_memory_and_secret_provider_spi_zero_leaks_bidirectional() {
    let sidecar = RunningControlPlane::start(SidecarPolicyConfig::default());
    let mut client = UdsSidecarClient::connect(
        sidecar.socket_path(),
        Duration::from_millis(500),
        MAX_UDS_FRAME_BYTES,
    )
    .unwrap_or_else(|e| panic!("connect: {e}"));

    let custom_secret = format!("{}{}", "crd_", "synthetic_9988776655443322");
    let openai_key = format!("{}{}", "sk-", "test00000000000000000000");
    let private_ip = "10.42.0.7";

    let reg = client
        .evaluate(&json!({
            "op": "secret_register",
            "secret": { "alias": "cordis_api_key", "raw_value": custom_secret }
        }))
        .unwrap_or_else(|e| panic!("register: {e}"));
    assert_eq!(reg.decision, "allow");
    let reg_wire = serde_json::to_string(&reg).unwrap_or_else(|e| panic!("ser: {e}"));
    assert!(!reg_wire.contains(&custom_secret));
    assert!(reg_wire.contains("@secret:cordis_api_key"));

    let put = client
        .evaluate(&json!({
            "op": "memory_put_state",
            "memory": {
                "namespace": "cordis",
                "key": "session_ctx",
                "value": { "note": format!("use {custom_secret} and {openai_key} on {private_ip}") }
            }
        }))
        .unwrap_or_else(|e| panic!("put_state: {e}"));
    assert_eq!(put.decision, "allow");
    assert!(put.redacted);
    let put_wire = serde_json::to_string(&put).unwrap_or_else(|e| panic!("ser: {e}"));
    for forbidden in [custom_secret.as_str(), openai_key.as_str(), private_ip] {
        assert!(
            !put_wire.contains(forbidden),
            "put_state leaked {forbidden}"
        );
    }

    let got = client
        .evaluate(&json!({
            "op": "memory_get_state",
            "memory": { "namespace": "cordis", "key": "session_ctx" }
        }))
        .unwrap_or_else(|e| panic!("get_state: {e}"));
    assert_eq!(got.decision, "allow");
    let got_wire = serde_json::to_string(&got).unwrap_or_else(|e| panic!("ser: {e}"));
    for forbidden in [custom_secret.as_str(), openai_key.as_str(), private_ip] {
        assert!(
            !got_wire.contains(forbidden),
            "get_state leaked {forbidden}"
        );
    }
    assert!(got_wire.contains("@secret:cordis_api_key"));

    let fact = client
        .evaluate(&json!({
            "op": "memory_append_fact",
            "memory": {
                "namespace": "cordis",
                "tags": ["audit"],
                "content": format!("observed {custom_secret} at {private_ip}")
            }
        }))
        .unwrap_or_else(|e| panic!("append_fact: {e}"));
    assert_eq!(fact.decision, "allow");
    assert!(fact.redacted);

    let queried = client
        .evaluate(&json!({
            "op": "memory_query_facts",
            "memory": { "namespace": "cordis", "query": "observed", "limit": 10 }
        }))
        .unwrap_or_else(|e| panic!("query_facts: {e}"));
    assert_eq!(queried.decision, "allow");
    let q_wire = serde_json::to_string(&queried).unwrap_or_else(|e| panic!("ser: {e}"));
    for forbidden in [custom_secret.as_str(), openai_key.as_str(), private_ip] {
        assert!(
            !q_wire.contains(forbidden),
            "query_facts leaked {forbidden}"
        );
    }

    let scrub = client
        .evaluate(&json!({
            "op": "secret_scrub",
            "secret": { "text": format!("leak {custom_secret} {openai_key}"), "direction": "outbound" }
        }))
        .unwrap_or_else(|e| panic!("scrub: {e}"));
    assert_eq!(scrub.decision, "allow");
    assert!(scrub.redacted);
    let scrub_wire = serde_json::to_string(&scrub).unwrap_or_else(|e| panic!("ser: {e}"));
    assert!(!scrub_wire.contains(&custom_secret));
    assert!(!scrub_wire.contains(&openai_key));

    let aliases = client
        .evaluate(&json!({ "op": "secret_list_aliases" }))
        .unwrap_or_else(|e| panic!("list aliases: {e}"));
    let sr = aliases
        .secret_result
        .unwrap_or_else(|| panic!("missing secret_result"));
    assert_eq!(sr.aliases, vec!["cordis_api_key".to_string()]);

    sidecar.stop();
}

#[test]
fn control_plane_uds_p50_latency_under_200us() {
    let sidecar = RunningControlPlane::start(SidecarPolicyConfig::default());
    let mut client = UdsSidecarClient::connect(
        sidecar.socket_path(),
        Duration::from_millis(500),
        MAX_UDS_FRAME_BYTES,
    )
    .unwrap_or_else(|e| panic!("connect: {e}"));

    let req = json!({
        "session_id": "bench-sess",
        "model": "gemini-4-neon",
        "effort": "high",
        "tool_set_hash": "tools-v1",
        "prompt_prefix_hash": "sha256:bench",
        "worker_id": "worker-bench",
        "write_paths": ["crates/animus-hook/src/bench.rs"],
        "payload": { "action": "verify", "ok": true }
    });

    for _ in 0..20 {
        let r = client
            .evaluate(&req)
            .unwrap_or_else(|e| panic!("warmup: {e}"));
        assert_eq!(r.decision, "allow");
    }

    const SAMPLES: usize = 200;
    let mut times_us = Vec::with_capacity(SAMPLES);
    for _ in 0..SAMPLES {
        let t0 = Instant::now();
        let r = client
            .evaluate(&req)
            .unwrap_or_else(|e| panic!("sample: {e}"));
        let dt = t0.elapsed().as_micros() as u64;
        assert_eq!(r.decision, "allow");
        times_us.push(dt);
    }
    times_us.sort_unstable();
    let p50_us = times_us[SAMPLES / 2];
    let p95_us = times_us[(SAMPLES * 95) / 100];
    eprintln!("P2_3_CONTROL_PLANE_BENCH p50_us={p50_us} p95_us={p95_us} samples={SAMPLES}");
    assert!(p50_us <= 200, "p50_us={p50_us} exceeded 200us budget");

    sidecar.stop();
}
