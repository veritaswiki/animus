//! Track 2: Physically out-of-workspace CAS trace (`trace/<sid>/{blobs,requests}.jsonl`).

#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};

use animus_protocol::security::sha256_hex;
use animus_protocol::{ContextMeter, UiArtifactRef};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::HumanJournal;
use crate::error::CoreError;
use crate::fs_util::{
    append_jsonl_private, canonical_or_lexical, read_jsonl_file, sanitize_identifier,
    set_permissions_mode, DIR_MODE_PRIVATE,
};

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
    blob_hashes: std::sync::Arc<
        std::sync::Mutex<std::collections::HashMap<String, std::collections::HashSet<String>>>,
    >,
}

impl OutOfBandTraceStore {
    /// Opens an out-of-band trace store after verifying physical isolation from `workspace_root`.
    pub fn open_isolated(
        traces_root: impl AsRef<Path>,
        workspace_root: Option<&Path>,
    ) -> Result<Self, CoreError> {
        let traces_root = traces_root.as_ref().to_path_buf();
        if let Some(ws) = workspace_root {
            let norm_traces = canonical_or_lexical(&traces_root);
            let norm_ws = canonical_or_lexical(ws);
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
        Ok(Self {
            traces_root,
            blob_hashes: std::sync::Arc::new(std::sync::Mutex::new(
                std::collections::HashMap::new(),
            )),
        })
    }

    /// Directory `<traces_root>/trace/<session_id>`.
    pub fn session_dir(&self, session_id: &str) -> PathBuf {
        self.traces_root
            .join("trace")
            .join(sanitize_identifier(session_id, "default"))
    }

    /// Deduplicates in O(1) via an in-memory per-session SHA-256 index and appends new blobs to
    /// `trace/<sid>/blobs.jsonl`, returning its SHA-256 hash.
    pub fn put_blob(
        &self,
        session_id: &str,
        content_type: impl Into<String>,
        content: &str,
    ) -> Result<String, CoreError> {
        let dir = self.ensure_session_dir(session_id)?;
        let blobs_path = dir.join("blobs.jsonl");
        let sha256 = sha256_hex(content.as_bytes());
        let session_key = sanitize_identifier(session_id, "default");

        // O(1) in-memory dedup (lazily seeded once from disk if blobs.jsonl already exists).
        if let Ok(mut guard) = self.blob_hashes.lock() {
            let entry = guard.entry(session_key.clone()).or_insert_with(|| {
                let mut set = std::collections::HashSet::new();
                if blobs_path.exists() {
                    if let Ok(existing) = self.read_blobs(session_id) {
                        for b in existing {
                            set.insert(b.sha256);
                        }
                    }
                }
                set
            });
            if entry.contains(&sha256) {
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
        if let Ok(mut guard) = self.blob_hashes.lock() {
            guard.entry(session_key).or_default().insert(sha256.clone());
        }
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
