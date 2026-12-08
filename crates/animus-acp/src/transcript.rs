use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

use animus_protocol::{ContextMeter, DEFAULT_LOW_CACHE_HIT_THRESHOLD};
use serde::{Deserialize, Serialize};

use crate::error::AcpError;

pub const MAX_TRANSCRIPT_LINE_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_TRANSCRIPT_ENTRIES: usize = 10_000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranscriptToolCall {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub args: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranscriptEntry {
    pub line_number: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub input_tokens: u64,
    pub cache_read_tokens: u64,
    pub output_tokens: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<String>,
    #[serde(default)]
    pub tool_calls: Vec<TranscriptToolCall>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct TranscriptSummary {
    pub entries: Vec<TranscriptEntry>,
    pub total_input_tokens: u64,
    pub total_cache_read_tokens: u64,
    pub total_output_tokens: u64,
    pub latest_input_tokens: u64,
    pub latest_cache_read_tokens: u64,
    pub latest_output_tokens: u64,
    pub planner_turns: u32,
    pub tool_call_count: usize,
}

impl TranscriptSummary {
    pub fn to_context_meter(
        &self,
        session_id: impl Into<String>,
        context_window_tokens: u64,
        rollover_fallback_tokens: u64,
    ) -> ContextMeter {
        let input_tokens = if self.latest_input_tokens > 0 {
            self.latest_input_tokens
        } else {
            self.total_input_tokens
        };
        let cache_read_tokens = if self.latest_input_tokens > 0 {
            self.latest_cache_read_tokens
        } else {
            self.total_cache_read_tokens
        };
        let mut consecutive_low_cache_turns: u32 = 0;
        for entry in &self.entries {
            if entry.input_tokens > 0 {
                let ratio = entry.cache_read_tokens.min(entry.input_tokens) as f64
                    / entry.input_tokens as f64;
                if ratio < DEFAULT_LOW_CACHE_HIT_THRESHOLD {
                    consecutive_low_cache_turns = consecutive_low_cache_turns.saturating_add(1);
                } else {
                    consecutive_low_cache_turns = 0;
                }
            }
        }

        let mut meter = ContextMeter {
            session_id: session_id.into(),
            turn: self.planner_turns,
            input_tokens,
            output_tokens: self.total_output_tokens,
            cache_read_tokens,
            context_window_tokens,
            rollover_recommended: false,
        };
        meter.rollover_recommended = meter
            .evaluate_rollover(rollover_fallback_tokens, consecutive_low_cache_turns)
            .is_some();
        meter
    }
}

enum BoundedLineStatus {
    Eof,
    Line,
    Oversized,
}

fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    buf: &mut Vec<u8>,
    max_bytes: usize,
) -> std::io::Result<BoundedLineStatus> {
    buf.clear();
    let mut read_any = false;
    let mut oversized = false;

    loop {
        let available = match reader.fill_buf() {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        };
        if available.is_empty() {
            break;
        }
        read_any = true;

        let newline_pos = available.iter().position(|&b| b == b'\n');
        let (chunk_len, found_newline) = match newline_pos {
            Some(pos) => (pos + 1, true),
            None => (available.len(), false),
        };

        if !oversized {
            let content_len = if found_newline {
                chunk_len.saturating_sub(1)
            } else {
                chunk_len
            };
            if buf.len().saturating_add(content_len) > max_bytes {
                oversized = true;
                buf.clear();
            } else if let Some(slice) = available.get(..content_len) {
                buf.extend_from_slice(slice);
            }
        }

        reader.consume(chunk_len);
        if found_newline {
            break;
        }
    }

    if !read_any {
        return Ok(BoundedLineStatus::Eof);
    }
    if oversized {
        return Ok(BoundedLineStatus::Oversized);
    }
    if buf.last() == Some(&b'\r') {
        buf.pop();
    }
    Ok(BoundedLineStatus::Line)
}

#[derive(Debug, Default, Clone, Copy)]
pub struct TranscriptReader;

impl TranscriptReader {
    pub fn read_file(path: impl AsRef<Path>) -> Result<TranscriptSummary, AcpError> {
        let file = File::open(path)?;
        let reader = BufReader::new(file);
        Self::read_from_buf(reader)
    }

    pub fn parse_str(contents: &str) -> TranscriptSummary {
        Self::read_from_buf(contents.as_bytes()).unwrap_or_default()
    }

    fn read_from_buf<R: BufRead>(mut reader: R) -> Result<TranscriptSummary, AcpError> {
        let mut summary = TranscriptSummary::default();
        let mut entries_window: VecDeque<TranscriptEntry> = VecDeque::new();
        let mut line_buf = Vec::new();
        let mut line_number: usize = 0;

        loop {
            match read_bounded_line(&mut reader, &mut line_buf, MAX_TRANSCRIPT_LINE_BYTES)? {
                BoundedLineStatus::Eof => break,
                BoundedLineStatus::Oversized => {
                    line_number = line_number.saturating_add(1);
                    continue;
                }
                BoundedLineStatus::Line => {
                    line_number = line_number.saturating_add(1);
                }
            }

            let Ok(line) = std::str::from_utf8(&line_buf) else {
                continue;
            };
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) else {
                continue;
            };

            if let Some(entry) = Self::parse_record(line_number, &val) {
                summary.total_input_tokens = summary
                    .total_input_tokens
                    .saturating_add(entry.input_tokens);
                summary.total_cache_read_tokens = summary
                    .total_cache_read_tokens
                    .saturating_add(entry.cache_read_tokens);
                summary.total_output_tokens = summary
                    .total_output_tokens
                    .saturating_add(entry.output_tokens);

                if entry.input_tokens > 0 || entry.output_tokens > 0 || entry.cache_read_tokens > 0
                {
                    summary.latest_input_tokens = entry.input_tokens;
                    summary.latest_cache_read_tokens = entry.cache_read_tokens;
                    summary.latest_output_tokens = entry.output_tokens;
                }

                let is_planner = entry
                    .entry_type
                    .as_deref()
                    .is_some_and(|t| t.to_ascii_uppercase().contains("PLANNER_RESPONSE"))
                    || entry.input_tokens > 0
                    || entry.output_tokens > 0
                    || !entry.tool_calls.is_empty()
                    || entry.thinking.is_some();

                if is_planner {
                    summary.planner_turns = summary.planner_turns.saturating_add(1);
                }

                summary.tool_call_count = summary
                    .tool_call_count
                    .saturating_add(entry.tool_calls.len());

                if entries_window.len() == MAX_TRANSCRIPT_ENTRIES {
                    entries_window.pop_front();
                }
                entries_window.push_back(entry);
            }
        }

        summary.entries = Vec::from(entries_window);
        Ok(summary)
    }

    fn parse_record(line_number: usize, val: &serde_json::Value) -> Option<TranscriptEntry> {
        let obj = val.as_object()?;

        let entry_type = obj
            .get("type")
            .or_else(|| obj.get("stepType"))
            .or_else(|| obj.get("step_type"))
            .and_then(serde_json::Value::as_str)
            .map(ToString::to_string);

        let scope = obj
            .get("plannerResponse")
            .or_else(|| obj.get("planner_response"))
            .and_then(serde_json::Value::as_object)
            .unwrap_or(obj);

        let usage = scope
            .get("usage")
            .or_else(|| obj.get("usage"))
            .or_else(|| scope.get("usageMetadata"))
            .or_else(|| obj.get("usageMetadata"))
            .and_then(serde_json::Value::as_object);

        let input_tokens = extract_u64(
            scope,
            usage,
            &["input_tokens", "inputTokens", "promptTokenCount"],
        );
        let cache_read_tokens = extract_u64(
            scope,
            usage,
            &[
                "cache_read_tokens",
                "cacheReadTokens",
                "cachedContentTokenCount",
            ],
        );
        let output_tokens = extract_u64(
            scope,
            usage,
            &["output_tokens", "outputTokens", "candidatesTokenCount"],
        );

        let model = scope
            .get("model")
            .or_else(|| obj.get("model"))
            .or_else(|| obj.get("modelName"))
            .and_then(serde_json::Value::as_str)
            .map(ToString::to_string);

        let thinking = scope
            .get("thinking")
            .or_else(|| obj.get("thinking"))
            .and_then(serde_json::Value::as_str)
            .map(ToString::to_string);

        let tool_calls = extract_tool_calls(scope, obj);

        if entry_type.is_none()
            && input_tokens == 0
            && cache_read_tokens == 0
            && output_tokens == 0
            && thinking.is_none()
            && tool_calls.is_empty()
        {
            return None;
        }

        Some(TranscriptEntry {
            line_number,
            entry_type,
            model,
            input_tokens,
            cache_read_tokens,
            output_tokens,
            thinking,
            tool_calls,
        })
    }
}

