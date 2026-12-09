use std::collections::HashMap;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use animus_core::fs_util::{
    canonical_or_lexical, ensure_private_dir, sanitize_identifier, write_private_bytes,
};

use crate::error::DaemonError;

use super::{SessionState, MAX_MESSAGES_PER_SESSION};

pub const MAX_SESSION_FILE_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_PERSISTED_SESSIONS: usize = 256;

#[derive(Debug, Clone)]
pub struct SessionStore {
    root_dir: PathBuf,
}

fn io_err(kind: ErrorKind, msg: String) -> DaemonError {
    DaemonError::Io(std::io::Error::new(kind, msg))
}

fn reject_symlink_dir(path: &Path) -> Result<(), DaemonError> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() || !meta.file_type().is_dir() => Err(io_err(
            ErrorKind::InvalidInput,
            format!("refusing symlink or non-directory '{}'", path.display()),
        )),
        Ok(_) => Ok(()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(DaemonError::Io(err)),
    }
}

fn reject_non_regular_file(path: &Path) -> Result<Option<std::fs::Metadata>, DaemonError> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() || !meta.file_type().is_file() => Err(io_err(
            ErrorKind::InvalidInput,
            format!("refusing symlink or non-regular file '{}'", path.display()),
        )),
        Ok(meta) => Ok(Some(meta)),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(DaemonError::Io(err)),
    }
}

fn is_session_json_name(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|name| !name.starts_with('.') && name.ends_with(".json"))
}

impl SessionStore {
    pub fn new(profile_dir: &Path) -> Result<Self, DaemonError> {
        let root_dir = profile_dir.join("sessions");
        reject_symlink_dir(&root_dir)?;
        ensure_private_dir(&root_dir)?;
        Ok(Self { root_dir })
    }

    pub fn root_dir(&self) -> &Path {
        &self.root_dir
    }

    fn check_within_root(&self, path: &Path) -> Result<(), DaemonError> {
        let norm_root = canonical_or_lexical(&self.root_dir);
        let norm_path = canonical_or_lexical(path);
        if !norm_path.starts_with(&norm_root) || norm_path == norm_root {
            return Err(DaemonError::SecurityViolation(format!(
                "session path escapes store root: '{}'",
                path.display()
            )));
        }
        Ok(())
    }

    fn session_file_path(&self, session_id: &str) -> Result<PathBuf, DaemonError> {
        reject_symlink_dir(&self.root_dir)?;
        let path = self.root_dir.join(format!(
            "{}.json",
            sanitize_identifier(session_id, "default")
        ));
        self.check_within_root(&path)?;
        reject_non_regular_file(&path)?;
        Ok(path)
    }

    pub fn save_sync(&self, session: &SessionState) -> Result<(), DaemonError> {
        reject_symlink_dir(&self.root_dir)?;
        ensure_private_dir(&self.root_dir)?;
        let path = self.session_file_path(&session.session_id)?;
        let bytes = serde_json::to_vec(session)?;
        if bytes.len() > MAX_SESSION_FILE_BYTES {
            return Err(io_err(
                ErrorKind::InvalidData,
                format!(
                    "session snapshot '{}' exceeds maximum size of {MAX_SESSION_FILE_BYTES} bytes",
                    session.session_id
                ),
            ));
        }
        write_private_bytes(&path, &bytes)?;
        self.prune_excess_sync(Some(&path));
        Ok(())
    }

    pub fn remove_sync(&self, session_id: &str) -> Result<(), DaemonError> {
        let path = self.session_file_path(session_id)?;
        if reject_non_regular_file(&path)?.is_some() {
            std::fs::remove_file(&path)?;
        }
        Ok(())
    }

