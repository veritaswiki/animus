#![forbid(unsafe_code)]

use std::time::{Duration, Instant};

use std::sync::Arc;

use animus_core::resilience::{
    AdaptiveLimiter, AdmissionController, AuditHashChain, CircuitBreaker, DegradationLevel,
    IdempotencyLookup, IdempotencyStore, LatencyHistogram, RequestPriority,
};
use animus_daemon::state::OpsAuditEntry;
use animus_daemon::DaemonState;
use animus_protocol::{Channel, DaemonStreamEvent, ProfileConfig};
use chrono::Utc;
use tempfile::TempDir;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::watch;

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

#[tokio::test]
async fn stress_daemon_backpressure_audit_chain_and_resilience(
) -> Result<(), Box<dyn std::error::Error>> {
    let tmp = TempDir::new()?;
    let spec = Channel::Dev.spec(tmp.path());
    let mut config = ProfileConfig::default();
    config.channel.mode = Channel::Dev;
    let state = DaemonState::new(spec, config, None)?;

    // 1. Broadcast backpressure overload (capacity 1024, burst 50,000 events)
    let burst_n = stress_scale(50_000, 5_000);
    let mut slow_rx = state.event_tx.subscribe();
    let t_burst = Instant::now();
    for i in 0..burst_n {
        state.emit_event(DaemonStreamEvent::ThinkingDelta {
            session_id: "sess-bp".to_string(),
            turn_id: "turn-1".to_string(),
            phase_label: Some("stress".to_string()),
            delta: format!("burst frame #{i}"),
            elapsed_ms: i as u64,
        });
    }
    let burst_ms = t_burst.elapsed().as_secs_f64() * 1000.0;

    // Slow consumer MUST observe RecvError::Lagged(skipped > 0) and then recover live frames
    let first = tokio::time::timeout(Duration::from_secs(2), slow_rx.recv()).await?;
    match first {
        Err(RecvError::Lagged(skipped)) => {
            assert!(
                skipped > 0,
                "vacuous truth guard: slow consumer must report skipped > 0 under overload"
            );
        }
        other => {
            return Err(
                format!("expected RecvError::Lagged under 50k burst, got {other:?}").into(),
            );
        }
    }
    let recovered = tokio::time::timeout(Duration::from_secs(2), slow_rx.recv()).await??;
    assert!(matches!(recovered, DaemonStreamEvent::ThinkingDelta { .. }));

    // 2. 50,000 true recursive SHA-384 AuditHashChain appends & full verification
    let audit_n = stress_scale(50_000, 5_000);
    let t_chain = Instant::now();
    let mut chain = AuditHashChain::new();
    let mut records = Vec::with_capacity(audit_n);
    for i in 0..audit_n {
        let d = chain.append("2026-12-04T00:00:00Z", "ops.audit", "ok");
        assert_eq!(d.seq, (i as u64) + 1);
        records.push(d);
    }
    let verified = AuditHashChain::verify_slice(records.iter().map(|d| {
        (
            d.seq,
            d.prev_hash_hex.as_str(),
            d.entry_hash_hex.as_str(),
            "2026-12-04T00:00:00Z",
            "ops.audit",
            "ok",
        )
    }));
    let chain_ms = t_chain.elapsed().as_secs_f64() * 1000.0;
    assert!(verified, "50k recursive SHA-384 chain must verify");

    // 3. Admission control + Degradation shedding + Lock-free AdaptiveLimiter + CircuitBreaker + Histogram
    let admission = AdmissionController::new(64, 4);
    admission.set_degradation_level(DegradationLevel::ShedBackground);
    assert!(admission.try_acquire_io(RequestPriority::Critical).is_ok());
    assert!(admission
        .try_acquire_io(RequestPriority::Background)
        .is_err());
    assert!(admission.try_acquire_io(RequestPriority::Bulk).is_err());

    let limiter = AdaptiveLimiter::new(16, 4, 64);
    let hist = LatencyHistogram::new();
    let limiter_iters = stress_scale(100_000, 5_000);
    let t_lim = Instant::now();
    for i in 0..limiter_iters {
        let permit = limiter.try_acquire(RequestPriority::Interactive)?;
        hist.record_us(((i % 1000) as u64) * 10);
        drop(permit);
    }
    let lim_ms = t_lim.elapsed().as_secs_f64() * 1000.0;
    let (p50, p95, p99, count) = hist.quantiles_us();
    assert_eq!(count, limiter_iters as u64);
    assert!(p50 <= p95 && p95 <= p99);

    let cb = CircuitBreaker::new(3, Duration::from_millis(50));
    let t0 = Instant::now();
    for _ in 0..3 {
        assert!(cb.allow_call(t0));
        cb.record_failure(t0);
    }
    assert!(!cb.allow_call(t0 + Duration::from_millis(10)));
    assert!(cb.allow_call(t0 + Duration::from_millis(60)));
    cb.record_success();

    println!(
        "[STRESS][daemon_resilience_50k] mode={} burst_n={} burst_ms={:.2} audit_n={} chain_ms={:.2} chain_ops_sec={:.1} limiter_iters={} lim_ms={:.2} lim_ops_sec={:.1} p50_us={} p95_us={} p99_us={}",
        mode_label(),
        burst_n,
        burst_ms,
        audit_n,
        chain_ms,
        (audit_n as f64) / (chain_ms / 1000.0).max(1e-6),
        limiter_iters,
        lim_ms,
        (limiter_iters as f64) / (lim_ms / 1000.0).max(1e-6),
        p50,
        p95,
        p99
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_multi_session_sse_audit_idempotency_and_cancel_stability(
) -> Result<(), Box<dyn std::error::Error>> {
    let tmp = TempDir::new()?;
    let spec = Channel::Dev.spec(tmp.path());
    let mut config = ProfileConfig::default();
    config.channel.mode = Channel::Dev;
    let state = Arc::new(DaemonState::new(spec, config, None)?);

    let sessions = 8usize;
    let expected_events = sessions * 3;
    let mut rx_a = state.event_tx.subscribe();
    let mut rx_b = state.event_tx.subscribe();

    let idempotency = Arc::new(tokio::sync::Mutex::new(IdempotencyStore::new(
        256,
        Duration::from_secs(60),
    )));

    // 1. Concurrent multi-session SSE broadcasts + ops_audit_chain + idempotency mutations.
    let mut handles = Vec::with_capacity(sessions);
    for idx in 0..sessions {
        let st = Arc::clone(&state);
        let idem = Arc::clone(&idempotency);
        handles.push(tokio::spawn(async move {
            let sid = format!("sess-conc-{idx}");
            let turn_id = format!("{sid}:turn-1");

            st.emit_thinking_delta(
                sid.clone(),
                turn_id.clone(),
                Some("Planning".to_string()),
                format!("step {idx}"),
                idx as u64,
            );
            st.emit_thinking_summary(
                sid.clone(),
                turn_id,
                format!("Planned {idx}"),
                (idx as u64) + 5,
                12,
            );
            st.emit_event(DaemonStreamEvent::TextDelta {
                session_id: sid.clone(),
                turn: 1,
                delta: format!("output-{idx}"),
            });

            st.record_ops_audit(OpsAuditEntry {
                timestamp: Utc::now(),
                channel: st.spec.channel,
                op: format!("ops.concurrent.{idx}"),
                accepted: true,
                detail: format!("concurrent audit {idx}"),
            })
            .await;

            let key = format!("idem-key-{idx}");
            let fp = format!("fp-{idx}");
            let now = Instant::now();
            {
                let mut guard = idem.lock().await;
                assert!(matches!(
                    guard.check(&key, &fp, now),
                    IdempotencyLookup::New
                ));
                guard.store(key.clone(), fp.clone(), 200, b"ok".to_vec(), now);
                assert!(matches!(
                    guard.check(&key, &fp, now),
                    IdempotencyLookup::Replay {
                        status_code: 200,
                        ..
                    }
                ));
                assert!(matches!(
                    guard.check(&key, "other-fp", now),
                    IdempotencyLookup::FingerprintMismatch
                ));
            }
        }));
    }

    for h in handles {
        h.await?;
    }

    // Both independent subscribers must observe all 24 events cleanly without lag or panic.
    let mut thinking_deltas = 0usize;
    let mut thinking_summaries = 0usize;
    let mut text_deltas = 0usize;
    for _ in 0..expected_events {
        let ev_a = tokio::time::timeout(Duration::from_secs(2), rx_a.recv()).await??;
        let _ev_b = tokio::time::timeout(Duration::from_secs(2), rx_b.recv()).await??;
        match ev_a {
            DaemonStreamEvent::ThinkingDelta { .. } => thinking_deltas += 1,
            DaemonStreamEvent::ThinkingSummary { .. } => thinking_summaries += 1,
            DaemonStreamEvent::TextDelta { .. } => text_deltas += 1,
            _ => {}
        }
    }
    assert_eq!(thinking_deltas, sessions);
    assert_eq!(thinking_summaries, sessions);
    assert_eq!(text_deltas, sessions);

    // 2. Concurrent cancel-channel registration and signaling without lost termination signals.
    let mut cancel_rxs = Vec::with_capacity(sessions);
    for idx in 0..sessions {
        let sid = format!("sess-cancel-{idx}");
        let (tx, rx) = watch::channel(false);
        state
            .active_external_cancels
            .write()
            .await
            .insert(sid.clone(), tx);
        cancel_rxs.push((sid, rx));
    }

    let mut cancel_handles = Vec::with_capacity(sessions);
    for (sid, _) in &cancel_rxs {
        let st = Arc::clone(&state);
        let sid = sid.clone();
        cancel_handles.push(tokio::spawn(async move {
            st.cancel_active_external_process(&sid).await
        }));
    }

    for h in cancel_handles {
        assert!(h.await?, "every active session cancel must return true");
    }
    for (sid, mut rx) in cancel_rxs {
        if !*rx.borrow() {
            tokio::time::timeout(Duration::from_secs(2), rx.changed()).await??;
        }
        assert!(
            *rx.borrow(),
            "session '{sid}' must observe cancel termination signal"
        );
    }

    Ok(())
}
