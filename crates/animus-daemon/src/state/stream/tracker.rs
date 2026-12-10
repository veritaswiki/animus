use std::collections::HashMap;
use std::time::Instant;

use animus_protocol::security::truncate_utf8_bytes;
use animus_protocol::{DaemonStreamEvent, ToolActivityStep};

use super::super::DaemonState;
use super::classify::{
    build_tool_group_label, classify_tool_category, extract_exit_code, extract_target_hint,
    normalize_tool_status, summarize_diff_value, summarize_thinking_text,
};
use super::{MAX_THINKING_BUFFER_BYTES, MAX_TURN_TOOL_STEPS};

pub struct TurnStreamTracker {
    session_id: String,
    turn: u32,
    turn_id: String,
    group_id: String,
    thinking_started_at: Option<Instant>,
    pub(super) thinking_buf: String,
    pub(super) thinking_total_bytes: usize,
    thinking_summary_emitted: bool,
    tool_group_started_at: Option<Instant>,
    pub(super) steps: Vec<ToolActivityStep>,
    pub(super) step_started_at: HashMap<String, Instant>,
}

impl TurnStreamTracker {
    pub fn new(session_id: impl Into<String>, turn: u32) -> Self {
        let session_id = session_id.into();
        let turn_id = format!("{session_id}:turn-{turn}");
        let group_id = format!("grp-{session_id}-t{turn}");
        Self {
            session_id,
            turn,
            turn_id,
            group_id,
            thinking_started_at: None,
            thinking_buf: String::new(),
            thinking_total_bytes: 0,
            thinking_summary_emitted: false,
            tool_group_started_at: None,
            steps: Vec::new(),
            step_started_at: HashMap::new(),
        }
    }

    pub fn turn_id(&self) -> &str {
        &self.turn_id
    }

    pub fn on_thinking_chunk(
        &mut self,
        state: &DaemonState,
        phase_label: Option<String>,
        delta: String,
    ) {
        if delta.is_empty() {
            return;
        }
        let started = *self.thinking_started_at.get_or_insert_with(Instant::now);
        let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.thinking_total_bytes = self.thinking_total_bytes.saturating_add(delta.len());
        if self.thinking_buf.len() < MAX_THINKING_BUFFER_BYTES {
            let remaining = MAX_THINKING_BUFFER_BYTES.saturating_sub(self.thinking_buf.len());
            let prefix = truncate_utf8_bytes(&delta, remaining);
            if !prefix.is_empty() {
                self.thinking_buf.push_str(prefix);
            }
        }
        self.thinking_summary_emitted = false;
        state.emit_thinking_delta(
            self.session_id.clone(),
            self.turn_id.clone(),
            phase_label,
            delta,
            elapsed_ms,
        );
    }

    pub fn flush_thinking_summary(&mut self, state: &DaemonState) {
        if self.thinking_summary_emitted || self.thinking_total_bytes == 0 {
            return;
        }
        let duration_ms = self
            .thinking_started_at
            .map(|t| u64::try_from(t.elapsed().as_millis()).unwrap_or(u64::MAX))
            .unwrap_or(0);
        let summary = summarize_thinking_text(&self.thinking_buf);
        let full_text_len = self.thinking_total_bytes;
        self.thinking_summary_emitted = true;
        state.emit_thinking_summary(
            self.session_id.clone(),
            self.turn_id.clone(),
            summary,
            duration_ms,
            full_text_len,
        );
    }

    pub fn on_tool_call_started(
        &mut self,
        state: &DaemonState,
        tool_call_id: String,
        tool_name: String,
        title: Option<String>,
        status: Option<String>,
        raw_input: Option<&serde_json::Value>,
    ) {
        self.flush_thinking_summary(state);
        state.emit_event(DaemonStreamEvent::ToolCallStarted {
            session_id: self.session_id.clone(),
            turn: self.turn,
            tool_call_id: tool_call_id.clone(),
            tool_name: tool_name.clone(),
        });

        let now = Instant::now();
        self.tool_group_started_at.get_or_insert(now);

        let normalized_status = normalize_tool_status(status.as_deref()).to_string();
        let step_title = title
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| tool_name.clone());
        let step = ToolActivityStep {
            step_id: tool_call_id.clone(),
            category: classify_tool_category(&tool_name).to_string(),
            title: step_title,
            target: extract_target_hint(raw_input),
            status: normalized_status,
            exit_code: None,
            diff_summary: None,
            duration_ms: 0,
        };

