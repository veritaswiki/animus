use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use animus_protocol::VarlockProxyConfig;
use base64::engine::general_purpose::{STANDARD as BASE64_STD, URL_SAFE_NO_PAD as BASE64_URL};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use url::{Host, Url};

use crate::error::CoreError;

use super::redaction::{percent_encode_basic, percent_encode_basic_lower, redact_single_pass};
use super::store::{SecretStore, SecretValue};

const MAX_PROXY_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
const ALIBABA_METADATA_IPV4: Ipv4Addr = Ipv4Addr::new(100, 100, 100, 200);
const AWS_EC2_METADATA_IPV6: Ipv6Addr = Ipv6Addr::new(0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254);

fn is_loopback_host(host: &Host<&str>) -> bool {
    match host {
        Host::Domain(domain) => domain
            .trim_end_matches('.')
            .eq_ignore_ascii_case("localhost"),
        Host::Ipv4(ip) => *ip == Ipv4Addr::LOCALHOST,
        Host::Ipv6(ip) => *ip == Ipv6Addr::LOCALHOST,
    }
}

fn is_blocked_ipv4(ip: Ipv4Addr) -> bool {
    ip.is_unspecified() || ip.is_link_local() || ip == ALIBABA_METADATA_IPV4
}

fn is_blocked_ipv6(ip: Ipv6Addr) -> bool {
    let is_link_local = (ip.segments()[0] & 0xffc0) == 0xfe80;
    ip.is_unspecified()
        || is_link_local
        || ip == AWS_EC2_METADATA_IPV6
        || ip.to_ipv4_mapped().is_some_and(is_blocked_ipv4)
}

fn is_blocked_host(host: &Host<&str>) -> bool {
    match host {
        Host::Domain(domain) => {
            let norm = domain.trim_end_matches('.').to_ascii_lowercase();
            norm.is_empty()
                || norm == "metadata.google.internal"
                || norm == "metadata.goog"
                || norm.ends_with(".metadata.google.internal")
                || norm.ends_with(".metadata.goog")
        }
        Host::Ipv4(ip) => is_blocked_ipv4(*ip),
        Host::Ipv6(ip) => is_blocked_ipv6(*ip),
    }
}

fn validate_outbound_url(parsed_url: &Url, raw_url: &str) -> Result<(), CoreError> {
    if !parsed_url.username().is_empty() || parsed_url.password().is_some() {
        return Err(CoreError::InvalidUrl {
            url: raw_url.to_string(),
            reason: "URL must not contain embedded credentials".to_string(),
        });
    }
    let host = parsed_url.host().ok_or_else(|| CoreError::InvalidUrl {
        url: raw_url.to_string(),
        reason: "URL is missing a host".to_string(),
    })?;
    match parsed_url.scheme() {
        "https" => {}
        "http" if is_loopback_host(&host) => {}
        other => {
            return Err(CoreError::InvalidUrl {
                url: raw_url.to_string(),
                reason: format!("disallowed URL scheme '{other}' for host"),
            });
        }
    }
    if is_blocked_host(&host) {
        return Err(CoreError::InvalidUrl {
            url: raw_url.to_string(),
            reason: "URL targets a blocked metadata, link-local, or unspecified address"
                .to_string(),
        });
    }
    Ok(())
}

