//! Lock-free [`MemoryRouter`] backed by `ArcSwap<ActiveMemoryBinding>` with zero-downtime
//! `hot_swap()`, automatic circuit-breaker degradation to [`SessionFrameProvider`], and
//! mandatory attribution + redaction writeback gating.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use animus_protocol::{MemoryProviderConfig, MemoryProviderKind, VarlockProxyConfig};
use arc_swap::ArcSwap;
use chrono::{DateTime, Utc};

use crate::error::CoreError;
use crate::memory::external_memory_provider::ExternalMemoryProvider;
use crate::memory::http_provider::HttpMemoryProvider;
use crate::memory::session_frame::SessionFrameProvider;
use crate::memory::spi::{
    redact_write_candidate, validate_writeback_gate, CompiledMemoryFrame, MemoryCompileInput,
    MemoryDerefBundle, MemoryDerefInput, MemoryFeedbackInput, MemoryProvider, MemoryProviderHealth,
    MemoryQuery, MemoryRecord, MemoryWriteCandidate, MemoryWriteOutcome,
};
use crate::secret_proxy::SecretStore;

/// Active lock-free memory binding swapped atomically via [`ArcSwap`].
pub struct ActiveMemoryBinding {
    pub primary: Option<Arc<dyn MemoryProvider>>,
    pub fallback: Arc<SessionFrameProvider>,
    pub bound_at: DateTime<Utc>,
    pub generation: u64,
}

/// Tuning parameters for [`MemoryRouter`] timeouts and circuit-breaker thresholds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryRouterConfig {
    /// Timeout for the pre-swap `primary.health()` probe during `hot_swap()`.
    pub health_check_timeout: Duration,
    /// Per-operation timeout for primary provider calls.
    pub op_timeout: Duration,
    /// Consecutive primary failures/timeouts required to trip the circuit breaker.
    pub failure_threshold: u32,
    /// Cooldown duration while the circuit remains open and traffic routes to fallback.
    pub circuit_open_duration: Duration,
}

impl Default for MemoryRouterConfig {
    fn default() -> Self {
        Self {
            health_check_timeout: Duration::from_millis(1500),
            op_timeout: Duration::from_secs(5),
            failure_threshold: 3,
            circuit_open_duration: Duration::from_secs(15),
        }
    }
}

#[derive(Debug, Default)]
struct CircuitBreakerState {
    consecutive_failures: u32,
    open_until: Option<Instant>,
    last_error: Option<String>,
}

/// Lock-free hot-swappable memory router with circuit breaker and fail-safe Layer 1 fallback.
pub struct MemoryRouter {
    binding: ArcSwap<ActiveMemoryBinding>,
    config: MemoryRouterConfig,
    breaker: Mutex<CircuitBreakerState>,
}

impl MemoryRouter {
    pub fn with_external_memory_default(
        provider: Arc<ExternalMemoryProvider>,
        fallback: Arc<SessionFrameProvider>,
    ) -> Self {
        Self::new(Some(provider), fallback, MemoryRouterConfig::default())
    }

    /// Creates a fallback-only [`MemoryRouter`] backed by [`SessionFrameProvider`].
    pub fn fallback_only(fallback: Arc<SessionFrameProvider>) -> Self {
        Self::new(None, fallback, MemoryRouterConfig::default())
    }

    /// Creates a [`MemoryRouter`] with an optional initial primary provider and Layer 1 fallback.
    pub fn new(
        primary: Option<Arc<dyn MemoryProvider>>,
        fallback: Arc<SessionFrameProvider>,
        config: MemoryRouterConfig,
    ) -> Self {
        let initial = ActiveMemoryBinding {
            primary,
            fallback,
            bound_at: Utc::now(),
            generation: 1,
        };
        Self {
            binding: ArcSwap::from_pointee(initial),
            config,
            breaker: Mutex::new(CircuitBreakerState::default()),
        }
    }

    /// Instantiates a [`MemoryRouter`] from out-of-repo [`MemoryProviderConfig`] entries.
    /// The first `HttpMemory` config becomes the initial primary; if none exist, runs fallback-only.
    pub fn from_configs(
        configs: &[MemoryProviderConfig],
        varlock_cfg: &VarlockProxyConfig,
        secret_store: &SecretStore,
        fallback: Arc<SessionFrameProvider>,
    ) -> Result<Self, CoreError> {
        Self::from_configs_with_config(
            configs,
            varlock_cfg,
            secret_store,
            fallback,
            MemoryRouterConfig::default(),
        )
    }

