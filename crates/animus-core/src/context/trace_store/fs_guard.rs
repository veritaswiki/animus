#![forbid(unsafe_code)]

use std::fs;
use std::io;
use std::path::Path;

use crate::error::CoreError;
use crate::fs_util::{set_permissions_mode, DIR_MODE_PRIVATE};

fn verify_entry_kind(path: &Path, expect_dir: bool) -> Result<bool, CoreError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            let ft = meta.file_type();
            let valid = if expect_dir {
                ft.is_dir()
            } else {
                ft.is_file()
            };
            if ft.is_symlink() || !valid {
                let msg = if expect_dir {
                    format!(
                        "trace directory '{}' must be a real directory, not a symlink or non-directory",
                        path.display()
                    )
                } else {
                    format!(
                        "trace file '{}' must be a regular file, not a symlink or non-regular file",
                        path.display()
                    )
                };
                return Err(CoreError::Io(io::Error::new(
                    io::ErrorKind::InvalidData,
                    msg,
                )));
            }
            Ok(true)
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(CoreError::Io(err)),
    }
}

pub(super) fn verify_real_dir_if_exists(path: &Path) -> Result<bool, CoreError> {
    verify_entry_kind(path, true)
}

pub(super) fn verify_regular_file_if_exists(path: &Path) -> Result<bool, CoreError> {
    verify_entry_kind(path, false)
}

pub(super) fn ensure_real_private_dir(path: &Path, create_parents: bool) -> Result<(), CoreError> {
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
