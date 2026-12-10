use std::time::Duration;

use reqwest::StatusCode;
use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::error::DaemonError;

pub const MAX_NOEMA_HTTP_RESPONSE_BYTES: usize = 1024 * 1024;
pub(super) const MAX_NOEMA_HTTP_ERROR_BYTES: usize = 16 * 1024;
const MAX_INITIAL_RESPONSE_CAPACITY: usize = 64 * 1024;

pub(super) fn build_mitosis_http_client() -> Result<reqwest::Client, DaemonError> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .map_err(|e| DaemonError::Internal(format!("mitosis HTTP client error: {e}")))
}

pub(super) async fn read_bounded_response_bytes(
    mut resp: reqwest::Response,
    max_bytes: usize,
    context: &str,
) -> Result<Vec<u8>, DaemonError> {
    let max_bytes_u64 = u64::try_from(max_bytes).unwrap_or(u64::MAX);
    if let Some(len) = resp.content_length() {
        if len > max_bytes_u64 {
            return Err(DaemonError::ServiceUnavailable(format!(
                "{context} response Content-Length ({len} bytes) exceeds {max_bytes} byte cap"
            )));
        }
    }
    let initial_cap = resp
        .content_length()
        .and_then(|n| usize::try_from(n).ok())
        .map_or(0, |n| n.min(max_bytes).min(MAX_INITIAL_RESPONSE_CAPACITY));
    let mut buf = Vec::with_capacity(initial_cap);
    while let Some(chunk) = resp.chunk().await.map_err(|e| {
        DaemonError::ServiceUnavailable(format!("{context} response read failed: {e}"))
    })? {
        if chunk.len() > max_bytes.saturating_sub(buf.len()) {
            return Err(DaemonError::ServiceUnavailable(format!(
                "{context} response body exceeds {max_bytes} byte cap"
            )));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

pub(super) async fn read_bounded_json<T: DeserializeOwned>(
    resp: reqwest::Response,
    max_bytes: usize,
    context: &str,
) -> Result<T, DaemonError> {
    let bytes = read_bounded_response_bytes(resp, max_bytes, context).await?;
    serde_json::from_slice(&bytes)
        .map_err(|e| DaemonError::Internal(format!("invalid JSON response from {context}: {e}")))
}

async fn read_truncated_error_body(mut resp: reqwest::Response, max_bytes: usize) -> String {
    let mut buf = Vec::with_capacity(max_bytes.min(4096));
    let mut truncated = false;
    while let Ok(Some(chunk)) = resp.chunk().await {
        let remaining = max_bytes.saturating_sub(buf.len());
        if remaining == 0 {
            truncated = true;
            break;
        }
        if chunk.len() > remaining {
            if let Some(head) = chunk.get(..remaining) {
                buf.extend_from_slice(head);
            }
            truncated = true;
            break;
        }
        buf.extend_from_slice(&chunk);
    }
    let mut body = String::from_utf8_lossy(&buf).into_owned();
    if truncated {
        body.push_str(" [truncated]");
    }
    body
}

fn map_http_status_error(status: StatusCode, url: &str, body: String) -> DaemonError {
    match status.as_u16() {
        400 => DaemonError::BadRequest(body),
        403 => DaemonError::Forbidden(body),
        404 => DaemonError::NotFound(body),
        409 => DaemonError::Conflict(body),
        _ => DaemonError::ServiceUnavailable(format!(
            "NOEMA locus '{url}' returned HTTP {status}: {body}"
        )),
    }
}

pub(super) async fn post_json_checked<Req, Resp>(
    http: &reqwest::Client,
    url: &str,
    payload: &Req,
) -> Result<Resp, DaemonError>
where
    Req: Serialize,
    Resp: DeserializeOwned,
{
    let resp = http.post(url).json(payload).send().await.map_err(|e| {
        DaemonError::ServiceUnavailable(format!("NOEMA locus HTTP POST '{url}' failed: {e}"))
    })?;
    let status = resp.status();
    if !status.is_success() {
        let body = read_truncated_error_body(resp, MAX_NOEMA_HTTP_ERROR_BYTES).await;
        return Err(map_http_status_error(status, url, body));
    }
    read_bounded_json(
        resp,
        MAX_NOEMA_HTTP_RESPONSE_BYTES,
        &format!("NOEMA locus '{url}'"),
    )
    .await
}
