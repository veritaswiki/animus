use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use arc_swap::ArcSwap;
use async_trait::async_trait;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use chrono::{DateTime, Utc};
use serde::de::DeserializeOwned;
use url::{Host, Url};

use crate::error::CoreError;
use crate::identity::jwk::{
    aud_matches, extract_str_list, select_jwk, verify_jwt_signature, JwkSet,
};
use crate::identity::spi::{
    IdentityProvider, OidcDiscoverySnapshot, PkceChallenge, VerifiedPrincipal,
};

const MAX_OIDC_RESPONSE_BYTES: usize = 256 * 1024;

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

fn build_discovery_url(issuer_base: &Url) -> Url {
    let mut url = issuer_base.clone();
    url.set_query(None);
    url.set_fragment(None);
    let base_path = url.path().trim_end_matches('/');
    let full_path = format!("{base_path}/.well-known/openid-configuration");
    url.set_path(&full_path);
    url
}

fn is_loopback_host(host: &Host<&str>) -> bool {
    match host {
        Host::Ipv4(ip) => ip.is_loopback(),
        Host::Ipv6(ip) => ip.is_loopback(),
        Host::Domain(domain) => {
            let lower = domain.trim_end_matches('.').to_ascii_lowercase();
            lower == "localhost" || lower.ends_with(".localhost")
        }
    }
}

fn is_forbidden_ipv4(ip: Ipv4Addr) -> bool {
    let octets = ip.octets();
    let is_cgnat = octets[0] == 100 && (64..=127).contains(&octets[1]);
    let is_benchmarking = octets[0] == 198 && (octets[1] == 18 || octets[1] == 19);
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || is_cgnat
        || is_benchmarking
}

fn is_forbidden_ipv6(ip: Ipv6Addr) -> bool {
    let first_seg = ip.segments()[0];
    let is_ula = (first_seg & 0xfe00) == 0xfc00;
    let is_link_local = (first_seg & 0xffc0) == 0xfe80;
    let is_site_local = (first_seg & 0xffc0) == 0xfec0;
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || ip.to_ipv4_mapped().is_some()
        || is_ula
        || is_link_local
        || is_site_local
}

fn is_forbidden_public_host(host: &Host<&str>) -> bool {
    match host {
        Host::Ipv4(ip) => is_forbidden_ipv4(*ip),
        Host::Ipv6(ip) => is_forbidden_ipv6(*ip),
        Host::Domain(domain) => {
            let lower = domain.trim_end_matches('.').to_ascii_lowercase();
            if lower.is_empty()
                || lower == "localhost"
                || lower.ends_with(".localhost")
                || lower == "metadata.google.internal"
                || lower == "metadata.goog"
                || lower.ends_with(".internal")
                || lower.ends_with(".local")
            {
                return true;
            }
            if let Ok(ip) = lower.parse::<IpAddr>() {
                return match ip {
                    IpAddr::V4(v4) => is_forbidden_ipv4(v4),
                    IpAddr::V6(v6) => is_forbidden_ipv6(v6),
                };
            }
            false
        }
    }
}

pub(crate) fn validate_oidc_endpoint(issuer_base: &Url, raw: &str) -> Result<Url, CoreError> {
    let url = Url::parse(raw).map_err(|e| CoreError::InvalidUrl {
        url: raw.to_string(),
        reason: e.to_string(),
    })?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(CoreError::InvalidUrl {
            url: raw.to_string(),
            reason: "OIDC endpoint must not contain embedded credentials".to_string(),
        });
    }
    if url.fragment().is_some() {
        return Err(CoreError::InvalidUrl {
            url: raw.to_string(),
            reason: "OIDC endpoint must not contain a fragment".to_string(),
        });
    }
    let Some(host) = url.host() else {
        return Err(CoreError::InvalidUrl {
            url: raw.to_string(),
            reason: "OIDC endpoint missing host".to_string(),
        });
    };

    if issuer_base.scheme() == "https" {
        if url.scheme() != "https" {
            return Err(CoreError::InvalidUrl {
                url: raw.to_string(),
                reason: "OIDC endpoint must use https for https issuer".to_string(),
            });
        }
        if is_forbidden_public_host(&host) {
            return Err(CoreError::InvalidUrl {
                url: raw.to_string(),
                reason: "OIDC endpoint host is forbidden".to_string(),
            });
        }
        return Ok(url);
    }

    if issuer_base.scheme() == "http" && issuer_base.host().is_some_and(|h| is_loopback_host(&h)) {
        if url.scheme() != "http" && url.scheme() != "https" {
            return Err(CoreError::InvalidUrl {
                url: raw.to_string(),
                reason: "OIDC endpoint must use http or https".to_string(),
            });
        }
        if !is_loopback_host(&host) {
            return Err(CoreError::InvalidUrl {
                url: raw.to_string(),
                reason: "loopback http issuer only permits loopback endpoints".to_string(),
            });
        }
        return Ok(url);
    }

    Err(CoreError::InvalidUrl {
        url: raw.to_string(),
        reason: "unsupported OIDC issuer scheme or host".to_string(),
    })
}

