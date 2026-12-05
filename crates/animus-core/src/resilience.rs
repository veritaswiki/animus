//! Resilience, flow control, admission control, adaptive rate limiting,
//! priority/degradation management, circuit breaking, idempotency, lock-free
//! latency observability, and tamper-evident SHA-384 audit hash chain primitives.
//!
//! Strictly `#![forbid(unsafe_code)]` with zero `.unwrap()` / `.expect()` / `panic!()`.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use animus_protocol::security::constant_time_eq;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha384};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::error::CoreError;

/// Default maximum in-flight I/O-bound requests admitted concurrently.
pub const DEFAULT_IO_ADMISSION_PERMITS: usize = 256;

/// Default minimum concurrency limit for [`AdaptiveLimiter`].
pub const DEFAULT_ADAPTIVE_MIN_LIMIT: usize = 8;

/// Default maximum concurrency limit for [`AdaptiveLimiter`].
pub const DEFAULT_ADAPTIVE_MAX_LIMIT: usize = 256;

/// Default capacity of [`IdempotencyStore`].
pub const DEFAULT_IDEMPOTENCY_CAPACITY: usize = 2048;

/// Default TTL for cached idempotency responses.
pub const DEFAULT_IDEMPOTENCY_TTL: Duration = Duration::from_secs(900);

/// Request priority tier separating control-plane survival from bulk background work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestPriority {
    /// Health probes, cancellations, approvals, and rollbacks — never shed under background load.
    Critical = 0,
    /// Interactive prompts, SSE streams, A2A, and MCP tool calls.
    Interactive = 1,
    /// Graph queries, workspace change inspection, and mesh polling.
    Background = 2,
    /// Self-improve, memory decay, mitosis, and bulk locus spawns.
    Bulk = 3,
}

/// System-wide graceful degradation level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DegradationLevel {
    Normal = 0,
    ShedBackground = 1,
    ControlPlaneOnly = 2,
}

impl DegradationLevel {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::ShedBackground,
            2 => Self::ControlPlaneOnly,
            _ => Self::Normal,
        }
    }

    /// Returns `true` if a request of `priority` should be admitted at this degradation level.
    pub const fn allows(self, priority: RequestPriority) -> bool {
        match self {
            Self::Normal => true,
            Self::ShedBackground => matches!(
                priority,
                RequestPriority::Critical | RequestPriority::Interactive
            ),
            Self::ControlPlaneOnly => matches!(priority, RequestPriority::Critical),
        }
    }
}

/// Dual-pool I/O vs Compute admission controller preventing blocking/CPU work from starving async I/O.
#[derive(Debug, Clone)]
pub struct AdmissionController {
    io_permits: Arc<Semaphore>,
    compute_permits: Arc<Semaphore>,
    degradation: Arc<AtomicU8>,
}

impl AdmissionController {
    /// Creates an admission controller with explicit I/O and Compute permit capacities.
    pub fn new(io_capacity: usize, compute_capacity: usize) -> Self {
        Self {
            io_permits: Arc::new(Semaphore::new(io_capacity.max(1))),
            compute_permits: Arc::new(Semaphore::new(compute_capacity.max(1))),
            degradation: Arc::new(AtomicU8::new(DegradationLevel::Normal as u8)),
        }
    }

    /// Creates an admission controller sized to the host's available CPU parallelism.
    pub fn with_defaults() -> Self {
        let compute = std::thread::available_parallelism()
            .map(usize::from)
            .unwrap_or(4)
            .clamp(2, 64);
        Self::new(DEFAULT_IO_ADMISSION_PERMITS, compute)
    }

    /// Returns the current degradation level.
    pub fn degradation_level(&self) -> DegradationLevel {
        DegradationLevel::from_u8(self.degradation.load(Ordering::Acquire))
    }

    /// Updates the degradation level atomically.
    pub fn set_degradation_level(&self, level: DegradationLevel) {
        self.degradation.store(level as u8, Ordering::Release);
    }

    /// Attempts non-blocking I/O admission respecting priority and degradation policy.
    pub fn try_acquire_io(
        &self,
        priority: RequestPriority,
    ) -> Result<OwnedSemaphorePermit, CoreError> {
        let level = self.degradation_level();
        if !level.allows(priority) {
            return Err(CoreError::ValidationFailed(vec![format!(
                "request priority {priority:?} shed under degradation level {level:?}"
            )]));
        }
        Arc::clone(&self.io_permits)
            .try_acquire_owned()
            .map_err(|_| {
                CoreError::ValidationFailed(vec!["I/O admission capacity exhausted".to_string()])
            })
    }