fn extract_u64(
    scope: &serde_json::Map<String, serde_json::Value>,
    usage: Option<&serde_json::Map<String, serde_json::Value>>,
    keys: &[&str],
) -> u64 {
    for key in keys {
        if let Some(v) = scope.get(*key).and_then(serde_json::Value::as_u64) {
            return v;
        }
        if let Some(u) = usage {
            if let Some(v) = u.get(*key).and_then(serde_json::Value::as_u64) {
                return v;
            }
        }
    }
    0
}

fn extract_tool_calls(
    scope: &serde_json::Map<String, serde_json::Value>,
    root: &serde_json::Map<String, serde_json::Value>,
) -> Vec<TranscriptToolCall> {
    let raw_arr = scope
        .get("tool_calls")
        .or_else(|| scope.get("toolCalls"))
        .or_else(|| root.get("tool_calls"))
        .or_else(|| root.get("toolCalls"))
        .and_then(serde_json::Value::as_array);

    let Some(arr) = raw_arr else {
        return Vec::new();
    };

    arr.iter()
        .filter_map(|item| {
            let map = item.as_object()?;
            let id = map
                .get("id")
                .or_else(|| map.get("toolCallId"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string();
            let name = map
                .get("name")
                .or_else(|| map.get("toolName"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string();
            let args = map
                .get("args")
                .or_else(|| map.get("arguments"))
                .or_else(|| map.get("argumentsJson"))
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            Some(TranscriptToolCall { id, name, args })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_str_skips_oversized_line_and_preserves_surrounding_records() {
        let oversized_thinking = "x".repeat(MAX_TRANSCRIPT_LINE_BYTES + 1024);
        let jsonl = format!(
            "{{\"type\":\"PLANNER_RESPONSE\",\"input_tokens\":100,\"cache_read_tokens\":80,\"output_tokens\":20}}\n\
             {{\"type\":\"PLANNER_RESPONSE\",\"input_tokens\":9999,\"thinking\":\"{oversized_thinking}\"}}\n\
             {{\"type\":\"PLANNER_RESPONSE\",\"input_tokens\":250,\"cache_read_tokens\":200,\"output_tokens\":40}}\n"
        );

        let summary = TranscriptReader::parse_str(&jsonl);
        assert_eq!(summary.entries.len(), 2);
        assert_eq!(summary.entries[0].line_number, 1);
        assert_eq!(summary.entries[1].line_number, 3);
        assert_eq!(summary.total_input_tokens, 350);
        assert_eq!(summary.total_cache_read_tokens, 280);
        assert_eq!(summary.total_output_tokens, 60);
        assert_eq!(summary.latest_input_tokens, 250);
        assert_eq!(summary.latest_cache_read_tokens, 200);
        assert_eq!(summary.latest_output_tokens, 40);
        assert_eq!(summary.planner_turns, 2);
    }

    #[test]
    fn parse_str_caps_retained_entries_while_preserving_exact_totals_and_latest() {
        let total_records = MAX_TRANSCRIPT_ENTRIES + 250;
        let mut jsonl = String::with_capacity(total_records * 96);
        for i in 1..=total_records {
            let input = 10 + (i as u64);
            let cache = 5 + (i as u64);
            let output = 2;
            jsonl.push_str(&format!(
                "{{\"type\":\"PLANNER_RESPONSE\",\"input_tokens\":{input},\"cache_read_tokens\":{cache},\"output_tokens\":{output}}}\n"
            ));
        }

        let summary = TranscriptReader::parse_str(&jsonl);
        assert_eq!(summary.entries.len(), MAX_TRANSCRIPT_ENTRIES);
        assert_eq!(summary.entries.first().map(|e| e.line_number), Some(251));
        assert_eq!(
            summary.entries.last().map(|e| e.line_number),
            Some(total_records)
        );

        let n = total_records as u64;
        let expected_input = 10 * n + n * (n + 1) / 2;
        let expected_cache = 5 * n + n * (n + 1) / 2;
        let expected_output = 2 * n;

        assert_eq!(summary.total_input_tokens, expected_input);
        assert_eq!(summary.total_cache_read_tokens, expected_cache);
        assert_eq!(summary.total_output_tokens, expected_output);
        assert_eq!(summary.latest_input_tokens, 10 + n);
        assert_eq!(summary.latest_cache_read_tokens, 5 + n);
        assert_eq!(summary.latest_output_tokens, 2);
        assert_eq!(summary.planner_turns, total_records as u32);
    }
}