    pub fn from_configs_with_config(
        configs: &[MemoryProviderConfig],
        varlock_cfg: &VarlockProxyConfig,
        secret_store: &SecretStore,
        fallback: Arc<SessionFrameProvider>,
        mut router_cfg: MemoryRouterConfig,
    ) -> Result<Self, CoreError> {
        let mut primary: Option<Arc<dyn MemoryProvider>> = None;
        let mut matched_cfg: Option<&MemoryProviderConfig> = None;
        for cfg in configs {
            if ExternalMemoryProvider::matches_config(cfg) {
                let provider = ExternalMemoryProvider::from_config(cfg, varlock_cfg, secret_store)?;
                primary = Some(Arc::new(provider));
                matched_cfg = Some(cfg);
                break;
            }
        }
        if primary.is_none() {
            for cfg in configs {
                if matches!(cfg.kind, MemoryProviderKind::HttpMemory) {
                    let provider = HttpMemoryProvider::from_config(cfg, varlock_cfg, secret_store)?;
                    primary = Some(Arc::new(provider));
                    matched_cfg = Some(cfg);
                    break;
                }
            }
        }
        if let Some(cfg) = matched_cfg {
            if let Some(op_timeout) =
                parse_duration_ms_extra(&cfg.extra, &["op_timeout_ms", "opTimeoutMs"], 50, 30_000)
            {
                router_cfg.op_timeout = op_timeout;
            }
            if let Some(health_timeout) = parse_duration_ms_extra(
                &cfg.extra,
                &["health_check_timeout_ms", "healthCheckTimeoutMs"],
                50,
                15_000,
            ) {
                router_cfg.health_check_timeout = health_timeout;
            }
        }
        Ok(Self::new(primary, fallback, router_cfg))
    }

    pub fn has_primary(&self) -> bool {
        self.binding.load().primary.is_some()
    }

    pub fn op_timeout(&self) -> Duration {
        self.config.op_timeout
    }

    /// Returns the currently active primary provider ID, or the fallback provider ID if unbound.
    pub fn active_provider_id(&self) -> String {
        let binding = self.binding.load();
        binding
            .primary
            .as_ref()
            .map(|p| p.id().to_string())
            .unwrap_or_else(|| binding.fallback.id().to_string())
    }

    /// Returns the monotonic hot-swap generation counter.
    pub fn generation(&self) -> u64 {
        self.binding.load().generation
    }

    /// Returns `true` if the primary circuit breaker is currently open.
    pub fn is_circuit_open(&self) -> bool {
        let mut guard = self
            .breaker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(until) = guard.open_until {
            if Instant::now() < until {
                return true;
            }
            // Cooldown elapsed: transition to half-open by allowing the next probe.
            guard.open_until = None;
            guard.consecutive_failures = 0;
        }
        false
    }

    /// Returns the current consecutive failure counter.
    pub fn consecutive_failures(&self) -> u32 {
        self.breaker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .consecutive_failures
    }

    /// Atomically hot-swaps the primary [`MemoryProvider`] with zero downtime.
    ///
    /// Probes `new_primary.health()` under `health_check_timeout` BEFORE calling `ArcSwap::store()`.
    /// Fails closed (preserving the previous binding untouched) if the health probe errors,
    /// times out, or reports `healthy == false`.
    pub async fn hot_swap(
        &self,
        new_primary: Arc<dyn MemoryProvider>,
    ) -> Result<MemoryProviderHealth, CoreError> {
        let probe = tokio::time::timeout(self.config.health_check_timeout, new_primary.health())
            .await
            .map_err(|_| {
                CoreError::MemoryError(format!(
                    "hot_swap rejected: provider '{}' health probe timed out after {}ms",
                    new_primary.id(),
                    self.config.health_check_timeout.as_millis()
                ))
            })??;

        if !probe.healthy {
            return Err(CoreError::MemoryError(format!(
                "hot_swap rejected: provider '{}' reported unhealthy ({})",
                new_primary.id(),
                probe.detail.as_deref().unwrap_or("no detail")
            )));
        }

        let current = self.binding.load();
        let next = ActiveMemoryBinding {
            primary: Some(new_primary),
            fallback: Arc::clone(&current.fallback),
            bound_at: Utc::now(),
            generation: current.generation.saturating_add(1),
        };
        self.binding.store(Arc::new(next));
        self.reset_breaker();
        Ok(probe)
    }

