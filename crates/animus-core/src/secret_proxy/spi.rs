//! Unified hot-swappable [`SecretProvider`] SPI, `Zeroizing` short-lived leases
//! (`TTL <= 300s`), and lock-free `ArcSwap<Arc<dyn SecretProvider>>` router.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use animus_protocol::security::sha256_hex;
use arc_swap::ArcSwap;
use async_trait::async_trait;
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::error::CoreError;

/// Hard upper bound for in-memory JIT secret leases (`300` seconds).
pub const MAX_LEASE_TTL_SECS: u64 = 300;

/// Capabilities declared by a [`SecretProvider`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretProviderCaps {
    pub supports_blind_proxy: bool,
    pub supports_jit_lease: bool,
    pub supports_hitl: bool,
}

/// Short-lived in-memory secret lease (`Zeroizing<String>` wiped on `Drop`, `TTL <= 300s`).
#[derive(Clone)]
pub struct SecretLease {
    secret: Zeroizing<String>,
    pub fingerprint: String,
    pub expires_at: Option<DateTime<Utc>>,
    pub audit_id: Option<String>,
}

impl SecretLease {
    /// Constructs a new [`SecretLease`], clamping any TTL strictly to `<= MAX_LEASE_TTL_SECS`.
    pub fn new(raw: String, ttl_secs: Option<u64>, audit_id: Option<String>) -> Self {
        let digest = sha256_hex(raw.as_bytes());
        let fingerprint = digest.get(..12).unwrap_or(&digest).to_string();
        let expires_at = ttl_secs.map(|s| {
            let clamped = s.clamp(1, MAX_LEASE_TTL_SECS) as i64;
            Utc::now() + ChronoDuration::seconds(clamped)
        });
        Self {
            secret: Zeroizing::new(raw),
            fingerprint,
            expires_at,
            audit_id,
        }
    }

    /// Exposes the secret strictly at the cryptographic/request signing boundary.
    pub fn expose_for_boundary(&self) -> &str {
        self.secret.as_str()
    }

    /// Returns `true` if this lease has passed its `expires_at` timestamp.
    pub fn is_expired(&self, now: DateTime<Utc>) -> bool {
        self.expires_at.is_some_and(|exp| now >= exp)
    }
}

impl fmt::Debug for SecretLease {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecretLease")
            .field("secret", &"[REDACTED]")
            .field("fingerprint", &self.fingerprint)
            .field("expires_at", &self.expires_at)
            .field("audit_id", &self.audit_id)
            .finish()
    }
}

/// Outcome of [`SecretProvider::resolve_lease`].
#[derive(Debug, Clone)]
pub enum LeaseOutcome {
    Granted(SecretLease),
    PendingApproval {
        approval_id: String,
        audit_id: String,
    },
}

/// Outbound HTTP request delegated to an edge blind-injection proxy (`Clavis /invoke`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlindProxyRequest {
    pub service: String,
    pub credential_ref: String,
    pub method: String,
    pub url: String,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_id: Option<String>,
}

/// Sanitized HTTP response returned from [`SecretProvider::execute_blind_proxy`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SanitizedHttpResponse {
    pub status: u16,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    pub body: String,
    pub redactions: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audit_id: Option<String>,
}

/// Pluggable async secret provider SPI.
#[async_trait]
pub trait SecretProvider: Send + Sync {
    fn id(&self) -> &str;
    fn supported_schemes(&self) -> &'static [&'static str];
    fn capabilities(&self) -> SecretProviderCaps;
    async fn health(&self) -> Result<bool, CoreError>;

    async fn resolve_lease(
        &self,
        secret_ref: &str,
        purpose: &str,
    ) -> Result<LeaseOutcome, CoreError>;

    async fn execute_blind_proxy(
        &self,
        _req: &BlindProxyRequest,
    ) -> Result<SanitizedHttpResponse, CoreError> {
        Err(CoreError::SecretProviderError(format!(
            "provider '{}' does not support blind_proxy",
            self.id()
        )))
    }
}

/// Lock-free hot-swappable [`SecretProvider`] router backed by `ArcSwap<Arc<dyn SecretProvider>>`.
pub struct SecretProviderRouter {
    active: ArcSwap<Arc<dyn SecretProvider>>,
    generation: AtomicU64,
    health_timeout: Duration,
    op_timeout: Duration,
}

impl SecretProviderRouter {
    pub fn new(initial: Arc<dyn SecretProvider>) -> Self {
        Self::with_timeouts(initial, Duration::from_millis(1500), Duration::from_secs(5))
    }

    pub fn with_timeouts(
        initial: Arc<dyn SecretProvider>,
        health_timeout: Duration,
        op_timeout: Duration,
    ) -> Self {
        Self {
            active: ArcSwap::from_pointee(initial),
            generation: AtomicU64::new(1),
            health_timeout,
            op_timeout,
        }
    }

    pub fn active_provider_id(&self) -> String {
        self.active.load().id().to_string()
    }

    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    /// Probes `new_provider.health()` under `health_timeout` BEFORE atomically swapping via
    /// `ArcSwap::store()`. Fails closed (preserves old provider) on timeout, error, or unhealthy.
    pub async fn hot_swap(&self, new_provider: Arc<dyn SecretProvider>) -> Result<(), CoreError> {
        let healthy = tokio::time::timeout(self.health_timeout, new_provider.health())
            .await
            .map_err(|_| {
                CoreError::SecretProviderError(format!(
                    "secret hot_swap rejected: '{}' health check timed out",
                    new_provider.id()
                ))
            })??;
        if !healthy {
            return Err(CoreError::SecretProviderError(format!(
                "secret hot_swap rejected: '{}' reported unhealthy",
                new_provider.id()
            )));
        }
        self.active.store(Arc::new(new_provider));
        self.generation.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    pub async fn health(&self) -> Result<bool, CoreError> {
        let provider = Arc::clone(&self.active.load());
        tokio::time::timeout(self.health_timeout, provider.health())
            .await
            .map_err(|_| {
                CoreError::SecretProviderError(format!(
                    "secret provider '{}' health timed out",
                    provider.id()
                ))
            })?
    }

    pub async fn resolve_lease(
        &self,
        secret_ref: &str,
        purpose: &str,
    ) -> Result<LeaseOutcome, CoreError> {
        let provider = Arc::clone(&self.active.load());
        tokio::time::timeout(self.op_timeout, provider.resolve_lease(secret_ref, purpose))
            .await
            .map_err(|_| {
                CoreError::SecretProviderError(format!(
                    "secret provider '{}' resolve_lease timed out",
                    provider.id()
                ))
            })?
    }

    pub async fn execute_blind_proxy(
        &self,
        req: &BlindProxyRequest,
    ) -> Result<SanitizedHttpResponse, CoreError> {
        let provider = Arc::clone(&self.active.load());
        tokio::time::timeout(self.op_timeout, provider.execute_blind_proxy(req))
            .await
            .map_err(|_| {
                CoreError::SecretProviderError(format!(
                    "secret provider '{}' blind_proxy timed out",
                    provider.id()
                ))
            })?
    }
}