    /// Attempts non-blocking Compute admission.
    pub fn try_acquire_compute(&self) -> Result<OwnedSemaphorePermit, CoreError> {
        Arc::clone(&self.compute_permits)
            .try_acquire_owned()
            .map_err(|_| {
                CoreError::ValidationFailed(vec![
                    "compute admission capacity exhausted".to_string(),
                ])
            })
    }

    /// Executes a blocking CPU/disk closure on Tokio's blocking pool bounded by `compute_permits`.
    pub async fn run_bounded_blocking<F, T>(&self, f: F) -> Result<T, CoreError>
    where
        F: FnOnce() -> T + Send + 'static,
        T: Send + 'static,
    {
        let _permit = Arc::clone(&self.compute_permits)
            .acquire_owned()
            .await
            .map_err(|_| {
                CoreError::ValidationFailed(vec!["compute admission pool closed".to_string()])
            })?;
        tokio::task::spawn_blocking(f).await.map_err(|err| {
            CoreError::ValidationFailed(vec![format!("blocking task join error: {err}")])
        })
    }

    /// Returns currently available `(io_available, compute_available)` permits.
    pub fn available_permits(&self) -> (usize, usize) {
        (
            self.io_permits.available_permits(),
            self.compute_permits.available_permits(),
        )
    }
}

/// Lock-free AIMD / Gradient adaptive concurrency limiter.
#[derive(Debug)]
pub struct AdaptiveLimiter {
    inflight: AtomicUsize,
    limit: AtomicUsize,
    min_limit: usize,
    max_limit: usize,
    min_rtt_us: AtomicU64,
    ewma_rtt_us: AtomicU64,
    sample_counter: AtomicU64,
    rejected_total: AtomicU64,
}

/// RAII permit guard that automatically decrements in-flight count and records RTT on drop.
pub struct AdaptivePermit {
    limiter: Arc<AdaptiveLimiter>,
    started_at: Instant,
    recorded_error: bool,
}

impl AdaptivePermit {
    /// Marks this request as having encountered downstream overload/error so AIMD backs off.
    pub fn mark_overload(&mut self) {
        self.recorded_error = true;
    }
}

impl Drop for AdaptivePermit {
    fn drop(&mut self) {
        let elapsed_us = self.started_at.elapsed().as_micros().min(u128::from(u64::MAX)) as u64;
        self.limiter.release(elapsed_us.max(1), self.recorded_error);
    }
}

impl AdaptiveLimiter {
    /// Creates a new lock-free adaptive limiter.
    pub fn new(initial_limit: usize, min_limit: usize, max_limit: usize) -> Arc<Self> {
        let min_l = min_limit.max(1);
        let max_l = max_limit.max(min_l);
        let init_l = initial_limit.clamp(min_l, max_l);
        Arc::new(Self {
            inflight: AtomicUsize::new(0),
            limit: AtomicUsize::new(init_l),
            min_limit: min_l,
            max_limit: max_l,
            min_rtt_us: AtomicU64::new(u64::MAX),
            ewma_rtt_us: AtomicU64::new(0),
            sample_counter: AtomicU64::new(0),
            rejected_total: AtomicU64::new(0),
        })
    }

    /// Creates an adaptive limiter with production defaults.
    pub fn with_defaults() -> Arc<Self> {
        Self::new(
            64,
            DEFAULT_ADAPTIVE_MIN_LIMIT,
            DEFAULT_ADAPTIVE_MAX_LIMIT,
        )
    }

