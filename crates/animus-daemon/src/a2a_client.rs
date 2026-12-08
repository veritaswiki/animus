//! Google A2A `v1.0.1` (`A2A-Version: 1.0`) async HTTP/JSON-RPC/SSE client.
//!
//! Used for Harness-to-Harness peer invocation (direct or via `app.animus.wiki/a2a/<harnessId>`)
//! and end-to-end verification tests.

use std::net::{Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use animus_protocol::a2a::{
    methods, AgentCard, JsonRpcId, JsonRpcRequest, JsonRpcResponse, SendMessageRequest,
    SendMessageResponse, StreamResponse, Task, A2A_HEADER_EXTENSIONS, A2A_HEADER_VERSION,
    A2A_MEDIA_TYPE, A2A_WIRE_VERSION, AGENT_CARD_WELL_KNOWN_PATH,
};
use ed25519_dalek::VerifyingKey;
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, AUTHORIZATION, CONTENT_TYPE};

use crate::a2a::ListTasksResponse;
use crate::crypto::{verify_agent_card_signature, DeviceIdentity};
use crate::error::DaemonError;

/// Default TCP/TLS connect timeout for outbound A2A requests.
pub const DEFAULT_A2A_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Default overall request timeout for outbound A2A requests (prevents unbounded hangs).
pub const DEFAULT_A2A_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

pub(crate) const MAX_A2A_JSON_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
pub(crate) const MAX_A2A_SSE_RESPONSE_BYTES: usize = 8 * 1024 * 1024;

fn is_blocked_ipv4(ip: Ipv4Addr) -> bool {
    ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_multicast()
        || ip.is_broadcast()
        || ip == Ipv4Addr::new(100, 100, 100, 200)
}

fn is_tailscale_cgnat_ipv4(ip: Ipv4Addr) -> bool {
    let [first, second, _, _] = ip.octets();
    first == 100 && (64..=127).contains(&second)
}

fn is_private_or_cgnat_ipv4(ip: Ipv4Addr) -> bool {
    !is_blocked_ipv4(ip) && (ip.is_private() || is_tailscale_cgnat_ipv4(ip))
}

fn is_blocked_ipv6(ip: Ipv6Addr) -> bool {
    if ip.is_unspecified() || ip.is_multicast() {
        return true;
    }
    if (ip.segments()[0] & 0xffc0) == 0xfe80 {
        return true;
    }
    if ip == Ipv6Addr::new(0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254) {
        return true;
    }
    if let Some(mapped) = ip.to_ipv4_mapped() {
        return is_blocked_ipv4(mapped);
    }
    if let Some(compat) = ip.to_ipv4() {
        if !ip.is_loopback() && is_blocked_ipv4(compat) {
            return true;
        }
    }
    false
}

pub(crate) fn validate_outbound_http_url(raw: &str) -> Result<reqwest::Url, DaemonError> {
    validate_outbound_peer_http_url(raw, None)
}

pub fn validate_outbound_peer_http_url(
    raw: &str,
    pinned_peer_key: Option<&VerifyingKey>,
) -> Result<reqwest::Url, DaemonError> {
    let parsed = reqwest::Url::parse(raw)
        .map_err(|e| DaemonError::BadRequest(format!("invalid outbound URL: {e}")))?;

    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(DaemonError::SecurityViolation(
            "outbound URL must not contain embedded credentials".to_string(),
        ));
    }

    if parsed.fragment().is_some() {
        return Err(DaemonError::BadRequest(
            "outbound URL must not contain a fragment".to_string(),
        ));
    }

    let Some(host) = parsed.host() else {
        return Err(DaemonError::BadRequest(
            "outbound URL must include a host".to_string(),
        ));
    };

    let (is_loopback, is_pinned_private_peer) = match &host {
        url::Host::Domain(domain) => {
            let normalized = domain.trim_end_matches('.').to_ascii_lowercase();
            if normalized.is_empty()
                || normalized == "metadata.google.internal"
                || normalized == "metadata.goog"
                || normalized == "metadata"
                || normalized == "instance-data"
                || normalized == "instance-data.ec2.internal"
                || normalized.ends_with(".metadata.google.internal")
                || normalized.ends_with(".metadata.goog")
            {
                return Err(DaemonError::SecurityViolation(format!(
                    "blocked metadata or invalid outbound host '{domain}'"
                )));
            }
            (normalized == "localhost", false)
        }
        url::Host::Ipv4(ip) => {
            if is_blocked_ipv4(*ip) {
                return Err(DaemonError::SecurityViolation(format!(
                    "blocked outbound IP address '{ip}'"
                )));
            }
            (
                *ip == Ipv4Addr::LOCALHOST,
                pinned_peer_key.is_some() && is_private_or_cgnat_ipv4(*ip),
            )
        }
        url::Host::Ipv6(ip) => {
            if is_blocked_ipv6(*ip) {
                return Err(DaemonError::SecurityViolation(format!(
                    "blocked outbound IP address '{ip}'"
                )));
            }
            (*ip == Ipv6Addr::LOCALHOST, false)
        }
    };

    match parsed.scheme() {
        "https" => Ok(parsed),
        "http" if is_loopback || is_pinned_private_peer => Ok(parsed),
        "http" => Err(DaemonError::SecurityViolation(
            "plaintext http outbound URL is only allowed for loopback hosts or pinned RFC1918/CGNAT peers"
                .to_string(),
        )),
        scheme => Err(DaemonError::SecurityViolation(format!(
            "unsupported outbound URL scheme '{scheme}'"
        ))),
    }
}

