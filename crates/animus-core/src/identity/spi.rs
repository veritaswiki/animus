//! Core [`IdentityProvider`] trait, [`VerifiedPrincipal`], PKCE `S256` generator, and
//! lock-free [`IdentityProviderRouter`] (`ArcSwap<Arc<dyn IdentityProvider>>`).

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use arc_swap::ArcSwap;
use async_trait::async_trait;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::error::CoreError;

/// Cryptographically verified caller principal returned by [`IdentityProvider::verify_bearer`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VerifiedPrincipal {
    pub subject: String,
    pub issuer: String,
    pub provider_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(default)]
    pub scopes: Vec<String>,
    #[serde(default)]
    pub roles: Vec<String>,
    #[serde(default)]
    pub memory_spaces: Vec<String>,
    #[serde(default)]
    pub memory_perms: Vec<String>,
    #[serde(default)]
    pub cardo_roles: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<DateTime<Utc>>,
}

/// Snapshot of an OIDC Provider's `/.well-known/openid-configuration` discovery metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OidcDiscoverySnapshot {
    pub issuer: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub userinfo_endpoint: Option<String>,
    pub jwks_uri: String,
    #[serde(default)]
    pub scopes_supported: Vec<String>,
    #[serde(default)]
    pub claims_supported: Vec<String>,
}

/// OAuth 2.1 PKCE `S256` verifier + challenge pair.
#[derive(Clone)]
pub struct PkceChallenge {
    verifier: Zeroizing<String>,
    pub challenge: String,
    pub method: &'static str,
}

impl PkceChallenge {
    pub fn verifier(&self) -> &str {
        self.verifier.as_str()
    }
}

impl fmt::Debug for PkceChallenge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PkceChallenge")
            .field("verifier", &"[REDACTED]")
            .field("challenge", &self.challenge)
            .field("method", &self.method)
            .finish()
    }
}

/// Computes an RFC 7636 PKCE `S256` challenge (`BASE64URL_NO_PAD(SHA256(verifier))`).
pub fn generate_pkce_s256(verifier: impl Into<String>) -> Result<PkceChallenge, CoreError> {
    let raw = verifier.into();
    if !(43..=128).contains(&raw.len()) {
        return Err(CoreError::Unauthorized(
            "PKCE verifier length must be between 43 and 128 characters".to_string(),
        ));
    }
    let digest = Sha256::digest(raw.as_bytes());
    let challenge = URL_SAFE_NO_PAD.encode(digest);
    Ok(PkceChallenge {
        verifier: Zeroizing::new(raw),
        challenge,
        method: "S256",
    })
}

/// Pluggable async identity provider SPI.
#[async_trait]
pub trait IdentityProvider: Send + Sync {
    fn id(&self) -> &str;
    async fn health(&self) -> Result<bool, CoreError>;

    /// Verifies a Bearer JWT (via `ArcSwap`-cached JWKS) or local opaque token (constant-time).
    /// MUST fail closed with [`CoreError::Unauthorized`] on any invalid, expired, or revoked token.
    async fn verify_bearer(
        &self,
        token: &str,
        expected_audience: &str,
    ) -> Result<VerifiedPrincipal, CoreError>;

    /// Optional OIDC discovery metadata snapshot.
    fn oidc_metadata(&self) -> Option<OidcDiscoverySnapshot> {
        None
    }
}

/// Lock-free hot-swappable [`IdentityProvider`] router backed by `ArcSwap<Arc<dyn IdentityProvider>>`.
pub struct IdentityProviderRouter {
    active: ArcSwap<Arc<dyn IdentityProvider>>,
    generation: AtomicU64,
    health_timeout: Duration,
    op_timeout: Duration,
}

impl IdentityProviderRouter {
    pub fn new(initial: Arc<dyn IdentityProvider>) -> Self {
        Self::with_timeouts(initial, Duration::from_millis(1500), Duration::from_secs(5))
    }

    pub fn with_timeouts(
        initial: Arc<dyn IdentityProvider>,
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
    pub async fn hot_swap(&self, new_provider: Arc<dyn IdentityProvider>) -> Result<(), CoreError> {
        let healthy = tokio::time::timeout(self.health_timeout, new_provider.health())
            .await
            .map_err(|_| {
                CoreError::Unauthorized(format!(
                    "identity hot_swap rejected: '{}' health check timed out",
                    new_provider.id()
                ))
            })??;
        if !healthy {
            return Err(CoreError::Unauthorized(format!(
                "identity hot_swap rejected: '{}' reported unhealthy",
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
                CoreError::Unauthorized(format!(
                    "identity provider '{}' health timed out",
                    provider.id()
                ))
            })?
    }

    pub async fn verify_bearer(
        &self,
        token: &str,
        expected_audience: &str,
    ) -> Result<VerifiedPrincipal, CoreError> {
        let provider = Arc::clone(&self.active.load());
        tokio::time::timeout(
            self.op_timeout,
            provider.verify_bearer(token, expected_audience),
        )
        .await
        .map_err(|_| {
            CoreError::Unauthorized(format!(
                "identity provider '{}' verify_bearer timed out",
                provider.id()
            ))
        })?
    }

    pub fn oidc_metadata(&self) -> Option<OidcDiscoverySnapshot> {
        self.active.load().oidc_metadata()
    }
}