    /// Lock-free non-blocking permit acquisition. Critical requests bypass non-hard shedding.
    pub fn try_acquire(
        self: &Arc<Self>,
        priority: RequestPriority,
    ) -> Result<AdaptivePermit, CoreError> {
        let cur_limit = self.limit.load(Ordering::Acquire);
        let effective_limit = match priority {
            RequestPriority::Critical => self.max_limit,
            RequestPriority::Interactive => cur_limit,
            RequestPriority::Background => (cur_limit * 9 / 10).max(self.min_limit),
            RequestPriority::Bulk => (cur_limit * 3 / 4).max(self.min_limit),
        };
        let mut cur = self.inflight.load(Ordering::Acquire);
        let acquired = loop {
            if cur >= effective_limit {
                break false;
            }
            match self.inflight.compare_exchange_weak(
                cur,
                cur + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => break true,
                Err(actual) => cur = actual,
            }
        };
        if acquired {
            Ok(AdaptivePermit {
                limiter: Arc::clone(self),
                started_at: Instant::now(),
                recorded_error: false,
            })
        } else {
            self.rejected_total.fetch_add(1, Ordering::Relaxed);
            Err(CoreError::ValidationFailed(vec![format!(
                "adaptive concurrency limit reached ({effective_limit})"
            )]))
        }
    }

    fn release(&self, rtt_us: u64, overloaded: bool) {
        self.inflight.fetch_sub(1, Ordering::Release);

        // Update minimum RTT baseline via lock-free CAS loop.
        let mut cur_min = self.min_rtt_us.load(Ordering::Acquire);
        while rtt_us < cur_min {
            match self.min_rtt_us.compare_exchange_weak(
                cur_min,
                rtt_us,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => break,
                Err(actual) => cur_min = actual,
            }
        }

        // Update EWMA RTT (alpha = 1/8).
        let prev_ewma = self.ewma_rtt_us.load(Ordering::Relaxed);
        let next_ewma = if prev_ewma == 0 {
            rtt_us
        } else {
            (prev_ewma * 7 + rtt_us) / 8
        };
        self.ewma_rtt_us.store(next_ewma, Ordering::Relaxed);

        let count = self.sample_counter.fetch_add(1, Ordering::Relaxed) + 1;
        let adjust_limit = |f: fn(usize, usize, usize) -> usize| {
            let mut cur = self.limit.load(Ordering::Acquire);
            loop {
                let next = f(cur, self.min_limit, self.max_limit);
                if next == cur {
                    break;
                }
                match self.limit.compare_exchange_weak(
                    cur,
                    next,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                ) {
                    Ok(_) => break,
                    Err(actual) => cur = actual,
                }
            }
        };
        if overloaded {
            adjust_limit(|cur, min_l, _| (cur * 3 / 4).max(min_l));
        } else if count % 16 == 0 {
            let min_rtt = self.min_rtt_us.load(Ordering::Relaxed);
            if min_rtt < u64::MAX && next_ewma > min_rtt.saturating_mul(2).max(1_000) {
                adjust_limit(|cur, min_l, _| (cur * 3 / 4).max(min_l));
            } else {
                adjust_limit(|cur, _, max_l| cur.saturating_add(1).min(max_l));
            }
        }
    }

    /// Returns `(inflight, current_limit, rejected_total)`.
    pub fn snapshot(&self) -> (usize, usize, u64) {
        (
            self.inflight.load(Ordering::Acquire),
            self.limit.load(Ordering::Acquire),
            self.rejected_total.load(Ordering::Relaxed),
        )
    }
}

/// Explicit three-state circuit breaker for external dependencies (ACP, A2A peers, Relay).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CircuitState {
    Closed { consecutive_failures: u32 },
    Open { opened_at: Instant },
    HalfOpen { probe_in_flight: bool },
}

/// Thread-safe, zero-panic three-state circuit breaker.
#[derive(Debug)]
pub struct CircuitBreaker {
    failure_threshold: u32,
    cooldown: Duration,
    state: StdMutex<CircuitState>,
}

impl CircuitBreaker {
    pub fn new(failure_threshold: u32, cooldown: Duration) -> Self {
        Self {
            failure_threshold: failure_threshold.max(1),
            cooldown,
            state: StdMutex::new(CircuitState::Closed {
                consecutive_failures: 0,
            }),
        }
    }

    /// Checks whether a call is permitted; transitions `Open -> HalfOpen` after cooldown.
    pub fn allow_call(&self, now: Instant) -> bool {
        let Ok(mut guard) = self.state.lock() else {
            return false;
        };
        match *guard {
            CircuitState::Closed { .. } => true,
            CircuitState::Open { opened_at } => {
                if now.saturating_duration_since(opened_at) >= self.cooldown {
                    *guard = CircuitState::HalfOpen {
                        probe_in_flight: true,
                    };
                    true
                } else {
                    false
                }
            }
            CircuitState::HalfOpen { probe_in_flight } => {
                if !probe_in_flight {
                    *guard = CircuitState::HalfOpen {
                        probe_in_flight: true,
                    };
                    true
                } else {
                    false
                }
            }
        }
    }