pub(crate) async fn read_bounded_body(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, DaemonError> {
    if let Some(len) = resp.content_length() {
        if len > max_bytes as u64 {
            return Err(DaemonError::BadRequest(format!(
                "response body exceeds maximum allowed size of {max_bytes} bytes"
            )));
        }
    }
    let mut buf = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| DaemonError::Internal(format!("failed to read response body: {e}")))?
    {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(DaemonError::BadRequest(format!(
                "response body exceeds maximum allowed size of {max_bytes} bytes"
            )));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

/// Typed Google A2A `v1.0.1` client supporting Discovery, JSON-RPC 2.0, HTTP+JSON, and SSE streaming.
#[derive(Clone)]
pub struct A2aClient {
    http: reqwest::Client,
    identity: Option<(String, DeviceIdentity)>,
    pinned_peer_key: Option<VerifyingKey>,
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
            .unwrap_or_else(|_| {
                let http = reqwest::Client::builder()
                    .redirect(reqwest::redirect::Policy::none())
                    .no_proxy()
                    .build()
                    .unwrap_or_else(|_| reqwest::Client::new());
                Self {
                    http,
                    identity: None,
                    pinned_peer_key: None,
                    extensions: Vec::new(),
                }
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
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .build()
            .map_err(|e| DaemonError::Internal(format!("failed to build A2A HTTP client: {e}")))?;
        Ok(Self {
            http,
            identity: None,
            pinned_peer_key: None,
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

    pub fn with_pinned_peer_key(mut self, peer_key: VerifyingKey) -> Self {
        self.pinned_peer_key = Some(peer_key);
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
        let validated = validate_outbound_peer_http_url(&url, self.pinned_peer_key.as_ref())?;
        let headers = self.build_headers(audience, b"", None)?;
        let resp = self
            .http
            .get(validated)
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
        let bytes = read_bounded_body(resp, MAX_A2A_JSON_RESPONSE_BYTES).await?;
        serde_json::from_slice(&bytes)
            .map_err(|e| DaemonError::Internal(format!("AgentCard parse failed: {e}")))
    }

    /// Discovers an Agent Card and verifies its detached RFC 8785 JCS + EdDSA JWS signature.
    pub async fn fetch_verified_agent_card(
        &self,
        base_url: &str,
        expected_key: &VerifyingKey,
    ) -> Result<AgentCard, DaemonError> {
        let pinned_client = self.clone().with_pinned_peer_key(*expected_key);
        let card = pinned_client.fetch_agent_card(base_url).await?;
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
        let validated =
            validate_outbound_peer_http_url(rpc_endpoint, self.pinned_peer_key.as_ref())?;
        let rpc = JsonRpcRequest::new(
            JsonRpcId::String(uuid::Uuid::new_v4().to_string()),
            methods::SEND_STREAMING_MESSAGE,
            Some(serde_json::to_value(req)?),
        );
        let body = serde_json::to_vec(&rpc)?;
        let headers = self.build_headers(rpc_endpoint, &body, Some("application/json"))?;
        let resp = self
            .http
            .post(validated)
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
        let bytes = read_bounded_body(resp, MAX_A2A_SSE_RESPONSE_BYTES).await?;
        let text = String::from_utf8(bytes)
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
        let validated = validate_outbound_peer_http_url(&url, self.pinned_peer_key.as_ref())?;
        let body = serde_json::to_vec(req)?;
        let headers = self.build_headers(audience, &body, Some(A2A_MEDIA_TYPE))?;
        let resp = self
            .http
            .post(validated)
            .headers(headers)
            .body(body)
            .send()
            .await
            .map_err(|e| DaemonError::Internal(format!("A2A HTTP send failed: {e}")))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let err_body = read_bounded_body(resp, MAX_A2A_JSON_RESPONSE_BYTES)
                .await
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .unwrap_or_default();
            return Err(DaemonError::BadRequest(format!(
                "A2A HTTP SendMessage failed ({status}): {err_body}"
            )));
        }
        let bytes = read_bounded_body(resp, MAX_A2A_JSON_RESPONSE_BYTES).await?;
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
        let validated = validate_outbound_peer_http_url(&url, self.pinned_peer_key.as_ref())?;
        let body = serde_json::to_vec(req)?;
        let headers = self.build_headers(audience, &body, Some(A2A_MEDIA_TYPE))?;
        let resp = self
            .http
            .post(validated)
            .headers(headers)
            .header(ACCEPT, "text/event-stream")
            .body(body)
            .send()
            .await
            .map_err(|e| DaemonError::Internal(format!("A2A HTTP stream failed: {e}")))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let err_body = read_bounded_body(resp, MAX_A2A_JSON_RESPONSE_BYTES)
                .await
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .unwrap_or_default();
            return Err(DaemonError::BadRequest(format!(
                "A2A HTTP SendStreamingMessage failed ({status}): {err_body}"
            )));
        }
        let bytes = read_bounded_body(resp, MAX_A2A_SSE_RESPONSE_BYTES).await?;
        let text = String::from_utf8(bytes)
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
        let validated =
            validate_outbound_peer_http_url(rpc_endpoint, self.pinned_peer_key.as_ref())?;
        let rpc = JsonRpcRequest::new(
            JsonRpcId::String(uuid::Uuid::new_v4().to_string()),
            method,
            Some(params),
        );
        let body = serde_json::to_vec(&rpc)?;
        let headers = self.build_headers(rpc_endpoint, &body, Some("application/json"))?;
        let resp = self
            .http
            .post(validated)
            .headers(headers)
            .body(body)
            .send()
            .await
            .map_err(|e| DaemonError::Internal(format!("A2A RPC '{method}' failed: {e}")))?;

        if !resp.status().is_success() {
            return Err(DaemonError::BadRequest(format!(
                "A2A RPC '{method}' failed with HTTP {}",
                resp.status()
            )));
        }
        let bytes = read_bounded_body(resp, MAX_A2A_JSON_RESPONSE_BYTES).await?;
        let decoded: JsonRpcResponse = serde_json::from_slice(&bytes)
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

#[cfg(test)]
mod tests {
    use super::*;
    use animus_protocol::Channel;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn validate_outbound_http_url_allows_valid_and_rejects_ssrf() {
        assert!(validate_outbound_http_url("https://peer.example.com/a2a").is_ok());
        assert!(validate_outbound_http_url("http://127.0.0.1:17420").is_ok());
        assert!(validate_outbound_http_url("http://localhost:17420/a2a").is_ok());
        assert!(validate_outbound_http_url("http://[::1]:17420").is_ok());

        let embedded_creds_url = format!("https://user:pass{}peer.example.com", "@");
        let cloud_meta_v4_url = format!("https://{}/", Ipv4Addr::new(100, 100, 100, 200));
        for blocked in [
            "http://peer.example.com",
            "http://192.168.1.20:17421/a2a",
            "file:///etc/passwd",
            embedded_creds_url.as_str(),
            "https://peer.example.com/a2a#frag",
            "http://169.254.169.254/latest/meta-data/",
            "http://169.254.170.2/v2/credentials",
            "https://169.254.169.254/latest/meta-data/",
            "https://169.254.10.20/",
            "https://[::ffff:169.254.169.254]/",
            "https://[::ffff:169.254.170.2]/",
            "https://[fd00:ec2::254]/",
            "https://[fe80::1]/",
            cloud_meta_v4_url.as_str(),
            "https://0.0.0.0/",
            "https://[::]/",
            "https://metadata.google.internal./",
            "https://metadata.google.internal/",
            "https://metadata.goog./",
        ] {
            assert!(
                validate_outbound_http_url(blocked).is_err(),
                "expected URL to be rejected: {blocked}"
            );
        }
    }

    #[test]
    fn pinned_peer_allows_cgnat_and_rfc1918_http_while_permanently_blocking_metadata() {
        let peer_id = DeviceIdentity::ephemeral(Channel::Stable).unwrap();
        let pinned_key = peer_id.verifying_key();

        let cgnat_url = format!("http://{}:17421/a2a", Ipv4Addr::new(100, 64, 5, 6));
        for allowed in [
            "http://10.0.0.5:17421/a2a",
            "http://172.16.8.9:17421/a2a",
            "http://192.168.1.20:17421/a2a",
            cgnat_url.as_str(),
        ] {
            assert!(
                validate_outbound_peer_http_url(allowed, Some(&pinned_key)).is_ok(),
                "expected pinned peer URL to be allowed: {allowed}"
            );
            assert!(
                validate_outbound_peer_http_url(allowed, None).is_err(),
                "expected unpinned plaintext URL to be rejected: {allowed}"
            );
        }

        let alibaba_meta = format!(
            "http://{}/latest/meta-data",
            Ipv4Addr::new(100, 100, 100, 200)
        );
        for blocked in [
            "http://169.254.169.254/latest/meta-data/",
            "http://169.254.170.2/v2/credentials",
            "http://[fd00:ec2::254]/latest/meta-data/",
            "http://[::ffff:169.254.169.254]/latest/meta-data/",
            "http://[::ffff:169.254.170.2]/",
            "http://[fe80::1]:17421/a2a",
            "http://8.8.8.8:17421/a2a",
            "http://peer.example.com:17421/a2a",
            alibaba_meta.as_str(),
        ] {
            assert!(
                validate_outbound_peer_http_url(blocked, Some(&pinned_key)).is_err(),
                "expected pinned peer metadata/public HTTP URL to be blocked: {blocked}"
            );
        }
    }

    #[tokio::test]
    async fn fetch_agent_card_fails_closed_on_redirect() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let mut req_buf = [0u8; 1024];
            let _ = socket.read(&mut req_buf).await;
            let raw = "HTTP/1.1 302 Found\r\nLocation: http://169.254.169.254/latest/meta-data/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            let _ = socket.write_all(raw.as_bytes()).await;
        });

        let client = A2aClient::new();
        let err = client
            .fetch_agent_card(&format!("http://{addr}"))
            .await
            .expect_err("302 redirect must fail closed");
        assert!(err.to_string().contains("302"), "unexpected error: {err}");
        let _ = server.await;
    }

    #[tokio::test]
    async fn read_bounded_body_and_client_reject_oversized_response() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let mut req_buf = [0u8; 1024];
            let _ = socket.read(&mut req_buf).await;
            let oversized_len = MAX_A2A_JSON_RESPONSE_BYTES + 1;
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {oversized_len}\r\nConnection: close\r\n\r\n"
            );
            let _ = socket.write_all(header.as_bytes()).await;
            let chunk = vec![b'a'; 64 * 1024];
            let mut remaining = oversized_len;
            while remaining > 0 {
                let to_write = remaining.min(chunk.len());
                if socket.write_all(&chunk[..to_write]).await.is_err() {
                    break;
                }
                remaining -= to_write;
            }
        });

        let client = A2aClient::new();
        let err = client
            .fetch_agent_card(&format!("http://{addr}"))
            .await
            .expect_err("oversized body must be rejected");
        assert!(
            err.to_string().contains("maximum allowed size"),
            "unexpected error: {err}"
        );
        let _ = server.await;

        let listener2 = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr2 = listener2.local_addr().expect("addr2");
        let server2 = tokio::spawn(async move {
            let (mut socket, _) = listener2.accept().await.expect("accept");
            let mut req_buf = [0u8; 1024];
            let _ = socket.read(&mut req_buf).await;
            let body = "0123456789abcdef0123456789abcdef";
            let raw = format!(
                "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{body}\r\n0\r\n\r\n",
                body.len()
            );
            let _ = socket.write_all(raw.as_bytes()).await;
        });

        let raw_client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .build()
            .expect("client");
        let resp = raw_client
            .get(format!("http://{addr2}/chunked"))
            .send()
            .await
            .expect("send");
        let err2 = read_bounded_body(resp, 16)
            .await
            .expect_err("chunked body exceeding limit must fail");
        assert!(
            err2.to_string().contains("maximum allowed size"),
            "unexpected error: {err2}"
        );
        let _ = server2.await;
    }
}
