//! Lock-free latency histogram and tamper-evident SHA-384 audit hash chain primitives.

#![forbid(unsafe_code)]

use std::sync::atomic::{AtomicU64, Ordering};

use animus_protocol::security::constant_time_eq;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha384};

use crate::error::CoreError;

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
/// Every entry links directly to the cryptographic digest of its predecessor using canonical
/// length-prefixed framing for variable-length fields:
/// `H_n = SHA-384(seq_be || prev_hash_48b || len(ts)_be || ts || len(op)_be || op || len(detail)_be || detail)`.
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

    /// Computes raw 48-byte SHA-384 digest without intermediate `format!` allocations,
    /// length-prefixing each variable-length field to prevent delimiter-injection collisions.
    pub fn compute_digest(
        seq: u64,
        prev_hash: &[u8; 48],
        timestamp: &str,
        op: &str,
        detail: &str,
    ) -> [u8; 48] {
        let mut hasher = Sha384::new();
        hasher.update(seq.to_be_bytes());
        hasher.update(prev_hash);
        for field in [timestamp, op, detail] {
            hasher.update((field.len() as u64).to_be_bytes());
            hasher.update(field.as_bytes());
        }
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
        let mut seq_exhausted = false;
        let mut count = 0usize;
        for (seq, prev_hex, entry_hex, ts, op, detail) in records {
            if seq_exhausted {
                return false;
            }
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
            match seq.checked_add(1) {
                Some(next) => expected_seq = Some(next),
                None => seq_exhausted = true,
            }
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