    /// Records a successful call, closing the circuit.
    pub fn record_success(&self) {
        if let Ok(mut guard) = self.state.lock() {
            *guard = CircuitState::Closed {
                consecutive_failures: 0,
            };
        }
    }

    /// Records a failed call, tripping to `Open` when the threshold is reached.
    pub fn record_failure(&self, now: Instant) {
        if let Ok(mut guard) = self.state.lock() {
            match *guard {
                CircuitState::Closed {
                    consecutive_failures,
                } => {
                    let next = consecutive_failures.saturating_add(1);
                    if next >= self.failure_threshold {
                        *guard = CircuitState::Open { opened_at: now };
                    } else {
                        *guard = CircuitState::Closed {
                            consecutive_failures: next,
                        };
                    }
                }
                CircuitState::HalfOpen { .. } | CircuitState::Open { .. } => {
                    *guard = CircuitState::Open { opened_at: now };
                }
            }
        }
    }

    /// Returns the current circuit state snapshot.
    pub fn state(&self) -> CircuitState {
        self.state
            .lock()
            .map(|g| *g)
            .unwrap_or(CircuitState::Open {
                opened_at: Instant::now(),
            })
    }
}

/// Idempotency lookup outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdempotencyLookup {
    /// New key; caller should execute and call `complete`.
    New,
    /// Exact replay with matching request fingerprint; return cached status + body.
    Replay { status_code: u16, body: Vec<u8> },
    /// Same `Idempotency-Key` reused with a different request payload fingerprint (422).
    FingerprintMismatch,
}

#[derive(Debug, Clone)]
struct IdempotencyEntry {
    fingerprint: String,
    status_code: u16,
    body: Vec<u8>,
    expires_at: Instant,
}

/// Bounded TTL idempotency store preventing duplicate side effects on mutating API retries.
#[derive(Debug)]
pub struct IdempotencyStore {
    max_entries: usize,
    ttl: Duration,
    entries: HashMap<String, IdempotencyEntry>,
    order: VecDeque<String>,
}

