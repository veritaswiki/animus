use std::collections::HashMap;
use std::time::Instant;

use animus_protocol::security::truncate_utf8_bytes;
use animus_protocol::{DaemonStreamEvent, ToolActivityStep};

use super::DaemonState;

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

pub fn classify_tool_category(tool_name: &str) -> &'static str {
    let lower = tool_name.trim().to_ascii_lowercase();
    if lower.contains("mesh")
        || lower.contains("a2a")
        || lower.contains("noema")
        || lower.contains("dispatch")
        || lower.contains("locus")
        || lower.contains("mitosis")
        || lower.contains("relay")
    {
        "mesh"
    } else if lower.contains("test")
        || lower.contains("clippy")
        || lower.contains("lint")
        || lower.contains("verify")
        || lower.contains("check")
    {
        "test"
    } else if lower.contains("search")
        || lower.contains("grep")
        || lower.contains("find")
        || lower.contains("glob")
        || lower.contains("query")
        || lower.contains("recall")
    {
        "search"
    } else if lower.contains("edit")
        || lower.contains("write")
        || lower.contains("patch")
        || lower.contains("apply")
        || lower.contains("replace")
        || lower.contains("create")
        || lower.contains("delete")
    {
        "edit"
    } else if lower.contains("read")
        || lower.contains("view")
        || lower.contains("open")
        || lower.contains("inspect")
        || lower.contains("list")
        || lower.contains("cat")
    {
        "read"
    } else {
        "exec"
    }
}

pub fn normalize_tool_status(raw: Option<&str>) -> &'static str {
    let Some(val) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return "running";
    };
    let lower = val.to_ascii_lowercase();
    if lower.contains("fail") || lower.contains("error") || lower.contains("cancel") {
        "failed"
    } else if lower.contains("approval") || lower.contains("input_required") {
        "awaiting_approval"
    } else if lower.contains("complete")
        || lower.contains("done")
        || lower.contains("succeed")
        || lower == "ok"
    {
        "completed"
    } else {
        "running"
    }
}

pub fn summarize_thinking_text(raw: &str) -> String {
    let mut out = String::with_capacity(MAX_THINKING_SUMMARY_BYTES + 4);
    let mut truncated = false;
    for word in raw.split_whitespace() {
        let sep = if out.is_empty() { 0 } else { 1 };
        if out.len() + sep + word.len() > MAX_THINKING_SUMMARY_BYTES {
            if out.len() + sep < MAX_THINKING_SUMMARY_BYTES {
                if sep == 1 {
                    out.push(' ');
                }
                let rem = MAX_THINKING_SUMMARY_BYTES - out.len();
                out.push_str(truncate_utf8_bytes(word, rem));
            }
            truncated = true;
            break;
        }
        if sep == 1 {
            out.push(' ');
        }
        out.push_str(word);
    }
    if out.is_empty() {
        return "Completed reasoning".to_string();
    }
    if truncated {
        let trimmed_len = out.trim_end().len();
        out.truncate(trimmed_len);
        out.push_str("...");
    }
    out
}

pub fn build_tool_group_label(steps: &[ToolActivityStep]) -> String {
    if steps.is_empty() {
        return "No tool steps".to_string();
    }
    let mut read_n = 0u32;
    let mut edit_n = 0u32;
    let mut exec_n = 0u32;
    let mut test_n = 0u32;
    let mut search_n = 0u32;
    let mut mesh_n = 0u32;

    for step in steps {
        match step.category.as_str() {
            "read" => read_n += 1,
            "edit" => edit_n += 1,
            "test" => test_n += 1,
            "search" => search_n += 1,
            "mesh" => mesh_n += 1,
            _ => exec_n += 1,
        }
    }

    let mut parts = Vec::new();
    if read_n > 0 {
        parts.push(pluralize(read_n, "Read", "file", "files"));
    }
    if search_n > 0 {
        parts.push(pluralize(search_n, "Searched", "query", "queries"));
    }
    if edit_n > 0 {
        parts.push(pluralize(edit_n, "Edited", "file", "files"));
    }
    if test_n > 0 {
        parts.push(pluralize(test_n, "Ran", "check", "checks"));
    }
    if mesh_n > 0 {
        parts.push(pluralize(
            mesh_n,
            "Dispatched",
            "mesh action",
            "mesh actions",
        ));
    }
    if exec_n > 0 {
        parts.push(pluralize(exec_n, "Ran", "command", "commands"));
    }
    parts.join(", ")
}

