//! Google A2A `v1.0.1` (`A2A-Version: 1.0`) async HTTP/JSON-RPC/SSE client.
//!
//! Used for Harness-to-Harness peer invocation (direct or via `app.animus.wiki/a2a/<harnessId>`)
//! and end-to-end verification tests.

use std::time::Duration;

use animus_protocol::a2a::{
    methods, AgentCard, JsonRpcId, JsonRpcRequest, JsonRpcResponse, SendMessageRequest,
    SendMessageResponse, StreamResponse, Task, A2A_HEADER_EXTENSIONS, A2A_HEADER_VERSION,
    A2A_MEDIA_TYPE, A2A_WIRE_VERSION, AGENT_CARD_WELL_KNOWN_PATH,
};
use ed25519_dalek::VerifyingKey;
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, AUTHORIZATION, CONTENT_TYPE};

use crate::a2a_server::ListTasksResponse;
use crate::crypto::{verify_agent_card_signature, DeviceIdentity};
use crate::error::DaemonError;

/// Default TCP/TLS connect timeout for outbound A2A requests.
pub const DEFAULT_A2A_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Default overall request timeout for outbound A2A requests (prevents unbounded hangs).
pub const DEFAULT_A2A_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Typed Google A2A `v1.0.1` client supporting Discovery, JSON-RPC 2.0, HTTP+JSON, and SSE streaming.
#[derive(Clone)]
pub struct A2aClient {
    http: reqwest::Client,
    identity: Option<(String, DeviceIdentity)>,
    extensions: Vec<String>,
}

impl Default for A2aClient {
    fn default() -> Self {
        Self::new()
    }
}

impl A2aClient {
    /// Creates an A2A v1.0.1 client with explicit connect (`10s`) & request (`30s`) timeouts
    /// and `.no_proxy()` parity across `animus-core` / `animus-cli`.
    pub fn new() -> Self {
        Self::with_timeouts(DEFAULT_A2A_CONNECT_TIMEOUT, DEFAULT_A2A_REQUEST_TIMEOUT)
            .unwrap_or_else(|_| Self {
                http: reqwest::Client::new(),
                identity: None,
                extensions: Vec::new(),
            })
    }

    /// Creates an A2A v1.0.1 client with an explicit overall request timeout.
    pub fn with_timeout(request_timeout: Duration) -> Result<Self, DaemonError> {
        let connect_timeout = request_timeout.min(DEFAULT_A2A_CONNECT_TIMEOUT);
        Self::with_timeouts(connect_timeout, request_timeout)
    }

    /// Creates an A2A v1.0.1 client with explicit connect and request timeouts.
    pub fn with_timeouts(
        connect_timeout: Duration,
        request_timeout: Duration,
    ) -> Result<Self, DaemonError> {
        let http = reqwest::Client::builder()
            .connect_timeout(connect_timeout)
            .timeout(request_timeout)
            .no_proxy()
            .build()
            .map_err(|e| DaemonError::Internal(format!("failed to build A2A HTTP client: {e}")))?;
        Ok(Self {
            http,
            identity: None,
            extensions: Vec::new(),
        })
    }

    /// Configures a Harness [`DeviceIdentity`] so every outbound request carries a fresh
    /// short-lived Ed25519 Bearer JWT (`iss`, `aud`, `jti`, `b256` body hash).
    pub fn with_identity(
        mut self,
        caller_harness_id: impl Into<String>,
        identity: DeviceIdentity,
    ) -> Self {
        self.identity = Some((caller_harness_id.into(), identity));
        self
    }

    /// Requests specific A2A extensions via the `A2A-Extensions` header.
    pub fn with_extensions(mut self, extensions: Vec<String>) -> Self {
        self.extensions = extensions;
        self
    }

    /// Discovers an Agent Card at `{base_url}/.well-known/agent-card.json`.
    pub async fn fetch_agent_card(&self, base_url: &str) -> Result<AgentCard, DaemonError> {
        let audience = base_url.trim_end_matches('/');
        let url = format!("{audience}{AGENT_CARD_WELL_KNOWN_PATH}");
        let headers = self.build_headers(audience, b"", None)?;
        let resp = self
            .http
            .get(&url)
            .headers(headers)
            .send()
            .await
            .map_err(|e| DaemonError::Internal(format!("A2A fetch_agent_card failed: {e}")))?;
        if !resp.status().is_success() {
            return Err(DaemonError::BadRequest(format!(
                "AgentCard fetch failed with HTTP {}",
                resp.status()
            )));
        }
        resp.json::<AgentCard>()
            .await
            .map_err(|e| DaemonError::Internal(format!("AgentCard parse failed: {e}")))
    }

