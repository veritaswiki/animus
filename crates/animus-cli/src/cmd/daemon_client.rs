use std::fmt;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use animus_core::profile::load_profile_or_default;
use animus_protocol::{ChannelSpec, DaemonStreamEvent};
use anyhow::{bail, Context, Result};
use serde::de::DeserializeOwned;
use serde::Serialize;
use tokio::sync::mpsc;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_DAEMON_RESPONSE_BYTES: usize = 8 * 1024 * 1024;
const MAX_SSE_LINE_BYTES: usize = 256 * 1024;
const SSE_CHANNEL_CAPACITY: usize = 256;

#[derive(Clone)]
pub struct DaemonControlClient {
    uds_path: PathBuf,
    bind_addr: String,
    bearer_token: Option<String>,
}

impl fmt::Debug for DaemonControlClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DaemonControlClient")
            .field("uds_path", &self.uds_path)
            .field("bind_addr", &self.bind_addr)
            .field(
                "bearer_token",
                &self.bearer_token.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

impl DaemonControlClient {
    pub fn from_spec(spec: &ChannelSpec) -> Result<Self> {
        let loaded = load_profile_or_default(spec)?;
        let bearer_token = fs::read_to_string(spec.run_dir.join("daemon.token"))
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        Ok(Self {
            uds_path: spec.uds_socket_path.clone(),
            bind_addr: loaded.config.daemon.bind_addr,
            bearer_token,
        })
    }

    fn build_http_request(
        &self,
        method: &str,
        path: &str,
        accept: &str,
        timeout: Option<Duration>,
    ) -> Result<(String, reqwest::RequestBuilder)> {
        let mut builder = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none());
        if let Some(t) = timeout {
            builder = builder.timeout(t);
        }
        let client = builder
            .build()
            .context("failed to build loopback HTTP client")?;
        let url = format!("http://{}{}", self.bind_addr, path);
        let mut req = match method {
            "POST" => client.post(&url),
            _ => client.get(&url),
        }
        .header("Accept", accept);
        if let Some(ref token) = self.bearer_token {
            req = req.header("Authorization", format!("Bearer {token}"));
        }
        Ok((url, req))
    }

    async fn request_json<Resp: DeserializeOwned>(
        &self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
        timeout: Duration,
    ) -> Result<Resp> {
        let mut uds_err = None;
        #[cfg(unix)]
        if self.uds_path.exists() {
            match self
                .request_uds_with_limits(method, path, body, timeout, MAX_DAEMON_RESPONSE_BYTES)
                .await
            {
                Ok(bytes) => {
                    return serde_json::from_slice(&bytes).with_context(|| {
                        format!("invalid JSON response from UDS {method} {path}")
                    });
                }
                Err(err) => uds_err = Some(err),
            }
        }
        let bytes = match self
            .request_http_with_limits(method, path, body, timeout, MAX_DAEMON_RESPONSE_BYTES)
            .await
        {
            Ok(bytes) => bytes,
            Err(http_err) => return Err(uds_err.unwrap_or(http_err)),
        };
        let transport = "HTTP";
        serde_json::from_slice(&bytes)
            .with_context(|| format!("invalid JSON response from {transport} {method} {path}"))
    }

    pub async fn get_json<Resp: DeserializeOwned>(&self, path: &str) -> Result<Resp> {
        self.request_json("GET", path, None, REQUEST_TIMEOUT).await
    }

    pub async fn post_json<Req: Serialize, Resp: DeserializeOwned>(
        &self,
        path: &str,
        body: &Req,
    ) -> Result<Resp> {
        self.post_json_with_timeout(path, body, REQUEST_TIMEOUT)
            .await
    }

    pub async fn post_json_with_timeout<Req: Serialize, Resp: DeserializeOwned>(
        &self,
        path: &str,
        body: &Req,
        timeout: Duration,
    ) -> Result<Resp> {
        let payload = serde_json::to_vec(body)?;
        self.request_json("POST", path, Some(&payload), timeout)
            .await
    }

    pub async fn subscribe_events_sse(
        &self,
        path: &str,
    ) -> Result<mpsc::Receiver<DaemonStreamEvent>> {
        #[cfg(unix)]
        if self.uds_path.exists() {
            if let Ok(rx) = self.subscribe_events_sse_uds(path).await {
                return Ok(rx);
            }
        }
        self.subscribe_events_sse_http(path).await
    }

    async fn subscribe_events_sse_http(
        &self,
        path: &str,
    ) -> Result<mpsc::Receiver<DaemonStreamEvent>> {
        let (url, req) = self.build_http_request("GET", path, "text/event-stream", None)?;
        let mut resp = tokio::time::timeout(REQUEST_TIMEOUT, req.send())
            .await
            .context("timed out connecting to daemon SSE endpoint")?
            .with_context(|| format!("failed to connect to daemon SSE at {url}"))?;
        let status = resp.status();
        if !status.is_success() {
            let bytes = read_bounded_http_body(resp, 64 * 1024)
                .await
                .unwrap_or_default();
            bail!(
                "daemon SSE HTTP {status} on GET {path}: {}",
                extract_error_detail(&bytes)
            );
        }

        let (tx, rx) = mpsc::channel(SSE_CHANNEL_CAPACITY);
        tokio::spawn(async move {
            let mut line_buf = Vec::new();
            loop {
                let chunk_opt = tokio::select! {
                    biased;
                    _ = tx.closed() => break,
                    res = resp.chunk() => res.ok().flatten(),
                };
                let Some(chunk) = chunk_opt else {
                    break;
                };
                if !pump_sse_bytes(chunk.as_ref(), &mut line_buf, &tx).await {
                    return;
                }
            }
        });
        Ok(rx)
    }

    #[cfg(unix)]
    async fn send_uds_request(
        &self,
        method: &str,
        path: &str,
        accept: &str,
        connection: &str,
        body: Option<&[u8]>,
    ) -> Result<tokio::net::UnixStream> {
        use tokio::io::AsyncWriteExt;
        use tokio::net::UnixStream;

        validate_uds_request_line(method, path)?;
        if let Some(tok) = self.bearer_token.as_deref() {
            if has_forbidden_ctrl(tok, false) {
                bail!("invalid daemon bearer token: contains forbidden control characters");
            }
        }
        let mut stream = tokio::time::timeout(REQUEST_TIMEOUT, UnixStream::connect(&self.uds_path))
            .await
            .context("timed out connecting to daemon UDS")?
            .with_context(|| {
                format!(
                    "failed to connect to daemon UDS '{}'",
                    self.uds_path.display()
                )
            })?;
        let mut head = format!(
            "{method} {path} HTTP/1.1\r\nHost: localhost\r\nAccept: {accept}\r\nConnection: {connection}\r\n"
        );
        if let Some(ref token) = self.bearer_token {
            head.push_str(&format!("Authorization: Bearer {token}\r\n"));
        }
        if let Some(payload) = body {
            head.push_str(&format!(
                "Content-Type: application/json\r\nContent-Length: {}\r\n",
                payload.len()
            ));
        }
        head.push_str("\r\n");
        stream.write_all(head.as_bytes()).await?;
        if let Some(payload) = body {
            stream.write_all(payload).await?;
        }
        stream.flush().await?;
        Ok(stream)
    }

    #[cfg(unix)]
    async fn subscribe_events_sse_uds(
        &self,
        path: &str,
    ) -> Result<mpsc::Receiver<DaemonStreamEvent>> {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};

        let stream = self
            .send_uds_request("GET", path, "text/event-stream", "keep-alive", None)
            .await?;
        let mut reader = BufReader::new(stream);
        let mut header_block = String::new();
        loop {
            let mut line = String::new();
            let n = tokio::time::timeout(REQUEST_TIMEOUT, reader.read_line(&mut line)).await??;
            if n == 0 || line == "\r\n" || line == "\n" {
                break;
            }
            header_block.push_str(&line);
        }
        let (status_code, is_chunked) = parse_http1_headers(&header_block)?;
        if !(200..300).contains(&status_code) {
            bail!("daemon UDS SSE HTTP {status_code} on GET {path}");
        }

        let (tx, rx) = mpsc::channel(SSE_CHANNEL_CAPACITY);
        tokio::spawn(async move {
            let mut line_buf = Vec::new();
            loop {
                let mut line = String::new();
                let ok = tokio::select! {
                    biased;
                    _ = tx.closed() => false,
                    res = reader.read_line(&mut line) => matches!(res, Ok(n) if n > 0),
                };
                if !ok {
                    break;
                }
                if is_chunked {
                    let size_hex = line.trim().split(';').next().unwrap_or("").trim();
                    let Ok(chunk_len) = usize::from_str_radix(size_hex, 16) else {
                        break;
                    };
                    if chunk_len == 0 {
                        break;
                    }
                    let mut chunk = vec![0u8; chunk_len.min(MAX_DAEMON_RESPONSE_BYTES)];
                    if reader.read_exact(&mut chunk).await.is_err() {
                        break;
                    }
                    let mut crlf = [0u8; 2];
                    let _ = reader.read_exact(&mut crlf).await;
                    if !pump_sse_bytes(&chunk, &mut line_buf, &tx).await {
                        return;
                    }
                } else if line.len() <= MAX_SSE_LINE_BYTES {
                    if let Some(ev) = parse_sse_event_line(&line) {
                        if tx.send(ev).await.is_err() {
                            return;
                        }
                    }
                }
            }
        });
        Ok(rx)
    }

    async fn request_http_with_limits(
        &self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
        timeout: Duration,
        max_response_bytes: usize,
    ) -> Result<Vec<u8>> {
        let (url, mut req) =
            self.build_http_request(method, path, "application/json", Some(timeout))?;
        if let Some(bytes) = body {
            req = req
                .header("Content-Type", "application/json")
                .body(bytes.to_vec());
        }
        let resp = req
            .send()
            .await
            .with_context(|| format!("failed to contact daemon at {url}"))?;
        let status = resp.status();
        let bytes = read_bounded_http_body(resp, max_response_bytes).await?;
        if !status.is_success() {
            bail!(
                "daemon HTTP {status} on {method} {path}: {}",
                extract_error_detail(&bytes)
            );
        }
        Ok(bytes)
    }

    #[cfg(unix)]
    async fn request_uds_with_limits(
        &self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
        timeout: Duration,
        max_response_bytes: usize,
    ) -> Result<Vec<u8>> {
        use tokio::io::AsyncReadExt;

        let stream = self
            .send_uds_request(method, path, "application/json", "close", body)
            .await?;
        let mut raw = Vec::new();
        let mut limited = stream.take((max_response_bytes.saturating_add(1)) as u64);
        tokio::time::timeout(timeout, limited.read_to_end(&mut raw))
            .await
            .context("timed out reading daemon UDS response")??;
        if raw.len() > max_response_bytes {
            bail!("daemon UDS response exceeds maximum allowed size of {max_response_bytes} bytes");
        }
        let (status_code, body_bytes) = parse_http1_response(&raw)?;
        if !(200..300).contains(&status_code) {
            bail!(
                "daemon UDS HTTP {status_code} on {method} {path}: {}",
                extract_error_detail(&body_bytes)
            );
        }
        Ok(body_bytes)
    }
}