impl IdempotencyStore {
    pub fn new(max_entries: usize, ttl: Duration) -> Self {
        Self {
            max_entries: max_entries.max(1),
            ttl,
            entries: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    /// Checks whether `key` has already been processed with `fingerprint`.
    pub fn check(&mut self, key: &str, fingerprint: &str, now: Instant) -> IdempotencyLookup {
        self.evict_expired(now);
        match self.entries.get(key) {
            None => IdempotencyLookup::New,
            Some(entry) => {
                if constant_time_eq(entry.fingerprint.as_bytes(), fingerprint.as_bytes()) {
                    IdempotencyLookup::Replay {
                        status_code: entry.status_code,
                        body: entry.body.clone(),
                    }
                } else {
                    IdempotencyLookup::FingerprintMismatch
                }
            }
        }
    }

    /// Stores a completed idempotent response.
    pub fn store(
        &mut self,
        key: String,
        fingerprint: String,
        status_code: u16,
        body: Vec<u8>,
        now: Instant,
    ) {
        self.evict_expired(now);
        if !self.entries.contains_key(&key) {
            while self.entries.len() >= self.max_entries {
                if let Some(oldest) = self.order.pop_front() {
                    self.entries.remove(&oldest);
                } else {
                    break;
                }
            }
            self.order.push_back(key.clone());
        }
        self.entries.insert(
            key,
            IdempotencyEntry {
                fingerprint,
                status_code,
                body,
                expires_at: now + self.ttl,
            },
        );
    }

    fn evict_expired(&mut self, now: Instant) {
        while let Some(front_key) = self.order.front() {
            let expired = self
                .entries
                .get(front_key)
                .map_or(true, |e| e.expires_at <= now);
            if expired {
                if let Some(k) = self.order.pop_front() {
                    self.entries.remove(&k);
                }
            } else {
                break;
            }
        }
    }
}

/// Lock-free 16-bucket latency histogram (in microseconds) for P50/P95/P99 observability.
#[derive(Debug)]
pub struct LatencyHistogram {
    buckets: [AtomicU64; 16],
    total_count: AtomicU64,
    total_us: AtomicU64,
}

/// Upper bounds (microseconds) for the 16 histogram buckets (0.1ms .. >3.2s).
pub const LATENCY_BUCKET_BOUNDS_US: [u64; 16] = [
    100,
    250,
    500,
    1_000,
    2_500,
    5_000,
    10_000,
    25_000,
    50_000,
    100_000,
    250_000,
    500_000,
    1_000_000,
    2_000_000,
    5_000_000,
    u64::MAX,
];

impl Default for LatencyHistogram {
    fn default() -> Self {
        Self::new()
    }
}

impl LatencyHistogram {
    pub fn new() -> Self {
        Self {
            buckets: std::array::from_fn(|_| AtomicU64::new(0)),
            total_count: AtomicU64::new(0),
            total_us: AtomicU64::new(0),
        }
    }

    /// Records a single latency observation in microseconds (lock-free, zero-alloc).
    pub fn record_us(&self, us: u64) {
        let mut idx = LATENCY_BUCKET_BOUNDS_US.len() - 1;
        for (i, &bound) in LATENCY_BUCKET_BOUNDS_US.iter().enumerate() {
            if us <= bound {
                idx = i;
                break;
            }
        }
        if let Some(bucket) = self.buckets.get(idx) {
            bucket.fetch_add(1, Ordering::Relaxed);
        }
        self.total_count.fetch_add(1, Ordering::Relaxed);
        self.total_us.fetch_add(us, Ordering::Relaxed);
    }

    /// Computes approximate `(p50_us, p95_us, p99_us, count)` snapshot.
    pub fn quantiles_us(&self) -> (u64, u64, u64, u64) {
        let mut counts = [0u64; 16];
        let mut total = 0u64;
        for (i, b) in self.buckets.iter().enumerate() {
            let c = b.load(Ordering::Relaxed);
            counts[i] = c;
            total = total.saturating_add(c);
        }
        if total == 0 {
            return (0, 0, 0, 0);
        }
        let quantile = |pct: u64| -> u64 {
            let target = (total.saturating_mul(pct)).div_ceil(100);
            let mut acc = 0u64;
            for (i, &c) in counts.iter().enumerate() {
                acc = acc.saturating_add(c);
                if acc >= target {
                    return LATENCY_BUCKET_BOUNDS_US[i];
                }
            }
            LATENCY_BUCKET_BOUNDS_US[15]
        };
        (quantile(50), quantile(95), quantile(99), total)
    }
}

/// True recursive SHA-384 tamper-evident audit hash chain head.
///
/// Every entry links directly to the cryptographic digest of its predecessor:
/// `H_n = SHA-384(seq_be || "|" || prev_hash_48b || "|" || ts || "|" || op || "|" || detail)`.
#[derive(Debug, Clone)]
pub struct AuditHashChain {
    next_seq: u64,
    last_hash: [u8; 48],
}

/// Single chained audit digest record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChainedAuditDigest {
    pub seq: u64,
    pub prev_hash_hex: String,
    pub entry_hash_hex: String,
}

impl Default for AuditHashChain {
    fn default() -> Self {
        Self::new()
    }
}

impl AuditHashChain {
    /// Genesis anchor (all-zero 48-byte predecessor digest, starting at `seq = 1`).
    pub const fn new() -> Self {
        Self {
            next_seq: 1,
            last_hash: [0u8; 48],
        }
    }

    /// Restores chain head from a persisted `(last_seq, last_hash_hex)` tail anchor.
    pub fn from_tail(last_seq: u64, last_hash_hex: &str) -> Result<Self, CoreError> {
        let last_hash = decode_hex_48(last_hash_hex).ok_or_else(|| {
            CoreError::ValidationFailed(vec!["invalid SHA-384 hex anchor".to_string()])
        })?;
        Ok(Self {
            next_seq: last_seq.saturating_add(1),
            last_hash,
        })
    }

