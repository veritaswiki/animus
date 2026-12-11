use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use crate::error::CoreError;

use super::{DIR_MODE_PRIVATE, FILE_MODE_PRIVATE};

pub(super) fn io_err(kind: ErrorKind, msg: impl Into<String>) -> CoreError {
    CoreError::Io(std::io::Error::new(kind, msg.into()))
}

pub(super) fn reject_symlink_path(path: &Path) -> Result<(), CoreError> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err(io_err(
            ErrorKind::InvalidInput,
            format!("refusing symlink path '{}'", path.display()),
        )),
        Ok(_) => Ok(()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(CoreError::Io(err)),
    }
}

pub(super) fn ensure_safe_parent_dir(parent: &Path) -> Result<(), CoreError> {
    if !parent.as_os_str().is_empty() {
        reject_symlink_path(parent)?;
        fs::create_dir_all(parent)?;
    }
    Ok(())
}

pub(super) fn inspect_regular_file(path: &Path) -> Result<Option<fs::Metadata>, CoreError> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() || !meta.file_type().is_file() => Err(io_err(
            ErrorKind::InvalidInput,
            format!("refusing non-regular file path '{}'", path.display()),
        )),
        Ok(meta) => Ok(Some(meta)),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(CoreError::Io(err)),
    }
}

pub(super) fn verify_open_regular_file(
    path: &Path,
    file: &fs::File,
    expected_meta: Option<&fs::Metadata>,
) -> Result<(), CoreError> {
    let handle_meta = file.metadata()?;
    if !handle_meta.file_type().is_file() {
        return Err(io_err(
            ErrorKind::InvalidInput,
            format!("refusing non-regular file handle '{}'", path.display()),
        ));
    }
    #[cfg(unix)]
    if let Some(prev) = expected_meta {
        use std::os::unix::fs::MetadataExt;
        if prev.dev() != handle_meta.dev() || prev.ino() != handle_meta.ino() {
            return Err(io_err(
                ErrorKind::InvalidInput,
                format!("file identity changed during open for '{}'", path.display()),
            ));
        }
    }
    #[cfg(not(unix))]
    let _ = expected_meta;
    Ok(())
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
    let _ = (path, mode);
    Ok(())
}

pub fn read_permissions_mode(path: &Path) -> Result<Option<u32>, CoreError> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        return Err(io_err(
            ErrorKind::InvalidInput,
            format!("refusing symlink path '{}'", path.display()),
        ));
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
        io_err(
            ErrorKind::NotFound,
            "Uid entry missing from /proc/self/status",
        )
    })
}

#[cfg(unix)]
pub(super) fn parse_euid_from_proc_status(status: &str) -> Option<u32> {
    status.lines().find_map(|line| {
        let mut fields = line.strip_prefix("Uid:")?.split_whitespace();
        let real_uid = fields.next();
        fields.next().or(real_uid)?.parse::<u32>().ok()
    })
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
