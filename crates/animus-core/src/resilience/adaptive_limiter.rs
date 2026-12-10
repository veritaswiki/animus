use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;

use super::{RequestPriority, DEFAULT_ADAPTIVE_MAX_LIMIT, DEFAULT_ADAPTIVE_MIN_LIMIT};
use crate::error::CoreError;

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

pub struct AdaptivePermit {
    limiter: Arc<AdaptiveLimiter>,
    started_at: Instant,
    recorded_error: bool,
}

impl AdaptivePermit {
    pub fn mark_overload(&mut self) {
        self.recorded_error = true;
    }
}

impl Drop for AdaptivePermit {
    fn drop(&mut self) {
        let elapsed_us = self
            .started_at
            .elapsed()
            .as_micros()
            .min(u128::from(u64::MAX)) as u64;
        self.limiter.release(elapsed_us.max(1), self.recorded_error);
    }
}

impl AdaptiveLimiter {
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

    pub fn with_defaults() -> Arc<Self> {
        Self::new(64, DEFAULT_ADAPTIVE_MIN_LIMIT, DEFAULT_ADAPTIVE_MAX_LIMIT)
    }

    pub fn try_acquire(
        self: &Arc<Self>,
        priority: RequestPriority,
    ) -> Result<AdaptivePermit, CoreError> {
        let cur_limit = self.limit.load(Ordering::Acquire);
        let effective_limit = match priority {
            RequestPriority::Critical => self.max_limit,
            RequestPriority::Interactive => cur_limit,
            RequestPriority::Background => {
                ((cur_limit as u128 * 9 / 10) as usize).max(self.min_limit)
            }
            RequestPriority::Bulk => ((cur_limit as u128 * 3 / 4) as usize).max(self.min_limit),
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

        let prev_ewma = self.ewma_rtt_us.load(Ordering::Relaxed);
        let next_ewma = if prev_ewma == 0 {
            rtt_us
        } else {
            ((u128::from(prev_ewma) * 7 + u128::from(rtt_us)) / 8) as u64
        };
        self.ewma_rtt_us.store(next_ewma, Ordering::Relaxed);

        let count = self
            .sample_counter
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_add(1);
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
            adjust_limit(|cur, min_l, _| ((cur as u128 * 3 / 4) as usize).max(min_l));
        } else if count % 16 == 0 {
            let min_rtt = self.min_rtt_us.load(Ordering::Relaxed);
            if min_rtt < u64::MAX && next_ewma > min_rtt.saturating_mul(2).max(1_000) {
                adjust_limit(|cur, min_l, _| ((cur as u128 * 3 / 4) as usize).max(min_l));
            } else {
                adjust_limit(|cur, _, max_l| cur.saturating_add(1).min(max_l));
            }
        }
    }

    pub fn snapshot(&self) -> (usize, usize, u64) {
        (
            self.inflight.load(Ordering::Acquire),
            self.limit.load(Ordering::Acquire),
            self.rejected_total.load(Ordering::Relaxed),
        )
    }
}
