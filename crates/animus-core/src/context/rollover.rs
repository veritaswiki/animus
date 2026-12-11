#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use animus_protocol::{ContextMeter, DaemonStreamEvent, RolloverReason, UiArtifactRef};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::working_context::WorkingContext;
use crate::error::CoreError;
use crate::fs_util::{append_jsonl_private, read_jsonl_file};

static ROLLOVER_ENTRY_SEQ: AtomicU64 = AtomicU64::new(0);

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
        entry_id: format!(
            "jr-rollover-{}-{}",
            now.timestamp_nanos_opt().unwrap_or(0),
            ROLLOVER_ENTRY_SEQ.fetch_add(1, Ordering::Relaxed)
        ),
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
