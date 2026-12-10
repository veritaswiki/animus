mod sse;
mod types;

#[cfg(test)]
mod client_test;

use std::fmt::Display;
use std::time::Duration;

use animus_protocol::security::truncate_utf8_bytes;
use tokio::sync::watch;

use crate::error::DaemonError;

pub use types::*;

const MAX_ERROR_SNIPPET_BYTES: usize = 512;

fn cancelled_err() -> DaemonError {
    DaemonError::ServiceUnavailable("openai-compat turn cancelled".to_string())
}

pub(super) fn redacted_unavailable(prefix: &str, err: impl Display, api_key: &str) -> DaemonError {
    let sanitized = redact_secret(&err.to_string(), api_key);
    DaemonError::ServiceUnavailable(format!("{prefix}: {sanitized}"))
}

async fn wait_for_cancel(cancel_rx: &mut watch::Receiver<bool>) {
    while !*cancel_rx.borrow() {
        if cancel_rx.changed().await.is_err() {
            break;
        }
    }
}

pub(super) async fn next_response_chunk(
    resp: &mut reqwest::Response,
    api_key: &str,
    err_prefix: &str,
    cancel_rx: &mut watch::Receiver<bool>,
) -> Result<Option<impl AsRef<[u8]>>, DaemonError> {
    tokio::select! {
        biased;
        _ = wait_for_cancel(cancel_rx) => Err(cancelled_err()),
        chunk_res = resp.chunk() => {
            chunk_res.map_err(|err| redacted_unavailable(err_prefix, err, api_key))
        }
    }
}

pub fn build_completions_url(base_url: &str) -> Result<String, DaemonError> {
    let trimmed = base_url.trim().trim_end_matches('/');
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        return Err(DaemonError::BadRequest(
            "openai-compat base_url must start with http:// or https://".to_string(),
        ));
    }
    let endpoint = if trimmed.ends_with("/chat/completions") {
        trimmed.to_string()
    } else {
        format!("{trimmed}/chat/completions")
    };
    url::Url::parse(&endpoint)
        .map_err(|err| DaemonError::BadRequest(format!("invalid openai-compat base_url: {err}")))?;
    Ok(endpoint)
}

pub fn build_http_client(timeout_ms: u64) -> Result<reqwest::Client, DaemonError> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_millis(timeout_ms.max(1_000)))
        .build()
        .map_err(|err| {
            DaemonError::Internal(format!("failed to build openai-compat HTTP client: {err}"))
        })
}

pub fn redact_secret(text: &str, secret: &str) -> String {
    if secret.is_empty() {
        text.to_string()
    } else {
        text.replace(secret, "[REDACTED]")
    }
}

pub async fn send_chat_completion(
    client: &reqwest::Client,
    endpoint: &str,
    api_key: &str,
    payload: &ChatCompletionRequest,
    max_response_bytes: usize,
    cancel_rx: &mut watch::Receiver<bool>,
) -> Result<ChatCompletionResponse, DaemonError> {
    send_chat_completion_stream(
        client,
        endpoint,
        api_key,
        payload,
        max_response_bytes,
        cancel_rx,
        |_| {},
    )
    .await
    .map(|o| o.response)
}

pub async fn send_chat_completion_stream<F>(
    client: &reqwest::Client,
    endpoint: &str,
    api_key: &str,
    payload: &ChatCompletionRequest,
    max_response_bytes: usize,
    cancel_rx: &mut watch::Receiver<bool>,
    mut on_event: F,
) -> Result<ChatCompletionStreamOutcome, DaemonError>
where
    F: FnMut(StreamEvent),
{
    if *cancel_rx.borrow() {
        return Err(cancelled_err());
    }

    let mut req = client.post(endpoint).json(payload);
    if !api_key.is_empty() {
        req = req.bearer_auth(api_key);
    }

    let mut resp = tokio::select! {
        biased;
        _ = wait_for_cancel(cancel_rx) => return Err(cancelled_err()),
        res = req.send() => res.map_err(|e| redacted_unavailable("openai-compat request failed", e, api_key))?,
    };

    let status = resp.status();
    if status.is_redirection() {
        return Err(DaemonError::SecurityViolation(format!(
            "openai-compat endpoint returned redirect HTTP {}; redirects are disabled",
            status.as_u16()
        )));
    }
    if let Some(len) = resp
        .content_length()
        .filter(|&l| l > max_response_bytes as u64)
    {
        return Err(DaemonError::ServiceUnavailable(format!(
            "openai-compat response content-length ({len}) exceeds limit ({max_response_bytes} bytes)"
        )));
    }
    let is_sse = status.is_success()
        && resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|ct| ct.to_ascii_lowercase().contains("text/event-stream"));
    if is_sse {
        return sse::read_sse_response(
            &mut resp,
            api_key,
            max_response_bytes,
            cancel_rx,
            &mut on_event,
        )
        .await;
    }

    let body = read_bounded_body(&mut resp, api_key, max_response_bytes, cancel_rx).await?;
    if !status.is_success() {
        let redacted = redact_secret(&String::from_utf8_lossy(&body), api_key);
        let snippet = truncate_utf8_bytes(&redacted, MAX_ERROR_SNIPPET_BYTES);
        return Err(DaemonError::ServiceUnavailable(format!(
            "openai-compat HTTP {}: {}",
            status.as_u16(),
            snippet.trim()
        )));
    }
    let response = serde_json::from_slice::<ChatCompletionResponse>(&body).map_err(|e| {
        redacted_unavailable("openai-compat returned invalid JSON response", e, api_key)
    })?;
    Ok(ChatCompletionStreamOutcome {
        response,
        streamed_text: false,
        streamed_thinking: false,
    })
}

async fn read_bounded_body(
    resp: &mut reqwest::Response,
    api_key: &str,
    max_response_bytes: usize,
    cancel_rx: &mut watch::Receiver<bool>,
) -> Result<Vec<u8>, DaemonError> {
    let mut body = Vec::new();
    while let Some(chunk) = next_response_chunk(
        resp,
        api_key,
        "openai-compat response stream failed",
        cancel_rx,
    )
    .await?
    {
        let slice = chunk.as_ref();
        if body.len().saturating_add(slice.len()) > max_response_bytes {
            return Err(DaemonError::ServiceUnavailable(format!(
                "openai-compat response exceeded max_response_bytes ({max_response_bytes} bytes)"
            )));
        }
        body.extend_from_slice(slice);
    }
    Ok(body)
}