fn has_header_ctl(s: &str) -> bool {
    s.bytes().any(|b| matches!(b, b'\r' | b'\n' | b'\0'))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboundRequest {
    pub method: String,
    pub url: String,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hitl_approval_token: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HitlSignal {
    pub secret_name: String,
    pub domain: String,
    pub path: String,
    pub method: String,
    pub reason: String,
}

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SanitizedHttpResponse {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub body: String,
    pub redacted_occurrences: usize,
}

#[derive(Clone)]
pub struct VarlockProxy {
    config: VarlockProxyConfig,
    store: SecretStore,
    hitl_methods: BTreeSet<String>,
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
    pub fn new(config: VarlockProxyConfig, store: SecretStore) -> Result<Self, CoreError> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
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

    pub fn with_hitl_escalation(mut self, enabled: bool) -> Self {
        self.escalate_unapproved_to_hitl = enabled;
        self
    }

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

    pub fn intercept_request(&self, req: &OutboundRequest) -> Result<InterceptDecision, CoreError> {
        let parsed_url = Url::parse(&req.url).map_err(|e| CoreError::InvalidUrl {
            url: req.url.clone(),
            reason: e.to_string(),
        })?;
        validate_outbound_url(&parsed_url, &req.url)?;
        let domain = parsed_url
            .host_str()
            .ok_or_else(|| CoreError::InvalidUrl {
                url: req.url.clone(),
                reason: "URL is missing a host".to_string(),
            })?
            .to_ascii_lowercase();
        let path = parsed_url.path().to_string();
        let method = req.method.trim().to_ascii_uppercase();
        let has_hitl_approval = req
            .hitl_approval_token
            .as_deref()
            .is_some_and(|t| !t.trim().is_empty());

        let mut injected_secrets: Vec<SecretValue> = Vec::new();
        let mut resolved_headers = BTreeMap::new();

        for (hk, hv) in &req.headers {
            if hk.trim().eq_ignore_ascii_case("host") {
                return Err(CoreError::HttpError(
                    "forbidden outbound Host header override".to_string(),
                ));
            }
            if has_header_ctl(hk) || has_header_ctl(hv) {
                return Err(CoreError::HttpError(
                    "outbound header contains forbidden control characters".to_string(),
                ));
            }
            match self.substitute_placeholders(
                hv,
                &domain,
                &path,
                &method,
                has_hitl_approval,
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
                has_hitl_approval,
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

    pub fn redact_response(
        &self,
        raw_body: &str,
        headers: &mut BTreeMap<String, String>,
        injected_secrets: &[SecretValue],
    ) -> (String, usize) {
        if injected_secrets.is_empty() {
            return (raw_body.to_string(), 0);
        }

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

        let mut resp = builder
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
        let mut raw_bytes: Vec<u8> = Vec::new();
        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|e| CoreError::HttpError(e.to_string()))?
        {
            if raw_bytes.len().saturating_add(chunk.len()) > MAX_PROXY_RESPONSE_BYTES {
                return Err(CoreError::HttpError(format!(
                    "outbound response body exceeded {MAX_PROXY_RESPONSE_BYTES} byte limit"
                )));
            }
            raw_bytes.extend_from_slice(&chunk);
        }
        let raw_body = String::from_utf8_lossy(&raw_bytes).into_owned();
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

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use animus_protocol::VarlockRoute;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    fn test_proxy_for(domain: &str, path_prefix: &str) -> VarlockProxy {
        let cfg = VarlockProxyConfig {
            enabled: true,
            placeholder_prefix: "@secret:".to_string(),
            scrub_env: true,
            allowed_routes: vec![VarlockRoute {
                secret_name: "api_key".to_string(),
                domain: domain.to_string(),
                path_prefix: path_prefix.to_string(),
                methods: vec!["GET".to_string(), "DELETE".to_string()],
            }],
        };
        let store = SecretStore::from_map(
            BTreeMap::from([("api_key".to_string(), "fixture-proxy-val-7788".to_string())]),
            false,
        );
        VarlockProxy::new(cfg, store).unwrap()
    }

    #[test]
    fn intercept_rejects_ssrf_plaintext_http_credentials_host_header_and_blank_hitl() {
        let proxy = test_proxy_for("api.example.com", "/v1/repos");

        let alibaba_meta = format!("https://{ALIBABA_METADATA_IPV4}/latest/meta-data/");
        for bad_url in [
            "http://api.example.com/v1/repos",
            "https://user:pass@example.com/v1/repos",
            "https://user@example.com/v1/repos",
            "https://169.254.169.254/latest/meta-data/",
            "https://[::ffff:169.254.169.254]/latest/meta-data/",
            "https://[fd00:ec2::254]/latest/meta-data/",
            alibaba_meta.as_str(),
            "https://metadata.google.internal./computeMetadata/v1/",
            "https://metadata.goog./computeMetadata/v1/",
            "https://0.0.0.0/v1/repos",
            "https://[::]/v1/repos",
        ] {
            let req = OutboundRequest {
                method: "GET".to_string(),
                url: bad_url.to_string(),
                headers: BTreeMap::new(),
                body: None,
                hitl_approval_token: None,
            };
            assert!(
                matches!(
                    proxy.intercept_request(&req),
                    Err(CoreError::InvalidUrl { .. })
                ),
                "expected InvalidUrl for {bad_url}"
            );
        }

        let host_override = OutboundRequest {
            method: "GET".to_string(),
            url: "https://api.example.com/v1/repos".to_string(),
            headers: BTreeMap::from([("Host".to_string(), "evil.example.com".to_string())]),
            body: None,
            hitl_approval_token: None,
        };
        assert!(matches!(
            proxy.intercept_request(&host_override),
            Err(CoreError::HttpError(_))
        ));

        let crlf_header = OutboundRequest {
            method: "GET".to_string(),
            url: "https://api.example.com/v1/repos".to_string(),
            headers: BTreeMap::from([("X-Test".to_string(), "ok\r\nX-Injected: 1".to_string())]),
            body: None,
            hitl_approval_token: None,
        };
        assert!(matches!(
            proxy.intercept_request(&crlf_header),
            Err(CoreError::HttpError(_))
        ));

        let blank_hitl = OutboundRequest {
            method: "DELETE".to_string(),
            url: "https://api.example.com/v1/repos/123".to_string(),
            headers: BTreeMap::from([(
                "Authorization".to_string(),
                "Bearer @secret:api_key".to_string(),
            )]),
            body: None,
            hitl_approval_token: Some("   \t ".to_string()),
        };
        assert!(matches!(
            proxy.intercept_request(&blank_hitl).unwrap(),
            InterceptDecision::RequireHitl(_)
        ));
    }

    #[tokio::test]
    async fn execute_outbound_blocks_redirects_and_oversized_bodies() {
        let redirect_hits = Arc::new(AtomicUsize::new(0));
        let hits_clone = Arc::clone(&redirect_hits);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let hits = Arc::clone(&hits_clone);
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req_text = String::from_utf8_lossy(&buf[..n]);
                    let first_line = req_text.lines().next().unwrap_or("");
                    if first_line.starts_with("GET /v1/redirect") {
                        let resp = format!(
                            "HTTP/1.1 302 Found\r\nLocation: http://{addr}/v1/leaked\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                    } else if first_line.starts_with("GET /v1/leaked") {
                        hits.fetch_add(1, Ordering::SeqCst);
                        let resp =
                            "HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\nleaked";
                        let _ = sock.write_all(resp.as_bytes()).await;
                    } else if first_line.starts_with("GET /v1/huge") {
                        let oversized = vec![b'A'; MAX_PROXY_RESPONSE_BYTES + 1024];
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            oversized.len()
                        );
                        let _ = sock.write_all(header.as_bytes()).await;
                        let _ = sock.write_all(&oversized).await;
                    }
                });
            }
        });

        let proxy = test_proxy_for("127.0.0.1", "/v1");

        let redirect_req = OutboundRequest {
            method: "GET".to_string(),
            url: format!("http://{addr}/v1/redirect"),
            headers: BTreeMap::from([(
                "Authorization".to_string(),
                "Bearer @secret:api_key".to_string(),
            )]),
            body: None,
            hitl_approval_token: None,
        };
        let redirect_resp = proxy.execute_outbound(&redirect_req).await.unwrap();
        assert_eq!(redirect_resp.status, 302);
        assert_eq!(redirect_hits.load(Ordering::SeqCst), 0);

        let huge_req = OutboundRequest {
            method: "GET".to_string(),
            url: format!("http://{addr}/v1/huge"),
            headers: BTreeMap::from([(
                "Authorization".to_string(),
                "Bearer @secret:api_key".to_string(),
            )]),
            body: None,
            hitl_approval_token: None,
        };
        assert!(matches!(
            proxy.execute_outbound(&huge_req).await,
            Err(CoreError::HttpError(_))
        ));
    }
}
