mod codec;
mod config;
#[cfg(test)]
mod tests;

use std::time::Duration;

use tokio::sync::Mutex;
use url::Url;
use zeroize::Zeroizing;

use crate::error::CoreError;
use crate::memory::http_provider::{
    join_endpoint_path, read_bounded_json, validate_memory_base_url, MAX_MEMORY_HTTP_BODY_BYTES,
};

use self::codec::{inspect_mcp_response, validate_mcp_session_id};

pub(crate) use self::codec::parse_recall_hits;
pub use self::config::ExternalMemoryProviderConfig;
pub(crate) use self::config::{build_config_from_provider, matches_external_memory_config};

pub(crate) struct ExternalMemoryClient {
    pub(crate) provider_id: String,
    base_url: Url,
    auth_token: Option<Zeroizing<String>>,
    pub(crate) read_timeout: Duration,
    pub(crate) write_timeout: Duration,
    http: reqwest::Client,
    mcp_session_id: Mutex<Option<String>>,
}

impl ExternalMemoryClient {
    pub(crate) fn new(cfg: &ExternalMemoryProviderConfig) -> Result<Self, CoreError> {
        if cfg.base_url.trim().is_empty() {
            return Err(CoreError::MemoryError(
                "external memory provider requires an explicit out-of-repo base_url".to_string(),
            ));
        }
        let base_url = validate_memory_base_url(&cfg.base_url)?;
        let http = reqwest::Client::builder()
            .pool_max_idle_per_host(8)
            .redirect(reqwest::redirect::Policy::none())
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
        join_endpoint_path(&self.base_url, path)
    }

    fn with_auth(&self, builder: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match &self.auth_token {
            Some(tok) => builder.header("Authorization", format!("Bearer {}", tok.as_str())),
            None => builder,
        }
    }

    pub(crate) fn map_status(&self, op: &str, status: u16) -> CoreError {
        let id = &self.provider_id;
        match status {
            401 | 403 => CoreError::Unauthorized(format!(
                "external memory '{id}' {op} denied (HTTP {status})"
            )),
            422 => CoreError::MemoryError(format!(
                "external memory '{id}' {op} rejected by ingress firewall (HTTP 422)"
            )),
            _ => CoreError::MemoryError(format!(
                "external memory '{id}' {op} returned HTTP {status}"
            )),
        }
    }

    pub(crate) async fn get_healthz(&self) -> Result<u16, CoreError> {
        let url = self.endpoint("/healthz")?;
        let resp = self
            .with_auth(self.http.get(url).timeout(self.read_timeout))
            .send()
            .await
            .map_err(|e| CoreError::MemoryError(format!("external memory healthz failed: {e}")))?;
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
            .map_err(|e| CoreError::MemoryError(format!("external memory {op} failed: {e}")))?;
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(self.map_status(op, status));
        }
        read_bounded_json(resp, MAX_MEMORY_HTTP_BODY_BYTES, op).await
    }

    async fn ensure_mcp_session(&self) -> Result<String, CoreError> {
        let mut guard = self.mcp_session_id.lock().await;
        if let Some(ref sid) = *guard {
            return Ok(sid.clone());
        }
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
                    .post(self.endpoint("/mcp")?)
                    .timeout(self.write_timeout)
                    .json(&init_req),
            )
            .send()
            .await
            .map_err(|e| {
                CoreError::MemoryError(format!("external memory mcp initialize failed: {e}"))
            })?;
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(self.map_status("mcp_initialize", status));
        }
        let raw_sid = resp
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| {
                CoreError::MemoryError(
                    "external memory mcp initialize missing Mcp-Session-Id".to_string(),
                )
            })?;
        let sid = validate_mcp_session_id(raw_sid)?;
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
            let req = self.with_auth(
                self.http
                    .post(url.clone())
                    .timeout(self.write_timeout)
                    .header("Mcp-Session-Id", &sid)
                    .json(&rpc),
            );
            let resp = match req.send().await {
                Ok(resp) => resp,
                Err(e) => {
                    self.invalidate_mcp_session(&sid).await;
                    return Err(CoreError::MemoryError(format!(
                        "external memory mcp {tool_name} failed: {e}"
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
            let body = read_bounded_json(resp, MAX_MEMORY_HTTP_BODY_BYTES, tool_name).await?;
            if let Some(value) = inspect_mcp_response(tool_name, attempt, body)? {
                return Ok(value);
            }
            self.invalidate_mcp_session(&sid).await;
        }

        Err(CoreError::MemoryError(format!(
            "external memory mcp {tool_name} failed after session rebuild retry"
        )))
    }
}
