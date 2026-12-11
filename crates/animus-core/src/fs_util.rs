#[cfg(test)]
mod fs_util_test;
mod jsonl;
mod permissions;

use std::fs;
use std::path::{Path, PathBuf};

use animus_protocol::normalize_lexical_path;

pub use jsonl::{append_jsonl_private, read_jsonl_file, write_private_bytes, write_private_file};
pub use permissions::{
    ensure_private_dir, read_permissions_mode, set_dir_mode_0700, set_file_mode_0600,
    set_permissions_mode, verify_private_file_mode,
};
#[cfg(unix)]
pub use permissions::{resolve_owner_uid, resolve_process_euid};

pub const DIR_MODE_PRIVATE: u32 = 0o700;
pub const FILE_MODE_PRIVATE: u32 = 0o600;
pub const MAX_JSONL_FILE_BYTES: usize = 16 * 1024 * 1024;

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
