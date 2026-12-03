//! FreeHand four-track context engine:
//! 1. Externalized `.animus/working_context.md` & `context_rollover` Handoff generation
//! 2. Physically out-of-workspace CAS trace `trace/<sid>/{blobs,requests}.jsonl` (prevents model peeking)
//! 3. Append-only human `journal.jsonl` immune to context pruning and rollover
//! 4. Directory trust gate, progressive Skill YAML front-matter index, output spill to
//!    `.animus/outputs/` before UTF-8-safe `truncate_middle`, and single-line `[animus-meter]`

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use animus_protocol::config::DEFAULT_ROLLOVER_FALLBACK_TOKENS;
use animus_protocol::{ContextMeter, DaemonStreamEvent, UiArtifactRef};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::gene_store::sha256_hex;
use crate::profile::{set_permissions_mode, write_private_file, DIR_MODE_PRIVATE};

/// Minimum turns before low-KV-cache heuristics recommend rollover (protects short tasks).
pub const SHORT_TASK_TURN_PROTECTION: u32 = 15;

/// Default utilization ratio threshold (`85%`) recommending rollover.
pub const DEFAULT_ROLLOVER_UTILIZATION_THRESHOLD: f64 = 0.85;

// ============================================================================
// Track 1: Working Context (.animus/working_context.md) & Rollover Handoff
// ============================================================================

/// Structured representation of `.animus/working_context.md`.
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
    /// Returns `<workspace>/.animus/working_context.md`.
    pub fn file_path(workspace_dir: impl AsRef<Path>) -> PathBuf {
        workspace_dir
            .as_ref()
            .join(".animus")
            .join("working_context.md")
    }

    /// Renders a concise, deterministic Markdown document for model continuity across rollovers.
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

    /// Saves `.animus/working_context.md` atomically inside `workspace_dir`.
    pub fn save_to_workspace(&self, workspace_dir: impl AsRef<Path>) -> Result<PathBuf, CoreError> {
        let path = Self::file_path(workspace_dir);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        write_private_file(&path, &self.render_markdown())?;
        Ok(path)
    }

    /// Reads raw `.animus/working_context.md` from `workspace_dir` if present.
    pub fn read_raw(workspace_dir: impl AsRef<Path>) -> Result<Option<String>, CoreError> {
        let path = Self::file_path(workspace_dir);
        if !path.exists() {
            return Ok(None);
        }
        Ok(Some(fs::read_to_string(path)?))
    }
}

/// Reason a session rollover was recommended or executed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RolloverReason {
    ModelAutonomous,
    FallbackTokenThreshold,
    ContextWindowPressure,
    KvCacheCollapse,
    OperatorRequested,
}

/// Handoff artifact generated when performing `context_rollover` into a clean ACP `session/new`.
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
    /// Converts this handoff into the protocol [`DaemonStreamEvent::SessionRollover`] event.
    pub fn to_stream_event(&self) -> DaemonStreamEvent {
        DaemonStreamEvent::SessionRollover {
            old_session_id: self.old_session_id.clone(),
            new_session_id: self.new_session_id.clone(),
            handoff_summary: self.handoff_markdown.clone(),
        }
    }
}

/// Evaluates whether `context_rollover` should be recommended.
///
/// Protects short tasks (`turn < 15`) from premature rollover unless the extreme fallback token
/// cap (default `500,000`) or `85%` window pressure is reached.
pub fn evaluate_rollover_recommendation(
    meter: &ContextMeter,
    fallback_tokens: u64,
    consecutive_low_cache_turns: u32,
) -> Option<RolloverReason> {
    if meter.input_tokens >= fallback_tokens {
        return Some(RolloverReason::FallbackTokenThreshold);
    }
    if meter.utilization_ratio() >= DEFAULT_ROLLOVER_UTILIZATION_THRESHOLD {
        return Some(RolloverReason::ContextWindowPressure);
    }
    if meter.turn >= SHORT_TASK_TURN_PROTECTION
        && consecutive_low_cache_turns >= 3
        && meter.cache_hit_ratio() < 0.35
    {
        return Some(RolloverReason::KvCacheCollapse);
    }
    None
}

/// Executes a `context_rollover`: updates `.animus/working_context.md`, records a rollover entry
/// in the append-only human `journal.jsonl` (never pruning prior journal history), and returns
/// the clean Handoff payload for opening a fresh ACP session.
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

