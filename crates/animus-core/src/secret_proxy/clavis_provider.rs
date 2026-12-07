use std::collections::BTreeMap;
use std::fmt;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use animus_protocol::security::RedactionPipeline;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use url::{Host, Url};
use zeroize::Zeroizing;

use crate::error::CoreError;
use crate::secret_proxy::secret_ref::*;
use crate::secret_proxy::spi::{
    BlindProxyRequest, LeaseOutcome, SanitizedHttpResponse, SecretLease, SecretProvider,
    SecretProviderCaps, MAX_LEASE_TTL_SECS,
};

const MAX_CLAVIS_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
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

fn validate_clavis_base_url(parsed: &Url, raw_url: &str) -> Result<(), CoreError> {
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(CoreError::InvalidUrl {
            url: raw_url.to_string(),
            reason: "clavis base_url must not contain embedded credentials".to_string(),
        });
    }
    let host = parsed.host().ok_or_else(|| CoreError::InvalidUrl {
        url: raw_url.to_string(),
        reason: "clavis base_url is missing a host".to_string(),
    })?;
    match parsed.scheme() {
        "https" => {}
        "http" if is_loopback_host(&host) => {}
        other => {
            return Err(CoreError::InvalidUrl {
                url: raw_url.to_string(),
                reason: format!("disallowed clavis base_url scheme '{other}' for host"),
            });
        }
    }
    if is_blocked_host(&host) {
        return Err(CoreError::InvalidUrl {
            url: raw_url.to_string(),
            reason:
                "clavis base_url targets a blocked metadata, link-local, or unspecified address"
                    .to_string(),
        });
    }
    Ok(())
}

fn is_valid_approval_id(approval_id: &str) -> bool {
    !approval_id.is_empty()
        && approval_id.len() <= 128
        && approval_id != "."
        && approval_id != ".."
        && !approval_id.contains("..")
        && approval_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

async fn read_bounded_json(
    mut resp: reqwest::Response,
    context: &str,
) -> Result<serde_json::Value, CoreError> {
    let mut raw_bytes: Vec<u8> = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| {
        CoreError::SecretProviderError(format!("clavis {context} body read failed: {e}"))
    })? {
        if raw_bytes.len().saturating_add(chunk.len()) > MAX_CLAVIS_RESPONSE_BYTES {
            return Err(CoreError::SecretProviderError(format!(
                "clavis {context} response body exceeded {MAX_CLAVIS_RESPONSE_BYTES} byte limit"
            )));
        }
        raw_bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&raw_bytes)
        .map_err(|e| CoreError::SecretProviderError(format!("invalid {context} JSON: {e}")))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClavisApprovalStatus {
    pub approval_id: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audit_id: Option<String>,
}

#[derive(Clone)]
pub struct ClavisSecretProvider {
    provider_id: String,
    base_url: Url,
    agent_token: Zeroizing<String>,
    timeout: Duration,
    http: reqwest::Client,
}

impl fmt::Debug for ClavisSecretProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClavisSecretProvider")
            .field("provider_id", &self.provider_id)
            .field("base_url", &self.base_url.as_str())
            .field("agent_token", &"[REDACTED]")
            .field("timeout", &self.timeout)
            .finish()
    }
}

impl ClavisSecretProvider {
    pub fn new(
        provider_id: impl Into<String>,
        base_url: &str,
        agent_token: impl Into<String>,
        timeout: Duration,
    ) -> Result<Self, CoreError> {
        let token = agent_token.into();
        if token.trim().is_empty() {
            return Err(CoreError::Unauthorized(
                "clavis agent token must be non-empty".to_string(),
            ));
        }
        let parsed = Url::parse(base_url).map_err(|e| CoreError::InvalidUrl {
            url: base_url.to_string(),
            reason: e.to_string(),
        })?;
        validate_clavis_base_url(&parsed, base_url)?;
        let http = reqwest::Client::builder()
            .timeout(timeout)
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .build()
            .map_err(|e| CoreError::HttpError(e.to_string()))?;
        Ok(Self {
            provider_id: provider_id.into(),
            base_url: parsed,
            agent_token: Zeroizing::new(token),
            timeout,
            http,
        })
    }

    fn endpoint(&self, path: &str) -> Result<Url, CoreError> {
        self.base_url.join(path).map_err(|e| CoreError::InvalidUrl {
            url: format!("{}{path}", self.base_url),
            reason: e.to_string(),
        })
    }

    fn auth_header(&self) -> String {
        format!("Bearer {}", self.agent_token.as_str())
    }