async fn pump_sse_bytes(
    chunk: &[u8],
    line_buf: &mut Vec<u8>,
    tx: &mpsc::Sender<DaemonStreamEvent>,
) -> bool {
    for &b in chunk {
        if b == b'\n' {
            let line = String::from_utf8_lossy(line_buf);
            if let Some(ev) = parse_sse_event_line(&line) {
                if tx.send(ev).await.is_err() {
                    return false;
                }
            }
            line_buf.clear();
        } else if line_buf.len() < MAX_SSE_LINE_BYTES {
            line_buf.push(b);
        }
    }
    true
}

#[cfg(any(unix, test))]
fn has_forbidden_ctrl(s: &str, forbid_ws: bool) -> bool {
    s.chars().any(|c| {
        c == '\r' || c == '\n' || c == '\0' || c.is_control() || (forbid_ws && c.is_whitespace())
    })
}

pub fn parse_sse_event_line(line: &str) -> Option<DaemonStreamEvent> {
    let trimmed = line.trim_end_matches('\r').trim();
    if trimmed.is_empty() || trimmed.starts_with(':') {
        return None;
    }
    let data = trimmed.strip_prefix("data:")?.trim();
    if data.is_empty() || data == "[DONE]" {
        return None;
    }
    serde_json::from_str::<DaemonStreamEvent>(data).ok()
}

