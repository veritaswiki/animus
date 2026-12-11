use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

use crate::error::ProtocolError;

pub fn expand_tilde(raw: &str, home_dir: &Path) -> PathBuf {
    let trimmed = raw.trim();
    if trimmed == "~" {
        return home_dir.to_path_buf();
    }
    if let Some(rest) = trimmed.strip_prefix("~/") {
        return home_dir.join(rest);
    }
    PathBuf::from(trimmed)
}

pub fn normalize_lexical_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => match out.components().next_back() {
                Some(Component::Normal(_)) => {
                    out.pop();
                }
                Some(Component::RootDir | Component::Prefix(_)) => {}
                Some(Component::ParentDir | Component::CurDir) | None => {
                    out.push(Component::ParentDir);
                }
            },
            other => out.push(other.as_os_str()),
        }
    }
    out
}

pub fn canonicalize_existing_ancestor(path: &Path) -> PathBuf {
    let normalized = normalize_lexical_path(path);
    let mut suffix: Vec<OsString> = Vec::new();
    let mut cursor = normalized.as_path();
    loop {
        if let Ok(mut out) = std::fs::canonicalize(cursor) {
            for part in suffix.into_iter().rev() {
                out.push(part);
            }
            return out;
        }
        match (cursor.file_name(), cursor.parent()) {
            (Some(name), Some(parent)) => {
                suffix.push(name.to_os_string());
                cursor = parent;
            }
            _ => return normalized,
        }
    }
}

pub fn ensure_path_outside_repo(
    candidate: &Path,
    repo_root_guard: Option<&Path>,
) -> Result<(), ProtocolError> {
    let abs_candidate = resolve_absolute_lexical(candidate);
    let resolved_candidate = canonicalize_existing_ancestor(&abs_candidate);

    if let Some(repo_root) = repo_root_guard {
        let abs_repo = resolve_absolute_lexical(repo_root);
        let resolved_repo = canonicalize_existing_ancestor(&abs_repo);
        if resolved_candidate.starts_with(&resolved_repo) || abs_candidate.starts_with(&abs_repo) {
            return Err(repo_violation(candidate));
        }
    }

    for check_path in [&abs_candidate, &resolved_candidate] {
        let mut cursor = Some(check_path.as_path());
        while let Some(dir) = cursor {
            if dir.join(".git").exists() {
                return Err(repo_violation(candidate));
            }
            cursor = dir.parent();
        }
    }

    Ok(())
}

fn resolve_absolute_lexical(path: &Path) -> PathBuf {
    if path.is_absolute() {
        normalize_lexical_path(path)
    } else if let Ok(cwd) = std::env::current_dir() {
        normalize_lexical_path(&cwd.join(path))
    } else {
        normalize_lexical_path(path)
    }
}

fn repo_violation(candidate: &Path) -> ProtocolError {
    ProtocolError::ConfigValidation(format!(
        "profile path '{}' must reside outside any git repository",
        candidate.display()
    ))
}
