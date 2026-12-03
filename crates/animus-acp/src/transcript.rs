use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

use animus_protocol::{ContextMeter, DEFAULT_LOW_CACHE_HIT_THRESHOLD};
use serde::{Deserialize, Serialize};

use crate::error::AcpError;

/// Tool call recorded inside an Antigravity `transcript.jsonl` entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranscriptToolCall {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub args: serde_json::Value,
}

/// Extracted per-step metrics and payload from a single Antigravity `transcript.jsonl` line.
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

/// Aggregated metrics parsed from an Antigravity `transcript.jsonl` file.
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
    /// Converts the latest transcript telemetry into a FreeHand [`ContextMeter`].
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

/// Parser for Antigravity `transcript.jsonl` files extracting exact `input_tokens`,
/// `cache_read_tokens`, `output_tokens`, `thinking`, and `tool_calls`.
#[derive(Debug, Default, Clone, Copy)]
pub struct TranscriptReader;

impl TranscriptReader {
    /// Parses a `transcript.jsonl` file from disk.
    pub fn read_file(path: impl AsRef<Path>) -> Result<TranscriptSummary, AcpError> {
        let file = File::open(path)?;
        let reader = BufReader::new(file);
        Self::read_from_buf(reader)
    }

    /// Parses newline-delimited JSON transcript records from an in-memory string.
    pub fn parse_str(contents: &str) -> TranscriptSummary {
        Self::read_from_buf(contents.as_bytes()).unwrap_or_default()
    }

    fn read_from_buf<R: BufRead>(reader: R) -> Result<TranscriptSummary, AcpError> {
        let mut summary = TranscriptSummary::default();

        for (idx, line_res) in reader.lines().enumerate() {
            let line = line_res?;
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) else {
                // Tolerate partial trailing writes when tailing a live transcript.
                continue;
            };

            if let Some(entry) = Self::parse_record(idx + 1, &val) {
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

                summary.tool_call_count += entry.tool_calls.len();
                summary.entries.push(entry);
            }
        }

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

        // Antigravity may place planner fields at top-level or nested under `plannerResponse` / `planner_response`.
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
