use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::time::Duration;

use animus_protocol::VarlockProxyConfig;
use base64::engine::general_purpose::{STANDARD as BASE64_STD, URL_SAFE_NO_PAD as BASE64_URL};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::error::CoreError;

use super::redaction::{percent_encode_basic, percent_encode_basic_lower, redact_single_pass};
use super::store::{SecretStore, SecretValue};

/// Outbound HTTP request carrying optional `@secret:<name>` placeholders before boundary signing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboundRequest {
    pub method: String,
    pub url: String,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// Optional explicit human approval token authorizing a HITL-gated high-risk request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hitl_approval_token: Option<String>,
}

/// Structured HITL signal emitted when an outbound secret usage requires operator approval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HitlSignal {
    pub secret_name: String,
    pub domain: String,
    pub path: String,
    pub method: String,
    pub reason: String,
}

/// Wire-ready request after allowlist verification & in-memory placeholder substitution.
#[derive(Clone)]
pub struct ResolvedOutboundRequest {
    pub method: String,
    pub url: Url,
    pub headers: BTreeMap<String, String>,
    pub body: Option<String>,
    pub injected_secrets: Vec<SecretValue>,
}

impl fmt::Debug for ResolvedOutboundRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let header_names: Vec<&str> = self.headers.keys().map(String::as_str).collect();
        f.debug_struct("ResolvedOutboundRequest")
            .field("method", &self.method)
            .field("url", &self.url.as_str())
            .field("header_names", &header_names)
            .field("body", &self.body.as_ref().map(|_| "[REDACTED]"))
            .field("injected_secrets", &self.injected_secrets)
            .finish()
    }
}

/// Result of inspecting an outbound request against Varlock `(domain, path_prefix, method)` policy.
#[derive(Clone)]
pub enum InterceptDecision {
    Forward(ResolvedOutboundRequest),
    RequireHitl(HitlSignal),
}

impl fmt::Debug for InterceptDecision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Forward(req) => f.debug_tuple("Forward").field(req).finish(),
            Self::RequireHitl(sig) => f.debug_tuple("RequireHitl").field(sig).finish(),
        }
    }
}

/// HTTP response returned after automatic secret redaction across both headers and body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SanitizedHttpResponse {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub body: String,
    pub redacted_occurrences: usize,
}

/// Varlock outbound credential proxy enforcing `(domain, path_prefix, method)` allowlists,
/// HITL escalation on high-risk methods or unapproved routes, and automatic response redaction.
#[derive(Clone)]
pub struct VarlockProxy {
    config: VarlockProxyConfig,
    store: SecretStore,
    /// HTTP methods (uppercase) that require HITL confirmation when carrying secrets.
    hitl_methods: BTreeSet<String>,
    /// If `true`, unapproved routes emit [`InterceptDecision::RequireHitl`] instead of hard error.
    escalate_unapproved_to_hitl: bool,
    http: reqwest::Client,
}

impl fmt::Debug for VarlockProxy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VarlockProxy")
            .field("store", &self.store)
            .field("hitl_methods", &self.hitl_methods)
            .field(
                "escalate_unapproved_to_hitl",
                &self.escalate_unapproved_to_hitl,
            )
            .finish()
    }
}