    /// Discovers an Agent Card and verifies its detached RFC 8785 JCS + EdDSA JWS signature.
    pub async fn fetch_verified_agent_card(
        &self,
        base_url: &str,
        expected_key: &VerifyingKey,
    ) -> Result<AgentCard, DaemonError> {
        let card = self.fetch_agent_card(base_url).await?;
        if !verify_agent_card_signature(&card, expected_key)? {
            return Err(DaemonError::SecurityViolation(
                "AgentCard EdDSA JWS signature verification failed".to_string(),
            ));
        }
        Ok(card)
    }

    /// Calls `SendMessage` via JSON-RPC 2.0 (`POST {rpc_endpoint}`).
    pub async fn send_message_rpc(
        &self,
        rpc_endpoint: &str,
        req: &SendMessageRequest,
    ) -> Result<SendMessageResponse, DaemonError> {
        let val = self
            .call_jsonrpc(
                rpc_endpoint,
                methods::SEND_MESSAGE,
                serde_json::to_value(req)?,
            )
            .await?;
        Ok(serde_json::from_value(val)?)
    }

    /// Calls `SendStreamingMessage` via JSON-RPC 2.0 SSE (`POST {rpc_endpoint}`).
    pub async fn send_streaming_message_rpc(
        &self,
        rpc_endpoint: &str,
        req: &SendMessageRequest,
    ) -> Result<Vec<StreamResponse>, DaemonError> {
        let rpc = JsonRpcRequest::new(
            JsonRpcId::String(uuid::Uuid::new_v4().to_string()),
            methods::SEND_STREAMING_MESSAGE,
            Some(serde_json::to_value(req)?),
        );
        let body = serde_json::to_vec(&rpc)?;
        let headers = self.build_headers(rpc_endpoint, &body, Some("application/json"))?;
        let resp = self
            .http
            .post(rpc_endpoint)
            .headers(headers)
            .header(ACCEPT, "text/event-stream")
            .body(body)
            .send()
            .await
            .map_err(|e| DaemonError::Internal(format!("A2A RPC stream failed: {e}")))?;

        if !resp.status().is_success() {
            return Err(DaemonError::BadRequest(format!(
                "A2A SendStreamingMessage failed with HTTP {}",
                resp.status()
            )));
        }
        let text = resp
            .text()
            .await
            .map_err(|e| DaemonError::Internal(format!("read SSE body failed: {e}")))?;
        parse_sse_stream_responses(&text, true)
    }

