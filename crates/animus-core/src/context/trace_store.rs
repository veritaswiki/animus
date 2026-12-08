#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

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
        ensure_real_private_dir(&traces_root, true)?;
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

        let mut cache_hit = false;
        let mut need_seed = false;
        if let Ok(guard) = self.blob_hashes.lock() {
            if let Some(set) = guard.get(&session_key) {
                if set.contains(&sha256) {
                    cache_hit = true;
                }
            } else {
                need_seed = true;
            }
        }
        if cache_hit {
            return Ok(sha256);
        }

        if need_seed {
            let mut seeded = HashSet::new();
            let mut found_on_disk = false;
            if blobs_exist {
                let existing: Vec<TraceBlobRecord> = read_jsonl_file(&blobs_path)?;
                for blob in existing {
                    if blob.sha256 == sha256 {
                        found_on_disk = true;
                    }
                    if seeded.len() < MAX_BLOBS_PER_SESSION {
                        seeded.insert(blob.sha256);
                    }
                }
            }
            if let Ok(mut guard) = self.blob_hashes.lock() {
                if !guard.contains_key(&session_key) {
                    evict_session_if_full(&mut guard);
                    guard.insert(session_key.clone(), seeded);
                }
            }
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
        if let Ok(mut guard) = self.blob_hashes.lock() {
            if !guard.contains_key(&session_key) {
                evict_session_if_full(&mut guard);
            }
            let set = guard.entry(session_key).or_default();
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
        let Some(dir) = self.verify_session_dir_if_exists(session_id)? else {
            return Ok(Vec::new());
        };
        let path = dir.join("blobs.jsonl");
        if !verify_regular_file_if_exists(&path)? {
            return Ok(Vec::new());
        }
        read_jsonl_file(&path)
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
        let Some(dir) = self.verify_session_dir_if_exists(session_id)? else {
            return Ok(Vec::new());
        };
        let path = dir.join("requests.jsonl");
        if !verify_regular_file_if_exists(&path)? {
            return Ok(Vec::new());
        }
        read_jsonl_file(&path)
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
        let journal_path = trace_dir.join("journal.jsonl");
        let journal = if self.verify_session_dir_if_exists(session_id)?.is_some()
            && verify_regular_file_if_exists(&journal_path)?
        {
            HumanJournal::new(journal_path).read_all()?
        } else {
            Vec::new()
        };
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
        ensure_real_private_dir(&self.traces_root, true)?;
        let trace_dir = self.traces_root.join("trace");
        ensure_real_private_dir(&trace_dir, false)?;
        let dir = trace_dir.join(sanitize_identifier(session_id, "default"));
        ensure_real_private_dir(&dir, false)?;
        Ok(dir)
    }

    fn verify_session_dir_if_exists(&self, session_id: &str) -> Result<Option<PathBuf>, CoreError> {
        if !verify_real_dir_if_exists(&self.traces_root)? {
            return Ok(None);
        }
        let trace_dir = self.traces_root.join("trace");
        if !verify_real_dir_if_exists(&trace_dir)? {
            return Ok(None);
        }
        let dir = trace_dir.join(sanitize_identifier(session_id, "default"));
        if !verify_real_dir_if_exists(&dir)? {
            return Ok(None);
        }
        Ok(Some(dir))
    }
}

fn evict_session_if_full(map: &mut HashMap<String, HashSet<String>>) {
    if map.len() >= MAX_TRACKED_SESSIONS {
        if let Some(evict_key) = map.keys().next().cloned() {
            map.remove(&evict_key);
        }
    }
}

fn verify_real_dir_if_exists(path: &Path) -> Result<bool, CoreError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            let ft = meta.file_type();
            if ft.is_symlink() || !ft.is_dir() {
                return Err(CoreError::Io(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "trace directory '{}' must be a real directory, not a symlink or non-directory",
                        path.display()
                    ),
                )));
            }
            Ok(true)
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(CoreError::Io(err)),
    }
}