// ============================================================================
// Track 2: Physically Out-of-Workspace CAS Trace (blobs.jsonl + requests.jsonl)
// ============================================================================

/// Content-addressed blob stored in `<traces_root>/trace/<sid>/blobs.jsonl`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceBlobRecord {
    pub sha256: String,
    pub content_type: String,
    pub byte_len: usize,
    pub content: String,
    pub recorded_at: DateTime<Utc>,
}

/// Ordered request/turn trace entry stored in `<traces_root>/trace/<sid>/requests.jsonl`.
///
/// Enforces the GenUI invariant: UI emissions are recorded ONLY as trajectory-safe
/// [`UiArtifactRef`] pointers (`{ui_artifact_id, summary}`), NEVER raw Tier 2 HTML.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceRequestRecord {
    pub seq: u64,
    pub turn: u32,
    pub kind: String,
    pub prompt_blob_sha256: Option<String>,
    pub response_blob_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ui_artifacts: Vec<UiArtifactRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meter: Option<ContextMeter>,
    pub timestamp: DateTime<Utc>,
}

/// Diagnostic summary returned by [`OutOfBandTraceStore::inspect_session`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionTraceSummary {
    pub session_id: String,
    pub trace_dir: PathBuf,
    pub unique_blobs: usize,
    pub total_requests: usize,
    pub journal_entries: usize,
    pub latest_meter: Option<ContextMeter>,
}

/// Physically isolated out-of-workspace CAS trace store (`trace/<sid>/{blobs,requests}.jsonl`).
///
/// Refuses initialization if `traces_root` overlaps with `workspace_root`, preventing a coding
/// agent operating inside the workspace from peeking at raw trajectories.
#[derive(Debug, Clone)]
pub struct OutOfBandTraceStore {
    traces_root: PathBuf,
}

impl OutOfBandTraceStore {
    /// Opens an out-of-band trace store after verifying physical isolation from `workspace_root`.
    pub fn open_isolated(
        traces_root: impl AsRef<Path>,
        workspace_root: Option<&Path>,
    ) -> Result<Self, CoreError> {
        let traces_root = traces_root.as_ref().to_path_buf();
        if let Some(ws) = workspace_root {
            let norm_traces = canonical_or_abs(&traces_root);
            let norm_ws = canonical_or_abs(ws);
            if norm_traces == norm_ws || norm_traces.starts_with(&norm_ws) {
                return Err(CoreError::ProfileInRepo {
                    path: format!(
                        "out-of-band trace root '{}' must be physically outside workspace '{}'",
                        traces_root.display(),
                        ws.display()
                    ),
                });
            }
        }
        fs::create_dir_all(&traces_root)?;
        set_permissions_mode(&traces_root, DIR_MODE_PRIVATE)?;
        Ok(Self { traces_root })
    }

    /// Directory `<traces_root>/trace/<session_id>`.
    pub fn session_dir(&self, session_id: &str) -> PathBuf {
        self.traces_root
            .join("trace")
            .join(sanitize_session_id(session_id))
    }

    /// Deduplicates and appends a blob to `trace/<sid>/blobs.jsonl`, returning its SHA-256 hash.
    pub fn put_blob(
        &self,
        session_id: &str,
        content_type: impl Into<String>,
        content: &str,
    ) -> Result<String, CoreError> {
        let dir = self.ensure_session_dir(session_id)?;
        let blobs_path = dir.join("blobs.jsonl");
        let sha256 = sha256_hex(content.as_bytes());

        // Check if already stored (content-addressed dedup).
        if blobs_path.exists() {
            let existing = self.read_blobs(session_id)?;
            if existing.iter().any(|b| b.sha256 == sha256) {
                return Ok(sha256);
            }
        }

        let record = TraceBlobRecord {
            sha256: sha256.clone(),
            content_type: content_type.into(),
            byte_len: content.len(),
            content: content.to_string(),
            recorded_at: Utc::now(),
        };
        append_jsonl_private(&blobs_path, &record)?;
        Ok(sha256)
    }

    /// Retrieves a content-addressed blob by SHA-256 and verifies integrity.
    pub fn get_blob(
        &self,
        session_id: &str,
        sha256: &str,
    ) -> Result<Option<TraceBlobRecord>, CoreError> {
        for blob in self.read_blobs(session_id)? {
            if blob.sha256 == sha256 {
                let actual = sha256_hex(blob.content.as_bytes());
                if actual != sha256 {
                    return Err(CoreError::CasIntegrityMismatch {
                        expected: sha256.to_string(),
                        actual,
                    });
                }
                return Ok(Some(blob));
            }
        }
        Ok(None)
    }

