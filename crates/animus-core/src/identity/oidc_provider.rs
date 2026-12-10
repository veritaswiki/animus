mod endpoint;
mod jwt;
#[cfg(test)]
mod tests;

use std::sync::Arc;
use std::time::{Duration, Instant};

use arc_swap::ArcSwap;
use async_trait::async_trait;
use chrono::Utc;
use url::Url;

use crate::error::CoreError;
use crate::identity::jwk::{select_jwk, verify_jwt_signature, JwkSet};
use crate::identity::spi::{
    IdentityProvider, OidcDiscoverySnapshot, PkceChallenge, VerifiedPrincipal,
};

pub(crate) use endpoint::validate_oidc_endpoint;
use endpoint::{build_discovery_url, fetch_json};
use jwt::{decode_jwt_segments, verify_claims_to_principal};

#[derive(Debug, Clone)]
pub struct OidcProviderConfig {
    pub provider_id: String,
    pub issuer_url: String,
    pub client_id: String,
    pub http_timeout: Duration,
    pub jwks_ttl: Duration,
    pub clock_skew_secs: i64,
}

#[derive(Debug, Clone, Default)]
struct CachedOidcState {
    discovery: Option<OidcDiscoverySnapshot>,
    jwks: JwkSet,
    fetched_at: Option<Instant>,
}

#[derive(Clone)]
pub struct GenericOidcIdentityProvider {
    config: OidcProviderConfig,
    issuer_base: Url,
    http: reqwest::Client,
    cache: Arc<ArcSwap<CachedOidcState>>,
}

impl GenericOidcIdentityProvider {
    pub fn new(config: OidcProviderConfig) -> Result<Self, CoreError> {
        let issuer_base = Url::parse(&config.issuer_url).map_err(|e| CoreError::InvalidUrl {
            url: config.issuer_url.clone(),
            reason: e.to_string(),
        })?;
        let http = reqwest::Client::builder()
            .timeout(config.http_timeout)
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .build()
            .map_err(|e| CoreError::HttpError(e.to_string()))?;
        Ok(Self {
            config,
            issuer_base,
            http,
            cache: Arc::new(ArcSwap::from_pointee(CachedOidcState::default())),
        })
    }

    pub async fn refresh_discovery_and_jwks(&self) -> Result<OidcDiscoverySnapshot, CoreError> {
        let discovery: OidcDiscoverySnapshot = fetch_json(
            &self.http,
            build_discovery_url(&self.issuer_base),
            "OIDC discovery",
        )
        .await?;
        if discovery.issuer.trim_end_matches('/') != self.config.issuer_url.trim_end_matches('/') {
            return Err(CoreError::Unauthorized(
                "OIDC discovery issuer mismatch".to_string(),
            ));
        }
        let jwks_url = validate_oidc_endpoint(&self.issuer_base, &discovery.jwks_uri)
            .map_err(|e| CoreError::Unauthorized(format!("invalid OIDC jwks_uri: {e}")))?;
        let jwks: JwkSet = fetch_json(&self.http, jwks_url, "JWKS").await?;
        self.cache.store(Arc::new(CachedOidcState {
            discovery: Some(discovery.clone()),
            jwks,
            fetched_at: Some(Instant::now()),
        }));
        Ok(discovery)
    }

    pub fn build_authorize_url(
        &self,
        redirect_uri: &str,
        scopes: &[&str],
        state: &str,
        pkce: &PkceChallenge,
    ) -> Result<Url, CoreError> {
        let guard = self.cache.load();
        let Some(ref disc) = guard.discovery else {
            return Err(CoreError::Unauthorized(
                "OIDC discovery metadata not yet loaded".to_string(),
            ));
        };
        let mut url = validate_oidc_endpoint(&self.issuer_base, &disc.authorization_endpoint)?;
        url.query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", &self.config.client_id)
            .append_pair("redirect_uri", redirect_uri)
            .append_pair("scope", &scopes.join(" "))
            .append_pair("state", state)
            .append_pair("code_challenge", &pkce.challenge)
            .append_pair("code_challenge_method", pkce.method);
        Ok(url)
    }