    pub fn load_file_sync(&self, path: &Path) -> Result<SessionState, DaemonError> {
        reject_symlink_dir(&self.root_dir)?;
        let path_meta = std::fs::symlink_metadata(path)?;
        if path_meta.file_type().is_symlink() || !path_meta.file_type().is_file() {
            return Err(io_err(
                ErrorKind::InvalidInput,
                format!("refusing symlink or non-regular file '{}'", path.display()),
            ));
        }
        self.check_within_root(path)?;
        if path_meta.len() > MAX_SESSION_FILE_BYTES as u64 {
            return Err(io_err(
                ErrorKind::InvalidData,
                format!(
                    "session snapshot '{}' exceeds maximum size of {MAX_SESSION_FILE_BYTES} bytes",
                    path.display()
                ),
            ));
        }

        let file = std::fs::File::open(path)?;
        let handle_meta = file.metadata()?;
        if !handle_meta.file_type().is_file() {
            return Err(io_err(
                ErrorKind::InvalidInput,
                format!("refusing non-regular file handle '{}'", path.display()),
            ));
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if path_meta.dev() != handle_meta.dev() || path_meta.ino() != handle_meta.ino() {
                return Err(io_err(
                    ErrorKind::InvalidInput,
                    format!("file identity changed during open for '{}'", path.display()),
                ));
            }
        }

        let mut buf = Vec::new();
        file.take((MAX_SESSION_FILE_BYTES as u64).saturating_add(1))
            .read_to_end(&mut buf)?;
        if buf.len() > MAX_SESSION_FILE_BYTES {
            return Err(io_err(
                ErrorKind::InvalidData,
                format!(
                    "session snapshot '{}' exceeds maximum size of {MAX_SESSION_FILE_BYTES} bytes",
                    path.display()
                ),
            ));
        }

        let mut session: SessionState = serde_json::from_slice(&buf)?;
        if session.messages.len() > MAX_MESSAGES_PER_SESSION {
            let excess = session.messages.len() - MAX_MESSAGES_PER_SESSION;
            session.messages.drain(0..excess);
        }
        Ok(session)
    }

    pub fn load_all_sync(&self) -> HashMap<String, SessionState> {
        if let Err(err) = reject_symlink_dir(&self.root_dir) {
            tracing::warn!(
                path = %self.root_dir.display(),
                error = %err,
                "refusing unsafe sessions directory on startup"
            );
            return HashMap::new();
        }
        let entries = match std::fs::read_dir(&self.root_dir) {
            Ok(iter) => iter,
            Err(err) if err.kind() == ErrorKind::NotFound => return HashMap::new(),
            Err(err) => {
                tracing::warn!(
                    path = %self.root_dir.display(),
                    error = %err,
                    "failed to read persisted sessions directory"
                );
                return HashMap::new();
            }
        };

        let mut loaded = Vec::new();
        for entry_res in entries {
            let Ok(entry) = entry_res else {
                continue;
            };
            let path = entry.path();
            if !is_session_json_name(&path) {
                continue;
            }
            match self.load_file_sync(&path) {
                Ok(sess) => loaded.push(sess),
                Err(err) => {
                    tracing::warn!(path = %path.display(), error = %err, "skipping invalid persisted session snapshot")
                }
            }
        }

        loaded.sort_by(|a, b| {
            b.updated_at
                .cmp(&a.updated_at)
                .then_with(|| b.created_at.cmp(&a.created_at))
        });
        loaded.truncate(MAX_PERSISTED_SESSIONS);
        loaded
            .into_iter()
            .map(|sess| (sess.session_id.clone(), sess))
            .collect()
    }