    /// Reads all stored blobs for `session_id`.
    pub fn read_blobs(&self, session_id: &str) -> Result<Vec<TraceBlobRecord>, CoreError> {
        let path = self.session_dir(session_id).join("blobs.jsonl");
        read_jsonl_file(&path)
    }

    /// Appends a turn/request record to `trace/<sid>/requests.jsonl`.
    pub fn append_request(
        &self,
        session_id: &str,
        record: &TraceRequestRecord,
    ) -> Result<(), CoreError> {
        let dir = self.ensure_session_dir(session_id)?;
        let req_path = dir.join("requests.jsonl");
        append_jsonl_private(&req_path, record)
    }

    /// Reads all ordered request records for `session_id`.
    pub fn read_requests(&self, session_id: &str) -> Result<Vec<TraceRequestRecord>, CoreError> {
        let path = self.session_dir(session_id).join("requests.jsonl");
        read_jsonl_file(&path)
    }

    /// Opens the append-only human journal associated with `session_id`.
    pub fn journal_for(&self, session_id: &str) -> Result<HumanJournal, CoreError> {
        let dir = self.ensure_session_dir(session_id)?;
        Ok(HumanJournal::new(dir.join("journal.jsonl")))
    }

    /// Inspects blob, request, and journal counts plus the latest [`ContextMeter`].
    pub fn inspect_session(&self, session_id: &str) -> Result<SessionTraceSummary, CoreError> {
        let trace_dir = self.session_dir(session_id);
        let blobs = self.read_blobs(session_id)?;
        let requests = self.read_requests(session_id)?;
        let journal = HumanJournal::new(trace_dir.join("journal.jsonl")).read_all()?;
        let latest_meter = requests.iter().rev().find_map(|r| r.meter.clone());
        Ok(SessionTraceSummary {
            session_id: session_id.to_string(),
            trace_dir,
            unique_blobs: blobs.len(),
            total_requests: requests.len(),
            journal_entries: journal.len(),
            latest_meter,
        })
    }

    fn ensure_session_dir(&self, session_id: &str) -> Result<PathBuf, CoreError> {
        let dir = self.session_dir(session_id);
        fs::create_dir_all(&dir)?;
        set_permissions_mode(&dir, DIR_MODE_PRIVATE)?;
        Ok(dir)
    }
}

// ============================================================================
// Track 3: Append-Only Human Journal (Immune to Context Pruning / Rollover)
// ============================================================================

/// Author role for an append-only human journal entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JournalAuthor {
    Human,
    Agent,
    System,
}

/// Category of an immutable journal record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JournalEntryKind {
    Message,
    Decision,
    Approval,
    Rollover,
    Error,
}

/// Single immutable record persisted in `journal.jsonl`.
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

/// Strictly append-only human conversation journal unaffected by context rollover or pruning.
#[derive(Debug, Clone)]
pub struct HumanJournal {
    path: PathBuf,
}

impl HumanJournal {
    /// Creates a handle bound to `path` (e.g. `<traces_root>/trace/<sid>/journal.jsonl`).
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    /// File path of the append-only journal.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Appends an immutable entry. Never truncates or removes existing entries.
    pub fn append(&self, entry: &JournalEntry) -> Result<(), CoreError> {
        append_jsonl_private(&self.path, entry)
    }

    /// Reads the complete chronological journal.
    pub fn read_all(&self) -> Result<Vec<JournalEntry>, CoreError> {
        read_jsonl_file(&self.path)
    }
}

// ============================================================================
// Track 4: Trust Gate, Progressive Skill Index, Spill+Truncate, Context Meter
// ============================================================================

/// Persisted directory trust allowlist gating workspace-local skill and instruction loading.
#[derive(Debug, Clone)]
pub struct DirectoryTrustGate {
    store_path: PathBuf,
    trusted: BTreeSet<PathBuf>,
}

