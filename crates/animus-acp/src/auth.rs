//! Read-only Antigravity ACP authentication-state inspection and safe fallback binary discovery.
//!
//! Strictly read-only: NEVER opens, reads, or logs the contents of any credential or token file.
//! Only inspects filesystem metadata (file names and non-zero byte lengths).

use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};

/// Maximum recursion depth when scanning `gemini_dir` for real non-empty auth/session artifacts.
const MAX_AUTH_SCAN_DEPTH: usize = 5;

/// Hard upper bound on visited directory entries to prevent runaway walks.
const MAX_AUTH_SCAN_ENTRIES: usize = 2048;

/// Returns standard user and system installation directories searched as a safe fallback
/// when an ACP provider CLI is not on the daemon's minimal `PATH`.
pub fn fallback_binary_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::with_capacity(6);
    if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
        let home_path = PathBuf::from(home);
        dirs.push(home_path.join(".local/bin"));
        dirs.push(home_path.join(".npm-global/bin"));
        dirs.push(home_path.join(".bun/bin"));
        dirs.push(home_path.join(".cargo/bin"));
    }
    dirs.push(PathBuf::from("/opt/homebrew/bin"));
    dirs.push(PathBuf::from("/usr/local/bin"));
    dirs
}

/// Combines `base_path` (typically `PATH`) with [`fallback_binary_dirs`] without duplicates.
pub fn build_effective_search_path(base_path: Option<&OsStr>) -> Option<OsString> {
    let mut paths: Vec<PathBuf> = base_path
        .map(std::env::split_paths)
        .map(Iterator::collect)
        .unwrap_or_default();
    for fallback in fallback_binary_dirs() {
        if !paths.iter().any(|p| p == &fallback) {
            paths.push(fallback);
        }
    }
    if paths.is_empty() {
        return None;
    }
    std::env::join_paths(paths).ok()
}

/// Recursively inspects an isolated `gemini_dir` using metadata only (NEVER reads file contents)
/// and returns `(logged_in, non_empty_file_count)`.
///
/// Empty directories, zero-byte placeholder files, or generic `settings.json` files NEVER mark
/// the channel as logged in. Only real non-empty credential or initialized session-state files
/// (`*oauth*`, `*token*`, `*cred*`, `*account*`, `jetski_state.pbtxt`, or `conversations/*.db`)
/// qualify.
pub fn inspect_gemini_auth_state(gemini_dir: &Path) -> (bool, usize) {
    if !gemini_dir.is_dir() {
        return (false, 0);
    }

    let mut visited = 0usize;
    let mut file_count = 0usize;
    let mut logged_in = false;
    scan_auth_dir(
        gemini_dir,
        None,
        0,
        &mut visited,
        &mut file_count,
        &mut logged_in,
    );
    (logged_in, file_count)
}

fn scan_auth_dir(
    dir: &Path,
    parent_dir_name: Option<&str>,
    depth: usize,
    visited: &mut usize,
    file_count: &mut usize,
    logged_in: &mut bool,
) {
    if depth > MAX_AUTH_SCAN_DEPTH || *visited >= MAX_AUTH_SCAN_ENTRIES {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if *visited >= MAX_AUTH_SCAN_ENTRIES {
            break;
        }
        *visited = visited.saturating_add(1);

        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        // Skip symlinks to prevent traversal cycles or escaping the isolated gemini_dir.
        if file_type.is_symlink() {
            continue;
        }

        let name_lc = entry.file_name().to_string_lossy().to_ascii_lowercase();
        let path = entry.path();
        if file_type.is_dir() {
            scan_auth_dir(
                &path,
                Some(&name_lc),
                depth + 1,
                visited,
                file_count,
                logged_in,
            );
            continue;
        }

        if !file_type.is_file() {
            continue;
        }

        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.len() == 0 {
            continue;
        }

        *file_count = file_count.saturating_add(1);
        if is_real_auth_artifact_name(&name_lc, parent_dir_name) {
            *logged_in = true;
        }
    }
}

fn is_real_auth_artifact_name(file_name_lc: &str, parent_dir_lc: Option<&str>) -> bool {
    if file_name_lc.contains("oauth")
        || file_name_lc.contains("token")
        || file_name_lc.contains("cred")
        || file_name_lc.contains("account")
        || file_name_lc == "jetski_state.pbtxt"
    {
        return true;
    }
    matches!(parent_dir_lc, Some("conversations")) && file_name_lc.ends_with(".db")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_dirs_and_zero_byte_files_never_report_logged_in() {
        let tmp = tempfile::tempdir().unwrap();
        let gemini_dir = tmp.path().join("gemini");
        assert_eq!(inspect_gemini_auth_state(&gemini_dir), (false, 0));

        // Empty directory + empty nested subdirectories (common after failed `agy` startup).
        fs::create_dir_all(gemini_dir.join("antigravity/conversations")).unwrap();
        fs::create_dir_all(gemini_dir.join("tmp")).unwrap();
        assert_eq!(inspect_gemini_auth_state(&gemini_dir), (false, 0));

        // Zero-byte placeholder credential file and generic settings.json must NOT mark logged_in.
        fs::write(gemini_dir.join("oauth_creds.json"), b"").unwrap();
        fs::write(gemini_dir.join("settings.json"), b"{}").unwrap();
        let (logged_in, count) = inspect_gemini_auth_state(&gemini_dir);
        assert!(!logged_in);
        assert_eq!(count, 1);
    }

    #[test]
    fn real_non_empty_auth_or_session_artifacts_report_logged_in() {
        // 1. Nested non-empty `oauth_creds.json`
        let tmp1 = tempfile::tempdir().unwrap();
        let g1 = tmp1.path().join("gemini");
        fs::create_dir_all(g1.join("antigravity")).unwrap();
        fs::write(g1.join("antigravity/oauth_creds.json"), b"{\"ok\":true}").unwrap();
        assert_eq!(inspect_gemini_auth_state(&g1), (true, 1));

        // 2. Non-empty `jetski_state.pbtxt`
        let tmp2 = tempfile::tempdir().unwrap();
        let g2 = tmp2.path().join("gemini");
        fs::create_dir_all(&g2).unwrap();
        fs::write(g2.join("jetski_state.pbtxt"), b"state: 1\n").unwrap();
        assert_eq!(inspect_gemini_auth_state(&g2), (true, 1));

        // 3. Initialized `conversations/*.db` (macOS Antigravity session store)
        let tmp3 = tempfile::tempdir().unwrap();
        let g3 = tmp3.path().join("gemini");
        fs::create_dir_all(g3.join("antigravity/conversations")).unwrap();
        fs::write(
            g3.join("antigravity/conversations/main.db"),
            b"SQLite format 3\0",
        )
        .unwrap();
        assert_eq!(inspect_gemini_auth_state(&g3), (true, 1));
    }

    #[test]
    fn fallback_binary_dirs_contains_standard_locations() {
        let dirs = fallback_binary_dirs();
        assert!(dirs.contains(&PathBuf::from("/opt/homebrew/bin")));
        assert!(dirs.contains(&PathBuf::from("/usr/local/bin")));
    }
}
