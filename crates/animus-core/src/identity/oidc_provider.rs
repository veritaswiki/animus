//! OIDC Discovery + `ArcSwap`-cached JWKS + PKCE `S256` [`ClavisOidcIdentityProvider`]
//! (first-class default) and [`GenericOidcIdentityProvider`].

use std::sync::Arc;
use std::time::{Duration, Instant};

use arc_swap::ArcSwap;
use async_trait::async_trait;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use chrono::{DateTime, Utc};
use url::Url;

use crate::error::CoreError;
use crate::identity::jwk::{
    aud_matches, extract_str_list, select_jwk, verify_jwt_signature, JwkSet,
};
use crate::identity::spi::{
    IdentityProvider, OidcDiscoverySnapshot, PkceChallenge, VerifiedPrincipal,
};

/// Configuration for [`ClavisOidcIdentityProvider`] / [`GenericOidcIdentityProvider`].
#[derive(Debug, Clone)]
pub struct OidcProviderConfig {
    pub provider_id: String,
    pub issuer_url: String,
    pub client_id: String,
    pub http_timeout: Duration,
    pub jwks_ttl: Duration,
    pub clock_skew_secs: i64,
}

#[derive(Debug, Clone)]
struct CachedOidcState {
    discovery: Option<OidcDiscoverySnapshot>,
    jwks: JwkSet,
    fetched_at: Option<Instant>,
}