    fn prune_excess_sync(&self, keep_path: Option<&Path>) {
        let Ok(entries) = std::fs::read_dir(&self.root_dir) else {
            return;
        };
        let mut files: Vec<(SystemTime, PathBuf)> = entries
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                if !is_session_json_name(&path) {
                    return None;
                }
                let meta = std::fs::symlink_metadata(&path).ok()?;
                if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                    return None;
                }
                Some((meta.modified().unwrap_or(SystemTime::UNIX_EPOCH), path))
            })
            .collect();

        if files.len() <= MAX_PERSISTED_SESSIONS {
            return;
        }
        files.sort_by_key(|a| std::cmp::Reverse(a.0));
        for (_, path) in files.into_iter().skip(MAX_PERSISTED_SESSIONS) {
            if keep_path.is_some_and(|keep| keep == path.as_path()) {
                continue;
            }
            let _ = std::fs::remove_file(&path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use animus_core::fs_util::read_permissions_mode;
    use animus_protocol::{AcpProviderKind, Channel, ContextMeter, GenUiMode};
    use chrono::Utc;
    use tempfile::tempdir;

    fn sample_session(session_id: &str, cwd: &str) -> SessionState {
        let now = Utc::now();
        SessionState {
            session_id: session_id.to_string(),
            acp_session_id: None,
            title: Some("kernel-k1".to_string()),
            provider: AcpProviderKind::default(),
            model_tier: None,
            model: None,
            channel: Channel::Stable,
            cwd: cwd.to_string(),
            cwd_explicit: true,
            genui_mode: GenUiMode::StrictGenUi,
            turn: 2,
            ui_emitted: true,
            meter: ContextMeter {
                session_id: session_id.to_string(),
                turn: 2,
                input_tokens: 420,
                output_tokens: 180,
                cache_read_tokens: 90,
                context_window_tokens: 1_000_000,
                rollover_recommended: false,
            },
            consecutive_low_cache_turns: 0,
            rolled_over_from: None,
            handoff_summary: None,
            context_prefix_hash: None,
            messages: Vec::new(),
            created_at: now,
            updated_at: now,
        }
    }

    #[test]
    fn save_and_load_all_enforces_private_modes_and_skips_corrupt_json() {
        let tmp = tempdir().expect("tempdir");
        let store = SessionStore::new(tmp.path()).expect("session store");
        let sess = sample_session("sess-valid", "/tmp/work");
        store.save_sync(&sess).expect("save session");

        let file_path = store.root_dir().join("sess-valid.json");
        #[cfg(unix)]
        {
            assert_eq!(
                read_permissions_mode(store.root_dir()).expect("dir mode"),
                Some(0o700)
            );
            assert_eq!(
                read_permissions_mode(&file_path).expect("file mode"),
                Some(0o600)
            );
        }

        std::fs::write(store.root_dir().join("corrupt.json"), b"{not-valid-json")
            .expect("write corrupt");

        let loaded = store.load_all_sync();
        assert_eq!(loaded.len(), 1);
        let restored = loaded.get("sess-valid").expect("restored session");
        assert_eq!(restored.cwd, "/tmp/work");
        assert!(restored.cwd_explicit);
        assert_eq!(restored.meter.input_tokens, 420);
    }

    #[cfg(unix)]
    #[test]
    fn load_rejects_symlink_escape_fail_closed() {
        use std::os::unix::fs::symlink;

        let tmp = tempdir().expect("tempdir");
        let store = SessionStore::new(tmp.path()).expect("session store");
        let outside = tmp.path().join("outside.json");
        let sess = sample_session("sess-outside", "/tmp/escape");
        std::fs::write(&outside, serde_json::to_vec(&sess).expect("serialize"))
            .expect("write outside");

        let link = store.root_dir().join("sess-outside.json");
        symlink(&outside, &link).expect("create symlink");

        let err = store
            .load_file_sync(&link)
            .expect_err("symlink must be rejected");
        match err {
            DaemonError::Io(io_err) => assert_eq!(io_err.kind(), std::io::ErrorKind::InvalidInput),
            other => panic!("expected InvalidInput, got {other:?}"),
        }

        let loaded = store.load_all_sync();
        assert!(!loaded.contains_key("sess-outside"));
    }

    #[test]
    fn load_rejects_oversized_snapshot_over_4_mib() {
        let tmp = tempdir().expect("tempdir");
        let store = SessionStore::new(tmp.path()).expect("session store");
        let huge_path = store.root_dir().join("sess-huge.json");
        let file = std::fs::File::create(&huge_path).expect("create huge file");
        file.set_len((MAX_SESSION_FILE_BYTES as u64) + 1)
            .expect("set len");

        let err = store
            .load_file_sync(&huge_path)
            .expect_err("oversized snapshot must be rejected");
        match err {
            DaemonError::Io(io_err) => assert_eq!(io_err.kind(), std::io::ErrorKind::InvalidData),
            other => panic!("expected InvalidData, got {other:?}"),
        }

        let loaded = store.load_all_sync();
        assert!(loaded.is_empty());
    }
}