fn ensure_real_private_dir(path: &Path, create_parents: bool) -> Result<(), CoreError> {
    if !verify_real_dir_if_exists(path)? {
        if create_parents {
            fs::create_dir_all(path)?;
        } else {
            match fs::create_dir(path) {
                Ok(()) => {}
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
                Err(err) => return Err(CoreError::Io(err)),
            }
        }
        if !verify_real_dir_if_exists(path)? {
            return Err(CoreError::Io(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("trace directory '{}' could not be verified", path.display()),
            )));
        }
    }
    set_permissions_mode(path, DIR_MODE_PRIVATE)?;
    Ok(())
}

fn verify_regular_file_if_exists(path: &Path) -> Result<bool, CoreError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            let ft = meta.file_type();
            if ft.is_symlink() || !ft.is_file() {
                return Err(CoreError::Io(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "trace file '{}' must be a regular file, not a symlink or non-regular file",
                        path.display()
                    ),
                )));
            }
            Ok(true)
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(CoreError::Io(err)),
    }
}

#[cfg(test)]
mod tests {
    use tempfile::tempdir;

    use super::*;

    fn assert_invalid_data<T: std::fmt::Debug>(res: Result<T, CoreError>) {
        match res {
            Err(CoreError::Io(err)) => assert_eq!(err.kind(), io::ErrorKind::InvalidData),
            other => panic!("expected CoreError::Io(InvalidData), got {other:?}"),
        }
    }

    fn sample_request(seq: u64) -> TraceRequestRecord {
        TraceRequestRecord {
            seq,
            turn: 1,
            kind: "turn".to_string(),
            prompt_blob_sha256: None,
            response_blob_sha256: None,
            ui_artifacts: Vec::new(),
            meter: None,
            timestamp: Utc::now(),
        }
    }

    #[test]
    fn roundtrip_and_dedup_work_normally() {
        let tmp = tempdir().unwrap();
        let store = OutOfBandTraceStore::open_isolated(tmp.path().join("traces"), None).unwrap();

        let h1 = store.put_blob("s1", "text/plain", "alpha").unwrap();
        let h2 = store.put_blob("s1", "text/plain", "alpha").unwrap();
        let h3 = store.put_blob("s1", "text/plain", "beta").unwrap();
        assert_eq!(h1, h2);
        assert_ne!(h1, h3);

        let blobs = store.read_blobs("s1").unwrap();
        assert_eq!(blobs.len(), 2);
        assert_eq!(store.get_blob("s1", &h1).unwrap().unwrap().content, "alpha");

        store.append_request("s1", &sample_request(1)).unwrap();
        assert_eq!(store.read_requests("s1").unwrap().len(), 1);
        let journal = store.journal_for("s1").unwrap();
        assert_eq!(journal.read_all().unwrap().len(), 0);
    }

    #[test]
    fn put_blob_rejects_payload_exceeding_4mib() {
        let tmp = tempdir().unwrap();
        let store = OutOfBandTraceStore::open_isolated(tmp.path().join("traces"), None).unwrap();

        let oversized = "a".repeat(MAX_TRACE_BLOB_BYTES + 1);
        assert_invalid_data(store.put_blob("s-big", "text/plain", &oversized));
        assert!(store.read_blobs("s-big").unwrap().is_empty());

        let exact = "b".repeat(MAX_TRACE_BLOB_BYTES);
        let hash = store.put_blob("s-big", "text/plain", &exact).unwrap();
        assert_eq!(store.read_blobs("s-big").unwrap().len(), 1);
        assert_eq!(
            store.get_blob("s-big", &hash).unwrap().unwrap().byte_len,
            MAX_TRACE_BLOB_BYTES
        );
    }

