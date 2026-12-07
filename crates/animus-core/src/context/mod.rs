#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};

use animus_protocol::{ContextMeter, DaemonStreamEvent, UiArtifactRef};
pub use animus_protocol::{
    RolloverReason, DEFAULT_ROLLOVER_UTILIZATION_THRESHOLD, SHORT_TASK_TURN_PROTECTION,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::fs_util::{
    append_jsonl_private, ensure_private_dir, read_jsonl_file, write_private_file,
};

mod output;
mod skills;
mod trace_store;

#[cfg(test)]
mod context_test;

pub use output::{spill_and_truncate_output, truncate_middle, ContextMeterTracker, SpilledOutput};
pub use skills::{
    parse_skill_front_matter, read_skill_section, scan_trusted_skills, DirectoryTrustGate,
    SkillFrontMatter, MAX_SKILL_FILE_BYTES,
};
pub use trace_store::{
    OutOfBandTraceStore, SessionTraceSummary, TraceBlobRecord, TraceRequestRecord,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkingContext {
    pub session_id: String,
    pub goal: String,
    #[serde(default)]
    pub verified_facts: Vec<String>,
    #[serde(default)]
    pub active_decisions: Vec<String>,
    #[serde(default)]
    pub open_questions: Vec<String>,
    #[serde(default)]
    pub next_steps: Vec<String>,
    #[serde(default)]
    pub active_artifacts: Vec<String>,
    pub updated_at: DateTime<Utc>,
}

impl WorkingContext {
    pub fn file_path(workspace_dir: impl AsRef<Path>) -> PathBuf {
        workspace_dir
            .as_ref()
            .join(".animus")
            .join("working_context.md")
    }

    pub fn render_markdown(&self) -> String {
        let mut out = format!(
            "# Working Context\n\n\
             - **Session**: `{}`\n\
             - **Updated**: `{}`\n\n\
             ## Goal\n{}\n\n",
            self.session_id,
            self.updated_at.to_rfc3339(),
            self.goal.trim()
        );
        push_list_section(&mut out, "Verified Facts", &self.verified_facts);
        push_list_section(&mut out, "Active Decisions", &self.active_decisions);
        push_list_section(&mut out, "Open Questions", &self.open_questions);
        push_list_section(&mut out, "Next Steps", &self.next_steps);
        push_list_section(&mut out, "Active Artifacts", &self.active_artifacts);
        out
    }

    pub fn save_to_workspace(&self, workspace_dir: impl AsRef<Path>) -> Result<PathBuf, CoreError> {
        let path = Self::file_path(workspace_dir);
        if let Some(parent) = path.parent() {
            ensure_private_dir(parent)?;
        }
        write_private_file(&path, &self.render_markdown())?;
        Ok(path)
    }

    pub fn read_raw(workspace_dir: impl AsRef<Path>) -> Result<Option<String>, CoreError> {
        let path = Self::file_path(workspace_dir);
        if !path.exists() {
            return Ok(None);
        }
        Ok(Some(fs::read_to_string(path)?))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RolloverHandoff {
    pub old_session_id: String,
    pub new_session_id: String,
    pub reason: RolloverReason,
    pub working_context_path: PathBuf,
    pub handoff_markdown: String,
    pub meter_snapshot: ContextMeter,
    pub created_at: DateTime<Utc>,
}

impl RolloverHandoff {
    pub fn to_stream_event(&self) -> DaemonStreamEvent {
        DaemonStreamEvent::SessionRollover {
            old_session_id: self.old_session_id.clone(),
            new_session_id: self.new_session_id.clone(),
            handoff_summary: self.handoff_markdown.clone(),
        }
    }
}

pub fn evaluate_rollover_recommendation(
    meter: &ContextMeter,
    fallback_tokens: u64,
    consecutive_low_cache_turns: u32,
) -> Option<RolloverReason> {
    meter.evaluate_rollover(fallback_tokens, consecutive_low_cache_turns)
}

pub fn perform_context_rollover(
    workspace_dir: impl AsRef<Path>,
    journal: &HumanJournal,
    mut working_ctx: WorkingContext,
    new_session_id: impl Into<String>,
    reason: RolloverReason,
    meter: ContextMeter,
) -> Result<RolloverHandoff, CoreError> {
    let old_session_id = working_ctx.session_id.clone();
    let new_session_id = new_session_id.into();
    let now = Utc::now();

    working_ctx.session_id = new_session_id.clone();
    working_ctx.updated_at = now;
    let working_context_path = working_ctx.save_to_workspace(workspace_dir)?;

    let handoff_markdown = format!(
        "# Session Handoff ({old_session_id} -> {new_session_id})\n\n\
         - **Reason**: `{reason:?}`\n\
         - **Previous Meter**: `{}`\n\
         - **Working Context**: `.animus/working_context.md`\n\n\
         {}\n",
        meter.format_meter_line(),
        working_ctx.render_markdown()
    );

    journal.append(&JournalEntry {
        entry_id: format!("jr-rollover-{}", now.timestamp_nanos_opt().unwrap_or(0)),
        session_id: old_session_id.clone(),
        turn: meter.turn,
        author: JournalAuthor::System,
        kind: JournalEntryKind::Rollover,
        summary: format!(
            "Rolled over session {old_session_id} -> {new_session_id} ({reason:?}); working context externalized"
        ),
        artifact_refs: Vec::new(),
        timestamp: now,
    })?;

    Ok(RolloverHandoff {
        old_session_id,
        new_session_id,
        reason,
        working_context_path,
        handoff_markdown,
        meter_snapshot: meter,
        created_at: now,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JournalAuthor {
    Human,
    Agent,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JournalEntryKind {
    Message,
    Decision,
    Approval,
    Rollover,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalEntry {
    pub entry_id: String,
    pub session_id: String,
    pub turn: u32,
    pub author: JournalAuthor,
    pub kind: JournalEntryKind,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artifact_refs: Vec<UiArtifactRef>,
    pub timestamp: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct HumanJournal {
    path: PathBuf,
}

impl HumanJournal {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn append(&self, entry: &JournalEntry) -> Result<(), CoreError> {
        append_jsonl_private(&self.path, entry)
    }

    pub fn read_all(&self) -> Result<Vec<JournalEntry>, CoreError> {
        read_jsonl_file(&self.path)
    }
}

fn push_list_section(out: &mut String, heading: &str, items: &[String]) {
    out.push_str(&format!("## {heading}\n"));
    if items.is_empty() {
        out.push_str("- (none)\n\n");
    } else {
        for item in items {
            out.push_str(&format!("- {}\n", item.trim()));
        }
        out.push('\n');
    }
}