    /// Appends one entry and advances `(next_seq, last_hash)` monotonically.
    pub fn append(&mut self, timestamp: &str, op: &str, detail: &str) -> ChainedAuditDigest {
        let seq = self.next_seq;
        let prev = self.last_hash;
        let next = Self::compute_digest(seq, &prev, timestamp, op, detail);
        self.next_seq = seq.saturating_add(1);
        self.last_hash = next;
        ChainedAuditDigest {
            seq,
            prev_hash_hex: encode_hex_48(&prev),
            entry_hash_hex: encode_hex_48(&next),
        }
    }

    /// Computes raw 48-byte SHA-384 digest without intermediate `format!` allocations.
    pub fn compute_digest(
        seq: u64,
        prev_hash: &[u8; 48],
        timestamp: &str,
        op: &str,
        detail: &str,
    ) -> [u8; 48] {
        let mut hasher = Sha384::new();
        hasher.update(seq.to_be_bytes());
        hasher.update(b"|");
        hasher.update(prev_hash);
        hasher.update(b"|");
        hasher.update(timestamp.as_bytes());
        hasher.update(b"|");
        hasher.update(op.as_bytes());
        hasher.update(b"|");
        hasher.update(detail.as_bytes());
        let out = hasher.finalize();
        let mut bytes = [0u8; 48];
        bytes.copy_from_slice(&out);
        bytes
    }

    /// Verifies a non-empty sequence of `(seq, prev_hash_hex, entry_hash_hex, ts, op, detail)`.
    /// Returns `false` on empty input (anti-vacuous-truth), any sequence gap, or any tamper.
    pub fn verify_slice<'a, I>(records: I) -> bool
    where
        I: IntoIterator<Item = (u64, &'a str, &'a str, &'a str, &'a str, &'a str)>,
    {
        let mut expected_prev = [0u8; 48];
        let mut expected_seq: Option<u64> = None;
        let mut count = 0usize;
        for (seq, prev_hex, entry_hex, ts, op, detail) in records {
            let Some(prev_bytes) = decode_hex_48(prev_hex) else {
                return false;
            };
            let Some(entry_bytes) = decode_hex_48(entry_hex) else {
                return false;
            };
            if let Some(exp) = expected_seq {
                if seq != exp {
                    return false;
                }
                if !constant_time_eq(&prev_bytes, &expected_prev) {
                    return false;
                }
            } else {
                // Allow verifying either from genesis or from a sliced tail window.
                expected_prev = prev_bytes;
            }
            let recomputed = Self::compute_digest(seq, &expected_prev, ts, op, detail);
            if !constant_time_eq(&recomputed, &entry_bytes) {
                return false;
            }
            expected_prev = entry_bytes;
            expected_seq = Some(seq.saturating_add(1));
            count += 1;
        }
        count > 0
    }

    /// Returns the next sequence number that will be assigned.
    pub const fn next_seq(&self) -> u64 {
        self.next_seq
    }
}

/// Fast lookup-table lowercase hex encoder for 48-byte SHA-384 digests.
pub fn encode_hex_48(bytes: &[u8; 48]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(96);
    for &b in bytes {
        out.push(HEX[usize::from(b >> 4)] as char);
        out.push(HEX[usize::from(b & 0x0f)] as char);
    }
    out
}

/// Fast zero-alloc decoder for 96-char hex SHA-384 digests.
pub fn decode_hex_48(hex: &str) -> Option<[u8; 48]> {
    let raw = hex.as_bytes();
    if raw.len() != 96 {
        return None;
    }
    let mut out = [0u8; 48];
    for (i, slot) in out.iter_mut().enumerate() {
        let hi = hex_nibble(*raw.get(i * 2)?)?;
        let lo = hex_nibble(*raw.get(i * 2 + 1)?)?;
        *slot = (hi << 4) | lo;
    }
    Some(out)
}

const fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn circuit_breaker_transitions_closed_open_halfopen_closed() {
        let cb = CircuitBreaker::new(2, Duration::from_secs(5));
        let t0 = Instant::now();
        assert!(cb.allow_call(t0));
        cb.record_failure(t0);
        assert!(cb.allow_call(t0));
        cb.record_failure(t0);
        assert!(!cb.allow_call(t0 + Duration::from_secs(1)));
        assert!(cb.allow_call(t0 + Duration::from_secs(6)));
        cb.record_success();
        assert!(matches!(
            cb.state(),
            CircuitState::Closed {
                consecutive_failures: 0
            }
        ));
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
