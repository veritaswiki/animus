use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use animus_protocol::normalize_lexical_path;
use chrono::Utc;
use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::error::CoreError;

pub const DIR_MODE_PRIVATE: u32 = 0o700;

pub const FILE_MODE_PRIVATE: u32 = 0o600;

static TMP_FILE_SEQ: AtomicU64 = AtomicU64::new(1);

pub fn ensure_private_dir(dir: &Path) -> Result<(), CoreError> {
    fs::create_dir_all(dir)?;
    set_permissions_mode(dir, DIR_MODE_PRIVATE)
}

pub fn set_dir_mode_0700(path: &Path) -> Result<(), CoreError> {
    set_permissions_mode(path, DIR_MODE_PRIVATE)
}

pub fn set_file_mode_0600(path: &Path) -> Result<(), CoreError> {
    set_permissions_mode(path, FILE_MODE_PRIVATE)
}

pub fn set_permissions_mode(path: &Path, mode: u32) -> Result<(), CoreError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    }
    #[cfg(not(unix))]
    {
        let _ = (path, mode);
    }
    Ok(())
}

pub fn read_permissions_mode(path: &Path) -> Result<Option<u32>, CoreError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let meta = fs::metadata(path)?;
        Ok(Some(meta.permissions().mode() & 0o777))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(None)
    }
}

#[cfg(unix)]
pub fn resolve_owner_uid(path: &Path) -> Result<u32, CoreError> {
    use std::os::unix::fs::MetadataExt;

    if let Ok(meta) = fs::metadata(path) {
        return Ok(meta.uid());
    }
    resolve_process_euid()
}

#[cfg(unix)]
pub fn resolve_process_euid() -> Result<u32, CoreError> {
    let status = fs::read_to_string("/proc/self/status")?;
    parse_euid_from_proc_status(&status).ok_or_else(|| {
        CoreError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "Uid entry missing from /proc/self/status",
        ))
    })
}

#[cfg(unix)]
fn parse_euid_from_proc_status(status: &str) -> Option<u32> {
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("Uid:") {
            let mut fields = rest.split_whitespace();
            let real_uid = fields.next();
            let effective_uid = fields.next().or(real_uid)?;
            return effective_uid.parse::<u32>().ok();
        }
    }
    None
}

pub fn verify_private_file_mode(path: &Path) -> Result<(), CoreError> {
    if let Some(mode) = read_permissions_mode(path)? {
        if mode & 0o077 != 0 {
            return Err(CoreError::PermissionViolation {
                path: path.display().to_string(),
                actual: mode,
                expected: FILE_MODE_PRIVATE,
            });
        }
    }
    Ok(())
}

pub fn write_private_file(path: &Path, content: &str) -> Result<(), CoreError> {
    write_private_bytes(path, content.as_bytes())
}

pub fn write_private_bytes(path: &Path, bytes: &[u8]) -> Result<(), CoreError> {
    let parent = path.parent().ok_or_else(|| {
        CoreError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("path '{}' has no parent directory", path.display()),
        ))
    })?;
    fs::create_dir_all(parent)?;
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("animus-file");
    let seq = TMP_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_name = format!(
        ".{file_name}.tmp.{}.{}.{}",
        std::process::id(),
        Utc::now().timestamp_nanos_opt().unwrap_or(0),
        seq
    );
    let tmp_path = parent.join(tmp_name);

    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;

        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(FILE_MODE_PRIVATE)
            .open(&tmp_path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }

    #[cfg(not(unix))]
    {
        fs::write(&tmp_path, bytes)?;
    }

    set_permissions_mode(&tmp_path, FILE_MODE_PRIVATE)?;
    fs::rename(&tmp_path, path)?;
    Ok(())
}

pub fn append_jsonl_private<T: Serialize>(path: &Path, item: &T) -> Result<(), CoreError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let line = serde_json::to_string(item)?;

    #[cfg(unix)]
    let mut file = {
        use std::os::unix::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .mode(FILE_MODE_PRIVATE)
            .open(path)?
    };
    #[cfg(not(unix))]
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;

    writeln!(file, "{line}")?;
    file.sync_all()?;
    set_permissions_mode(path, FILE_MODE_PRIVATE)?;
    Ok(())
}

pub fn read_jsonl_file<T: DeserializeOwned>(path: &Path) -> Result<Vec<T>, CoreError> {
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

pub fn canonical_or_lexical(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| normalize_lexical_path(path))
}

pub fn sanitize_identifier(raw: &str, fallback: &str) -> String {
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
        fallback.to_string()
    } else {
        clean
    }
}

#[cfg(test)]
mod tests {
    use tempfile::tempdir;

    use super::*;

    #[test]
    fn private_jsonl_enforces_0600_and_roundtrips() {
        let tmp = tempdir().unwrap();
        let path = tmp.path().join("nested/records.jsonl");
        append_jsonl_private(&path, &serde_json::json!({"k": 1})).unwrap();
        append_jsonl_private(&path, &serde_json::json!({"k": 2})).unwrap();

        #[cfg(unix)]
        assert_eq!(read_permissions_mode(&path).unwrap(), Some(0o600));

        let rows: Vec<serde_json::Value> = read_jsonl_file(&path).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["k"], 1);
        assert_eq!(rows[1]["k"], 2);
    }

    #[test]
    fn verify_private_file_mode_rejects_world_readable() {
        let tmp = tempdir().unwrap();
        let path = tmp.path().join("secret.key");
        write_private_bytes(&path, b"secret-bytes").unwrap();
        verify_private_file_mode(&path).expect("0600 must pass");

        #[cfg(unix)]
        {
            set_permissions_mode(&path, 0o644).unwrap();
            let err = verify_private_file_mode(&path).expect_err("0644 must fail");
            assert!(matches!(err, CoreError::PermissionViolation { .. }));
        }
    }

    #[cfg(unix)]
    #[test]
    fn resolve_owner_uid_reads_metadata_and_parses_proc_status_fallback() {
        use std::os::unix::fs::MetadataExt;

        let tmp = tempdir().unwrap();
        let path = tmp.path().join("owner.dat");
        write_private_bytes(&path, b"ok").unwrap();
        let expected = fs::metadata(&path).unwrap().uid();

        assert_eq!(resolve_owner_uid(&path).unwrap(), expected);
        assert_eq!(
            parse_euid_from_proc_status("Name:\tanimus\nUid:\t1000\t1002\t1002\t1002\n"),
            Some(1002)
        );
        assert_eq!(
            parse_euid_from_proc_status("Name:\tanimus\nGid:\t1000\n"),
            None
        );

        if Path::new("/proc/self/status").exists() {
            let missing = tmp.path().join("does-not-exist");
            assert_eq!(resolve_owner_uid(&missing).unwrap(), expected);
        }
    }
}
