#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use super::super::{
        AdaptiveLimiter, AdmissionController, AuditHashChain, CircuitBreaker, CircuitState,
        DegradationLevel, IdempotencyLookup, IdempotencyStore, RequestPriority,
    };

    #[test]
    fn adaptive_limiter_backs_off_on_overload_and_recovers() {
        let limiter = AdaptiveLimiter::new(16, 4, 32);
        {
            let Ok(mut p) = limiter.try_acquire(RequestPriority::Interactive) else {
                panic!("expected permit");
            };
            p.mark_overload();
        }
        let (inflight, limit, _) = limiter.snapshot();
        assert_eq!(inflight, 0);
        assert_eq!(limit, 12);
    }

    #[test]
    fn adaptive_limiter_enforces_priority_tiers_clamping_and_concurrency() {
        let clamped = AdaptiveLimiter::new(0, 0, 0);
        let (_, lim, _) = clamped.snapshot();
        assert_eq!(lim, 1);

        let limiter = AdaptiveLimiter::new(10, 4, 20);
        let mut bulk_permits = Vec::new();
        for _ in 0..7 {
            bulk_permits.push(
                limiter
                    .try_acquire(RequestPriority::Bulk)
                    .expect("bulk within 75% tier"),
            );
        }
        assert!(limiter.try_acquire(RequestPriority::Bulk).is_err());
        assert!(limiter.try_acquire(RequestPriority::Background).is_ok());
        assert!(limiter.try_acquire(RequestPriority::Critical).is_ok());
        drop(bulk_permits);

        let shared = Arc::clone(&limiter);
        let mut handles = Vec::new();
        for _ in 0..4 {
            let l = Arc::clone(&shared);
            handles.push(std::thread::spawn(move || {
                for _ in 0..8 {
                    if let Ok(p) = l.try_acquire(RequestPriority::Interactive) {
                        drop(p);
                    }
                }
            }));
        }
        for h in handles {
            h.join().expect("thread join");
        }
        let (inflight, _, _) = limiter.snapshot();
        assert_eq!(inflight, 0);
    }

    #[test]
    fn degradation_level_from_u8_and_allows_matrix() {
        assert_eq!(DegradationLevel::from_u8(0), DegradationLevel::Normal);
        assert_eq!(
            DegradationLevel::from_u8(1),
            DegradationLevel::ShedBackground
        );
        assert_eq!(
            DegradationLevel::from_u8(2),
            DegradationLevel::ControlPlaneOnly
        );
        assert_eq!(DegradationLevel::from_u8(99), DegradationLevel::Normal);

        assert!(DegradationLevel::Normal.allows(RequestPriority::Bulk));
        assert!(DegradationLevel::ShedBackground.allows(RequestPriority::Critical));
        assert!(DegradationLevel::ShedBackground.allows(RequestPriority::Interactive));
        assert!(!DegradationLevel::ShedBackground.allows(RequestPriority::Background));
        assert!(!DegradationLevel::ShedBackground.allows(RequestPriority::Bulk));
        assert!(DegradationLevel::ControlPlaneOnly.allows(RequestPriority::Critical));
        assert!(!DegradationLevel::ControlPlaneOnly.allows(RequestPriority::Interactive));
    }

    #[tokio::test]
    async fn admission_controller_sheds_bounds_and_runs_blocking() {
        let ctrl = AdmissionController::new(0, 0);
        assert_eq!(ctrl.available_permits(), (1, 1));

        ctrl.set_degradation_level(DegradationLevel::ControlPlaneOnly);
        assert_eq!(ctrl.degradation_level(), DegradationLevel::ControlPlaneOnly);
        assert!(ctrl.try_acquire_io(RequestPriority::Interactive).is_err());

        let io_permit = ctrl
            .try_acquire_io(RequestPriority::Critical)
            .expect("critical admitted");
        assert!(ctrl.try_acquire_io(RequestPriority::Critical).is_err());
        drop(io_permit);

        let compute_permit = ctrl.try_acquire_compute().expect("compute admitted");
        assert!(ctrl.try_acquire_compute().is_err());
        drop(compute_permit);

        let computed = ctrl
            .run_bounded_blocking(|| 40 + 2)
            .await
            .expect("blocking task ok");
        assert_eq!(computed, 42);
        assert_eq!(ctrl.available_permits(), (1, 1));
    }

    #[test]
    fn circuit_breaker_transitions_closed_open_halfopen_closed() {
        let cb = CircuitBreaker::new(2, Duration::from_secs(5));
        let t0 = Instant::now();
        assert!(cb.allow_call(t0));
        cb.record_failure(t0);
        assert!(cb.allow_call(t0));
        cb.record_failure(t0);
        assert!(!cb.allow_call(t0 + Duration::from_secs(1)));
        assert!(cb.allow_call(t0 + Duration::from_secs(6)));
        assert!(!cb.allow_call(t0 + Duration::from_secs(6)));
        cb.record_failure(t0 + Duration::from_secs(6));
        assert!(!cb.allow_call(t0 + Duration::from_secs(8)));
        assert!(cb.allow_call(t0 + Duration::from_secs(12)));
        cb.record_success();
        assert!(matches!(
            cb.state(),
            CircuitState::Closed {
                consecutive_failures: 0
            }
        ));

        let min_cb = CircuitBreaker::new(0, Duration::ZERO);
        min_cb.record_failure(t0);
        assert!(matches!(min_cb.state(), CircuitState::Open { .. }));
        assert!(min_cb.allow_call(t0));
    }

    #[test]
    fn idempotency_store_replay_mismatch_expiry_and_eviction() {
        let t0 = Instant::now();
        let mut zero_ttl = IdempotencyStore::new(4, Duration::ZERO);
        zero_ttl.store("k0".into(), "fp".into(), 200, b"ok".to_vec(), t0);
        assert_eq!(zero_ttl.check("k0", "fp", t0), IdempotencyLookup::New);

        let mut store = IdempotencyStore::new(2, Duration::from_secs(10));
        store.store("k1".into(), "fp1".into(), 201, b"one".to_vec(), t0);
        assert_eq!(
            store.check("k1", "fp1", t0 + Duration::from_secs(5)),
            IdempotencyLookup::Replay {
                status_code: 201,
                body: b"one".to_vec(),
            }
        );
        assert_eq!(
            store.check("k1", "fp-other", t0 + Duration::from_secs(5)),
            IdempotencyLookup::FingerprintMismatch
        );

        store.store("k1".into(), "fp1-v2".into(), 200, b"one-v2".to_vec(), t0);
        store.store("k2".into(), "fp2".into(), 200, b"two".to_vec(), t0);
        store.store("k3".into(), "fp3".into(), 200, b"three".to_vec(), t0);
        assert_eq!(store.check("k1", "fp1-v2", t0), IdempotencyLookup::New);
        assert!(matches!(
            store.check("k2", "fp2", t0),
            IdempotencyLookup::Replay { .. }
        ));
        assert!(matches!(
            store.check("k3", "fp3", t0),
            IdempotencyLookup::Replay { .. }
        ));

        assert_eq!(
            store.check("k2", "fp2", t0 + Duration::from_secs(10)),
            IdempotencyLookup::New
        );
    }

    #[test]
    fn audit_hash_chain_detects_tamper_and_rejects_empty() {
        assert!(!AuditHashChain::verify_slice(std::iter::empty()));
        let mut chain = AuditHashChain::new();
        let d1 = chain.append("2026-12-04T00:00:00Z", "reload", "ok");
        let d2 = chain.append("2026-12-04T00:00:01Z", "approve", "granted");
        let rows = [
            (
                d1.seq,
                d1.prev_hash_hex.as_str(),
                d1.entry_hash_hex.as_str(),
                "2026-12-04T00:00:00Z",
                "reload",
                "ok",
            ),
            (
                d2.seq,
                d2.prev_hash_hex.as_str(),
                d2.entry_hash_hex.as_str(),
                "2026-12-04T00:00:01Z",
                "approve",
                "granted",
            ),
        ];
        assert!(AuditHashChain::verify_slice(rows));

        let tampered = [
            (
                d1.seq,
                d1.prev_hash_hex.as_str(),
                d1.entry_hash_hex.as_str(),
                "2026-12-04T00:00:00Z",
                "reload",
                "TAMPERED",
            ),
            rows[1],
        ];
        assert!(!AuditHashChain::verify_slice(tampered));
    }
}
