mod parser;
mod reader;
#[cfg(test)]
mod transcript_test;

use animus_protocol::{ContextMeter, DEFAULT_LOW_CACHE_HIT_THRESHOLD};
use serde::{Deserialize, Serialize};

pub use reader::TranscriptReader;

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
        let (input_tokens, cache_read_tokens) = if self.latest_input_tokens > 0 {
            (self.latest_input_tokens, self.latest_cache_read_tokens)
        } else {
            (self.total_input_tokens, self.total_cache_read_tokens)
        };

        let consecutive_low_cache_turns =
            self.entries
                .iter()
                .filter(|e| e.input_tokens > 0)
                .fold(0u32, |acc, e| {
                    let ratio =
                        e.cache_read_tokens.min(e.input_tokens) as f64 / e.input_tokens as f64;
                    if ratio < DEFAULT_LOW_CACHE_HIT_THRESHOLD {
                        acc.saturating_add(1)
                    } else {
                        0
                    }
                });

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
