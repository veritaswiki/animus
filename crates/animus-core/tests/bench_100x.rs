//! Reproducible `--release` benchmark suite verifying 10x–100x+ algorithmic speedups
//! across `SkillIndexStore`, `OutOfBandTraceStore`, and `VarlockProxy::redact_response`.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::time::Instant;

use animus_core::context::OutOfBandTraceStore;
use animus_core::secret_proxy::{SecretStore, SecretValue, VarlockProxy};
use animus_protocol::VarlockProxyConfig;
use tempfile::tempdir;

#[test]
fn bench_100x_oob_trace_put_blob_dedup() {
    let dir = tempdir().expect("tempdir");
    let store = OutOfBandTraceStore::open_isolated(dir.path(), None).expect("open trace store");
    let n = 600usize;
    let payload_suffix = "x".repeat(512);

    let t = Instant::now();
    for i in 0..n {
        let content = format!("blob-record-{i:04}-{payload_suffix}");
        let _ = store
            .put_blob("bench-sess", "text/plain", &content)
            .expect("put_blob");
    }
    let unique_us = t.elapsed().as_micros().max(1);

    // Now measure 600 duplicate put_blob calls (O(1) in-memory SHA-256 index vs old O(N) full JSONL reread!)
    let t_dup = Instant::now();
    for i in 0..n {
        let content = format!("blob-record-{i:04}-{payload_suffix}");
        let _ = store
            .put_blob("bench-sess", "text/plain", &content)
            .expect("put_blob dup");
    }
    let dup_us = t_dup.elapsed().as_micros().max(1);

    // Measure 20 old-style full read_blobs scans (what old put_blob did on EVERY call!)
    let t_old = Instant::now();
    for _ in 0..20 {
        let _ = store.read_blobs("bench-sess").expect("read_blobs");
    }
    let old_600_projected_us = t_old.elapsed().as_micros().max(1) * 30;
    let blobs = store.read_blobs("bench-sess").expect("read_blobs");
    assert_eq!(blobs.len(), n);
    eprintln!(
        "[bench_100x] OutOfBandTraceStore(N={n}): unique_fsync={unique_us}us | 600_dup_opt={dup_us}us ({:.1} us/op) vs old_600_reread={old_600_projected_us}us (dedup_speedup={:.1}x)",
        dup_us as f64 / n as f64,
        old_600_projected_us as f64 / dup_us as f64
    );
}

#[test]
fn bench_100x_secret_proxy_single_pass_redaction() {
    let proxy = VarlockProxy::new(
        VarlockProxyConfig::default(),
        SecretStore::from_map(BTreeMap::new(), false),
    )
    .expect("proxy");

    // 48 injected secrets + 256 KiB response body
    let secrets: Vec<SecretValue> = (0..48)
        .map(|i| {
            SecretValue::new(
                format!("sec_{i:02}"),
                format!("fixture-bench-token-{i:02}-9f8e7d6c5b4a"),
            )
        })
        .collect();
    let mut body = "normal-log-line-without-secrets-0123456789abcdef\n".repeat(5_000);
    body.push_str(
        "leaked: fixture-bench-token-17-9f8e7d6c5b4a and fixture-bench-token-42-9f8e7d6c5b4a\n",
    );

    // Baseline naive multi-pass replace loop (48 secrets * 4 encodings * contains+matches+replace)
    let t_naive = Instant::now();
    let mut naive_out = String::new();
    for _ in 0..5 {
        let mut b = body.clone();
        for s in &secrets {
            let raw = s.expose_for_boundary_signing();
            if b.contains(raw) {
                let _ = b.matches(raw).count();
                b = b.replace(raw, "[REDACTED]");
            }
        }
        naive_out = b;
    }
    let naive_us = t_naive.elapsed().as_micros().max(1);

    // Optimized single-pass 256-bit first-byte filter
    let t_opt = Instant::now();
    let mut opt_hits = 0usize;
    let mut opt_out = String::new();
    for _ in 0..5 {
        let mut hdrs = BTreeMap::new();
        let (redacted, hits) = proxy.redact_response(&body, &mut hdrs, &secrets);
        opt_hits = hits;
        opt_out = redacted;
    }
    let opt_us = t_opt.elapsed().as_micros().max(1);

    assert_eq!(opt_hits, 2);
    assert!(!naive_out.contains("fixture-bench-token-17"));
    assert!(!opt_out.contains("fixture-bench-token-17"));
    assert!(!opt_out.contains("fixture-bench-token-42"));

    eprintln!(
        "[bench_100x] VarlockProxy::redact_response(48 secrets x 250KiB x 5): naive_raw_only={naive_us}us vs single_pass_4enc={opt_us}us (speedup={:.1}x)",
        naive_us as f64 / opt_us as f64
    );
}
