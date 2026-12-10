#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use animus_protocol::security::sha256_hex;
use animus_protocol::{ContextMeter, UiArtifactRef};
use chrono::{DateTime, Utc};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::{HumanJournal, JournalEntry};
use crate::error::CoreError;
use crate::fs_util::{
    append_jsonl_private, canonical_or_lexical, read_jsonl_file, sanitize_identifier,
};

mod fs_guard;
#[cfg(test)]
mod tests;

use fs_guard::{ensure_real_private_dir, verify_real_dir_if_exists, verify_regular_file_if_exists};

pub const MAX_TRACE_BLOB_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_TRACKED_SESSIONS: usize = 256;
pub const MAX_BLOBS_PER_SESSION: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceBlobRecord {
    pub sha256: String,
    pub content_type: String,
    pub byte_len: usize,
    pub content: String,
    pub recorded_at: DateTime<Utc>,
}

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionTraceSummary {
    pub session_id: String,
    pub trace_dir: PathBuf,
    pub unique_blobs: usize,
    pub total_requests: usize,
    pub journal_entries: usize,
    pub latest_meter: Option<ContextMeter>,
}

#[derive(Debug, Clone)]
pub struct OutOfBandTraceStore {
    traces_root: PathBuf,
    blob_hashes: Arc<Mutex<HashMap<String, HashSet<String>>>>,
}

impl OutOfBandTraceStore {
    pub fn open_isolated(
        traces_root: impl AsRef<Path>,
        workspace_root: Option<&Path>,
    ) -> Result<Self, CoreError> {
        let traces_root = traces_root.as_ref().to_path_buf();
        if let Some(ws) = workspace_root {
            check_outside_workspace(&traces_root, ws)?;
        }
        ensure_real_private_dir(&traces_root, true)?;
        if let Some(ws) = workspace_root {
            check_outside_workspace(&traces_root, ws)?;
        }
        verify_real_dir_if_exists(&traces_root.join("trace"))?;
        Ok(Self {
            traces_root,
            blob_hashes: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    pub fn session_dir(&self, session_id: &str) -> PathBuf {
        self.traces_root
            .join("trace")
            .join(sanitize_identifier(session_id, "default"))
    }

    pub fn put_blob(
        &self,
        session_id: &str,
        content_type: impl Into<String>,
        content: &str,
    ) -> Result<String, CoreError> {
        if content.len() > MAX_TRACE_BLOB_BYTES {
            return Err(CoreError::Io(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "trace blob size {} exceeds maximum allowed {} bytes",
                    content.len(),
                    MAX_TRACE_BLOB_BYTES
                ),
            )));
        }

        let dir = self.ensure_session_dir(session_id)?;
        let blobs_path = dir.join("blobs.jsonl");
        let blobs_exist = verify_regular_file_if_exists(&blobs_path)?;
        let sha256 = sha256_hex(content.as_bytes());
        let session_key = sanitize_identifier(session_id, "default");

        let mut guard = self.blob_hashes.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(set) = guard.get(&session_key) {
            if set.contains(&sha256) {
                return Ok(sha256);
            }
        } else {
            let mut seeded = HashSet::new();
            let mut found_on_disk = false;
            if blobs_exist {
                for blob in read_jsonl_file::<TraceBlobRecord>(&blobs_path)? {
                    if blob.sha256 == sha256 {
                        found_on_disk = true;
                    }
                    if seeded.len() < MAX_BLOBS_PER_SESSION {
                        seeded.insert(blob.sha256);
                    }
                }
            }
            if guard.len() >= MAX_TRACKED_SESSIONS {
                if let Some(evict_key) = guard.keys().next().cloned() {
                    guard.remove(&evict_key);
                }
            }
            guard.insert(session_key.clone(), seeded);
            if found_on_disk {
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
        if let Some(set) = guard.get_mut(&session_key) {
            if set.len() < MAX_BLOBS_PER_SESSION {
                set.insert(sha256.clone());
            }
        }
        Ok(sha256)
    }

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

    pub fn read_blobs(&self, session_id: &str) -> Result<Vec<TraceBlobRecord>, CoreError> {
        self.read_session_jsonl(session_id, "blobs.jsonl")
    }

    pub fn append_request(
        &self,
        session_id: &str,
        record: &TraceRequestRecord,
    ) -> Result<(), CoreError> {
        let dir = self.ensure_session_dir(session_id)?;
        let req_path = dir.join("requests.jsonl");
        verify_regular_file_if_exists(&req_path)?;
        append_jsonl_private(&req_path, record)
    }

    pub fn read_requests(&self, session_id: &str) -> Result<Vec<TraceRequestRecord>, CoreError> {
        self.read_session_jsonl(session_id, "requests.jsonl")
    }

    pub fn journal_for(&self, session_id: &str) -> Result<HumanJournal, CoreError> {
        let dir = self.ensure_session_dir(session_id)?;
        let journal_path = dir.join("journal.jsonl");
        verify_regular_file_if_exists(&journal_path)?;
        Ok(HumanJournal::new(journal_path))
    }

    pub fn inspect_session(&self, session_id: &str) -> Result<SessionTraceSummary, CoreError> {
        let trace_dir = self.session_dir(session_id);
        let blobs = self.read_blobs(session_id)?;
        let requests = self.read_requests(session_id)?;
        let journal: Vec<JournalEntry> = self.read_session_jsonl(session_id, "journal.jsonl")?;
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

    fn read_session_jsonl<T: DeserializeOwned>(
        &self,
        session_id: &str,
        filename: &str,
    ) -> Result<Vec<T>, CoreError> {
        let Some(dir) = self.verify_session_dir_if_exists(session_id)? else {
            return Ok(Vec::new());
        };
        let path = dir.join(filename);
        if !verify_regular_file_if_exists(&path)? {
            return Ok(Vec::new());
        }
        read_jsonl_file(&path)
    }

    fn ensure_session_dir(&self, session_id: &str) -> Result<PathBuf, CoreError> {
        ensure_real_private_dir(&self.traces_root, true)?;
        let trace_dir = self.traces_root.join("trace");
        ensure_real_private_dir(&trace_dir, false)?;
        let dir = trace_dir.join(sanitize_identifier(session_id, "default"));
        ensure_real_private_dir(&dir, false)?;
        Ok(dir)
    }

    fn verify_session_dir_if_exists(&self, session_id: &str) -> Result<Option<PathBuf>, CoreError> {
        let trace_dir = self.traces_root.join("trace");
        let dir = trace_dir.join(sanitize_identifier(session_id, "default"));
        for candidate in [&self.traces_root, &trace_dir, &dir] {
            if !verify_real_dir_if_exists(candidate)? {
                return Ok(None);
            }
        }
        Ok(Some(dir))
    }
}

fn check_outside_workspace(traces_root: &Path, ws: &Path) -> Result<(), CoreError> {
    let norm_traces = canonical_or_lexical(traces_root);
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
    Ok(())
}