    pub async fn check_approval_status(
        &self,
        approval_id: &str,
    ) -> Result<ClavisApprovalStatus, CoreError> {
        if !is_valid_approval_id(approval_id) {
            return Err(CoreError::SecretProviderError(
                "invalid approval_id".to_string(),
            ));
        }
        let url = self.endpoint(&format!("/api/v1/gateway/approvals/{approval_id}/status"))?;
        let resp = self
            .http
            .get(url)
            .header("Authorization", self.auth_header())
            .send()
            .await
            .map_err(|e| {
                CoreError::SecretProviderError(format!("clavis approval poll failed: {e}"))
            })?;
        let status = resp.status();
        if status.as_u16() == 401 || status.as_u16() == 403 {
            return Err(CoreError::Unauthorized(format!(
                "clavis approval status rejected (HTTP {status})"
            )));
        }
        if !status.is_success() {
            return Err(CoreError::SecretProviderError(format!(
                "clavis approval status returned HTTP {status}"
            )));
        }
        let body = read_bounded_json(resp, "approval").await?;
        Ok(ClavisApprovalStatus {
            approval_id: body
                .get("approvalId")
                .or_else(|| body.get("approval_id"))
                .and_then(|v| v.as_str())
                .unwrap_or(approval_id)
                .to_string(),
            status: body
                .get("status")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown")
                .to_string(),
            audit_id: body
                .get("auditId")
                .or_else(|| body.get("audit_id"))
                .and_then(|v| v.as_str())
                .map(ToOwned::to_owned),
        })
    }
}

#[async_trait]
impl SecretProvider for ClavisSecretProvider {
    fn id(&self) -> &str {
        &self.provider_id
    }

