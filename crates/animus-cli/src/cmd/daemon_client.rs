//! Shared loopback HTTP / `0600` UDS client for talking to the local `animus-daemon`.
//!
//! Prefers the channel-isolated `0600` Unix Domain Socket when present on Unix targets,
//! falling back to the configured localhost HTTP `bind_addr`. Automatically attaches the
//! per-boot `0600` bearer token from `<profile>/run/daemon.token` when present.

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use animus_core::profile::load_profile_or_default;
use animus_protocol::ChannelSpec;
use anyhow::{bail, Context, Result};
use serde::de::DeserializeOwned;
use serde::Serialize;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Local daemon Control API client supporting both `0600` UDS and loopback HTTP.
#[derive(Debug, Clone)]
pub struct DaemonControlClient {
    uds_path: PathBuf,
    bind_addr: String,
    bearer_token: Option<String>,
}

impl DaemonControlClient {
    /// Builds a client from the channel isolation spec and loaded profile config.
    pub fn from_spec(spec: &ChannelSpec) -> Result<Self> {
        let loaded = load_profile_or_default(spec)?;
        let bind_addr = loaded.config.daemon.bind_addr;
        let token_path = spec.run_dir.join("daemon.token");
        let bearer_token = fs::read_to_string(&token_path)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        Ok(Self {
            uds_path: spec.uds_socket_path.clone(),
            bind_addr,
            bearer_token,
        })
    }

    /// Issues an authenticated `GET` request and deserializes the JSON response.
    pub async fn get_json<Resp: DeserializeOwned>(&self, path: &str) -> Result<Resp> {
        #[cfg(unix)]
        if self.uds_path.exists() {
            match self.request_uds("GET", path, None).await {
                Ok(bytes) => {
                    return serde_json::from_slice(&bytes)
                        .with_context(|| format!("invalid JSON response from UDS GET {path}"));
                }
                Err(uds_err) => {
                    if let Ok(resp) = self.request_http("GET", path, None).await {
                        return serde_json::from_slice(&resp).with_context(|| {
                            format!("invalid JSON response from HTTP GET {path}")
                        });
                    }
                    return Err(uds_err);
                }
            }
        }

        let bytes = self.request_http("GET", path, None).await?;
        serde_json::from_slice(&bytes)
            .with_context(|| format!("invalid JSON response from HTTP GET {path}"))
    }

    /// Issues an authenticated `POST` request with JSON body and deserializes the JSON response.
    pub async fn post_json<Req: Serialize, Resp: DeserializeOwned>(
        &self,
        path: &str,
        body: &Req,
    ) -> Result<Resp> {
        self.post_json_with_timeout(path, body, REQUEST_TIMEOUT)
            .await
    }

    /// Issues an authenticated `POST` request with an explicit request timeout (e.g. long-running
    /// autonomous `animus goal` executions).
    pub async fn post_json_with_timeout<Req: Serialize, Resp: DeserializeOwned>(
        &self,
        path: &str,
        body: &Req,
        timeout: Duration,
    ) -> Result<Resp> {
        let payload = serde_json::to_vec(body)?;

        #[cfg(unix)]
        if self.uds_path.exists() {
            match self
                .request_uds_with_timeout("POST", path, Some(&payload), timeout)
                .await
            {
                Ok(bytes) => {
                    return serde_json::from_slice(&bytes)
                        .with_context(|| format!("invalid JSON response from UDS POST {path}"));
                }
                Err(uds_err) => {
                    if let Ok(resp) = self
                        .request_http_with_timeout("POST", path, Some(&payload), timeout)
                        .await
                    {
                        return serde_json::from_slice(&resp).with_context(|| {
                            format!("invalid JSON response from HTTP POST {path}")
                        });
                    }
                    return Err(uds_err);
                }
            }
        }

        let bytes = self
            .request_http_with_timeout("POST", path, Some(&payload), timeout)
            .await?;
        serde_json::from_slice(&bytes)
            .with_context(|| format!("invalid JSON response from HTTP POST {path}"))
    }

