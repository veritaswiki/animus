#![forbid(unsafe_code)]

use std::fs;
use std::io::{self, Read};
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
    compile_skill_index, parse_skill_front_matter, read_skill_section, scan_trusted_skills,
    CompiledSkillIndex, DirectoryTrustGate, SkillFrontMatter, MAX_SKILL_FILE_BYTES,
};
pub use trace_store::{
    OutOfBandTraceStore, SessionTraceSummary, TraceBlobRecord, TraceRequestRecord,
};

pub const MAX_WORKING_CONTEXT_BYTES: u64 = 256 * 1024;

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
            reject_symlink_path(parent)?;
        }
        reject_symlink_path(&path)?;
        if let Some(parent) = path.parent() {
            ensure_private_dir(parent)?;
        }
        write_private_file(&path, &self.render_markdown())?;
        Ok(path)
    }

    pub fn read_raw(workspace_dir: impl AsRef<Path>) -> Result<Option<String>, CoreError> {
        let path = Self::file_path(workspace_dir);
        if let Some(parent) = path.parent() {
            reject_symlink_path(parent)?;
        }
        read_regular_file_bounded(&path, MAX_WORKING_CONTEXT_BYTES)
    }
}

fn reject_symlink_path(path: &Path) -> Result<(), CoreError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(CoreError::Io(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("refusing to follow symlink path '{}'", path.display()),
                )));
            }
            Ok(())
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(CoreError::Io(err)),
    }
}

fn read_regular_file_bounded(path: &Path, max_bytes: u64) -> Result<Option<String>, CoreError> {
    let link_meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(CoreError::Io(err)),
    };
    if link_meta.file_type().is_symlink() || !link_meta.file_type().is_file() {
        return Err(CoreError::Io(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("refusing to read non-regular path '{}'", path.display()),
        )));
    }

    let file = fs::File::open(path)?;
    let file_meta = file.metadata()?;
    if !file_meta.is_file() {
        return Err(CoreError::Io(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("opened handle is not a regular file '{}'", path.display()),
        )));
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if file_meta.dev() != link_meta.dev() || file_meta.ino() != link_meta.ino() {
            return Err(CoreError::Io(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("file identity changed during open '{}'", path.display()),
            )));
        }
    }

    let mut buf = Vec::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut buf)?;
    if (buf.len() as u64) > max_bytes {
        return Err(CoreError::Io(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "file '{}' exceeds maximum size of {} bytes",
                path.display(),
                max_bytes
            ),
        )));
    }

    let text = String::from_utf8(buf).map_err(|err| {
        CoreError::Io(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("file '{}' is not valid UTF-8: {err}", path.display()),
        ))
    })?;
    Ok(Some(text))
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

#[cfg(test)]
mod working_context_hardening_tests {
    use std::fs;
    use std::io;

    use chrono::Utc;
    use tempfile::tempdir;

    use super::{WorkingContext, MAX_WORKING_CONTEXT_BYTES};
    use crate::error::CoreError;

    fn sample_context() -> WorkingContext {
        WorkingContext {
            session_id: "sess-hardening".to_string(),
            goal: "Verify symlink and bounded read guards".to_string(),
            verified_facts: vec!["bounded reader active".to_string()],
            active_decisions: vec!["reject symlinks".to_string()],
            open_questions: Vec::new(),
            next_steps: vec!["run regression tests".to_string()],
            active_artifacts: Vec::new(),
            updated_at: Utc::now(),
        }
    }

    fn assert_invalid_data(err: CoreError) {
        match err {
            CoreError::Io(io_err) => assert_eq!(io_err.kind(), io::ErrorKind::InvalidData),
            other => panic!("expected CoreError::Io(InvalidData), got {other:?}"),
        }
    }

    #[test]
    fn read_raw_returns_none_when_working_context_missing() {
        let tmp = tempdir().unwrap();
        let workspace = tmp.path().join("ws");
        fs::create_dir_all(&workspace).unwrap();

        assert_eq!(WorkingContext::read_raw(&workspace).unwrap(), None);
    }

    #[test]
    fn save_and_read_raw_roundtrip_succeeds() {
        let tmp = tempdir().unwrap();
        let workspace = tmp.path().join("ws");
        fs::create_dir_all(&workspace).unwrap();

        let ctx = sample_context();
        let saved_path = ctx.save_to_workspace(&workspace).unwrap();
        assert_eq!(saved_path, WorkingContext::file_path(&workspace));

        let raw = WorkingContext::read_raw(&workspace)
            .unwrap()
            .expect("saved working context must be readable");
        assert_eq!(raw, ctx.render_markdown());
    }

    #[test]
    fn read_raw_rejects_oversized_working_context() {
        let tmp = tempdir().unwrap();
        let workspace = tmp.path().join("ws");
        let animus_dir = workspace.join(".animus");
        fs::create_dir_all(&animus_dir).unwrap();

        let path = WorkingContext::file_path(&workspace);
        let exact = "a".repeat(MAX_WORKING_CONTEXT_BYTES as usize);
        fs::write(&path, &exact).unwrap();
        let exact_read = WorkingContext::read_raw(&workspace)
            .unwrap()
            .expect("exact-limit working context must succeed");
        assert_eq!(exact_read.len() as u64, MAX_WORKING_CONTEXT_BYTES);

        let oversized = "b".repeat(MAX_WORKING_CONTEXT_BYTES as usize + 1);
        fs::write(&path, &oversized).unwrap();
        let err = WorkingContext::read_raw(&workspace)
            .expect_err("oversized working context must be rejected");
        assert_invalid_data(err);
    }

    #[cfg(unix)]
    #[test]
    fn read_raw_and_save_reject_symlinked_working_context_file() {
        use std::os::unix::fs::symlink;

        let tmp = tempdir().unwrap();
        let workspace = tmp.path().join("ws");
        let animus_dir = workspace.join(".animus");
        let outside_file = tmp.path().join("outside.md");
        fs::create_dir_all(&animus_dir).unwrap();
        fs::write(&outside_file, "outside-secret").unwrap();

        let link_path = WorkingContext::file_path(&workspace);
        symlink(&outside_file, &link_path).unwrap();

        let read_err = WorkingContext::read_raw(&workspace)
            .expect_err("symlinked working_context.md must be rejected on read");
        assert_invalid_data(read_err);

        let save_err = sample_context()
            .save_to_workspace(&workspace)
            .expect_err("symlinked working_context.md must be rejected on save");
        assert_invalid_data(save_err);
        assert_eq!(fs::read_to_string(&outside_file).unwrap(), "outside-secret");
    }

    #[cfg(unix)]
    #[test]
    fn read_raw_and_save_reject_symlinked_animus_parent_dir() {
        use std::os::unix::fs::symlink;

        let tmp = tempdir().unwrap();
        let workspace = tmp.path().join("ws");
        let outside_dir = tmp.path().join("outside-animus");
        fs::create_dir_all(&workspace).unwrap();
        fs::create_dir_all(&outside_dir).unwrap();
        fs::write(outside_dir.join("working_context.md"), "outside-context").unwrap();

        symlink(&outside_dir, workspace.join(".animus")).unwrap();

        let read_err = WorkingContext::read_raw(&workspace)
            .expect_err("symlinked .animus directory must be rejected on read");
        assert_invalid_data(read_err);

        let save_err = sample_context()
            .save_to_workspace(&workspace)
            .expect_err("symlinked .animus directory must be rejected on save");
        assert_invalid_data(save_err);
        assert_eq!(
            fs::read_to_string(outside_dir.join("working_context.md")).unwrap(),
            "outside-context"
        );
    }
}