    /// Atomically detaches the primary provider, routing all traffic to [`SessionFrameProvider`].
    pub fn detach_primary(&self) {
        let current = self.binding.load();
        let next = ActiveMemoryBinding {
            primary: None,
            fallback: Arc::clone(&current.fallback),
            bound_at: Utc::now(),
            generation: current.generation.saturating_add(1),
        };
        self.binding.store(Arc::new(next));
        self.reset_breaker();
    }

    /// Probes health of the active provider (or fallback when unbound / circuit open).
    pub async fn health(&self) -> Result<MemoryProviderHealth, CoreError> {
        let binding = self.binding.load();
        if let Some(ref primary) = binding.primary {
            if self.is_circuit_open() {
                return Ok(MemoryProviderHealth {
                    provider_id: primary.id().to_string(),
                    healthy: false,
                    latency_ms: 0,
                    detail: Some("primary_circuit_open".to_string()),
                });
            }
            match tokio::time::timeout(self.config.health_check_timeout, primary.health()).await {
                Ok(Ok(h)) => {
                    if h.healthy {
                        self.record_success();
                    }
                    return Ok(h);
                }
                Ok(Err(err)) => {
                    self.record_failure(&err.to_string());
                    return Ok(MemoryProviderHealth {
                        provider_id: primary.id().to_string(),
                        healthy: false,
                        latency_ms: 0,
                        detail: Some(err.to_string()),
                    });
                }
                Err(_) => {
                    self.record_failure("health timeout");
                    return Ok(MemoryProviderHealth {
                        provider_id: primary.id().to_string(),
                        healthy: false,
                        latency_ms: self.config.health_check_timeout.as_millis() as u64,
                        detail: Some("health probe timed out".to_string()),
                    });
                }
            }
        }
        binding.fallback.health().await
    }

    /// Compiles context via primary provider, auto-falling back to [`SessionFrameProvider`]
    /// when unbound, circuit-open, errored, or timed out.
    pub async fn compile_context(
        &self,
        input: &MemoryCompileInput,
    ) -> Result<CompiledMemoryFrame, CoreError> {
        let binding = self.binding.load();
        if let Some(ref primary) = binding.primary {
            if !self.is_circuit_open() {
                match tokio::time::timeout(self.config.op_timeout, primary.compile_context(input))
                    .await
                {
                    Ok(Ok(frame)) => {
                        self.record_success();
                        return Ok(frame);
                    }
                    Ok(Err(err)) => {
                        self.record_failure(&err.to_string());
                    }
                    Err(_) => {
                        self.record_failure("compile_context timeout");
                    }
                }
            }
        }
        binding.fallback.compile_context(input).await
    }

    /// Recalls memories via primary provider, auto-falling back to [`SessionFrameProvider`]
    /// on failure, timeout, or open circuit.
    pub async fn recall(&self, query: &MemoryQuery) -> Result<Vec<MemoryRecord>, CoreError> {
        let binding = self.binding.load();
        if let Some(ref primary) = binding.primary {
            if !self.is_circuit_open() {
                match tokio::time::timeout(self.config.op_timeout, primary.recall(query)).await {
                    Ok(Ok(records)) => {
                        self.record_success();
                        return Ok(records);
                    }
                    Ok(Err(err)) => {
                        self.record_failure(&err.to_string());
                    }
                    Err(_) => {
                        self.record_failure("recall timeout");
                    }
                }
            }
        }
        binding.fallback.recall(query).await
    }

    /// Dereferences a memory URI (clamped `<= 16 KiB`), auto-falling back on primary failure.
    pub async fn deref(&self, input: &MemoryDerefInput) -> Result<MemoryDerefBundle, CoreError> {
        let binding = self.binding.load();
        if let Some(ref primary) = binding.primary {
            if !self.is_circuit_open() {
                match tokio::time::timeout(self.config.op_timeout, primary.deref(input)).await {
                    Ok(Ok(bundle)) => {
                        self.record_success();
                        return Ok(bundle);
                    }
                    Ok(Err(err)) => {
                        self.record_failure(&err.to_string());
                    }
                    Err(_) => {
                        self.record_failure("deref timeout");
                    }
                }
            }
        }
        binding.fallback.deref(input).await
    }

