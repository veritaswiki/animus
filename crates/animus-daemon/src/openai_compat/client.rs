use std::time::Duration;

use animus_protocol::security::truncate_utf8_bytes;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::error::DaemonError;

const MAX_ERROR_SNIPPET_BYTES: usize = 512;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<ChatToolCall>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatToolCall {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub function: ChatFunctionCall,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatFunctionCall {
    pub name: String,
    pub arguments: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChatCompletionRequest {
    pub model: String,
    pub messages: Vec<ChatMessage>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_choice: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ChatCompletionResponse {
    #[serde(default)]
    pub choices: Vec<ChatChoice>,
    #[serde(default)]
    pub usage: Option<ChatUsage>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ChatChoice {
    pub message: ChatResponseMessage,
    #[serde(default)]
    pub finish_reason: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ChatResponseMessage {
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub reasoning_content: Option<String>,
    #[serde(default)]
    pub tool_calls: Option<Vec<ChatToolCall>>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ChatUsage {
    #[serde(default)]
    pub prompt_tokens: u64,
    #[serde(default)]
    pub completion_tokens: u64,
    #[serde(default)]
    pub total_tokens: u64,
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
        return text.to_string();
    }
    text.replace(secret, "[REDACTED]")
}

pub async fn send_chat_completion(
    client: &reqwest::Client,
    endpoint: &str,
    api_key: &str,
    payload: &ChatCompletionRequest,
    max_response_bytes: usize,
    cancel_rx: &mut watch::Receiver<bool>,
) -> Result<ChatCompletionResponse, DaemonError> {
    if *cancel_rx.borrow() {
        return Err(DaemonError::ServiceUnavailable(
            "openai-compat turn cancelled".to_string(),
        ));
    }

    let mut req = client.post(endpoint).json(payload);
    if !api_key.is_empty() {
        req = req.bearer_auth(api_key);
    }

    let mut resp = tokio::select! {
        biased;
        _ = cancel_rx.changed() => {
            return Err(DaemonError::ServiceUnavailable(
                "openai-compat turn cancelled".to_string(),
            ));
        }
        res = req.send() => {
            res.map_err(|err| {
                let sanitized = redact_secret(&err.to_string(), api_key);
                DaemonError::ServiceUnavailable(format!("openai-compat request failed: {sanitized}"))
            })?
        }
    };

    let status = resp.status();
    if status.is_redirection() {
        return Err(DaemonError::SecurityViolation(format!(
            "openai-compat endpoint returned redirect HTTP {}; redirects are disabled",
            status.as_u16()
        )));
    }

    if let Some(content_len) = resp.content_length() {
        if content_len > max_response_bytes as u64 {
            return Err(DaemonError::ServiceUnavailable(format!(
                "openai-compat response content-length ({content_len}) exceeds limit ({max_response_bytes} bytes)"
            )));
        }
    }

    let mut body = Vec::new();
    loop {
        tokio::select! {
            biased;
            changed = cancel_rx.changed() => {
                if changed.is_err() || *cancel_rx.borrow() {
                    return Err(DaemonError::ServiceUnavailable("openai-compat turn cancelled".to_string()));
                }
            }
            chunk_res = resp.chunk() => {
                match chunk_res {
                    Ok(Some(chunk)) => {
                        if body.len().saturating_add(chunk.len()) > max_response_bytes {
                            return Err(DaemonError::ServiceUnavailable(format!(
                                "openai-compat response exceeded max_response_bytes ({max_response_bytes} bytes)"
                            )));
                        }
                        body.extend_from_slice(&chunk);
                    }
                    Ok(None) => break,
                    Err(err) => {
                        let sanitized = redact_secret(&err.to_string(), api_key);
                        return Err(DaemonError::ServiceUnavailable(format!(
                            "openai-compat response stream failed: {sanitized}"
                        )));
                    }
                }
            }
        }
    }

    if !status.is_success() {
        let raw_text = String::from_utf8_lossy(&body);
        let redacted = redact_secret(&raw_text, api_key);
        let snippet = truncate_utf8_bytes(&redacted, MAX_ERROR_SNIPPET_BYTES);
        return Err(DaemonError::ServiceUnavailable(format!(
            "openai-compat HTTP {}: {}",
            status.as_u16(),
            snippet.trim()
        )));
    }

    serde_json::from_slice::<ChatCompletionResponse>(&body).map_err(|err| {
        let sanitized = redact_secret(&err.to_string(), api_key);
        DaemonError::ServiceUnavailable(format!(
            "openai-compat returned invalid JSON response: {sanitized}"
        ))
    })
}