    #[test]
    fn blob_hash_index_enforces_session_bound_and_preserves_dedup() {
        let tmp = tempdir().unwrap();
        let store = OutOfBandTraceStore::open_isolated(tmp.path().join("traces"), None).unwrap();

        let first_hash = store.put_blob("sess-0", "text/plain", "seed-0").unwrap();
        for idx in 1..=(MAX_TRACKED_SESSIONS + 8) {
            let sid = format!("sess-{idx}");
            store
                .put_blob(&sid, "text/plain", &format!("payload-{idx}"))
                .unwrap();
        }
        let tracked = store.blob_hashes.lock().unwrap().len();
        assert!(tracked <= MAX_TRACKED_SESSIONS);

        let dedup_hash = store.put_blob("sess-0", "text/plain", "seed-0").unwrap();
        assert_eq!(first_hash, dedup_hash);
        assert_eq!(store.read_blobs("sess-0").unwrap().len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn open_isolated_rejects_symlink_traces_root_without_chmod() {
        use std::os::unix::fs::{symlink, PermissionsExt};

        let tmp = tempdir().unwrap();
        let external = tmp.path().join("external");
        fs::create_dir_all(&external).unwrap();
        fs::set_permissions(&external, fs::Permissions::from_mode(0o755)).unwrap();

        let symlink_root = tmp.path().join("traces-link");
        symlink(&external, &symlink_root).unwrap();

        assert_invalid_data(OutOfBandTraceStore::open_isolated(&symlink_root, None));
        let mode = fs::metadata(&external).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755);
    }

    #[cfg(unix)]
    #[test]
    fn session_dir_rejects_symlink_trace_and_session_dirs_without_chmod() {
        use std::os::unix::fs::{symlink, PermissionsExt};

        let tmp = tempdir().unwrap();
        let traces_root = tmp.path().join("traces");
        let store = OutOfBandTraceStore::open_isolated(&traces_root, None).unwrap();

        let external = tmp.path().join("external");
        fs::create_dir_all(&external).unwrap();
        fs::set_permissions(&external, fs::Permissions::from_mode(0o755)).unwrap();

        let trace_subdir = traces_root.join("trace");
        symlink(&external, &trace_subdir).unwrap();
        assert_invalid_data(store.put_blob("s1", "text/plain", "x"));
        assert_invalid_data(store.read_blobs("s1"));
        assert_invalid_data(store.read_requests("s1"));
        assert_invalid_data(store.append_request("s1", &sample_request(1)));
        assert_invalid_data(store.journal_for("s1"));
        assert_eq!(
            fs::metadata(&external).unwrap().permissions().mode() & 0o777,
            0o755
        );

        fs::remove_file(&trace_subdir).unwrap();
        fs::create_dir(&trace_subdir).unwrap();
        let linked_session = trace_subdir.join("s-link");
        symlink(&external, &linked_session).unwrap();
        assert_invalid_data(store.put_blob("s-link", "text/plain", "x"));
        assert_invalid_data(store.read_blobs("s-link"));
        assert_invalid_data(store.read_requests("s-link"));
        assert_invalid_data(store.append_request("s-link", &sample_request(1)));
        assert_invalid_data(store.journal_for("s-link"));
        assert_eq!(
            fs::metadata(&external).unwrap().permissions().mode() & 0o777,
            0o755
        );
    }

    #[cfg(unix)]
    #[test]
    fn file_operations_reject_symlink_and_dangling_symlink_targets() {
        use std::os::unix::fs::symlink;

        let tmp = tempdir().unwrap();
        let traces_root = tmp.path().join("traces");
        let store = OutOfBandTraceStore::open_isolated(&traces_root, None).unwrap();

        let session_dir = traces_root.join("trace").join("s-files");
        fs::create_dir_all(&session_dir).unwrap();

        let outside_file = tmp.path().join("outside.txt");
        fs::write(&outside_file, "keep-untouched").unwrap();

        symlink(&outside_file, session_dir.join("blobs.jsonl")).unwrap();
        symlink(&outside_file, session_dir.join("requests.jsonl")).unwrap();
        symlink(&outside_file, session_dir.join("journal.jsonl")).unwrap();

        assert_invalid_data(store.put_blob("s-files", "text/plain", "payload"));
        assert_invalid_data(store.read_blobs("s-files"));
        assert_invalid_data(store.append_request("s-files", &sample_request(1)));
        assert_invalid_data(store.read_requests("s-files"));
        assert_invalid_data(store.journal_for("s-files"));
        assert_eq!(fs::read_to_string(&outside_file).unwrap(), "keep-untouched");

        let dangling_session = traces_root.join("trace").join("s-dangling");
        fs::create_dir_all(&dangling_session).unwrap();
        let missing_target = tmp.path().join("never-created.jsonl");
        symlink(&missing_target, dangling_session.join("blobs.jsonl")).unwrap();
        assert_invalid_data(store.put_blob("s-dangling", "text/plain", "payload"));
        assert_invalid_data(store.read_blobs("s-dangling"));
        assert!(!missing_target.exists());
    }
}
