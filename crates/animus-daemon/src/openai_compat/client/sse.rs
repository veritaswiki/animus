use std::collections::BTreeMap;

use serde::Deserialize;
use tokio::sync::watch;

use super::types::{
    ChatChoice, ChatCompletionResponse, ChatCompletionStreamOutcome, ChatFunctionCall,
    ChatResponseMessage, ChatToolCall, ChatUsage, StreamEvent,
};
use super::{next_response_chunk, redacted_unavailable};
use crate::error::DaemonError;

const MAX_SSE_LINE_BYTES: usize = 256 * 1024;

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ChatStreamChunk {
    choices: Vec<ChatStreamChoice>,
    usage: Option<ChatUsage>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ChatStreamChoice {
    delta: ChatStreamDelta,
    finish_reason: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ChatStreamDelta {
    content: Option<String>,
    reasoning_content: Option<String>,
    tool_calls: Option<Vec<ChatStreamToolCallDelta>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ChatStreamToolCallDelta {
    index: usize,
    id: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
    function: Option<ChatStreamFunctionDelta>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ChatStreamFunctionDelta {
    name: Option<String>,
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
    fn ingest_raw_line<F>(
        &mut self,
        raw: &[u8],
        api_key: &str,
        on_event: &mut F,
    ) -> Result<bool, DaemonError>
    where
        F: FnMut(StreamEvent),
    {
        let line = String::from_utf8_lossy(raw);
        let Some(data) = line.trim_end_matches('\r').trim().strip_prefix("data:") else {
            return Ok(false);
        };
        let trimmed = data.trim();
        if trimmed.is_empty() {
            return Ok(false);
        }
        if trimmed == "[DONE]" {
            return Ok(true);
        }
        let chunk: ChatStreamChunk = serde_json::from_str(trimmed).map_err(|err| {
            redacted_unavailable(
                "openai-compat returned invalid SSE JSON chunk",
                err,
                api_key,
            )
        })?;
        self.saw_any_chunk = true;
        if chunk.usage.is_some() {
            self.usage = chunk.usage;
        }
        let Some(choice) = chunk.choices.into_iter().next() else {
            return Ok(false);
        };
        if choice.finish_reason.is_some() {
            self.finish_reason = choice.finish_reason;
        }
        if let Some(reasoning) = choice.delta.reasoning_content.filter(|s| !s.is_empty()) {
            self.reasoning.push_str(&reasoning);
            self.streamed_thinking = true;
            on_event(StreamEvent::ThinkingDelta(reasoning));
        }
        if let Some(text) = choice.delta.content.filter(|s| !s.is_empty()) {
            self.content.push_str(&text);
            self.streamed_text = true;
            on_event(StreamEvent::TextDelta(text));
        }
        for delta in choice.delta.tool_calls.into_iter().flatten() {
            let entry = self
                .tool_calls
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

pub(super) async fn read_sse_response<F>(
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
    let mut line_buf = Vec::new();
    let mut acc = SseAccumulator::default();
    let mut done = false;

    while !done {
        let Some(chunk) =
            next_response_chunk(resp, api_key, "openai-compat SSE stream failed", cancel_rx)
                .await?
        else {
            break;
        };
        let slice = chunk.as_ref();
        total_bytes = total_bytes.saturating_add(slice.len());
        if total_bytes > max_response_bytes {
            return Err(DaemonError::ServiceUnavailable(format!(
                "openai-compat SSE response exceeded max_response_bytes ({max_response_bytes} bytes)"
            )));
        }
        for &byte in slice {
            if byte == b'\n' {
                done = acc.ingest_raw_line(&line_buf, api_key, on_event)?;
                line_buf.clear();
                if done {
                    break;
                }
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
    if !done && !line_buf.is_empty() {
        let _ = acc.ingest_raw_line(&line_buf, api_key, on_event)?;
    }
    Ok(acc.into_outcome())
}
