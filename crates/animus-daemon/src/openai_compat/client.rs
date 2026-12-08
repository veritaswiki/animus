use std::collections::BTreeMap;
use std::time::Duration;

use animus_protocol::security::truncate_utf8_bytes;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::error::DaemonError;

const MAX_ERROR_SNIPPET_BYTES: usize = 512;
const MAX_SSE_LINE_BYTES: usize = 256 * 1024;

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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChatToolCall {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub function: ChatFunctionCall,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stream: Option<bool>,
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

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
pub struct ChatUsage {
    #[serde(default)]
    pub prompt_tokens: u64,
    #[serde(default)]
    pub completion_tokens: u64,
    #[serde(default)]
    pub total_tokens: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamEvent {
    TextDelta(String),
    ThinkingDelta(String),
}

#[derive(Debug, Clone)]
pub struct ChatCompletionStreamOutcome {
    pub response: ChatCompletionResponse,
    pub streamed_text: bool,
    pub streamed_thinking: bool,
}

#[derive(Debug, Deserialize)]
struct ChatStreamChunk {
    #[serde(default)]
    choices: Vec<ChatStreamChoice>,
    #[serde(default)]
    usage: Option<ChatUsage>,
}

#[derive(Debug, Deserialize)]
struct ChatStreamChoice {
    #[serde(default)]
    delta: ChatStreamDelta,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct ChatStreamDelta {
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    reasoning_content: Option<String>,
    #[serde(default)]
    tool_calls: Option<Vec<ChatStreamToolCallDelta>>,
}

#[derive(Debug, Deserialize)]
struct ChatStreamToolCallDelta {
    #[serde(default)]
    index: usize,
    #[serde(default)]
    id: Option<String>,
    #[serde(rename = "type", default)]
    kind: Option<String>,
    #[serde(default)]
    function: Option<ChatStreamFunctionDelta>,
}

#[derive(Debug, Deserialize)]
struct ChatStreamFunctionDelta {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    arguments: Option<String>,
}

#[derive(Default)]
struct SseAccumulator {
    saw_any_chunk: bool,
    content: String,
    reasoning: String,
    tool_calls: BTreeMap<usize, ChatToolCall>,
    finish_reason: Option<String>,
    usage: Option<ChatUsage>,
    streamed_text: bool,
    streamed_thinking: bool,
}

impl SseAccumulator {
    fn ingest_data_line<F>(
        &mut self,
        data: &str,
        api_key: &str,
        on_event: &mut F,
    ) -> Result<bool, DaemonError>
    where
        F: FnMut(StreamEvent),
    {
        let trimmed = data.trim();
        if trimmed.is_empty() {
            return Ok(false);
        }
        if trimmed == "[DONE]" {
            return Ok(true);
        }
        let chunk: ChatStreamChunk = serde_json::from_str(trimmed).map_err(|err| {
            let sanitized = redact_secret(&err.to_string(), api_key);
            DaemonError::ServiceUnavailable(format!(
                "openai-compat returned invalid SSE JSON chunk: {sanitized}"
            ))
        })?;
        self.saw_any_chunk = true;
        if let Some(usage) = chunk.usage {
            self.usage = Some(usage);
        }
        if let Some(choice) = chunk.choices.into_iter().next() {
            if let Some(reason) = choice.finish_reason {
                self.finish_reason = Some(reason);
            }
            if let Some(reasoning) = choice.delta.reasoning_content {
                if !reasoning.is_empty() {
                    self.reasoning.push_str(&reasoning);
                    self.streamed_thinking = true;
                    on_event(StreamEvent::ThinkingDelta(reasoning));
                }
            }
            if let Some(text) = choice.delta.content {
                if !text.is_empty() {
                    self.content.push_str(&text);
                    self.streamed_text = true;
                    on_event(StreamEvent::TextDelta(text));
                }
            }
            if let Some(deltas) = choice.delta.tool_calls {
                for delta in deltas {
                    let entry =
                        self.tool_calls
                            .entry(delta.index)
                            .or_insert_with(|| ChatToolCall {
                                id: String::new(),
                                kind: "function".to_string(),
                                function: ChatFunctionCall {
                                    name: String::new(),
                                    arguments: String::new(),
                                },
                            });
                    if let Some(id) = delta.id.filter(|s| !s.is_empty()) {
                        entry.id = id;
                    }
                    if let Some(kind) = delta.kind.filter(|s| !s.is_empty()) {
                        entry.kind = kind;
                    }
                    if let Some(func) = delta.function {
                        if let Some(name) = func.name {
                            entry.function.name.push_str(&name);
                        }
                        if let Some(args) = func.arguments {
                            entry.function.arguments.push_str(&args);
                        }
                    }
                }
            }
        }
        Ok(false)
    }

    fn into_outcome(self) -> ChatCompletionStreamOutcome {
        let tool_calls: Vec<ChatToolCall> = self
            .tool_calls
            .into_values()
            .enumerate()
            .map(|(idx, mut tc)| {
                if tc.id.is_empty() {
                    tc.id = format!("call_{idx}");
                }
                if tc.kind.is_empty() {
                    tc.kind = "function".to_string();
                }
                tc
            })
            .collect();
        let choices = if self.saw_any_chunk {
            vec![ChatChoice {
                message: ChatResponseMessage {
                    content: (!self.content.is_empty()).then_some(self.content),
                    reasoning_content: (!self.reasoning.is_empty()).then_some(self.reasoning),
                    tool_calls: (!tool_calls.is_empty()).then_some(tool_calls),
                },
                finish_reason: self.finish_reason,
            }]
        } else {
            Vec::new()
        };
        ChatCompletionStreamOutcome {
            response: ChatCompletionResponse {
                choices,
                usage: self.usage,
            },
            streamed_text: self.streamed_text,
            streamed_thinking: self.streamed_thinking,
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
    let outcome = send_chat_completion_stream(
        client,
        endpoint,
        api_key,
        payload,
        max_response_bytes,
        cancel_rx,
        |_| {},
    )
    .await?;
    Ok(outcome.response)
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

    let is_sse = status.is_success()
        && resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|ct| ct.to_ascii_lowercase().contains("text/event-stream"));

    if is_sse {
        return read_sse_response(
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
        let raw_text = String::from_utf8_lossy(&body);
        let redacted = redact_secret(&raw_text, api_key);
        let snippet = truncate_utf8_bytes(&redacted, MAX_ERROR_SNIPPET_BYTES);
        return Err(DaemonError::ServiceUnavailable(format!(
            "openai-compat HTTP {}: {}",
            status.as_u16(),
            snippet.trim()
        )));
    }

    let response = serde_json::from_slice::<ChatCompletionResponse>(&body).map_err(|err| {
        let sanitized = redact_secret(&err.to_string(), api_key);
        DaemonError::ServiceUnavailable(format!(
            "openai-compat returned invalid JSON response: {sanitized}"
        ))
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
    Ok(body)
}

async fn read_sse_response<F>(
    resp: &mut reqwest::Response,
    api_key: &str,
    max_response_bytes: usize,
    cancel_rx: &mut watch::Receiver<bool>,
    on_event: &mut F,
) -> Result<ChatCompletionStreamOutcome, DaemonError>
where
    F: FnMut(StreamEvent),
{
    let max_line_bytes = MAX_SSE_LINE_BYTES.min(max_response_bytes.max(1024));
    let mut total_bytes: usize = 0;
    let mut line_buf: Vec<u8> = Vec::new();
    let mut acc = SseAccumulator::default();
    let mut done = false;

    while !done {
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
                        total_bytes = total_bytes.saturating_add(chunk.len());
                        if total_bytes > max_response_bytes {
                            return Err(DaemonError::ServiceUnavailable(format!(
                                "openai-compat SSE response exceeded max_response_bytes ({max_response_bytes} bytes)"
                            )));
                        }
                        for &byte in chunk.as_ref() {
                            if byte == b'\n' {
                                if process_sse_line(&line_buf, api_key, &mut acc, on_event)? {
                                    done = true;
                                    break;
                                }
                                line_buf.clear();
                            } else {
                                if line_buf.len() >= max_line_bytes {
                                    return Err(DaemonError::ServiceUnavailable(format!(
                                        "openai-compat SSE line exceeded limit ({max_line_bytes} bytes)"
                                    )));
                                }
                                line_buf.push(byte);
                            }
                        }
                    }
                    Ok(None) => break,
                    Err(err) => {
                        let sanitized = redact_secret(&err.to_string(), api_key);
                        return Err(DaemonError::ServiceUnavailable(format!(
                            "openai-compat SSE stream failed: {sanitized}"
                        )));
                    }
                }
            }
        }
    }

    if !done && !line_buf.is_empty() {
        let _ = process_sse_line(&line_buf, api_key, &mut acc, on_event)?;
    }
    Ok(acc.into_outcome())
}

fn process_sse_line<F>(
    raw: &[u8],
    api_key: &str,
    acc: &mut SseAccumulator,
    on_event: &mut F,
) -> Result<bool, DaemonError>
where
    F: FnMut(StreamEvent),
{
    let line = String::from_utf8_lossy(raw);
    let trimmed = line.trim_end_matches('\r').trim();
    if trimmed.is_empty() || trimmed.starts_with(':') {
        return Ok(false);
    }
    if let Some(data) = trimmed.strip_prefix("data:") {
        return acc.ingest_data_line(data, api_key, on_event);
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn spawn_mock_http_server(
        content_type: &'static str,
        chunks: Vec<String>,
    ) -> Result<String, Box<dyn std::error::Error>> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        tokio::spawn(async move {
            if let Ok((mut socket, _)) = listener.accept().await {
                let mut req_buf = [0u8; 4096];
                let _ = socket.read(&mut req_buf).await;
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n"
                );
                let _ = socket.write_all(header.as_bytes()).await;
                for chunk in chunks {
                    let frame = format!("{:x}\r\n{}\r\n", chunk.len(), chunk);
                    let _ = socket.write_all(frame.as_bytes()).await;
                    let _ = socket.flush().await;
                }
                let _ = socket.write_all(b"0\r\n\r\n").await;
                let _ = socket.shutdown().await;
            }
        });
        Ok(format!("http://{addr}/v1/chat/completions"))
    }

    #[tokio::test]
    async fn stream_parses_sse_text_thinking_tool_calls_and_usage(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let chunks = vec![
            "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"plan \"}}]}\n\n".to_string(),
            "data: {\"choices\":[{\"delta\":{\"content\":\"Hello \"}}]}\n\n".to_string(),
            "data: {\"choices\":[{\"delta\":{\"content\":\"world\",\"tool_calls\":[{\"index\":0,\"id\":\"tc_1\",\"type\":\"function\",\"function\":{\"name\":\"read_file\",\"arguments\":\"{\\\"path\\\":\"}}]}}]}\n\n".to_string(),
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"\\\"a.txt\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}],\"usage\":{\"prompt_tokens\":12,\"completion_tokens\":8,\"total_tokens\":20}}\n\n".to_string(),
            "data: [DONE]\n\n".to_string(),
        ];
        let endpoint = spawn_mock_http_server("text/event-stream", chunks).await?;
        let client = build_http_client(5_000)?;
        let (_tx, mut cancel_rx) = watch::channel(false);
        let payload = ChatCompletionRequest {
            model: "test-model".to_string(),
            messages: vec![ChatMessage {
                role: "user".to_string(),
                content: Some("hi".to_string()),
                tool_calls: None,
                tool_call_id: None,
            }],
            tools: Vec::new(),
            tool_choice: None,
            reasoning_effort: None,
            stream: Some(true),
        };

        let mut events = Vec::new();
        let outcome = send_chat_completion_stream(
            &client,
            &endpoint,
            "",
            &payload,
            256 * 1024,
            &mut cancel_rx,
            |ev| events.push(ev),
        )
        .await?;

        assert!(outcome.streamed_text);
        assert!(outcome.streamed_thinking);
        assert_eq!(
            events,
            vec![
                StreamEvent::ThinkingDelta("plan ".to_string()),
                StreamEvent::TextDelta("Hello ".to_string()),
                StreamEvent::TextDelta("world".to_string()),
            ]
        );
        let choice = outcome.response.choices.first().ok_or("missing choice")?;
        assert_eq!(choice.message.content.as_deref(), Some("Hello world"));
        assert_eq!(choice.finish_reason.as_deref(), Some("tool_calls"));
        let calls = choice
            .message
            .tool_calls
            .as_ref()
            .ok_or("missing tool_calls")?;
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].id, "tc_1");
        assert_eq!(calls[0].function.name, "read_file");
        assert_eq!(calls[0].function.arguments, "{\"path\":\"a.txt\"}");
        assert_eq!(
            outcome.response.usage,
            Some(ChatUsage {
                prompt_tokens: 12,
                completion_tokens: 8,
                total_tokens: 20,
            })
        );
        Ok(())
    }

    #[tokio::test]
    async fn stream_falls_back_to_non_streaming_json() -> Result<(), Box<dyn std::error::Error>> {
        let body = serde_json::json!({
            "choices": [{
                "message": { "content": "plain reply" },
                "finish_reason": "stop"
            }],
            "usage": { "prompt_tokens": 5, "completion_tokens": 3, "total_tokens": 8 }
        })
        .to_string();
        let endpoint = spawn_mock_http_server("application/json", vec![body]).await?;
        let client = build_http_client(5_000)?;
        let (_tx, mut cancel_rx) = watch::channel(false);
        let payload = ChatCompletionRequest {
            model: "test-model".to_string(),
            messages: Vec::new(),
            tools: Vec::new(),
            tool_choice: None,
            reasoning_effort: None,
            stream: Some(true),
        };
        let outcome = send_chat_completion_stream(
            &client,
            &endpoint,
            "",
            &payload,
            64 * 1024,
            &mut cancel_rx,
            |_| {},
        )
        .await?;
        assert!(!outcome.streamed_text);
        assert_eq!(
            outcome
                .response
                .choices
                .first()
                .and_then(|c| c.message.content.as_deref()),
            Some("plain reply")
        );
        Ok(())
    }
}