impl DirectoryTrustGate {
    /// Loads trusted directories from `store_path` (`<profile_dir>/trusted_dirs.json`).
    pub fn load(store_path: impl AsRef<Path>) -> Result<Self, CoreError> {
        let store_path = store_path.as_ref().to_path_buf();
        let trusted = if store_path.exists() {
            let raw = fs::read_to_string(&store_path)?;
            serde_json::from_str(&raw)?
        } else {
            BTreeSet::new()
        };
        Ok(Self {
            store_path,
            trusted,
        })
    }

    /// Grants trust to `dir` (canonicalized when existing) and persists the allowlist (`0600`).
    pub fn trust(&mut self, dir: impl AsRef<Path>) -> Result<PathBuf, CoreError> {
        let canon = canonical_or_abs(dir.as_ref());
        self.trusted.insert(canon.clone());
        self.save()?;
        Ok(canon)
    }

    /// Revokes trust from `dir` and persists the allowlist.
    pub fn revoke(&mut self, dir: impl AsRef<Path>) -> Result<bool, CoreError> {
        let canon = canonical_or_abs(dir.as_ref());
        let removed = self.trusted.remove(&canon);
        if removed {
            self.save()?;
        }
        Ok(removed)
    }

    /// Returns `true` if `dir` or any ancestor directory is explicitly trusted.
    pub fn is_trusted(&self, dir: impl AsRef<Path>) -> bool {
        let canon = canonical_or_abs(dir.as_ref());
        self.trusted
            .iter()
            .any(|t| canon == *t || canon.starts_with(t))
    }

    /// Enforces that `dir` is trusted before loading local skills or project instructions.
    pub fn require_trusted(&self, dir: impl AsRef<Path>) -> Result<(), CoreError> {
        if self.is_trusted(dir.as_ref()) {
            Ok(())
        } else {
            Err(CoreError::UntrustedDirectory {
                path: dir.as_ref().display().to_string(),
            })
        }
    }

    fn save(&self) -> Result<(), CoreError> {
        let json = serde_json::to_string_pretty(&self.trusted)?;
        write_private_file(&self.store_path, &json)
    }
}

/// Compact metadata extracted from a progressive skill's YAML front-matter (`--- ... ---`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillFrontMatter {
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub triggers: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub path: PathBuf,
}

impl SkillFrontMatter {
    /// Formats a compact 1-line index entry suitable for progressive context injection.
    pub fn format_index_line(&self) -> String {
        format!(
            "- {}: {} [path: {}]",
            self.name,
            self.description,
            self.path.display()
        )
    }
}

/// Parses YAML front-matter from a `SKILL.md` file without loading the full body into prompts.
pub fn parse_skill_front_matter(raw: &str, path: impl AsRef<Path>) -> Option<SkillFrontMatter> {
    let mut lines = raw.lines();
    if lines.next()?.trim() != "---" {
        return None;
    }

    let mut name = None;
    let mut description = None;
    let mut version = None;
    let mut triggers = Vec::new();
    let mut tags = Vec::new();
    let mut active_list: Option<&str> = None;

    for line in lines {
        let trimmed = line.trim();
        if trimmed == "---" {
            break;
        }
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(item) = trimmed.strip_prefix("- ") {
            let clean = unquote_yaml(item.trim());
            match active_list {
                Some("triggers") => triggers.push(clean),
                Some("tags") => tags.push(clean),
                _ => {}
            }
            continue;
        }
        active_list = None;
        if let Some((k, v)) = trimmed.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim();
            match key.as_str() {
                "name" => name = Some(unquote_yaml(val)),
                "description" => description = Some(unquote_yaml(val)),
                "version" => version = Some(unquote_yaml(val)),
                "triggers" => {
                    if val.is_empty() {
                        active_list = Some("triggers");
                    } else {
                        triggers.extend(parse_inline_yaml_list(val));
                    }
                }
                "tags" => {
                    if val.is_empty() {
                        active_list = Some("tags");
                    } else {
                        tags.extend(parse_inline_yaml_list(val));
                    }
                }
                _ => {}
            }
        }
    }

    let name = name.filter(|s| !s.is_empty())?;
    let description = description.filter(|s| !s.is_empty())?;
    Some(SkillFrontMatter {
        name,
        description,
        triggers,
        tags,
        version,
        path: path.as_ref().to_path_buf(),
    })
}

