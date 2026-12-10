use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::error::CoreError;

mod adaptive_limiter;
mod circuit_breaker;
mod idempotency;
mod telemetry;

#[cfg(test)]
mod resilience_test;

pub use adaptive_limiter::{AdaptiveLimiter, AdaptivePermit};
pub use circuit_breaker::{CircuitBreaker, CircuitState};
pub use idempotency::{IdempotencyLookup, IdempotencyStore};
pub use telemetry::{AuditHashChain, ChainedAuditDigest, LatencyHistogram};

pub const DEFAULT_IO_ADMISSION_PERMITS: usize = 256;
pub const DEFAULT_ADAPTIVE_MIN_LIMIT: usize = 8;
pub const DEFAULT_ADAPTIVE_MAX_LIMIT: usize = 256;
pub const DEFAULT_IDEMPOTENCY_CAPACITY: usize = 2048;
pub const DEFAULT_IDEMPOTENCY_TTL: Duration = Duration::from_secs(900);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestPriority {
    Critical = 0,
    Interactive = 1,
    Background = 2,
    Bulk = 3,
}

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

#[derive(Debug, Clone)]
pub struct AdmissionController {
    io_permits: Arc<Semaphore>,
    compute_permits: Arc<Semaphore>,
    degradation: Arc<AtomicU8>,
}

impl AdmissionController {
    pub fn new(io_capacity: usize, compute_capacity: usize) -> Self {
        Self {
            io_permits: Arc::new(Semaphore::new(io_capacity.max(1))),
            compute_permits: Arc::new(Semaphore::new(compute_capacity.max(1))),
            degradation: Arc::new(AtomicU8::new(DegradationLevel::Normal as u8)),
        }
    }

    pub fn with_defaults() -> Self {
        let compute = std::thread::available_parallelism()
            .map(usize::from)
            .unwrap_or(4)
            .clamp(2, 64);
        Self::new(DEFAULT_IO_ADMISSION_PERMITS, compute)
    }

    pub fn degradation_level(&self) -> DegradationLevel {
        DegradationLevel::from_u8(self.degradation.load(Ordering::Acquire))
    }

    pub fn set_degradation_level(&self, level: DegradationLevel) {
        self.degradation.store(level as u8, Ordering::Release);
    }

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

    pub fn try_acquire_compute(&self) -> Result<OwnedSemaphorePermit, CoreError> {
        Arc::clone(&self.compute_permits)
            .try_acquire_owned()
            .map_err(|_| {
                CoreError::ValidationFailed(
                    vec!["compute admission capacity exhausted".to_string()],
                )
            })
    }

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

    pub fn available_permits(&self) -> (usize, usize) {
        (
            self.io_permits.available_permits(),
            self.compute_permits.available_permits(),
        )
    }
}
