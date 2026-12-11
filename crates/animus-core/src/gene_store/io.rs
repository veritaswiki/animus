use std::fs;
use std::io::{ErrorKind, Read};
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

use crate::error::CoreError;

pub(super) const MAX_GENE_BLOB_BYTES: usize = 16 * 1024 * 1024;
pub(super) const MAX_GENE_MANIFEST_BYTES: usize = 4 * 1024 * 1024;
pub(super) const MAX_HEAD_REF_BYTES: usize = 256;

pub(super) fn invalid_data(message: String) -> CoreError {
    CoreError::Io(std::io::Error::new(ErrorKind::InvalidData, message))
}

pub(super) fn read_regular_file_optional(
    path: &Path,
    max_bytes: usize,
    label: &str,
) -> Result<Option<Vec<u8>>, CoreError> {
    let not_reg = || {
        invalid_data(format!(
            "{label} at '{}' must be a regular file",
            path.display()
        ))
    };
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(CoreError::Io(e)),
    };
    if !meta.file_type().is_file() {
        return Err(not_reg());
    }
    let file = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(CoreError::Io(e)),
    };
    let handle = file.metadata()?;
    #[cfg(unix)]
    let same = meta.dev() == handle.dev() && meta.ino() == handle.ino();
    #[cfg(not(unix))]
    let same = true;
    if !handle.file_type().is_file() || !same {
        return Err(not_reg());
    }
    let mut buf = Vec::new();
    file.take((max_bytes as u64).saturating_add(1))
        .read_to_end(&mut buf)?;
    if buf.len() > max_bytes {
        return Err(invalid_data(format!(
            "{label} at '{}' exceeds {max_bytes} byte limit",
            path.display()
        )));
    }
    Ok(Some(buf))
}

pub(super) fn read_regular_string_optional(
    path: &Path,
    max_bytes: usize,
    label: &str,
) -> Result<Option<String>, CoreError> {
    read_regular_file_optional(path, max_bytes, label)?
        .map(|b| {
            String::from_utf8(b).map_err(|e| {
                invalid_data(format!(
                    "{label} at '{}' is not valid UTF-8: {e}",
                    path.display()
                ))
            })
        })
        .transpose()
}

pub(super) fn ensure_materialization_root(dest_root: &Path) -> Result<(), CoreError> {
    match fs::symlink_metadata(dest_root) {
        Ok(meta) if meta.file_type().is_dir() => Ok(()),
        Ok(_) => Err(invalid_data(format!(
            "materialization root '{}' must be a directory",
            dest_root.display()
        ))),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(fs::create_dir_all(dest_root)?),
        Err(err) => Err(CoreError::Io(err)),
    }
}

pub(super) fn ensure_safe_materialization_path(
    dest_root: &Path,
    rel_path: &Path,
) -> Result<PathBuf, CoreError> {
    let mut current = dest_root.to_path_buf();
    let mut iter = rel_path.components().peekable();
    while let Some(component) = iter.next() {
        let Component::Normal(part) = component else {
            return Err(invalid_data(format!(
                "materialization path '{}' contains non-normal component",
                rel_path.display()
            )));
        };
        current.push(part);
        let is_last = iter.peek().is_none();
        if let Some(meta) = match fs::symlink_metadata(&current) {
            Ok(m) => Some(m),
            Err(e) if e.kind() == ErrorKind::NotFound => None,
            Err(e) => return Err(CoreError::Io(e)),
        } {
            let ft = meta.file_type();
            let reason = if ft.is_symlink() {
                Some("refusing to traverse or overwrite symlink at")
            } else if !is_last && !ft.is_dir() {
                Some("intermediate materialization path is not a directory:")
            } else if is_last && !ft.is_file() {
                Some("target materialization path is not a regular file:")
            } else {
                None
            };
            if let Some(msg) = reason {
                return Err(invalid_data(format!("{msg} '{}'", current.display())));
            }
        }
    }
    Ok(current)
}
