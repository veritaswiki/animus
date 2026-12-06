//! Low-level HTTP `/v1/*` and Streamable HTTP `/mcp` session transport helpers for
//! [`super::NormaMemoryProvider`].

use std::fmt;
use std::time::Duration;

use animus_protocol::security::truncate_utf8_bytes;
use animus_protocol::{MemoryProviderConfig, MemoryProviderKind, VarlockProxyConfig};
use chrono::Utc;
use tokio::sync::Mutex;
use url::Url;
use zeroize::Zeroizing;

use crate::error::CoreError;
use crate::memory::spi::MemoryRecord;
use crate::secret_proxy::SecretStore;

/// Configuration for [`super::NormaMemoryProvider`] (strictly out-of-repo; zero hardcoded IPs).
#[derive(Clone)]
pub struct NormaProviderConfig {
    pub provider_id: String,
    pub base_url: String,
    pub space_id: String,
    pub auth_token: Option<Zeroizing<String>>,
    pub read_timeout: Duration,
    pub write_timeout: Duration,
    pub max_active_rules: Option<usize>,
    pub session_start_max_bytes: Option<usize>,
    pub read_only: bool,
}

impl fmt::Debug for NormaProviderConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NormaProviderConfig")
            .field("provider_id", &self.provider_id)
            .field("base_url", &self.base_url)
            .field("space_id", &self.space_id)
            .field(
                "auth_token",
                &self.auth_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("read_only", &self.read_only)
            .finish()
    }
}

pub(crate) fn matches_norma_config(cfg: &MemoryProviderConfig) -> bool {
    if matches!(&cfg.kind, MemoryProviderKind::Custom(k) if k.eq_ignore_ascii_case("norma")) {
        return true;
    }
    if cfg.id.eq_ignore_ascii_case("norma") {
        return true;
    }
    cfg.extra
        .get("dialect")
        .and_then(|v| v.as_str())
        .is_some_and(|d| d.eq_ignore_ascii_case("norma"))
}