pub(crate) async fn read_bounded_http_body(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>> {
    if resp
        .content_length()
        .is_some_and(|len| len > max_bytes as u64)
    {
        bail!("HTTP response exceeds maximum allowed size of {max_bytes} bytes");
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        if bytes.len().saturating_add(chunk.len()) > max_bytes {
            bail!("HTTP response exceeds maximum allowed size of {max_bytes} bytes");
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

#[cfg(any(unix, test))]
fn validate_uds_request_line(method: &str, path: &str) -> Result<()> {
    if method.is_empty()
        || !method.bytes().all(|b| b.is_ascii_uppercase())
        || has_forbidden_ctrl(method, true)
    {
        bail!("invalid HTTP method for daemon UDS request");
    }
    if !path.starts_with('/') {
        bail!("invalid daemon UDS request path: must start with '/'");
    }
    if has_forbidden_ctrl(path, true) {
        bail!(
            "invalid daemon UDS request path: contains forbidden control or whitespace characters"
        );
    }
    Ok(())
}

fn extract_error_detail(body: &[u8]) -> String {
    if let Ok(val) = serde_json::from_slice::<serde_json::Value>(body) {
        if let Some(s) = val
            .get("detail")
            .or_else(|| val.pointer("/error/message"))
            .and_then(serde_json::Value::as_str)
        {
            return s.to_string();
        }
    }
    String::from_utf8_lossy(body).trim().to_string()
}

#[cfg(any(unix, test))]
fn parse_http1_headers(header_text: &str) -> Result<(u16, bool)> {
    let status_code = header_text
        .lines()
        .next()
        .context("missing HTTP status line")?
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .context("invalid HTTP status code in UDS response")?;
    let is_chunked = header_text.lines().any(|line| {
        let lower = line.to_ascii_lowercase();
        lower.starts_with("transfer-encoding:") && lower.contains("chunked")
    });
    Ok((status_code, is_chunked))
}

#[cfg(any(unix, test))]
fn parse_http1_response(raw: &[u8]) -> Result<(u16, Vec<u8>)> {
    let sep = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .context("malformed HTTP response over UDS (missing header separator)")?;
    let header_text = String::from_utf8_lossy(raw.get(..sep).context("invalid header slice")?);
    let (status_code, is_chunked) = parse_http1_headers(&header_text)?;
    let body_slice = raw.get(sep + 4..).context("missing body slice")?;
    let body = if is_chunked {
        decode_chunked_body(body_slice)?
    } else {
        body_slice.to_vec()
    };
    Ok((status_code, body))
}

#[cfg(any(unix, test))]
fn decode_chunked_body(mut data: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    while let Some(crlf) = data.windows(2).position(|w| w == b"\r\n") {
        let size_str = String::from_utf8_lossy(data.get(..crlf).context("invalid size slice")?);
        let size_hex = size_str.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_hex, 16)
            .context("invalid chunk size in UDS HTTP response")?;
        data = data
            .get(crlf + 2..)
            .context("truncated chunked HTTP body over UDS")?;
        if size == 0 {
            break;
        }
        let chunk = data
            .get(..size)
            .context("truncated chunked HTTP body over UDS")?;
        out.extend_from_slice(chunk);
        data = data
            .get(size..)
            .context("truncated chunked HTTP body over UDS")?;
        if let Some(rest) = data.strip_prefix(b"\r\n") {
            data = rest;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    #[cfg(unix)]
    use tokio::net::UnixListener;

    use super::*;

    #[test]
    fn debug_redacts_bearer_token() {
        let with_token = DaemonControlClient {
            uds_path: PathBuf::from("/tmp/daemon.sock"),
            bind_addr: "127.0.0.1:4242".to_string(),
            bearer_token: Some("super-secret-daemon-token".to_string()),
        };
        let rendered = format!("{with_token:?}");
        assert!(rendered.contains("Some(\"[REDACTED]\")"));
        assert!(!rendered.contains("super-secret-daemon-token"));

        let without_token = DaemonControlClient {
            uds_path: PathBuf::from("/tmp/daemon.sock"),
            bind_addr: "127.0.0.1:4242".to_string(),
            bearer_token: None,
        };
        let rendered_none = format!("{without_token:?}");
        assert!(rendered_none.contains("bearer_token: None"));
    }

    #[test]
    fn validate_uds_request_line_rejects_smuggling_and_invalid_inputs() {
        assert!(validate_uds_request_line("GET", "/api/v1/health").is_ok());
        assert!(validate_uds_request_line("POST", "/api/v1/goals?limit=10").is_ok());

        for bad_path in [
            "api/v1/health",
            "/api/v1/health\r\nX-Injected: true",
            "/api/v1/health\nGET /evil HTTP/1.1",
            "/api/v1/health\0tail",
            "/api/v1/health HTTP/1.1",
            "/api/v1/\x1bhealth",
        ] {
            assert!(
                validate_uds_request_line("GET", bad_path).is_err(),
                "expected invalid UDS path to be rejected: {bad_path:?}"
            );
        }

        for bad_method in ["", "GET\r\n", "GET ", "get", "PO\0ST"] {
            assert!(
                validate_uds_request_line(bad_method, "/api/v1/health").is_err(),
                "expected invalid UDS method to be rejected: {bad_method:?}"
            );
        }
    }

    #[tokio::test]
    async fn http_client_rejects_oversized_response_and_does_not_follow_redirects() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        tokio::spawn(async move {
            for _ in 0..2 {
                if let Ok((mut stream, _)) = listener.accept().await {
                    let mut buf = vec![0u8; 4096];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    if req.starts_with("GET /oversized ") {
                        let body = "x".repeat(512);
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{body}\r\n0\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                    } else {
                        let resp = "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/leak\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                        let _ = stream.write_all(resp.as_bytes()).await;
                    }
                }
            }
        });

        let client = DaemonControlClient {
            uds_path: PathBuf::from("/nonexistent/daemon.sock"),
            bind_addr: addr.to_string(),
            bearer_token: Some("http-secret-tok".to_string()),
        };

        let oversized_err = client
            .request_http_with_limits("GET", "/oversized", None, Duration::from_secs(5), 128)
            .await
            .expect_err("oversized HTTP response must be rejected");
        assert!(oversized_err
            .to_string()
            .contains("exceeds maximum allowed size"));

        let redirect_err = client
            .request_http_with_limits("GET", "/redirect", None, Duration::from_secs(5), 1024)
            .await
            .expect_err("HTTP redirect must not be followed");
        assert!(redirect_err.to_string().contains("302"));
    }

    #[tokio::test]
    async fn subscribe_events_sse_streams_daemon_events_over_http() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = vec![0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                assert!(req
                    .to_ascii_lowercase()
                    .contains("authorization: bearer sse-tok-1"));
                let ev1 = serde_json::to_string(&DaemonStreamEvent::TextDelta {
                    session_id: "s1".to_string(),
                    turn: 1,
                    delta: "hi".to_string(),
                })
                .unwrap();
                let payload = format!("data: {ev1}\n\n");
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{payload}\r\n0\r\n\r\n",
                    payload.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });

        let client = DaemonControlClient {
            uds_path: PathBuf::from("/nonexistent/daemon.sock"),
            bind_addr: addr.to_string(),
            bearer_token: Some("sse-tok-1".to_string()),
        };
        let mut rx = client.subscribe_events_sse("/api/v1/events").await.unwrap();
        let ev = rx.recv().await.unwrap();
        assert_eq!(
            ev,
            DaemonStreamEvent::TextDelta {
                session_id: "s1".to_string(),
                turn: 1,
                delta: "hi".to_string(),
            }
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn uds_client_rejects_oversized_response() {
        let tmp = tempfile::Builder::new()
            .prefix("dc")
            .tempdir_in("/tmp")
            .unwrap();
        let sock_path = tmp.path().join("daemon.sock");
        let listener = UnixListener::bind(&sock_path).unwrap();

        tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = vec![0u8; 4096];
                let _ = stream.read(&mut buf).await;
                let payload = "a".repeat(512);
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{payload}"
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });

        let client = DaemonControlClient {
            uds_path: sock_path,
            bind_addr: "127.0.0.1:1".to_string(),
            bearer_token: Some("uds-tok-123".to_string()),
        };
        let err = client
            .request_uds_with_limits("GET", "/api/v1/health", None, Duration::from_secs(5), 128)
            .await
            .expect_err("oversized UDS response must be rejected");
        assert!(err.to_string().contains("exceeds maximum allowed size"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn uds_client_handles_chunked_json_and_bearer_auth() {
        let tmp = tempfile::Builder::new()
            .prefix("dc")
            .tempdir_in("/tmp")
            .unwrap();
        let sock_path = tmp.path().join("daemon.sock");
        let listener = UnixListener::bind(&sock_path).unwrap();

        tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = vec![0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                assert!(req.contains("Authorization: Bearer uds-tok-123"));
                let chunk1 = r#"{"ok":"#;
                let chunk2 = r#"true}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{}\r\n{:x}\r\n{}\r\n0\r\n\r\n",
                    chunk1.len(),
                    chunk1,
                    chunk2.len(),
                    chunk2
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });

        let client = DaemonControlClient {
            uds_path: sock_path,
            bind_addr: "127.0.0.1:1".to_string(),
            bearer_token: Some("uds-tok-123".to_string()),
        };
        let val: serde_json::Value = client.get_json("/api/v1/health").await.unwrap();
        assert_eq!(val["ok"], true);
    }

    #[test]
    fn parse_http1_response_rejects_missing_header_separator() {
        let err = parse_http1_response(b"HTTP/1.1 200 OK\r\nContent-Type: application/json")
            .expect_err("response without CRLFCRLF separator must fail");
        assert!(err.to_string().contains("missing header separator"));
    }

    #[test]
    fn parse_http1_response_handles_multibyte_utf8_bodies() {
        let body = r#"{"msg":"你好世界🦀🚀"}"#;
        let raw = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{body}");
        let (status, parsed) = parse_http1_response(raw.as_bytes()).unwrap();
        assert_eq!(status, 200);
        assert_eq!(std::str::from_utf8(&parsed).unwrap(), body);

        let bytes = body.as_bytes();
        let split_at = bytes.len() / 2;
        let part1 = &bytes[..split_at];
        let part2 = &bytes[split_at..];
        let mut chunked_resp = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
        chunked_resp.extend_from_slice(format!("{:x}\r\n", part1.len()).as_bytes());
        chunked_resp.extend_from_slice(part1);
        chunked_resp.extend_from_slice(b"\r\n");
        chunked_resp.extend_from_slice(format!("{:x}\r\n", part2.len()).as_bytes());
        chunked_resp.extend_from_slice(part2);
        chunked_resp.extend_from_slice(b"\r\n0\r\n\r\n");

        let (chunked_status, chunked_body) = parse_http1_response(&chunked_resp).unwrap();
        assert_eq!(chunked_status, 200);
        assert_eq!(std::str::from_utf8(&chunked_body).unwrap(), body);
    }

    #[test]
    fn decode_chunked_body_rejects_truncated_and_invalid_chunks() {
        let err = decode_chunked_body(b"a\r\nshort")
            .expect_err("truncated chunk payload must return an error");
        assert!(err.to_string().contains("truncated chunked HTTP body"));

        let bad_hex = decode_chunked_body(b"zz\r\nabc\r\n0\r\n\r\n")
            .expect_err("non-hex chunk size must return an error");
        assert!(bad_hex.to_string().contains("invalid chunk size"));
    }
}