/// Scans a trusted skills directory for `SKILL.md` files and returns compact front-matter records.
pub fn scan_trusted_skills(
    skills_dir: impl AsRef<Path>,
    trust_gate: &DirectoryTrustGate,
) -> Result<Vec<SkillFrontMatter>, CoreError> {
    let dir = skills_dir.as_ref();
    trust_gate.require_trusted(dir)?;
    if !dir.exists() {
        return Ok(Vec::new());
    }

    let mut found = Vec::new();
    let mut visited = HashSet::new();
    collect_skill_files(dir, &mut visited, &mut found)?;
    found.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.path.cmp(&b.path)));
    Ok(found)
}

/// Lazily reads a single Markdown `## <heading>` section from a skill file on demand.
pub fn read_skill_section(
    skill_path: impl AsRef<Path>,
    heading: &str,
) -> Result<Option<String>, CoreError> {
    let raw = fs::read_to_string(skill_path)?;
    let target = heading.trim().to_ascii_lowercase();
    let mut capturing = false;
    let mut section_level = 0usize;
    let mut buf = Vec::new();

    for line in raw.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with('#') {
            let level = trimmed.bytes().take_while(|&b| b == b'#').count();
            let title = trimmed[level..].trim().to_ascii_lowercase();
            if capturing && level <= section_level {
                break;
            }
            if !capturing && title == target {
                capturing = true;
                section_level = level;
                buf.push(line);
                continue;
            }
        }
        if capturing {
            buf.push(line);
        }
    }

    if buf.is_empty() {
        Ok(None)
    } else {
        Ok(Some(buf.join("\n")))
    }
}

/// Result of spilling raw tool output to `.animus/outputs/` before middle truncation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpilledOutput {
    pub artifact_path: PathBuf,
    pub display_text: String,
    pub truncated: bool,
    pub total_chars: usize,
    pub omitted_chars: usize,
}