    async fn load_or_refresh_jwks(&self, wanted_kid: Option<&str>) -> Result<JwkSet, CoreError> {
        let snap = self.cache.load();
        let cache_fresh = snap
            .fetched_at
            .is_some_and(|t| t.elapsed() < self.config.jwks_ttl);
        let has_key = !snap.jwks.keys.is_empty()
            && match wanted_kid {
                Some(kid) => snap.jwks.keys.iter().any(|k| k.kid.as_deref() == Some(kid)),
                None => true,
            };
        if cache_fresh && has_key {
            return Ok(snap.jwks.clone());
        }
        match self.refresh_discovery_and_jwks().await {
            Ok(_) => Ok(self.cache.load().jwks.clone()),
            Err(_) if cache_fresh && !snap.jwks.keys.is_empty() => Ok(snap.jwks.clone()),
            Err(err) => Err(err),
        }
    }
}

#[async_trait]
impl IdentityProvider for GenericOidcIdentityProvider {
    fn id(&self) -> &str {
        &self.config.provider_id
    }

    async fn health(&self) -> Result<bool, CoreError> {
        Ok(self.refresh_discovery_and_jwks().await.is_ok())
    }

    async fn verify_bearer(
        &self,
        token: &str,
        expected_audience: &str,
    ) -> Result<VerifiedPrincipal, CoreError> {
        let decoded = decode_jwt_segments(token)?;
        let jwks = self.load_or_refresh_jwks(decoded.kid.as_deref()).await?;
        let key = select_jwk(&jwks, decoded.kid.as_deref(), &decoded.alg)?;
        verify_jwt_signature(
            key,
            &decoded.alg,
            decoded.signing_input.as_bytes(),
            &decoded.sig_bytes,
        )?;
        let expected_iss = self
            .cache
            .load()
            .discovery
            .as_ref()
            .map(|d| d.issuer.clone())
            .unwrap_or_else(|| self.config.issuer_url.trim_end_matches('/').to_string());
        verify_claims_to_principal(
            &decoded.payload_bytes,
            &expected_iss,
            expected_audience,
            &self.config.provider_id,
            self.config.clock_skew_secs,
            Utc::now().timestamp(),
        )
    }

    fn oidc_metadata(&self) -> Option<OidcDiscoverySnapshot> {
        self.cache.load().discovery.clone()
    }
}

#[derive(Clone)]
pub struct ClavisOidcIdentityProvider {
    inner: GenericOidcIdentityProvider,
}

impl ClavisOidcIdentityProvider {
    pub fn new(
        provider_id: impl Into<String>,
        clavis_issuer_url: impl Into<String>,
        client_id: impl Into<String>,
        http_timeout: Duration,
    ) -> Result<Self, CoreError> {
        let inner = GenericOidcIdentityProvider::new(OidcProviderConfig {
            provider_id: provider_id.into(),
            issuer_url: clavis_issuer_url.into(),
            client_id: client_id.into(),
            http_timeout,
            jwks_ttl: Duration::from_secs(300),
            clock_skew_secs: 30,
        })?;
        Ok(Self { inner })
    }

    pub async fn refresh_discovery_and_jwks(&self) -> Result<OidcDiscoverySnapshot, CoreError> {
        self.inner.refresh_discovery_and_jwks().await
    }

    pub fn build_authorize_url(
        &self,
        redirect_uri: &str,
        scopes: &[&str],
        state: &str,
        pkce: &PkceChallenge,
    ) -> Result<Url, CoreError> {
        self.inner
            .build_authorize_url(redirect_uri, scopes, state, pkce)
    }
}

#[async_trait]
impl IdentityProvider for ClavisOidcIdentityProvider {
    fn id(&self) -> &str {
        self.inner.id()
    }

    async fn health(&self) -> Result<bool, CoreError> {
        self.inner.health().await
    }

    async fn verify_bearer(
        &self,
        token: &str,
        expected_audience: &str,
    ) -> Result<VerifiedPrincipal, CoreError> {
        self.inner.verify_bearer(token, expected_audience).await
    }

    fn oidc_metadata(&self) -> Option<OidcDiscoverySnapshot> {
        self.inner.oidc_metadata()
    }
}