fn pluralize(count: u32, verb: &str, singular: &str, plural: &str) -> String {
    let noun = if count == 1 { singular } else { plural };
    format!("{verb} {count} {noun}")
}

fn extract_target_hint(raw_input: Option<&serde_json::Value>) -> Option<String> {
    let obj = raw_input?.as_object()?;
    for key in [
        "path", "file", "filePath", "target", "command", "cmd", "query", "hostId",
    ] {
        if let Some(val) = obj.get(key).and_then(|v| v.as_str()) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Some(truncate_utf8_bytes(trimmed, 120).to_string());
            }
        }
    }
    None
}

fn extract_exit_code(raw_output: Option<&serde_json::Value>) -> Option<i32> {
    let obj = raw_output?.as_object()?;
    for key in ["exitCode", "exit_code", "code"] {
        if let Some(code) = obj.get(key).and_then(|v| v.as_i64()) {
            if let Ok(narrow) = i32::try_from(code) {
                return Some(narrow);
            }
        }
    }
    None
}

fn summarize_diff_value(diff: Option<&serde_json::Value>) -> Option<String> {
    let val = diff?;
    if let Some(s) = val.as_str() {
        let mut adds = 0u32;
        let mut dels = 0u32;
        for line in s.lines() {
            if line.starts_with('+') && !line.starts_with("+++") {
                adds = adds.saturating_add(1);
            } else if line.starts_with('-') && !line.starts_with("---") {
                dels = dels.saturating_add(1);
            }
        }
        if adds > 0 || dels > 0 {
            return Some(format!("+{adds} -{dels}"));
        }
        let trimmed = s.trim();
        if !trimmed.is_empty() {
            return Some(truncate_utf8_bytes(trimmed, 80).to_string());
        }
    }
    if let Some(obj) = val.as_object() {
        let adds = obj.get("additions").and_then(|v| v.as_u64());
        let dels = obj.get("deletions").and_then(|v| v.as_u64());
        if let (Some(a), Some(d)) = (adds, dels) {
            return Some(format!("+{a} -{d}"));
        }
    }
    None
}

pub struct TurnStreamTracker {
    session_id: String,
    turn: u32,
    turn_id: String,
    group_id: String,
    thinking_started_at: Option<Instant>,
    thinking_buf: String,
    thinking_total_bytes: usize,
    thinking_summary_emitted: bool,
    tool_group_started_at: Option<Instant>,
    steps: Vec<ToolActivityStep>,
    step_started_at: HashMap<String, Instant>,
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

#[cfg(test)]
mod tests {
    use animus_protocol::{Channel, ChannelSpec, ProfileConfig};
    use tempfile::tempdir;

    use super::*;

    #[test]
    fn classifies_tool_categories_and_statuses_deterministically() {
        assert_eq!(classify_tool_category("read_file"), "read");
        assert_eq!(classify_tool_category("edit_file"), "edit");
        assert_eq!(classify_tool_category("cargo_test"), "test");
        assert_eq!(classify_tool_category("grep_search"), "search");
        assert_eq!(classify_tool_category("mesh_dispatch"), "mesh");
        assert_eq!(classify_tool_category("run_command"), "exec");

        assert_eq!(normalize_tool_status(None), "running");
        assert_eq!(normalize_tool_status(Some("in_progress")), "running");
        assert_eq!(normalize_tool_status(Some("completed")), "completed");
        assert_eq!(normalize_tool_status(Some("failed")), "failed");
        assert_eq!(
            normalize_tool_status(Some("awaiting_approval")),
            "awaiting_approval"
        );
    }

