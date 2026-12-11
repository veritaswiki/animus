use std::fs;
use std::io::{ErrorKind, Read};
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path};

use crate::error::DaemonError;

use super::StoredArtifactMeta;

pub(super) const MAX_ARTIFACT_ID_LEN: usize = 128;
pub(super) const MAX_ARTIFACT_META_BYTES: usize = 64 * 1024;
pub(super) const MAX_ARTIFACT_DATA_BYTES: usize = 4 * 1024 * 1024;

pub(super) fn validate_artifact_id(id: &str) -> Result<(), DaemonError> {
    let valid = !id.is_empty()
        && id.len() <= MAX_ARTIFACT_ID_LEN
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if !valid {
        return Err(DaemonError::BadRequest(format!(
            "invalid artifact id '{id}'"
        )));
    }
    Ok(())
}

pub(super) fn validate_artifact_meta(
    id: &str,
    meta: &StoredArtifactMeta,
) -> Result<(), DaemonError> {
    if meta.ui_artifact_id != id {
        return Err(DaemonError::SecurityViolation(format!(
            "artifact metadata id mismatch for '{id}'"
        )));
    }
    let filename = &meta.filename;
    let is_expected = *filename == format!("{id}.html") || *filename == format!("{id}.json");
    let path = Path::new(filename);
    let is_single_normal = matches!(
        path.components().collect::<Vec<_>>().as_slice(),
        [Component::Normal(_)]
    );
    if !is_expected
        || !is_single_normal
        || filename.contains(['/', '\\'])
        || filename.contains("..")
        || path.is_absolute()
    {
        return Err(DaemonError::SecurityViolation(format!(
            "unsafe artifact filename '{filename}' for '{id}'"
        )));
    }
    Ok(())
}

pub(super) fn read_bounded_regular_file(
    path: &Path,
    max_bytes: usize,
    label: &str,
) -> Result<Vec<u8>, DaemonError> {
    let lmeta = fs::symlink_metadata(path).map_err(|err| {
        if err.kind() == ErrorKind::NotFound {
            DaemonError::NotFound(format!("{label} not found"))
        } else {
            DaemonError::Io(err)
        }
    })?;
    let not_regular = || DaemonError::SecurityViolation(format!("{label} is not a regular file"));
    if !lmeta.file_type().is_file() {
        return Err(not_regular());
    }
    let file = fs::File::open(path)?;
    let fmeta = file.metadata()?;
    if !fmeta.file_type().is_file() {
        return Err(not_regular());
    }
    #[cfg(unix)]
    if lmeta.dev() != fmeta.dev() || lmeta.ino() != fmeta.ino() {
        return Err(DaemonError::SecurityViolation(format!(
            "{label} changed during open"
        )));
    }
    let mut buf = Vec::new();
    file.take((max_bytes as u64).saturating_add(1))
        .read_to_end(&mut buf)?;
    if buf.len() > max_bytes {
        return Err(DaemonError::SecurityViolation(format!(
            "{label} exceeds maximum size of {max_bytes} bytes"
        )));
    }
    Ok(buf)
}
