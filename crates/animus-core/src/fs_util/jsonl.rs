use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use chrono::Utc;
use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::error::CoreError;

use super::permissions::{
    ensure_safe_parent_dir, inspect_regular_file, io_err, verify_open_regular_file,
};
#[cfg(unix)]
use super::FILE_MODE_PRIVATE;
use super::MAX_JSONL_FILE_BYTES;

static TMP_FILE_SEQ: AtomicU64 = AtomicU64::new(1);

pub fn write_private_file(path: &Path, content: &str) -> Result<(), CoreError> {
    write_private_bytes(path, content.as_bytes())
}

pub fn write_private_bytes(path: &Path, bytes: &[u8]) -> Result<(), CoreError> {
    let parent = path.parent().ok_or_else(|| {
        io_err(
            ErrorKind::InvalidInput,
            format!("path '{}' has no parent directory", path.display()),
        )
    })?;
    ensure_safe_parent_dir(parent)?;
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("animus-file");
    let seq = TMP_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(
        ".{file_name}.tmp.{}.{}.{}",
        std::process::id(),
        Utc::now().timestamp_nanos_opt().unwrap_or(0),
        seq
    ));

    #[cfg(unix)]
    let write_res: Result<(), std::io::Error> = (|| {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(FILE_MODE_PRIVATE)
            .open(&tmp_path)?;
        file.set_permissions(fs::Permissions::from_mode(FILE_MODE_PRIVATE))?;
        file.write_all(bytes)?;
        file.sync_all()
    })();
    #[cfg(not(unix))]
    let write_res = fs::write(&tmp_path, bytes);

    if let Err(err) = write_res.and_then(|()| fs::rename(&tmp_path, path)) {
        let _ = fs::remove_file(&tmp_path);
        return Err(CoreError::Io(err));
    }
    Ok(())
}

pub fn append_jsonl_private<T: Serialize>(path: &Path, item: &T) -> Result<(), CoreError> {
    if let Some(parent) = path.parent() {
        ensure_safe_parent_dir(parent)?;
    }
    let existing_meta = inspect_regular_file(path)?;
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

    verify_open_regular_file(path, &file, existing_meta.as_ref())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(FILE_MODE_PRIVATE))?;
    }

    writeln!(file, "{line}")?;
    file.sync_all()?;
    Ok(())
}

pub fn read_jsonl_file<T: DeserializeOwned>(path: &Path) -> Result<Vec<T>, CoreError> {
    let Some(path_meta) = inspect_regular_file(path)? else {
        return Ok(Vec::new());
    };
    let file = fs::File::open(path)?;
    verify_open_regular_file(path, &file, Some(&path_meta))?;

    let limit = (MAX_JSONL_FILE_BYTES as u64).saturating_add(1);
    let mut buf = Vec::new();
    file.take(limit).read_to_end(&mut buf)?;
    if buf.len() > MAX_JSONL_FILE_BYTES {
        return Err(io_err(
            ErrorKind::InvalidData,
            format!(
                "jsonl file '{}' exceeds maximum size of {} bytes",
                path.display(),
                MAX_JSONL_FILE_BYTES
            ),
        ));
    }

    let raw = String::from_utf8(buf).map_err(|err| {
        io_err(
            ErrorKind::InvalidData,
            format!("invalid UTF-8 in '{}': {err}", path.display()),
        )
    })?;

    raw.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| Ok(serde_json::from_str(line)?))
        .collect()
}