    #[test]
    fn turn_tracker_emits_thinking_and_tool_activity_group_lifecycle() {
        let tmp = tempdir().unwrap();
        let spec = ChannelSpec::from_profile_dir(Channel::Dev, tmp.path().join(".animus-dev"));
        let state = DaemonState::new(spec, ProfileConfig::default(), None).unwrap();
        let mut rx = state.event_tx.subscribe();

        let mut tracker = TurnStreamTracker::new("sess-stream-1", 2);
        assert_eq!(tracker.turn_id(), "sess-stream-1:turn-2");

        tracker.on_thinking_chunk(
            &state,
            Some("Inspecting files".to_string()),
            "Reading daemon_api.rs ".to_string(),
        );
        tracker.on_thinking_chunk(&state, None, "and checking tests.".to_string());
        tracker.on_tool_call_started(
            &state,
            "tc-1".to_string(),
            "read_file".to_string(),
            Some("Read daemon_api.rs".to_string()),
            Some("running".to_string()),
            Some(&serde_json::json!({ "path": "crates/animus-protocol/src/daemon_api.rs" })),
        );
        tracker.on_tool_call_updated(
            &state,
            "tc-1",
            Some("completed"),
            Some(&serde_json::json!({ "exitCode": 0 })),
            Some(&serde_json::json!("+12\n-2\n")),
        );
        tracker.finish(&state);

        let mut events = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            events.push(ev);
        }

        assert!(events.iter().any(|ev| matches!(
            ev,
            DaemonStreamEvent::ThinkingDelta {
                session_id,
                turn_id,
                phase_label: Some(lbl),
                ..
            } if session_id == "sess-stream-1"
                && turn_id == "sess-stream-1:turn-2"
                && lbl == "Inspecting files"
        )));
        assert!(events.iter().any(|ev| matches!(
            ev,
            DaemonStreamEvent::ThinkingSummary {
                summary,
                full_text_len,
                ..
            } if summary.contains("Reading daemon_api.rs") && *full_text_len > 20
        )));
        assert!(events.iter().any(|ev| matches!(
            ev,
            DaemonStreamEvent::ToolActivityGroup {
                status,
                semantic_label,
                completed_count: 1,
                total_count: 1,
                steps,
                ..
            } if status == "completed"
                && semantic_label == "Read 1 file"
                && steps.len() == 1
                && steps[0].category == "read"
                && steps[0].exit_code == Some(0)
                && steps[0].diff_summary.as_deref() == Some("+1 -1")
        )));
    }

    #[test]
    fn turn_tracker_bounds_thinking_buffer_and_tool_steps() {
        let tmp = tempdir().unwrap();
        let spec = ChannelSpec::from_profile_dir(Channel::Dev, tmp.path().join(".animus-dev"));
        let state = DaemonState::new(spec, ProfileConfig::default(), None).unwrap();
        let mut rx = state.event_tx.subscribe();

        let mut tracker = TurnStreamTracker::new("sess-bounded", 1);
        let chunk = "reasoning-word ".repeat(256);
        let chunks_count = 32usize;
        let expected_total_len = chunk.len() * chunks_count;
        for _ in 0..chunks_count {
            tracker.on_thinking_chunk(&state, None, chunk.clone());
        }
        assert!(tracker.thinking_buf.len() <= MAX_THINKING_BUFFER_BYTES);
        assert_eq!(tracker.thinking_total_bytes, expected_total_len);

        tracker.flush_thinking_summary(&state);

        let mut found_summary = None;
        while let Ok(ev) = rx.try_recv() {
            if let DaemonStreamEvent::ThinkingSummary {
                summary,
                full_text_len,
                ..
            } = ev
            {
                found_summary = Some((summary, full_text_len));
            }
        }
        let (summary, full_text_len) = found_summary.unwrap();
        assert_eq!(full_text_len, expected_total_len);
        assert!(summary.starts_with("reasoning-word "));
        assert!(summary.ends_with("..."));

        for idx in 0..(MAX_TURN_TOOL_STEPS + 40) {
            tracker.on_tool_call_started(
                &state,
                format!("tc-{idx}"),
                "read_file".to_string(),
                None,
                Some("running".to_string()),
                None,
            );
        }
        assert_eq!(tracker.steps.len(), MAX_TURN_TOOL_STEPS);
        assert_eq!(tracker.step_started_at.len(), MAX_TURN_TOOL_STEPS);

        tracker.on_tool_call_updated(
            &state,
            "tc-0",
            Some("completed"),
            Some(&serde_json::json!({ "exitCode": 0 })),
            None,
        );
        assert_eq!(tracker.steps[0].status, "completed");

        tracker.on_tool_call_updated(
            &state,
            "tc-untracked-over-cap",
            Some("completed"),
            None,
            None,
        );
        assert_eq!(tracker.steps.len(), MAX_TURN_TOOL_STEPS);
    }
}