/// Spills complete tool output to `<workspace>/.animus/outputs/t{turn}_c{call_idx}.log` FIRST,
/// then applies UTF-8-safe middle truncation when exceeding `max_chars`.
pub fn spill_and_truncate_output(
    workspace_dir: impl AsRef<Path>,
    turn: u32,
    call_idx: u32,
    raw_output: &str,
    max_chars: usize,
) -> Result<SpilledOutput, CoreError> {
    let outputs_dir = workspace_dir.as_ref().join(".animus").join("outputs");
    fs::create_dir_all(&outputs_dir)?;
    let file_name = format!("t{turn}_c{call_idx}.log");
    let artifact_path = outputs_dir.join(&file_name);
    fs::write(&artifact_path, raw_output)?;

    let total_chars = raw_output.chars().count();
    let rel_hint = format!(".animus/outputs/{file_name}");
    if total_chars <= max_chars || max_chars == 0 {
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

/// UTF-8 character-boundary safe middle truncation preserving head and tail context.
///
/// Returns `(truncated_string, omitted_char_count)`.
pub fn truncate_middle(
    input: &str,
    max_chars: usize,
    saved_path_hint: Option<&str>,
) -> (String, usize) {
    let total_chars = input.chars().count();
    if total_chars <= max_chars || max_chars == 0 {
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

/// Stateful per-session tracker producing FreeHand `[animus-meter]` trailers for `PreInvocation`.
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
    /// Creates a new meter tracker for `session_id`.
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

    /// Updates counters after a turn and returns the refreshed [`ContextMeter`].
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

    /// Returns the current [`ContextMeter`] snapshot.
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

    /// Formats the single-line `[animus-meter]` trailer for `PreInvocation`.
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

fn collect_skill_files(
    dir: &Path,
    visited: &mut HashSet<PathBuf>,
    out: &mut Vec<SkillFrontMatter>,
) -> Result<(), CoreError> {
    let canon = canonical_or_abs(dir);
    if !visited.insert(canon) {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            collect_skill_files(&path, visited, out)?;
        } else if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n == "SKILL.md")
        {
            let raw = fs::read_to_string(&path)?;
            if let Some(fm) = parse_skill_front_matter(&raw, &path) {
                out.push(fm);
            }
        }
    }
    Ok(())
}

fn unquote_yaml(raw: &str) -> String {
    let s = raw.trim();
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        return s[1..s.len() - 1].to_string();
    }
    s.to_string()
}

fn parse_inline_yaml_list(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    let inner = trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(trimmed);
    inner
        .split(',')
        .map(unquote_yaml)
        .filter(|s| !s.is_empty())
        .collect()
}

fn sanitize_session_id(raw: &str) -> String {
    let clean: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if clean.is_empty() {
        "default".to_string()
    } else {
        clean
    }
}

fn canonical_or_abs(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn append_jsonl_private<T: Serialize>(path: &Path, value: &T) -> Result<(), CoreError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let line = serde_json::to_string(value)?;

    #[cfg(unix)]
    let mut file = {
        use std::os::unix::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .mode(crate::profile::FILE_MODE_PRIVATE)
            .open(path)?
    };
    #[cfg(not(unix))]
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;

    writeln!(file, "{line}")?;
    file.sync_all()?;
    Ok(())
}

fn read_jsonl_file<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<Vec<T>, CoreError> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let raw = fs::read_to_string(path)?;
    let mut out = Vec::new();
    for line in raw.lines() {
        if line.trim().is_empty() {
            continue;
        }
        out.push(serde_json::from_str(line)?);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use animus_protocol::UiArtifactKind;
    use tempfile::tempdir;

    use super::*;

    #[test]
    fn out_of_band_trace_enforces_workspace_isolation_and_dedups_blobs() {
        let tmp = tempdir().unwrap();
        let workspace = tmp.path().join("workspace");
        let traces = tmp.path().join("profile-traces");
        fs::create_dir_all(&workspace).unwrap();

        // Placing trace store inside workspace must fail!
        let bad = OutOfBandTraceStore::open_isolated(workspace.join("trace"), Some(&workspace));
        assert!(matches!(bad, Err(CoreError::ProfileInRepo { .. })));

        // Out-of-workspace store succeeds and deduplicates CAS blobs.
        let store = OutOfBandTraceStore::open_isolated(&traces, Some(&workspace)).unwrap();
        let h1 = store
            .put_blob("sess-1", "text/plain", "hello world")
            .unwrap();
        let h2 = store
            .put_blob("sess-1", "text/plain", "hello world")
            .unwrap();
        assert_eq!(h1, h2);
        assert_eq!(store.read_blobs("sess-1").unwrap().len(), 1);
        assert_eq!(
            store.get_blob("sess-1", &h1).unwrap().unwrap().content,
            "hello world"
        );

        let meter = ContextMeter {
            session_id: "sess-1".to_string(),
            turn: 3,
            input_tokens: 40_000,
            output_tokens: 1_200,
            cache_read_tokens: 34_000,
            context_window_tokens: 1_000_000,
            rollover_recommended: false,
        };
        store
            .append_request(
                "sess-1",
                &TraceRequestRecord {
                    seq: 1,
                    turn: 3,
                    kind: "turn".to_string(),
                    prompt_blob_sha256: Some(h1),
                    response_blob_sha256: None,
                    ui_artifacts: vec![UiArtifactRef {
                        ui_artifact_id: "ui-1".to_string(),
                        summary: "Status KPI card".to_string(),
                        kind: Some(UiArtifactKind::CardSchema),
                        content_sha256: None,
                    }],
                    meter: Some(meter),
                    timestamp: Utc::now(),
                },
            )
            .unwrap();

        let summary = store.inspect_session("sess-1").unwrap();
        assert_eq!(summary.unique_blobs, 1);
        assert_eq!(summary.total_requests, 1);
        assert!(summary.latest_meter.is_some());
    }

    #[test]
    fn context_rollover_writes_working_context_without_pruning_human_journal() {
        let tmp = tempdir().unwrap();
        let workspace = tmp.path().join("ws");
        let traces = tmp.path().join("traces");
        fs::create_dir_all(&workspace).unwrap();

        let store = OutOfBandTraceStore::open_isolated(&traces, Some(&workspace)).unwrap();
        let journal = store.journal_for("sess-old").unwrap();

        // Append human entries prior to rollover.
        journal
            .append(&JournalEntry {
                entry_id: "jr-1".to_string(),
                session_id: "sess-old".to_string(),
                turn: 1,
                author: JournalAuthor::Human,
                kind: JournalEntryKind::Message,
                summary: "Implement FreeHand four-track context engine".to_string(),
                artifact_refs: Vec::new(),
                timestamp: Utc::now(),
            })
            .unwrap();

        let mut tracker = ContextMeterTracker::new("sess-old", 1_000_000, Some(500_000));
        let meter = tracker.record_turn(520_000, 3_500, 400_000);
        assert!(meter.rollover_recommended);
        assert_eq!(
            meter.format_meter_line(),
            "[animus-meter] turn=1 in=520000 out=3500 cache_hit=77% ctx=52% rollover=true"
        );

        let handoff = perform_context_rollover(
            &workspace,
            &journal,
            WorkingContext {
                session_id: "sess-old".to_string(),
                goal: "Finish core engine".to_string(),
                verified_facts: vec!["CAS store passes tests".to_string()],
                active_decisions: vec!["Keep always-on <= 3 KB".to_string()],
                open_questions: Vec::new(),
                next_steps: vec!["Implement DAG scheduler".to_string()],
                active_artifacts: vec![".animus/outputs/t1_c1.log".to_string()],
                updated_at: Utc::now(),
            },
            "sess-new",
            RolloverReason::FallbackTokenThreshold,
            meter,
        )
        .unwrap();

        assert!(handoff.working_context_path.exists());
        assert!(handoff.handoff_markdown.contains("sess-old -> sess-new"));
        // Append-only human journal retains original message PLUS rollover record.
        let entries = journal.read_all().unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].entry_id, "jr-1");
        assert_eq!(entries[1].kind, JournalEntryKind::Rollover);
    }

    #[test]
    fn trust_gate_progressive_skills_and_utf8_safe_spill_truncate() {
        let tmp = tempdir().unwrap();
        let workspace = tmp.path().join("ws");
        let skills_dir = workspace.join("skills/rust-guide");
        fs::create_dir_all(&skills_dir).unwrap();
        let skill_file = skills_dir.join("SKILL.md");
        fs::write(
            &skill_file,
            "---\nname: rust-perf\ndescription: Latency tuning playbook\ntriggers: [latency, perf]\ntags:\n  - rust\n  - core\n---\n\n## Overview\nAlways benchmark first.\n\n## Allocation\nPrefer slices over cloning.\n",
        )
        .unwrap();

        let mut gate = DirectoryTrustGate::load(tmp.path().join("trusted_dirs.json")).unwrap();
        // Untrusted directory must be blocked.
        assert!(matches!(
            scan_trusted_skills(workspace.join("skills"), &gate),
            Err(CoreError::UntrustedDirectory { .. })
        ));

        // After explicit trust grant, progressive front-matter indexing succeeds.
        gate.trust(&workspace).unwrap();
        let skills = scan_trusted_skills(workspace.join("skills"), &gate).unwrap();
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].name, "rust-perf");
        assert_eq!(skills[0].triggers, vec!["latency", "perf"]);
        assert_eq!(skills[0].tags, vec!["rust", "core"]);
        assert!(skills[0]
            .format_index_line()
            .contains("rust-perf: Latency tuning playbook"));

        // Lazy section read fetches only requested heading.
        let section = read_skill_section(&skill_file, "Allocation")
            .unwrap()
            .expect("section");
        assert!(section.contains("Prefer slices"));
        assert!(!section.contains("Always benchmark first"));

        // Spill-to-disk before UTF-8-safe truncate_middle (including multi-byte CJK chars).
        let raw = format!("前缀开始-{}结束后缀", "数据片段".repeat(200));
        let spilled = spill_and_truncate_output(&workspace, 4, 2, &raw, 80).unwrap();
        assert!(spilled.truncated);
        assert!(spilled.artifact_path.exists());
        assert_eq!(fs::read_to_string(&spilled.artifact_path).unwrap(), raw);
        assert!(spilled.display_text.contains("前缀开始"));
        assert!(spilled.display_text.contains("结束后缀"));
        assert!(spilled.display_text.contains(".animus/outputs/t4_c2.log"));
    }

    #[test]
    fn meter_protects_short_tasks_and_flags_sustained_kv_cache_collapse() {
        let mut tracker = ContextMeterTracker::new("sess-short", 1_000_000, Some(500_000));
        // Turns 1..=14 with low cache hit must NOT trigger rollover prematurely.
        for _ in 0..14 {
            let m = tracker.record_turn(100_000, 500, 10_000);
            assert!(
                !m.rollover_recommended,
                "short task turn {} should not trigger cache-collapse rollover",
                m.turn
            );
        }
        // On turn 15 with >= 3 consecutive low-cache turns, rollover IS recommended.
        let m15 = tracker.record_turn(100_000, 500, 10_000);
        assert_eq!(m15.turn, 15);
        assert!(m15.rollover_recommended);
    }
}