        if let Some(existing) = self.steps.iter_mut().find(|s| s.step_id == tool_call_id) {
            self.step_started_at.insert(tool_call_id, now);
            *existing = step;
            self.emit_current_group(state);
        } else if self.steps.len() < MAX_TURN_TOOL_STEPS {
            self.step_started_at.insert(tool_call_id, now);
            self.steps.push(step);
            self.emit_current_group(state);
        }
    }

    pub fn on_tool_call_updated(
        &mut self,
        state: &DaemonState,
        tool_call_id: &str,
        status: Option<&str>,
        raw_output: Option<&serde_json::Value>,
        diff: Option<&serde_json::Value>,
    ) {
        let now = Instant::now();
        self.tool_group_started_at.get_or_insert(now);
        let normalized_status = normalize_tool_status(status);
        let exit_code = extract_exit_code(raw_output);
        let diff_summary = summarize_diff_value(diff);
        let elapsed_ms = self
            .step_started_at
            .get(tool_call_id)
            .map(|started| u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX))
            .unwrap_or(0);

        let mut updated = false;
        if let Some(step) = self.steps.iter_mut().find(|s| s.step_id == tool_call_id) {
            step.status = normalized_status.to_string();
            if exit_code.is_some() {
                step.exit_code = exit_code;
            }
            if diff_summary.is_some() {
                step.diff_summary = diff_summary.clone();
            }
            step.duration_ms = elapsed_ms;
            updated = true;
        } else if self.steps.len() < MAX_TURN_TOOL_STEPS {
            self.steps.push(ToolActivityStep {
                step_id: tool_call_id.to_string(),
                category: "exec".to_string(),
                title: tool_call_id.to_string(),
                target: None,
                status: normalized_status.to_string(),
                exit_code,
                diff_summary: diff_summary.clone(),
                duration_ms: elapsed_ms,
            });
            updated = true;
        }

        if matches!(normalized_status, "completed" | "failed") {
            let summary = diff_summary.or_else(|| {
                raw_output
                    .and_then(|v| v.as_str())
                    .map(|s| truncate_utf8_bytes(s.trim(), 160).to_string())
                    .filter(|s| !s.is_empty())
            });
            state.emit_event(DaemonStreamEvent::ToolCallCompleted {
                session_id: self.session_id.clone(),
                turn: self.turn,
                tool_call_id: tool_call_id.to_string(),
                ok: normalized_status == "completed",
                summary,
            });
        }
        if updated {
            self.emit_current_group(state);
        }
    }

    pub fn finish(&mut self, state: &DaemonState) {
        self.flush_thinking_summary(state);
        let mut changed = false;
        for step in &mut self.steps {
            if step.status == "running" {
                step.status = "completed".to_string();
                if let Some(started) = self.step_started_at.get(&step.step_id) {
                    step.duration_ms =
                        u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                }
                changed = true;
            }
        }
        if changed {
            self.emit_current_group(state);
        }
    }

    fn emit_current_group(&self, state: &DaemonState) {
        if self.steps.is_empty() {
            return;
        }
        let total_count = u32::try_from(self.steps.len()).unwrap_or(u32::MAX);
        let completed_count = u32::try_from(
            self.steps
                .iter()
                .filter(|s| matches!(s.status.as_str(), "completed" | "failed"))
                .count(),
        )
        .unwrap_or(u32::MAX);

        let group_status = if self.steps.iter().any(|s| s.status == "awaiting_approval") {
            "awaiting_approval"
        } else if self.steps.iter().any(|s| s.status == "running") {
            "running"
        } else if self.steps.iter().any(|s| s.status == "failed") {
            "failed"
        } else {
            "completed"
        };

        let duration_ms = self
            .tool_group_started_at
            .map(|t| u64::try_from(t.elapsed().as_millis()).unwrap_or(u64::MAX))
            .unwrap_or(0);

        state.emit_tool_activity_group(
            self.session_id.clone(),
            self.turn_id.clone(),
            self.group_id.clone(),
            group_status,
            build_tool_group_label(&self.steps),
            completed_count,
            total_count,
            duration_ms,
            self.steps.clone(),
        );
    }
}