    async fn request_http(&self, method: &str, path: &str, body: Option<&[u8]>) -> Result<Vec<u8>> {
        self.request_http_with_timeout(method, path, body, REQUEST_TIMEOUT)
            .await
    }

    async fn request_http_with_timeout(
        &self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
        timeout: Duration,
    ) -> Result<Vec<u8>> {
        let client = reqwest::Client::builder()
            .timeout(timeout)
            .no_proxy()
            .build()
            .context("failed to build loopback HTTP client")?;
        let url = format!("http://{}{}", self.bind_addr, path);
        let mut req = match method {
            "POST" => client.post(&url),
            _ => client.get(&url),
        };
        req = req.header("Accept", "application/json");
        if let Some(ref token) = self.bearer_token {
            req = req.header("Authorization", format!("Bearer {token}"));
        }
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
        let bytes = resp.bytes().await?.to_vec();
        if !status.is_success() {
            bail!(
                "daemon HTTP {status} on {method} {path}: {}",
                extract_error_detail(&bytes)
            );
        }
        Ok(bytes)
    }

    #[cfg(unix)]
    async fn request_uds(&self, method: &str, path: &str, body: Option<&[u8]>) -> Result<Vec<u8>> {
        self.request_uds_with_timeout(method, path, body, REQUEST_TIMEOUT)
            .await
    }

    #[cfg(unix)]
    async fn request_uds_with_timeout(
        &self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
        timeout: Duration,
    ) -> Result<Vec<u8>> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::UnixStream;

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
            "{method} {path} HTTP/1.1\r\nHost: localhost\r\nAccept: application/json\r\nConnection: close\r\n"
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

        let mut raw = Vec::new();
        tokio::time::timeout(timeout, stream.read_to_end(&mut raw))
            .await
            .context("timed out reading daemon UDS response")??;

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

fn extract_error_detail(body: &[u8]) -> String {
    if let Ok(val) = serde_json::from_slice::<serde_json::Value>(body) {
        if let Some(detail) = val.get("detail").and_then(serde_json::Value::as_str) {
            return detail.to_string();
        }
        if let Some(msg) = val
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(serde_json::Value::as_str)
        {
            return msg.to_string();
        }
    }
    String::from_utf8_lossy(body).trim().to_string()
}

#[cfg(any(unix, test))]
fn parse_http1_response(raw: &[u8]) -> Result<(u16, Vec<u8>)> {
    let sep = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .context("malformed HTTP response over UDS (missing header separator)")?;
    let header_bytes = raw
        .get(..sep)
        .context("malformed HTTP response over UDS (invalid header slice)")?;
    let header_text = String::from_utf8_lossy(header_bytes);
    let status_line = header_text
        .lines()
        .next()
        .context("missing HTTP status line")?;
    let status_code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .context("invalid HTTP status code in UDS response")?;

    let is_chunked = header_text.lines().any(|line| {
        let lower = line.to_ascii_lowercase();
        lower.starts_with("transfer-encoding:") && lower.contains("chunked")
    });

    let body_slice = raw
        .get(sep + 4..)
        .context("malformed HTTP response over UDS (missing body slice)")?;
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
        let size_bytes = data
            .get(..crlf)
            .context("malformed chunked HTTP body over UDS (invalid size slice)")?;
        let size_str = String::from_utf8_lossy(size_bytes);
        let size_hex = size_str.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_hex, 16)
            .context("invalid chunk size in UDS HTTP response")?;
        data = data
            .get(crlf + 2..)
            .context("truncated chunked HTTP body over UDS (missing chunk payload)")?;
        if size == 0 {
            break;
        }
        let Some(chunk) = data.get(..size) else {
            bail!("truncated chunked HTTP body over UDS");
        };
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
    #[cfg(unix)]
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    #[cfg(unix)]
    use tokio::net::UnixListener;

    use super::*;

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

        // Also test chunked transfer encoding where a multi-byte UTF-8 sequence is split across chunks.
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