async fn read_bounded_json<T: DeserializeOwned>(
    mut resp: reqwest::Response,
    label: &str,
) -> Result<T, CoreError> {
    if let Some(len) = resp.content_length() {
        if len > MAX_OIDC_RESPONSE_BYTES as u64 {
            return Err(CoreError::Unauthorized(format!(
                "{label} response exceeds {MAX_OIDC_RESPONSE_BYTES} byte limit"
            )));
        }
    }
    let mut buf = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| CoreError::Unauthorized(format!("{label} read failed: {e}")))?
    {
        if buf.len().saturating_add(chunk.len()) > MAX_OIDC_RESPONSE_BYTES {
            return Err(CoreError::Unauthorized(format!(
                "{label} response exceeds {MAX_OIDC_RESPONSE_BYTES} byte limit"
            )));
        }
        buf.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&buf)
        .map_err(|e| CoreError::Unauthorized(format!("invalid {label} JSON: {e}")))
}

fn strip_bearer_prefix(token: &str) -> &str {
    let trimmed = token.trim();
    if let Some((scheme, rest)) = trimmed.split_once(' ') {
        if scheme.eq_ignore_ascii_case("bearer") {
            return rest.trim();
        }
    }
    trimmed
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
            cache: Arc::new(ArcSwap::from_pointee(CachedOidcState {
                discovery: None,
                jwks: JwkSet::default(),
                fetched_at: None,
            })),
        })
    }

    pub async fn refresh_discovery_and_jwks(&self) -> Result<OidcDiscoverySnapshot, CoreError> {
        let disc_url = build_discovery_url(&self.issuer_base);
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
        let discovery: OidcDiscoverySnapshot =
            read_bounded_json(disc_resp, "OIDC discovery").await?;

        if discovery.issuer.trim_end_matches('/') != self.config.issuer_url.trim_end_matches('/') {
            return Err(CoreError::Unauthorized(
                "OIDC discovery issuer mismatch".to_string(),
            ));
        }

        let jwks_url = validate_oidc_endpoint(&self.issuer_base, &discovery.jwks_uri)
            .map_err(|e| CoreError::Unauthorized(format!("invalid OIDC jwks_uri: {e}")))?;

        let jwks_resp = self
            .http
            .get(jwks_url)
            .send()
            .await
            .map_err(|e| CoreError::Unauthorized(format!("JWKS fetch failed: {e}")))?;
        if !jwks_resp.status().is_success() {
            return Err(CoreError::Unauthorized(format!(
                "JWKS fetch returned HTTP {}",
                jwks_resp.status()
            )));
        }
        let jwks: JwkSet = read_bounded_json(jwks_resp, "JWKS").await?;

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
        let cleaned = strip_bearer_prefix(token);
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
        let memory_spaces = extract_str_list(&claims, "memory_spaces");
        let memory_perms = extract_str_list(&claims, "memory_perms");
        let cardo_roles = extract_str_list(&claims, "cardo_roles");

        Ok(VerifiedPrincipal {
            subject,
            issuer: iss.to_string(),
            provider_id: self.config.provider_id.clone(),
            email,
            scopes,
            roles,
            memory_spaces,
            memory_perms,
            cardo_roles,
            expires_at: DateTime::from_timestamp(exp, 0),
        })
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