/// Shared OIDC + `ArcSwap`-cached JWKS verification engine.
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
            .no_proxy()
            .build()
            .map_err(|e| CoreError::HttpError(e.to_string()))?;
        Ok(Self {
            config,
            issuer_base,
            http,
            cache: Arc::new(ArcSwap::from_pointee(CachedOidcState {
                discovery: None,
                jwks: JwkSet::default(),
                fetched_at: None,
            })),
        })
    }

    /// Fetches `/.well-known/openid-configuration` + `jwks_uri` and atomically stores them
    /// in the `ArcSwap` cache.
    pub async fn refresh_discovery_and_jwks(&self) -> Result<OidcDiscoverySnapshot, CoreError> {
        let disc_url = self
            .issuer_base
            .join("/.well-known/openid-configuration")
            .map_err(|e| CoreError::InvalidUrl {
                url: self.config.issuer_url.clone(),
                reason: e.to_string(),
            })?;
        let disc_resp = self
            .http
            .get(disc_url)
            .send()
            .await
            .map_err(|e| CoreError::Unauthorized(format!("OIDC discovery failed: {e}")))?;
        if !disc_resp.status().is_success() {
            return Err(CoreError::Unauthorized(format!(
                "OIDC discovery returned HTTP {}",
                disc_resp.status()
            )));
        }
        let discovery: OidcDiscoverySnapshot = disc_resp
            .json()
            .await
            .map_err(|e| CoreError::Unauthorized(format!("invalid OIDC discovery JSON: {e}")))?;

        let jwks_resp = self
            .http
            .get(&discovery.jwks_uri)
            .send()
            .await
            .map_err(|e| CoreError::Unauthorized(format!("JWKS fetch failed: {e}")))?;
        if !jwks_resp.status().is_success() {
            return Err(CoreError::Unauthorized(format!(
                "JWKS fetch returned HTTP {}",
                jwks_resp.status()
            )));
        }
        let jwks: JwkSet = jwks_resp
            .json()
            .await
            .map_err(|e| CoreError::Unauthorized(format!("invalid JWKS JSON: {e}")))?;

        self.cache.store(Arc::new(CachedOidcState {
            discovery: Some(discovery.clone()),
            jwks,
            fetched_at: Some(Instant::now()),
        }));
        Ok(discovery)
    }

    /// Builds an OAuth 2.1 PKCE `S256` authorization URL from cached discovery metadata.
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
        let mut url =
            Url::parse(&disc.authorization_endpoint).map_err(|e| CoreError::InvalidUrl {
                url: disc.authorization_endpoint.clone(),
                reason: e.to_string(),
            })?;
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
        let cleaned = token.strip_prefix("Bearer ").unwrap_or(token).trim();
        let parts: Vec<&str> = cleaned.split('.').collect();
        if parts.len() != 3 {
            return Err(CoreError::Unauthorized(
                "malformed JWT: expected 3 segments".to_string(),
            ));
        }
        let header_bytes = URL_SAFE_NO_PAD
            .decode(parts[0])
            .map_err(|_| CoreError::Unauthorized("invalid JWT header base64".to_string()))?;
        let payload_bytes = URL_SAFE_NO_PAD
            .decode(parts[1])
            .map_err(|_| CoreError::Unauthorized("invalid JWT payload base64".to_string()))?;
        let sig_bytes = URL_SAFE_NO_PAD
            .decode(parts[2])
            .map_err(|_| CoreError::Unauthorized("invalid JWT signature base64".to_string()))?;

        let header: serde_json::Value = serde_json::from_slice(&header_bytes)
            .map_err(|_| CoreError::Unauthorized("invalid JWT header JSON".to_string()))?;
        let alg = header
            .get("alg")
            .and_then(|v| v.as_str())
            .ok_or_else(|| CoreError::Unauthorized("JWT missing alg".to_string()))?;
        let kid = header.get("kid").and_then(|v| v.as_str());

        let jwks = self.load_or_refresh_jwks(kid).await?;
        let key = select_jwk(&jwks, kid, alg)?;
        let signing_input = format!("{}.{}", parts[0], parts[1]);
        verify_jwt_signature(key, alg, signing_input.as_bytes(), &sig_bytes)?;

        let claims: serde_json::Value = serde_json::from_slice(&payload_bytes)
            .map_err(|_| CoreError::Unauthorized("invalid JWT claims JSON".to_string()))?;

        let expected_iss = self
            .cache
            .load()
            .discovery
            .as_ref()
            .map(|d| d.issuer.clone())
            .unwrap_or_else(|| self.config.issuer_url.trim_end_matches('/').to_string());
        let iss = claims
            .get("iss")
            .and_then(|v| v.as_str())
            .ok_or_else(|| CoreError::Unauthorized("JWT missing iss".to_string()))?;
        if iss.trim_end_matches('/') != expected_iss.trim_end_matches('/') {
            return Err(CoreError::Unauthorized("JWT issuer mismatch".to_string()));
        }

        if !expected_audience.is_empty() && !aud_matches(&claims, expected_audience) {
            return Err(CoreError::Unauthorized("JWT audience mismatch".to_string()));
        }

        let now_ts = Utc::now().timestamp();
        let exp = claims
            .get("exp")
            .and_then(|v| v.as_i64())
            .ok_or_else(|| CoreError::Unauthorized("JWT missing exp".to_string()))?;
        if now_ts > exp.saturating_add(self.config.clock_skew_secs) {
            return Err(CoreError::Unauthorized("JWT expired".to_string()));
        }
        if let Some(nbf) = claims.get("nbf").and_then(|v| v.as_i64()) {
            if now_ts.saturating_add(self.config.clock_skew_secs) < nbf {
                return Err(CoreError::Unauthorized("JWT not yet valid".to_string()));
            }
        }

        let subject = claims
            .get("sub")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| CoreError::Unauthorized("JWT missing sub".to_string()))?
            .to_string();
        let email = claims
            .get("email")
            .and_then(|v| v.as_str())
            .map(ToOwned::to_owned);
        let scopes = claims
            .get("scope")
            .and_then(|v| v.as_str())
            .map(|s| s.split_whitespace().map(ToOwned::to_owned).collect())
            .unwrap_or_default();
        let roles = extract_str_list(&claims, "roles");
        let norma_spaces = extract_str_list(&claims, "norma_spaces");
        let norma_perms = extract_str_list(&claims, "norma_perms");
        let cardo_roles = extract_str_list(&claims, "cardo_roles");

        Ok(VerifiedPrincipal {
            subject,
            issuer: iss.to_string(),
            provider_id: self.config.provider_id.clone(),
            email,
            scopes,
            roles,
            norma_spaces,
            norma_perms,
            cardo_roles,
            expires_at: DateTime::from_timestamp(exp, 0),
        })
    }

    fn oidc_metadata(&self) -> Option<OidcDiscoverySnapshot> {
        self.cache.load().discovery.clone()
    }
}

/// First-class default Clavis OIDC [`IdentityProvider`] (wraps [`GenericOidcIdentityProvider`]
/// with Clavis discovery + `norma_spaces`/`norma_perms`/`cardo_roles` claim projection).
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
