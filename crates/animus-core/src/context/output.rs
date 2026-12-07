#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use animus_protocol::config::DEFAULT_ROLLOVER_FALLBACK_TOKENS;
use animus_protocol::ContextMeter;
use serde::{Deserialize, Serialize};

use super::evaluate_rollover_recommendation;
use crate::error::CoreError;
use crate::fs_util::{ensure_private_dir, write_private_file};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpilledOutput {
    pub artifact_path: PathBuf,
    pub display_text: String,
    pub truncated: bool,
    pub total_chars: usize,
    pub omitted_chars: usize,
}

pub fn spill_and_truncate_output(
    workspace_dir: impl AsRef<Path>,
    turn: u32,
    call_idx: u32,
    raw_output: &str,
    max_chars: usize,
) -> Result<SpilledOutput, CoreError> {
    let animus_dir = workspace_dir.as_ref().join(".animus");
    ensure_private_dir(&animus_dir)?;
    let outputs_dir = animus_dir.join("outputs");
    ensure_private_dir(&outputs_dir)?;
    let file_name = format!("t{turn}_c{call_idx}.log");
    let artifact_path = outputs_dir.join(&file_name);
    write_private_file(&artifact_path, raw_output)?;

    let total_chars = raw_output.chars().count();
    let rel_hint = format!(".animus/outputs/{file_name}");
    if total_chars <= max_chars {
        return Ok(SpilledOutput {
            artifact_path,
            display_text: raw_output.to_string(),
            truncated: false,
            total_chars,
            omitted_chars: 0,
        });
    }

    let (display_text, omitted_chars) = truncate_middle(raw_output, max_chars, Some(&rel_hint));
    Ok(SpilledOutput {
        artifact_path,
        display_text,
        truncated: true,
        total_chars,
        omitted_chars,
    })
}

pub fn truncate_middle(
    input: &str,
    max_chars: usize,
    saved_path_hint: Option<&str>,
) -> (String, usize) {
    let total_chars = input.chars().count();
    if total_chars <= max_chars {
        return (input.to_string(), 0);
    }

    let keep_head = max_chars / 2;
    let keep_tail = max_chars - keep_head;
    let omitted = total_chars.saturating_sub(keep_head + keep_tail);

    let head: String = input.chars().take(keep_head).collect();
    let tail_start = total_chars - keep_tail;
    let tail: String = input.chars().skip(tail_start).collect();

    let marker = match saved_path_hint {
        Some(path) => {
            format!("\n... [truncated {omitted} chars; full output saved to {path}] ...\n")
        }
        None => format!("\n... [truncated {omitted} chars] ...\n"),
    };

    (format!("{head}{marker}{tail}"), omitted)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContextMeterTracker {
    pub session_id: String,
    pub context_window_tokens: u64,
    pub rollover_fallback_tokens: u64,
    pub turn: u32,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub consecutive_low_cache_turns: u32,
}

impl ContextMeterTracker {
    pub fn new(
        session_id: impl Into<String>,
        context_window_tokens: u64,
        rollover_fallback_tokens: Option<u64>,
    ) -> Self {
        Self {
            session_id: session_id.into(),
            context_window_tokens,
            rollover_fallback_tokens: rollover_fallback_tokens
                .unwrap_or(DEFAULT_ROLLOVER_FALLBACK_TOKENS),
            turn: 0,
            input_tokens: 0,
            output_tokens: 0,
            cache_read_tokens: 0,
            consecutive_low_cache_turns: 0,
        }
    }

    pub fn record_turn(
        &mut self,
        input_tokens: u64,
        output_tokens: u64,
        cache_read_tokens: u64,
    ) -> ContextMeter {
        self.turn = self.turn.saturating_add(1);
        self.input_tokens = input_tokens;
        self.output_tokens = self.output_tokens.saturating_add(output_tokens);
        self.cache_read_tokens = cache_read_tokens;

        let provisional = self.snapshot_with_rollover(false);
        if provisional.input_tokens > 0 && provisional.cache_hit_ratio() < 0.35 {
            self.consecutive_low_cache_turns = self.consecutive_low_cache_turns.saturating_add(1);
        } else {
            self.consecutive_low_cache_turns = 0;
        }

        let recommend = evaluate_rollover_recommendation(
            &provisional,
            self.rollover_fallback_tokens,
            self.consecutive_low_cache_turns,
        )
        .is_some();

        self.snapshot_with_rollover(recommend)
    }

    pub fn current_meter(&self) -> ContextMeter {
        let provisional = self.snapshot_with_rollover(false);
        let recommend = evaluate_rollover_recommendation(
            &provisional,
            self.rollover_fallback_tokens,
            self.consecutive_low_cache_turns,
        )
        .is_some();
        self.snapshot_with_rollover(recommend)
    }

    pub fn format_meter_line(&self) -> String {
        self.current_meter().format_meter_line()
    }

    fn snapshot_with_rollover(&self, rollover_recommended: bool) -> ContextMeter {
        ContextMeter {
            session_id: self.session_id.clone(),
            turn: self.turn,
            input_tokens: self.input_tokens,
            output_tokens: self.output_tokens,
            cache_read_tokens: self.cache_read_tokens,
            context_window_tokens: self.context_window_tokens,
            rollover_recommended,
        }
    }
}