    /// Persists a gated learning candidate after enforcing:
    /// 1. `AttributionVerdict::Attributed` + complete 3-field [`animus_protocol::LearningEdge`]
    /// 2. Secret redaction via [`redact_write_candidate`] (zero plaintext credentials)
    /// 3. Circuit-breaker guard (returns `Blocked { reason: "primary_circuit_open" }` when open)
    pub async fn assert_learning(
        &self,
        candidate: &MemoryWriteCandidate,
    ) -> Result<MemoryWriteOutcome, CoreError> {
        let binding = self.binding.load();
        let target_id = binding
            .primary
            .as_ref()
            .map(|p| p.id().to_string())
            .unwrap_or_else(|| binding.fallback.id().to_string());

        if let Err(reason) = validate_writeback_gate(candidate) {
            return Ok(MemoryWriteOutcome::Blocked {
                provider_id: target_id,
                reason,
            });
        }

        let (redacted, _redacted_count) = redact_write_candidate(candidate);

        let Some(ref primary) = binding.primary else {
            return binding.fallback.assert_learning(&redacted).await;
        };

        if self.is_circuit_open() {
            return Ok(MemoryWriteOutcome::Blocked {
                provider_id: primary.id().to_string(),
                reason: "primary_circuit_open".to_string(),
            });
        }

        if primary.is_read_only() {
            return Ok(MemoryWriteOutcome::SkippedReadOnly {
                provider_id: primary.id().to_string(),
            });
        }

        match tokio::time::timeout(self.config.op_timeout, primary.assert_learning(&redacted)).await
        {
            Ok(Ok(outcome)) => {
                self.record_success();
                Ok(outcome)
            }
            Ok(Err(err)) => {
                self.record_failure(&err.to_string());
                if self.is_circuit_open() {
                    Ok(MemoryWriteOutcome::Blocked {
                        provider_id: primary.id().to_string(),
                        reason: "primary_circuit_open".to_string(),
                    })
                } else {
                    Err(err)
                }
            }
            Err(_) => {
                self.record_failure("assert_learning timeout");
                if self.is_circuit_open() {
                    Ok(MemoryWriteOutcome::Blocked {
                        provider_id: primary.id().to_string(),
                        reason: "primary_circuit_open".to_string(),
                    })
                } else {
                    Err(CoreError::MemoryError(format!(
                        "provider '{}' assert_learning timed out",
                        primary.id()
                    )))
                }
            }
        }
    }

    /// Forwards memory utility feedback to the primary provider when bound and closed.
    pub async fn record_feedback(&self, input: &MemoryFeedbackInput) -> Result<(), CoreError> {
        let binding = self.binding.load();
        if let Some(ref primary) = binding.primary {
            if !self.is_circuit_open() {
                match tokio::time::timeout(self.config.op_timeout, primary.record_feedback(input))
                    .await
                {
                    Ok(Ok(())) => {
                        self.record_success();
                        return Ok(());
                    }
                    Ok(Err(err)) => {
                        self.record_failure(&err.to_string());
                    }
                    Err(_) => {
                        self.record_failure("record_feedback timeout");
                    }
                }
            }
        }
        binding.fallback.record_feedback(input).await
    }

    fn record_success(&self) {
        let mut guard = self
            .breaker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.consecutive_failures = 0;
        guard.open_until = None;
        guard.last_error = None;
    }

    fn record_failure(&self, reason: &str) {
        let mut guard = self
            .breaker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.consecutive_failures = guard.consecutive_failures.saturating_add(1);
        guard.last_error = Some(reason.to_string());
        if guard.consecutive_failures >= self.config.failure_threshold.max(1) {
            guard.open_until = Some(Instant::now() + self.config.circuit_open_duration);
        }
    }

    fn reset_breaker(&self) {
        let mut guard = self
            .breaker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.consecutive_failures = 0;
        guard.open_until = None;
        guard.last_error = None;
    }
}

fn parse_duration_ms_extra(
    extra: &BTreeMap<String, serde_json::Value>,
    keys: &[&str],
    min_ms: u64,
    max_ms: u64,
) -> Option<Duration> {
    for key in keys {
        if let Some(val) = extra.get(*key) {
            let parsed = val
                .as_u64()
                .or_else(|| val.as_str().and_then(|raw| raw.trim().parse::<u64>().ok()));
            if let Some(ms) = parsed {
                return Some(Duration::from_millis(ms.clamp(min_ms, max_ms)));
            }
        }
    }
    None
}
