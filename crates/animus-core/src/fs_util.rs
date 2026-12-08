use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use animus_protocol::normalize_lexical_path;
use chrono::Utc;
use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::error::CoreError;

pub const DIR_MODE_PRIVATE: u32 = 0o700;

pub const FILE_MODE_PRIVATE: u32 = 0o600;

pub const MAX_JSONL_FILE_BYTES: usize = 16 * 1024 * 1024;

static TMP_FILE_SEQ: AtomicU64 = AtomicU64::new(1);

fn reject_symlink_path(path: &Path) -> Result<(), CoreError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(CoreError::Io(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!("refusing symlink path '{}'", path.display()),
                )));
            }
            Ok(())
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(CoreError::Io(err)),
    }
}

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
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        return Err(CoreError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("refusing symlink path '{}'", path.display()),
        )));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        Ok(Some(meta.permissions().mode() & 0o777))
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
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
    if !parent.as_os_str().is_empty() {
        reject_symlink_path(parent)?;
        fs::create_dir_all(parent)?;
    }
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
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(FILE_MODE_PRIVATE)
            .open(&tmp_path)?;
        file.set_permissions(fs::Permissions::from_mode(FILE_MODE_PRIVATE))?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }

    #[cfg(not(unix))]
    {
        fs::write(&tmp_path, bytes)?;
    }

    fs::rename(&tmp_path, path)?;
    Ok(())
}

pub fn append_jsonl_private<T: Serialize>(path: &Path, item: &T) -> Result<(), CoreError> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            reject_symlink_path(parent)?;
            fs::create_dir_all(parent)?;
        }
    }
    reject_symlink_path(path)?;
    let existing_meta = match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                return Err(CoreError::Io(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!("refusing non-regular file path '{}'", path.display()),
                )));
            }
            Some(meta)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => return Err(CoreError::Io(err)),
    };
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

    let handle_meta = file.metadata()?;
    if !handle_meta.file_type().is_file() {
        return Err(CoreError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("refusing non-regular file handle '{}'", path.display()),
        )));
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        if let Some(prev) = existing_meta {
            if prev.dev() != handle_meta.dev() || prev.ino() != handle_meta.ino() {
                return Err(CoreError::Io(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!("file identity changed during open for '{}'", path.display()),
                )));
            }
        }
        file.set_permissions(fs::Permissions::from_mode(FILE_MODE_PRIVATE))?;
    }
    #[cfg(not(unix))]
    {
        let _ = existing_meta;
    }

    writeln!(file, "{line}")?;
    file.sync_all()?;
    Ok(())
}

pub fn read_jsonl_file<T: DeserializeOwned>(path: &Path) -> Result<Vec<T>, CoreError> {
    let path_meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(CoreError::Io(err)),
    };
    if path_meta.file_type().is_symlink() || !path_meta.file_type().is_file() {
        return Err(CoreError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("refusing symlink or non-regular file '{}'", path.display()),
        )));
    }

    let file = fs::File::open(path)?;
    let handle_meta = file.metadata()?;
    if !handle_meta.file_type().is_file() {
        return Err(CoreError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("refusing non-regular file handle '{}'", path.display()),
        )));
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if path_meta.dev() != handle_meta.dev() || path_meta.ino() != handle_meta.ino() {
            return Err(CoreError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("file identity changed during open for '{}'", path.display()),
            )));
        }
    }

    let limit = (MAX_JSONL_FILE_BYTES as u64).saturating_add(1);
    let mut buf = Vec::new();
    file.take(limit).read_to_end(&mut buf)?;
    if buf.len() > MAX_JSONL_FILE_BYTES {
        return Err(CoreError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "jsonl file '{}' exceeds maximum size of {} bytes",
                path.display(),
                MAX_JSONL_FILE_BYTES
            ),
        )));
    }

    let raw = String::from_utf8(buf).map_err(|err| {
        CoreError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("invalid UTF-8 in '{}': {err}", path.display()),
        ))
    })?;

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

    #[test]
    fn read_jsonl_file_rejects_oversized_file() {
        let tmp = tempdir().unwrap();
        let path = tmp.path().join("oversized.jsonl");
        let file = fs::File::create(&path).unwrap();
        file.set_len((MAX_JSONL_FILE_BYTES as u64) + 1).unwrap();

        let err = read_jsonl_file::<serde_json::Value>(&path)
            .expect_err("oversized JSONL file must fail");
        match err {
            CoreError::Io(io_err) => assert_eq!(io_err.kind(), std::io::ErrorKind::InvalidData),
            other => panic!("expected CoreError::Io(InvalidData), got {other:?}"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn symlink_paths_are_rejected_across_read_append_and_verify() {
        use std::os::unix::fs::symlink;

        let tmp = tempdir().unwrap();
        let target = tmp.path().join("target.jsonl");
        write_private_bytes(&target, b"{\"k\":1}\n").unwrap();
        let link = tmp.path().join("link.jsonl");
        symlink(&target, &link).unwrap();

        let read_err = read_jsonl_file::<serde_json::Value>(&link)
            .expect_err("read_jsonl_file must reject symlink");
        match read_err {
            CoreError::Io(io_err) => assert_eq!(io_err.kind(), std::io::ErrorKind::InvalidInput),
            other => panic!("expected CoreError::Io(InvalidInput), got {other:?}"),
        }

        let append_err = append_jsonl_private(&link, &serde_json::json!({"k": 2}))
            .expect_err("append_jsonl_private must reject symlink");
        match append_err {
            CoreError::Io(io_err) => assert_eq!(io_err.kind(), std::io::ErrorKind::InvalidInput),
            other => panic!("expected CoreError::Io(InvalidInput), got {other:?}"),
        }

        let verify_err = verify_private_file_mode(&link)
            .expect_err("verify_private_file_mode must reject symlink");
        match verify_err {
            CoreError::Io(io_err) => assert_eq!(io_err.kind(), std::io::ErrorKind::InvalidInput),
            other => panic!("expected CoreError::Io(InvalidInput), got {other:?}"),
        }

        let real_dir = tmp.path().join("real_dir");
        fs::create_dir_all(&real_dir).unwrap();
        let link_dir = tmp.path().join("link_dir");
        symlink(&real_dir, &link_dir).unwrap();
        let write_err = write_private_bytes(&link_dir.join("out.txt"), b"data")
            .expect_err("write_private_bytes must reject symlink parent");
        match write_err {
            CoreError::Io(io_err) => assert_eq!(io_err.kind(), std::io::ErrorKind::InvalidInput),
            other => panic!("expected CoreError::Io(InvalidInput), got {other:?}"),
        }
    }
}
