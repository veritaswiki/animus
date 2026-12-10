use animus_protocol::{DaemonStreamEvent, ToolActivityStep};

use super::DaemonState;

mod classify;
mod tracker;

#[cfg(test)]
mod stream_test;

pub use classify::{
    build_tool_group_label, classify_tool_category, normalize_tool_status, summarize_thinking_text,
};
pub use tracker::TurnStreamTracker;

pub const MAX_THINKING_SUMMARY_BYTES: usize = 160;

pub const MAX_THINKING_BUFFER_BYTES: usize = MAX_THINKING_SUMMARY_BYTES * 4;

pub const MAX_TURN_TOOL_STEPS: usize = 256;

impl DaemonState {
    pub fn emit_thinking_delta(
        &self,
        session_id: impl Into<String>,
        turn_id: impl Into<String>,
        phase_label: Option<String>,
        delta: impl Into<String>,
        elapsed_ms: u64,
    ) {
        self.emit_event(DaemonStreamEvent::ThinkingDelta {
            session_id: session_id.into(),
            turn_id: turn_id.into(),
            phase_label,
            delta: delta.into(),
            elapsed_ms,
        });
    }

    pub fn emit_thinking_summary(
        &self,
        session_id: impl Into<String>,
        turn_id: impl Into<String>,
        summary: impl Into<String>,
        duration_ms: u64,
        full_text_len: usize,
    ) {
        self.emit_event(DaemonStreamEvent::ThinkingSummary {
            session_id: session_id.into(),
            turn_id: turn_id.into(),
            summary: summary.into(),
            duration_ms,
            full_text_len,
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub fn emit_tool_activity_group(
        &self,
        session_id: impl Into<String>,
        turn_id: impl Into<String>,
        group_id: impl Into<String>,
        status: impl Into<String>,
        semantic_label: impl Into<String>,
        completed_count: u32,
        total_count: u32,
        duration_ms: u64,
        steps: Vec<ToolActivityStep>,
    ) {
        self.emit_event(DaemonStreamEvent::ToolActivityGroup {
            session_id: session_id.into(),
            turn_id: turn_id.into(),
            group_id: group_id.into(),
            status: status.into(),
            semantic_label: semantic_label.into(),
            completed_count,
            total_count,
            duration_ms,
            steps,
        });
    }
}