    /// Calls `SendMessage` via HTTP+JSON binding (`POST {base_url}/message:send`, `application/a2a+json`).
    pub async fn send_message_http(
        &self,
        base_url: &str,
        req: &SendMessageRequest,
    ) -> Result<SendMessageResponse, DaemonError> {
        let audience = base_url.trim_end_matches('/');
        let url = format!("{audience}/message:send");
        let body = serde_json::to_vec(req)?;
        let headers = self.build_headers(audience, &body, Some(A2A_MEDIA_TYPE))?;
        let resp = self
            .http
            .post(&url)
            .headers(headers)
            .body(body)
            .send()
            .await
            .map_err(|e| DaemonError::Internal(format!("A2A HTTP send failed: {e}")))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let err_body = resp.text().await.unwrap_or_default();
            return Err(DaemonError::BadRequest(format!(
                "A2A HTTP SendMessage failed ({status}): {err_body}"
            )));
        }
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| DaemonError::Internal(format!("read HTTP body failed: {e}")))?;
        Ok(serde_json::from_slice(&bytes)?)
    }

    /// Calls `SendStreamingMessage` via HTTP+JSON+SSE (`POST {base_url}/message:stream`).
    pub async fn send_streaming_message_http(
        &self,
        base_url: &str,
        req: &SendMessageRequest,
    ) -> Result<Vec<StreamResponse>, DaemonError> {
        let audience = base_url.trim_end_matches('/');
        let url = format!("{audience}/message:stream");
        let body = serde_json::to_vec(req)?;
        let headers = self.build_headers(audience, &body, Some(A2A_MEDIA_TYPE))?;
        let resp = self
            .http
            .post(&url)
            .headers(headers)
            .header(ACCEPT, "text/event-stream")
            .body(body)
            .send()
            .await
            .map_err(|e| DaemonError::Internal(format!("A2A HTTP stream failed: {e}")))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let err_body = resp.text().await.unwrap_or_default();
            return Err(DaemonError::BadRequest(format!(
                "A2A HTTP SendStreamingMessage failed ({status}): {err_body}"
            )));
        }
        let text = resp
            .text()
            .await
            .map_err(|e| DaemonError::Internal(format!("read SSE body failed: {e}")))?;
        parse_sse_stream_responses(&text, false)
    }

    /// Calls `GetTask` via JSON-RPC 2.0.
    pub async fn get_task_rpc(
        &self,
        rpc_endpoint: &str,
        task_id: &str,
    ) -> Result<Task, DaemonError> {
        let val = self
            .call_jsonrpc(
                rpc_endpoint,
                methods::GET_TASK,
                serde_json::json!({ "id": task_id }),
            )
            .await?;
        Ok(serde_json::from_value(val)?)
    }

    /// Calls `ListTasks` via JSON-RPC 2.0.
    pub async fn list_tasks_rpc(
        &self,
        rpc_endpoint: &str,
        context_id: Option<&str>,
    ) -> Result<ListTasksResponse, DaemonError> {
        let params = match context_id {
            Some(ctx) => serde_json::json!({ "contextId": ctx }),
            None => serde_json::json!({}),
        };
        let val = self
            .call_jsonrpc(rpc_endpoint, methods::LIST_TASKS, params)
            .await?;
        Ok(serde_json::from_value(val)?)
    }

    /// Calls `CancelTask` via JSON-RPC 2.0.
    pub async fn cancel_task_rpc(
        &self,
        rpc_endpoint: &str,
        task_id: &str,
    ) -> Result<Task, DaemonError> {
        let val = self
            .call_jsonrpc(
                rpc_endpoint,
                methods::CANCEL_TASK,
                serde_json::json!({ "id": task_id }),
            )
            .await?;
        Ok(serde_json::from_value(val)?)
    }

    /// Calls `GetExtendedAgentCard` via JSON-RPC 2.0.
    pub async fn get_extended_agent_card_rpc(
        &self,
        rpc_endpoint: &str,
    ) -> Result<AgentCard, DaemonError> {
        let val = self
            .call_jsonrpc(
                rpc_endpoint,
                methods::GET_EXTENDED_AGENT_CARD,
                serde_json::json!({}),
            )
            .await?;
        Ok(serde_json::from_value(val)?)
    }

    async fn call_jsonrpc(
        &self,
        rpc_endpoint: &str,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, DaemonError> {
        let rpc = JsonRpcRequest::new(
            JsonRpcId::String(uuid::Uuid::new_v4().to_string()),
            method,
            Some(params),
        );
        let body = serde_json::to_vec(&rpc)?;
        let headers = self.build_headers(rpc_endpoint, &body, Some("application/json"))?;
        let resp = self
            .http
            .post(rpc_endpoint)
            .headers(headers)
            .body(body)
            .send()
            .await
            .map_err(|e| DaemonError::Internal(format!("A2A RPC '{method}' failed: {e}")))?;

        let decoded: JsonRpcResponse = resp
            .json()
            .await
            .map_err(|e| DaemonError::Internal(format!("A2A RPC decode failed: {e}")))?;
        if let Some(err) = decoded.error {
            return Err(DaemonError::BadRequest(format!(
                "A2A RPC error ({}): {}",
                err.code, err.message
            )));
        }
        Ok(decoded.result.unwrap_or(serde_json::Value::Null))
    }

    fn build_headers(
        &self,
        url: &str,
        raw_body: &[u8],
        content_type: Option<&str>,
    ) -> Result<HeaderMap, DaemonError> {
        let mut headers = HeaderMap::new();
        headers.insert(
            A2A_HEADER_VERSION,
            HeaderValue::from_static(A2A_WIRE_VERSION),
        );
        if let Some(ct) = content_type {
            headers.insert(
                CONTENT_TYPE,
                HeaderValue::from_str(ct).map_err(|e| DaemonError::BadRequest(e.to_string()))?,
            );
        }
        if !self.extensions.is_empty() {
            headers.insert(
                A2A_HEADER_EXTENSIONS,
                HeaderValue::from_str(&self.extensions.join(","))
                    .map_err(|e| DaemonError::BadRequest(e.to_string()))?,
            );
        }
        if let Some((caller_id, identity)) = &self.identity {
            let jwt = identity.sign_a2a_bearer_jwt(caller_id, url, raw_body, 60)?;
            headers.insert(
                AUTHORIZATION,
                HeaderValue::from_str(&format!("Bearer {jwt}"))
                    .map_err(|e| DaemonError::Crypto(e.to_string()))?,
            );
        }
        Ok(headers)
    }
}

/// Parses SSE `data: ...` events into [`StreamResponse`] values (handling both raw HTTP+JSON
/// and JSON-RPC-enveloped streaming frames).
pub fn parse_sse_stream_responses(
    sse_body: &str,
    jsonrpc_wrapped: bool,
) -> Result<Vec<StreamResponse>, DaemonError> {
    let mut frames = Vec::new();
    for line in sse_body.lines() {
        let trimmed = line.trim();
        let Some(data) = trimmed.strip_prefix("data:") else {
            continue;
        };
        let payload = data.trim();
        if payload.is_empty() {
            continue;
        }
        if jsonrpc_wrapped {
            let rpc: JsonRpcResponse = serde_json::from_str(payload)?;
            if let Some(err) = rpc.error {
                return Err(DaemonError::BadRequest(format!(
                    "A2A SSE JSON-RPC error ({}): {}",
                    err.code, err.message
                )));
            }
            if let Some(res) = rpc.result {
                frames.push(serde_json::from_value(res)?);
            }
        } else {
            frames.push(serde_json::from_str(payload)?);
        }
    }
    Ok(frames)
}