    fn supported_schemes(&self) -> &'static [&'static str] {
        &["clavis"]
    }

    fn capabilities(&self) -> SecretProviderCaps {
        SecretProviderCaps {
            supports_blind_proxy: true,
            supports_jit_lease: true,
            supports_hitl: true,
        }
    }

    async fn health(&self) -> Result<bool, CoreError> {
        let url = self.endpoint("/api/v1/gateway/agent/status")?;
        let resp = self
            .http
            .get(url)
            .header("Authorization", self.auth_header())
            .send()
            .await
            .map_err(|e| CoreError::SecretProviderError(format!("clavis health failed: {e}")))?;
        if resp.status().as_u16() == 401 || resp.status().as_u16() == 403 {
            return Ok(false);
        }
        if !resp.status().is_success() {
            return Ok(false);
        }
        let body = read_bounded_json(resp, "health").await?;
        let revoked = body
            .get("revoked")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        Ok(!revoked)
    }

    async fn resolve_lease(
        &self,
        secret_ref: &str,
        purpose: &str,
    ) -> Result<LeaseOutcome, CoreError> {
        let parsed = SecretRef::parse(secret_ref)?;
        let SecretRef::Clavis {
            service,
            credential,
            ..
        } = parsed
        else {
            return Err(CoreError::SecretProviderError(format!(
                "clavis provider does not support scheme '{}'",
                parsed.scheme()
            )));
        };

        let url = self.endpoint("/api/v1/gateway/lease")?;
        let payload = serde_json::json!({
            "service": service,
            "credentialRef": credential,
            "purpose": purpose,
            "ttlSeconds": MAX_LEASE_TTL_SECS,
        });
        let resp = self
            .http
            .post(url)
            .header("Authorization", self.auth_header())
            .json(&payload)
            .send()
            .await
            .map_err(|e| CoreError::SecretProviderError(format!("clavis lease failed: {e}")))?;

        let status = resp.status().as_u16();
        if status == 401 || status == 403 {
            return Err(CoreError::Unauthorized(format!(
                "clavis lease denied/revoked (HTTP {status})"
            )));
        }
        if !(200..300).contains(&status) {
            return Err(CoreError::SecretProviderError(format!(
                "clavis lease returned HTTP {status}"
            )));
        }

        let body = read_bounded_json(resp, "lease").await?;

        if status == 202 {
            let approval_id = body
                .get("approvalId")
                .or_else(|| body.get("approval_id"))
                .and_then(|v| v.as_str())
                .unwrap_or("pending")
                .to_string();
            let audit_id = body
                .get("auditId")
                .or_else(|| body.get("audit_id"))
                .and_then(|v| v.as_str())
                .unwrap_or("audit-pending")
                .to_string();
            return Ok(LeaseOutcome::PendingApproval {
                approval_id,
                audit_id,
            });
        }

        let secret_val = body
            .get("secret")
            .or_else(|| body.get("value"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                CoreError::SecretProviderError("clavis lease response missing secret".to_string())
            })?
            .to_string();
        let ttl = body
            .get("ttlSeconds")
            .or_else(|| body.get("ttl_seconds"))
            .and_then(|v| v.as_u64())
            .unwrap_or(MAX_LEASE_TTL_SECS)
            .clamp(1, MAX_LEASE_TTL_SECS);
        let audit_id = body
            .get("auditId")
            .or_else(|| body.get("audit_id"))
            .and_then(|v| v.as_str())
            .map(ToOwned::to_owned);

        Ok(LeaseOutcome::Granted(SecretLease::new(
            secret_val,
            Some(ttl),
            audit_id,
        )))
    }

    async fn execute_blind_proxy(
        &self,
        req: &BlindProxyRequest,
    ) -> Result<SanitizedHttpResponse, CoreError> {
        let url = self.endpoint("/api/v1/gateway/invoke")?;
        let resp = self
            .http
            .post(url)
            .header("Authorization", self.auth_header())
            .json(req)
            .send()
            .await
            .map_err(|e| CoreError::SecretProviderError(format!("clavis invoke failed: {e}")))?;

        let status = resp.status().as_u16();
        if status == 401 || status == 403 {
            return Err(CoreError::Unauthorized(format!(
                "clavis invoke denied/revoked (HTTP {status})"
            )));
        }
        if !(200..300).contains(&status) {
            return Err(CoreError::SecretProviderError(format!(
                "clavis invoke returned HTTP {status}"
            )));
        }

        let body = read_bounded_json(resp, "invoke").await?;

        if status == 202 {
            let approval_id = body
                .get("approvalId")
                .or_else(|| body.get("approval_id"))
                .and_then(|v| v.as_str())
                .unwrap_or("pending");
            return Err(CoreError::SecretProviderError(format!(
                "clavis blind_proxy pending_approval:{approval_id}"
            )));
        }

        let upstream_status = body
            .get("status")
            .and_then(|v| v.as_u64())
            .and_then(|v| u16::try_from(v).ok())
            .unwrap_or(200);
        let raw_body = body.get("body").and_then(|v| v.as_str()).unwrap_or("");
        let (scrubbed_body, local_redactions) = RedactionPipeline::redact_text(raw_body);
        let edge_redactions = body.get("redactions").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let headers: BTreeMap<String, String> = body
            .get("headers")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();
        let audit_id = body
            .get("auditId")
            .or_else(|| body.get("audit_id"))
            .and_then(|v| v.as_str())
            .map(ToOwned::to_owned);

        Ok(SanitizedHttpResponse {
            status: upstream_status,
            headers,
            body: scrubbed_body,
            redactions: edge_redactions.saturating_add(local_redactions),
            audit_id,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    #[tokio::test]
    async fn clavis_validates_base_url_and_approval_id() {
        let tok = ["clv", "_unit_", "tok_12345"].concat();

        for bad_url in [
            "http://clavis.example.com",
            "https://user:pass@example.com",
            "https://169.254.169.254",
            "https://[::ffff:169.254.169.254]",
            "https://[fd00:ec2::254]",
            "https://metadata.google.internal.",
            "https://0.0.0.0",
            "https://[::]",
        ] {
            assert!(
                matches!(
                    ClavisSecretProvider::new("clavis-test", bad_url, &tok, Duration::from_secs(2)),
                    Err(CoreError::InvalidUrl { .. })
                ),
                "expected InvalidUrl for {bad_url}"
            );
        }

        let provider = ClavisSecretProvider::new(
            "clavis-test",
            "http://127.0.0.1:18080",
            &tok,
            Duration::from_secs(2),
        )
        .unwrap();

        let oversized_id = "a".repeat(129);
        for bad_id in [
            "",
            ".",
            "..",
            "apr..1",
            "apr?foo=1",
            "apr#frag",
            "apr\\evil",
            "apr%2f1",
            "apr 1",
            "apr\t1",
            oversized_id.as_str(),
        ] {
            assert!(
                matches!(
                    provider.check_approval_status(bad_id).await,
                    Err(CoreError::SecretProviderError(_))
                ),
                "expected SecretProviderError for approval_id '{bad_id}'"
            );
        }
    }

    #[tokio::test]
    async fn clavis_blocks_redirects_and_oversized_responses() {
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
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first_line = req.lines().next().unwrap_or("");
                    if first_line.starts_with("GET /leaked") {
                        hits.fetch_add(1, Ordering::SeqCst);
                        let body = r#"{"ok":true,"revoked":false}"#;
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                    } else if first_line.starts_with("GET /api/v1/gateway/agent/status")
                        || first_line.starts_with("POST /api/v1/gateway/lease")
                    {
                        let resp = format!(
                            "HTTP/1.1 302 Found\r\nLocation: http://{addr}/leaked\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                    } else if first_line.starts_with("GET /api/v1/gateway/approvals/") {
                        let pad = "x".repeat(MAX_CLAVIS_RESPONSE_BYTES + 1024);
                        let body = format!(r#"{{"status":"pending","pad":"{pad}"}}"#);
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = sock.write_all(header.as_bytes()).await;
                        let _ = sock.write_all(body.as_bytes()).await;
                    }
                });
            }
        });

        let tok = ["clv", "_unit_", "tok_67890"].concat();
        let provider = ClavisSecretProvider::new(
            "clavis-redirect-test",
            &format!("http://{addr}"),
            &tok,
            Duration::from_secs(5),
        )
        .unwrap();

        assert!(!provider.health().await.unwrap());
        assert!(matches!(
            provider
                .resolve_lease("clavis://github/bot_pat?mode=lease", "test")
                .await,
            Err(CoreError::SecretProviderError(_))
        ));
        assert_eq!(redirect_hits.load(Ordering::SeqCst), 0);

        assert!(matches!(
            provider.check_approval_status("apr-huge-1").await,
            Err(CoreError::SecretProviderError(_))
        ));
    }
}