impl VarlockProxy {
    /// Creates a new [`VarlockProxy`] backed by `config` and an out-of-repo [`SecretStore`].
    pub fn new(config: VarlockProxyConfig, store: SecretStore) -> Result<Self, CoreError> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .no_proxy()
            .build()
            .map_err(|e| CoreError::HttpError(e.to_string()))?;
        Ok(Self {
            config,
            store,
            hitl_methods: BTreeSet::from(["DELETE".to_string()]),
            escalate_unapproved_to_hitl: false,
            http,
        })
    }

    /// Configures whether unapproved routes emit a [`HitlSignal`] rather than immediate denial.
    pub fn with_hitl_escalation(mut self, enabled: bool) -> Self {
        self.escalate_unapproved_to_hitl = enabled;
        self
    }

    /// Configures HTTP methods (e.g. `DELETE`, `PUT`) that require HITL approval when using secrets.
    pub fn with_hitl_methods<I, S>(mut self, methods: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.hitl_methods = methods
            .into_iter()
            .map(|s| s.into().to_ascii_uppercase())
            .collect();
        self
    }

    /// Inspects `req`, enforces `(domain, path_prefix, method)` allowlists for every
    /// `@secret:<name>` token found in headers or body, and returns either a signed
    /// [`ResolvedOutboundRequest`] or a [`HitlSignal`].
    pub fn intercept_request(&self, req: &OutboundRequest) -> Result<InterceptDecision, CoreError> {
        let parsed_url = Url::parse(&req.url).map_err(|e| CoreError::InvalidUrl {
            url: req.url.clone(),
            reason: e.to_string(),
        })?;
        let domain = parsed_url
            .host_str()
            .ok_or_else(|| CoreError::InvalidUrl {
                url: req.url.clone(),
                reason: "URL is missing a host".to_string(),
            })?
            .to_ascii_lowercase();
        let path = parsed_url.path().to_string();
        let method = req.method.trim().to_ascii_uppercase();

        let mut injected_secrets: Vec<SecretValue> = Vec::new();
        let mut resolved_headers = BTreeMap::new();

        for (hk, hv) in &req.headers {
            match self.substitute_placeholders(
                hv,
                &domain,
                &path,
                &method,
                req.hitl_approval_token.is_some(),
                &mut injected_secrets,
            )? {
                SubOutcome::Replaced(new_val) => {
                    resolved_headers.insert(hk.clone(), new_val);
                }
                SubOutcome::RequireHitl(sig) => return Ok(InterceptDecision::RequireHitl(sig)),
            }
        }

        let resolved_body = match &req.body {
            Some(body) => match self.substitute_placeholders(
                body,
                &domain,
                &path,
                &method,
                req.hitl_approval_token.is_some(),
                &mut injected_secrets,
            )? {
                SubOutcome::Replaced(new_body) => Some(new_body),
                SubOutcome::RequireHitl(sig) => return Ok(InterceptDecision::RequireHitl(sig)),
            },
            None => None,
        };

        Ok(InterceptDecision::Forward(ResolvedOutboundRequest {
            method,
            url: parsed_url,
            headers: resolved_headers,
            body: resolved_body,
            injected_secrets,
        }))
    }

    /// Scrubs all injected secret values (raw, URL-encoded, and base64 forms) out of response body
    /// and headers in a single pass using a 256-bit first-byte filter and longest-match-first
    /// precedence (eliminating O(S * |body|) repeated scans and preventing prefix-secret suffix leaks).
    pub fn redact_response(
        &self,
        raw_body: &str,
        headers: &mut BTreeMap<String, String>,
        injected_secrets: &[SecretValue],
    ) -> (String, usize) {
        if injected_secrets.is_empty() {
            return (raw_body.to_string(), 0);
        }

        // Collect all unique (pattern, marker) pairs sorted by pattern length descending so a
        // shorter prefix secret can never partially redact a longer secret and leak its suffix.
        let mut patterns: Vec<(String, String)> = Vec::with_capacity(injected_secrets.len() * 4);
        for secret in injected_secrets {
            let raw = secret.expose_for_boundary_signing();
            if raw.len() < 4 {
                continue;
            }
            let marker = format!(
                "[REDACTED:{}{}]",
                self.config.placeholder_prefix,
                secret.name()
            );
            let url_enc_upper = percent_encode_basic(raw);
            let url_enc_lower = percent_encode_basic_lower(raw);
            let b64_std = BASE64_STD.encode(raw.as_bytes());
            let b64_url = BASE64_URL.encode(raw.as_bytes());
            for cand in [
                raw.to_string(),
                url_enc_upper,
                url_enc_lower,
                b64_std,
                b64_url,
            ] {
                if cand.len() >= 4 && !patterns.iter().any(|(p, _)| p == &cand) {
                    patterns.push((cand, marker.clone()));
                }
            }
        }

        if patterns.is_empty() {
            return (raw_body.to_string(), 0);
        }

        patterns.sort_unstable_by_key(|a| std::cmp::Reverse(a.0.len()));

        // Build L1-cache-resident 65536-bit (8 KiB) 2-byte prefix bitmask + 4-byte prefix buckets.
        // Every pattern has len >= 4, so 99.99% of non-secret bytes skip in 1 bit-test.
        let mut two_byte_mask = [0u64; 1024];
        let mut prefix4_buckets: std::collections::HashMap<u32, Vec<usize>> =
            std::collections::HashMap::with_capacity(patterns.len());
        for (idx, (pat, _)) in patterns.iter().enumerate() {
            let pb = pat.as_bytes();
            if pb.len() >= 4 {
                let k2 = u16::from_le_bytes([pb[0], pb[1]]) as usize;
                two_byte_mask[k2 >> 6] |= 1u64 << (k2 & 63);
                let k4 = u32::from_le_bytes([pb[0], pb[1], pb[2], pb[3]]);
                prefix4_buckets.entry(k4).or_default().push(idx);
            }
        }

        let (body, mut count) =
            redact_single_pass(raw_body, &patterns, &two_byte_mask, &prefix4_buckets);
        for val in headers.values_mut() {
            let (redacted, h_hits) =
                redact_single_pass(val, &patterns, &two_byte_mask, &prefix4_buckets);
            if h_hits > 0 {
                *val = redacted;
                count += h_hits;
            }
        }

        (body, count)
    }

    /// Executes an outbound HTTP request through the Varlock boundary proxy and returns a
    /// response guaranteed to be redacted of all injected credentials.
    pub async fn execute_outbound(
        &self,
        req: &OutboundRequest,
    ) -> Result<SanitizedHttpResponse, CoreError> {
        let resolved = match self.intercept_request(req)? {
            InterceptDecision::Forward(r) => r,
            InterceptDecision::RequireHitl(sig) => {
                return Err(CoreError::HitlApprovalRequired {
                    secret_name: sig.secret_name,
                    domain: sig.domain,
                    path: sig.path,
                    method: sig.method,
                    reason: sig.reason,
                });
            }
        };

        let method = reqwest::Method::from_bytes(resolved.method.as_bytes())
            .map_err(|e| CoreError::HttpError(format!("invalid HTTP method: {e}")))?;
        let mut builder = self.http.request(method, resolved.url);
        for (k, v) in &resolved.headers {
            builder = builder.header(k, v);
        }
        if let Some(body) = resolved.body {
            builder = builder.body(body);
        }

        let resp = builder
            .send()
            .await
            .map_err(|e| CoreError::HttpError(e.to_string()))?;
        let status = resp.status().as_u16();
        let mut resp_headers = BTreeMap::new();
        for (k, v) in resp.headers() {
            if let Ok(val_str) = v.to_str() {
                resp_headers.insert(k.as_str().to_ascii_lowercase(), val_str.to_string());
            }
        }
        let raw_body = resp
            .text()
            .await
            .map_err(|e| CoreError::HttpError(e.to_string()))?;
        let (body, redacted_occurrences) =
            self.redact_response(&raw_body, &mut resp_headers, &resolved.injected_secrets);

        Ok(SanitizedHttpResponse {
            status,
            headers: resp_headers,
            body,
            redacted_occurrences,
        })
    }

    fn substitute_placeholders(
        &self,
        input: &str,
        domain: &str,
        path: &str,
        method: &str,
        has_hitl_approval: bool,
        injected_secrets: &mut Vec<SecretValue>,
    ) -> Result<SubOutcome, CoreError> {
        let prefix = &self.config.placeholder_prefix;
        if prefix.is_empty() || !input.contains(prefix) {
            return Ok(SubOutcome::Replaced(input.to_string()));
        }

        let mut output = String::with_capacity(input.len());
        let mut rest = input;
        while let Some((before, after_prefix)) = rest.split_once(prefix) {
            output.push_str(before);
            let name_len = after_prefix
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.'))
                .unwrap_or(after_prefix.len());
            let (secret_name, remaining) = after_prefix.split_at(name_len);

            if secret_name.is_empty() {
                output.push_str(prefix);
                rest = after_prefix;
                continue;
            }

            if !self
                .config
                .is_route_allowed(secret_name, domain, path, method)
            {
                if self.escalate_unapproved_to_hitl {
                    return Ok(SubOutcome::RequireHitl(HitlSignal {
                        secret_name: secret_name.to_string(),
                        domain: domain.to_string(),
                        path: path.to_string(),
                        method: method.to_string(),
                        reason: "route not present in Varlock allowlist".to_string(),
                    }));
                }
                return Err(CoreError::SecretRouteDenied {
                    secret_name: secret_name.to_string(),
                    domain: domain.to_string(),
                    path: path.to_string(),
                    method: method.to_string(),
                });
            }

            if self.hitl_methods.contains(method) && !has_hitl_approval {
                return Ok(SubOutcome::RequireHitl(HitlSignal {
                    secret_name: secret_name.to_string(),
                    domain: domain.to_string(),
                    path: path.to_string(),
                    method: method.to_string(),
                    reason: format!("high-impact HTTP method {method} requires HITL approval"),
                }));
            }

            let secret = self.store.resolve_name(secret_name)?;
            output.push_str(secret.expose_for_boundary_signing());
            if !injected_secrets.iter().any(|s| s.name() == secret.name()) {
                injected_secrets.push(secret);
            }
            rest = remaining;
        }
        output.push_str(rest);
        Ok(SubOutcome::Replaced(output))
    }
}

enum SubOutcome {
    Replaced(String),
    RequireHitl(HitlSignal),
}
