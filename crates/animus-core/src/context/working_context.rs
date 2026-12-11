#![forbid(unsafe_code)]

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::fs_util::{ensure_private_dir, write_private_file};

pub const MAX_WORKING_CONTEXT_BYTES: u64 = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkingContext {
    pub session_id: String,
    pub goal: String,
    #[serde(default)]
    pub verified_facts: Vec<String>,
    #[serde(default)]
    pub active_decisions: Vec<String>,
    #[serde(default)]
    pub open_questions: Vec<String>,
    #[serde(default)]
    pub next_steps: Vec<String>,
    #[serde(default)]
    pub active_artifacts: Vec<String>,
    pub updated_at: DateTime<Utc>,
}

impl WorkingContext {
    pub fn file_path(workspace_dir: impl AsRef<Path>) -> PathBuf {
        workspace_dir
            .as_ref()
            .join(".animus")
            .join("working_context.md")
    }

    pub fn render_markdown(&self) -> String {
        let mut out = format!(
            "# Working Context\n\n- **Session**: `{}`\n- **Updated**: `{}`\n\n## Goal\n{}\n\n",
            self.session_id,
            self.updated_at.to_rfc3339(),
            self.goal.trim()
        );
        push_list_section(&mut out, "Verified Facts", &self.verified_facts);
        push_list_section(&mut out, "Active Decisions", &self.active_decisions);
        push_list_section(&mut out, "Open Questions", &self.open_questions);
        push_list_section(&mut out, "Next Steps", &self.next_steps);
        push_list_section(&mut out, "Active Artifacts", &self.active_artifacts);
        out
    }

    pub fn save_to_workspace(&self, workspace_dir: impl AsRef<Path>) -> Result<PathBuf, CoreError> {
        let path = Self::file_path(workspace_dir);
        reject_symlink_path(&path)?;
        if let Some(parent) = path.parent() {
            reject_symlink_path(parent)?;
            ensure_private_dir(parent)?;
        }
        write_private_file(&path, &self.render_markdown())?;
        Ok(path)
    }

    pub fn read_raw(workspace_dir: impl AsRef<Path>) -> Result<Option<String>, CoreError> {
        let path = Self::file_path(workspace_dir);
        if let Some(parent) = path.parent() {
            reject_symlink_path(parent)?;
        }
        read_regular_file_bounded(&path, MAX_WORKING_CONTEXT_BYTES)
    }
}

fn invalid_data(msg: String) -> CoreError {
    CoreError::Io(io::Error::new(io::ErrorKind::InvalidData, msg))
}

fn reject_symlink_path(path: &Path) -> Result<(), CoreError> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err(invalid_data(format!(
            "refusing to follow symlink path '{}'",
            path.display()
        ))),
        Ok(_) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(CoreError::Io(err)),
    }
}

fn read_regular_file_bounded(path: &Path, max_bytes: u64) -> Result<Option<String>, CoreError> {
    let link_meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(CoreError::Io(err)),
    };
    if link_meta.file_type().is_symlink() || !link_meta.file_type().is_file() {
        return Err(invalid_data(format!(
            "refusing to read non-regular path '{}'",
            path.display()
        )));
    }
    let file = fs::File::open(path)?;
    let file_meta = file.metadata()?;
    if !file_meta.is_file() {
        return Err(invalid_data(format!(
            "opened handle is not a regular file '{}'",
            path.display()
        )));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if file_meta.dev() != link_meta.dev() || file_meta.ino() != link_meta.ino() {
            return Err(invalid_data(format!(
                "file identity changed during open '{}'",
                path.display()
            )));
        }
    }
    let mut buf = Vec::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut buf)?;
    if (buf.len() as u64) > max_bytes {
        return Err(invalid_data(format!(
            "file '{}' exceeds maximum size of {} bytes",
            path.display(),
            max_bytes
        )));
    }
    String::from_utf8(buf).map(Some).map_err(|err| {
        invalid_data(format!(
            "file '{}' is not valid UTF-8: {err}",
            path.display()
        ))
    })
}

fn push_list_section(out: &mut String, heading: &str, items: &[String]) {
    out.push_str(&format!("## {heading}\n"));
    if items.is_empty() {
        out.push_str("- (none)\n\n");
    } else {
        for item in items {
            out.push_str(&format!("- {}\n", item.trim()));
        }
        out.push('\n');
    }
}
