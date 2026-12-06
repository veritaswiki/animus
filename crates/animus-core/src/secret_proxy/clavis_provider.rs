//! First-class default [`ClavisSecretProvider`] connecting to Clavis Agent Gateway
//! (`/api/v1/gateway/agent/status`, `/api/v1/gateway/invoke`, `/api/v1/gateway/lease`,
//! `/api/v1/gateway/approvals/:id/status`) with zero local plaintext persistence.

use std::collections::BTreeMap;
use std::fmt;
use std::time::Duration;

use animus_protocol::security::RedactionPipeline;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use url::Url;
use zeroize::Zeroizing;

use crate::error::CoreError;
use crate::secret_proxy::secret_ref::*;
use crate::secret_proxy::spi::{
    BlindProxyRequest, LeaseOutcome, SanitizedHttpResponse, SecretLease, SecretProvider,
    SecretProviderCaps, MAX_LEASE_TTL_SECS,
};

/// Approval poll response from `GET /api/v1/gateway/approvals/:id/status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClavisApprovalStatus {
    pub approval_id: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audit_id: Option<String>,
}

/// First-class Clavis [`SecretProvider`] supporting edge blind-injection (`/invoke`) and
/// short-lived HITL-gated JIT leases (`/lease`, `TTL <= 300s`, `Zeroizing<String>`).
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
    /// Creates a new [`ClavisSecretProvider`] targeting an explicit out-of-repo Clavis URL.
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
        let http = reqwest::Client::builder()
            .timeout(timeout)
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

    /// Queries `GET /api/v1/gateway/approvals/:id/status` for a pending HITL approval ticket.
    pub async fn check_approval_status(
        &self,
        approval_id: &str,
    ) -> Result<ClavisApprovalStatus, CoreError> {
        if approval_id.trim().is_empty() || approval_id.contains('/') || approval_id.contains("..")
        {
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
        let body: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| CoreError::SecretProviderError(format!("invalid approval JSON: {e}")))?;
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
        let body: serde_json::Value = resp.json().await.unwrap_or(serde_json::Value::Null);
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

        let body: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| CoreError::SecretProviderError(format!("invalid lease JSON: {e}")))?;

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

        if !(200..300).contains(&status) {
            return Err(CoreError::SecretProviderError(format!(
                "clavis lease returned HTTP {status}"
            )));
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

        let body: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| CoreError::SecretProviderError(format!("invalid invoke JSON: {e}")))?;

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

        if !(200..300).contains(&status) {
            return Err(CoreError::SecretProviderError(format!(
                "clavis invoke returned HTTP {status}"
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