pub(crate) fn build_config_from_provider(
    cfg: &MemoryProviderConfig,
    varlock_cfg: &VarlockProxyConfig,
    secret_store: &SecretStore,
) -> Result<NormaProviderConfig, CoreError> {
    let space_id = cfg
        .extra
        .get("space_id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("default")
        .to_string();
    let auth_token = if let Some(raw) = cfg.extra.get("auth_token").and_then(|v| v.as_str()) {
        match secret_store.resolve_placeholder(varlock_cfg, raw)? {
            Some(sec) => Some(Zeroizing::new(
                sec.expose_for_boundary_signing().to_string(),
            )),
            None if !raw.trim().is_empty() => Some(Zeroizing::new(raw.to_string())),
            None => None,
        }
    } else {
        None
    };
    Ok(NormaProviderConfig {
        provider_id: cfg.id.clone(),
        base_url: cfg.endpoint.clone(),
        space_id,
        auth_token,
        read_timeout: Duration::from_millis(1500),
        write_timeout: Duration::from_millis(3000),
        max_active_rules: cfg.max_active_rules,
        session_start_max_bytes: cfg.session_start_max_bytes,
        read_only: cfg.read_only,
    })
}

pub(crate) struct NormaHttpTransport {
    pub(crate) provider_id: String,
    base_url: Url,
    auth_token: Option<Zeroizing<String>>,
    pub(crate) read_timeout: Duration,
    pub(crate) write_timeout: Duration,
    http: reqwest::Client,
    mcp_session_id: Mutex<Option<String>>,
}

impl NormaHttpTransport {
    pub(crate) fn new(cfg: &NormaProviderConfig) -> Result<Self, CoreError> {
        if cfg.base_url.trim().is_empty() {
            return Err(CoreError::MemoryError(
                "norma provider requires an explicit out-of-repo base_url".to_string(),
            ));
        }
        let base_url = Url::parse(&cfg.base_url).map_err(|e| CoreError::InvalidUrl {
            url: cfg.base_url.clone(),
            reason: e.to_string(),
        })?;
        let http = reqwest::Client::builder()
            .pool_max_idle_per_host(8)
            .no_proxy()
            .build()
            .map_err(|e| CoreError::HttpError(e.to_string()))?;
        Ok(Self {
            provider_id: cfg.provider_id.clone(),
            base_url,
            auth_token: cfg.auth_token.clone(),
            read_timeout: cfg.read_timeout,
            write_timeout: cfg.write_timeout,
            http,
            mcp_session_id: Mutex::new(None),
        })
    }

    pub(crate) fn endpoint(&self, path: &str) -> Result<Url, CoreError> {
        self.base_url.join(path).map_err(|e| CoreError::InvalidUrl {
            url: format!("{}{path}", self.base_url),
            reason: e.to_string(),
        })
    }

    fn with_auth(&self, builder: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match &self.auth_token {
            Some(tok) => builder.header("Authorization", format!("Bearer {}", tok.as_str())),
            None => builder,
        }
    }

    pub(crate) fn map_status(&self, op: &str, status: u16) -> CoreError {
        if status == 401 || status == 403 {
            CoreError::Unauthorized(format!(
                "norma '{}' {op} denied (HTTP {status})",
                self.provider_id
            ))
        } else if status == 422 {
            CoreError::MemoryError(format!(
                "norma '{}' {op} rejected by ingress firewall (HTTP 422)",
                self.provider_id
            ))
        } else {
            CoreError::MemoryError(format!(
                "norma '{}' {op} returned HTTP {status}",
                self.provider_id
            ))
        }
    }

    pub(crate) async fn get_healthz(&self) -> Result<u16, CoreError> {
        let url = self.endpoint("/healthz")?;
        let resp = self
            .with_auth(self.http.get(url).timeout(self.read_timeout))
            .send()
            .await
            .map_err(|e| CoreError::MemoryError(format!("norma healthz failed: {e}")))?;
        Ok(resp.status().as_u16())
    }

    pub(crate) async fn post_json(
        &self,
        path: &str,
        op: &str,
        timeout: Duration,
        payload: &serde_json::Value,
    ) -> Result<serde_json::Value, CoreError> {
        let url = self.endpoint(path)?;
        let resp = self
            .with_auth(self.http.post(url).timeout(timeout).json(payload))
            .send()
            .await
            .map_err(|e| CoreError::MemoryError(format!("norma {op} failed: {e}")))?;
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(self.map_status(op, status));
        }
        resp.json()
            .await
            .map_err(|e| CoreError::MemoryError(format!("invalid norma {op} JSON: {e}")))
    }

    async fn ensure_mcp_session(&self) -> Result<String, CoreError> {
        let mut guard = self.mcp_session_id.lock().await;
        if let Some(ref sid) = *guard {
            return Ok(sid.clone());
        }
        let url = self.endpoint("/mcp")?;
        let init_req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": { "name": "animus", "version": env!("CARGO_PKG_VERSION") }
            }
        });
        let resp = self
            .with_auth(
                self.http
                    .post(url)
                    .timeout(self.write_timeout)
                    .json(&init_req),
            )
            .send()
            .await
            .map_err(|e| CoreError::MemoryError(format!("norma mcp initialize failed: {e}")))?;
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(self.map_status("mcp_initialize", status));
        }
        let sid = resp
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
            .map(ToOwned::to_owned)
            .ok_or_else(|| {
                CoreError::MemoryError("norma mcp initialize missing Mcp-Session-Id".to_string())
            })?;
        *guard = Some(sid.clone());
        Ok(sid)
    }

    pub(crate) async fn current_mcp_session_id(&self) -> Option<String> {
        self.mcp_session_id.lock().await.clone()
    }

    async fn invalidate_mcp_session(&self, stale_sid: &str) {
        let mut guard = self.mcp_session_id.lock().await;
        if guard.as_deref() == Some(stale_sid) {
            *guard = None;
        }
    }

    pub(crate) async fn call_mcp_tool(
        &self,
        tool_name: &str,
        arguments: serde_json::Value,
    ) -> Result<serde_json::Value, CoreError> {
        let url = self.endpoint("/mcp")?;
        let rpc = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": tool_name, "arguments": arguments }
        });

        for attempt in 0..2 {
            let sid = self.ensure_mcp_session().await?;
            let resp = match self
                .with_auth(
                    self.http
                        .post(url.clone())
                        .timeout(self.write_timeout)
                        .header("Mcp-Session-Id", &sid)
                        .json(&rpc),
                )
                .send()
                .await
            {
                Ok(resp) => resp,
                Err(e) => {
                    self.invalidate_mcp_session(&sid).await;
                    return Err(CoreError::MemoryError(format!(
                        "norma mcp {tool_name} failed: {e}"
                    )));
                }
            };

            let status = resp.status().as_u16();
            if attempt == 0 && matches!(status, 400 | 404 | 410) {
                self.invalidate_mcp_session(&sid).await;
                continue;
            }
            if !(200..300).contains(&status) {
                return Err(self.map_status(tool_name, status));
            }

            let body: serde_json::Value = resp
                .json()
                .await
                .map_err(|e| CoreError::MemoryError(format!("invalid norma mcp JSON: {e}")))?;
            if let Some(err) = body.get("error") {
                let code = err.get("code").and_then(|v| v.as_i64()).unwrap_or(0);
                let msg = err
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("norma mcp tool error");
                if attempt == 0 && msg.to_ascii_lowercase().contains("session") {
                    self.invalidate_mcp_session(&sid).await;
                    continue;
                }
                if code == -32003 {
                    return Err(CoreError::Unauthorized(format!("norma {tool_name}: {msg}")));
                }
                return Err(CoreError::MemoryError(format!(
                    "norma {tool_name} error ({code}): {msg}"
                )));
            }
            if body
                .get("result")
                .and_then(|r| r.get("isError"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                return Err(CoreError::MemoryError(format!(
                    "norma {tool_name} returned isError=true"
                )));
            }
            return Ok(body);
        }

        Err(CoreError::MemoryError(format!(
            "norma mcp {tool_name} failed after session rebuild retry"
        )))
    }
}

pub(crate) fn parse_recall_hits(
    body: &serde_json::Value,
    space: &str,
    limit: usize,
) -> Vec<MemoryRecord> {
    body.get("hits")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .take(limit)
        .map(|h| {
            let id = h
                .get("atom_id")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown")
                .to_string();
            let raw = h
                .get("clause")
                .or_else(|| h.get("summary"))
                .or_else(|| h.get("text"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let score = h.get("score").and_then(|v| v.as_f64()).unwrap_or(0.8);
            MemoryRecord {
                id: id.clone(),
                title: format!("norma:{id}"),
                content: truncate_utf8_bytes(raw, 1024).to_string(),
                space_id: Some(space.to_string()),
                confidence: score.clamp(0.0, 1.0),
                cas_hash: None,
                tags: vec!["norma".to_string()],
                created_at: Utc::now(),
            }
        })
        .collect()
}
