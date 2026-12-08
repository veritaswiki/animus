use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::fs_util::write_private_file;

const MAX_IMPOSSIBLE_FILE_BYTES: usize = 512 * 1024;

fn read_bounded_impossible_file(path: &Path) -> Result<Option<String>, CoreError> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(CoreError::Io(err)),
    };
    if !meta.file_type().is_file() {
        return Err(CoreError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("refusing to read non-regular file '{}'", path.display()),
        )));
    }
    let file = fs::File::open(path)?;
    let mut buf = Vec::new();
    file.take((MAX_IMPOSSIBLE_FILE_BYTES as u64) + 1)
        .read_to_end(&mut buf)?;
    if buf.len() > MAX_IMPOSSIBLE_FILE_BYTES {
        return Err(CoreError::Io(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "IMPOSSIBLE.md '{}' exceeds maximum size of {MAX_IMPOSSIBLE_FILE_BYTES} bytes",
                path.display()
            ),
        )));
    }
    let raw = String::from_utf8(buf)
        .map_err(|err| CoreError::Io(io::Error::new(io::ErrorKind::InvalidData, err)))?;
    Ok(Some(raw))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImpossibleStatus {
    StillImpossible,
    NewlySolvable,
    CrutchRemoved,
}

impl ImpossibleStatus {
    fn as_tag(self) -> &'static str {
        match self {
            Self::StillImpossible => "still_impossible",
            Self::NewlySolvable => "newly_solvable",
            Self::CrutchRemoved => "crutch_removed",
        }
    }

    fn parse_tag(raw: &str) -> Self {
        match raw.trim() {
            "newly_solvable" => Self::NewlySolvable,
            "crutch_removed" => Self::CrutchRemoved,
            _ => Self::StillImpossible,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImpossibleEntry {
    pub id: String,
    pub title: String,
    pub model_baseline: String,
    pub failure_symptom: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crutch_asset_path: Option<String>,
    pub status: ImpossibleStatus,
    pub last_checked_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct ImpossibleRegistry {
    path: PathBuf,
    entries: Vec<ImpossibleEntry>,
}

impl ImpossibleRegistry {
    pub fn load(path: impl AsRef<Path>) -> Result<Self, CoreError> {
        let path = path.as_ref().to_path_buf();
        let entries = match read_bounded_impossible_file(&path)? {
            Some(raw) => parse_impossible_markdown(&raw),
            None => Vec::new(),
        };
        Ok(Self { path, entries })
    }

    pub fn upsert(&mut self, entry: ImpossibleEntry) -> Result<(), CoreError> {
        if let Some(existing) = self.entries.iter_mut().find(|e| e.id == entry.id) {
            *existing = entry;
        } else {
            self.entries.push(entry);
        }
        self.save()
    }

    pub fn mark_solvable(
        &mut self,
        id: &str,
        new_model: impl Into<String>,
    ) -> Result<Option<String>, CoreError> {
        let entry = self
            .entries
            .iter_mut()
            .find(|e| e.id == id)
            .ok_or_else(|| CoreError::ProposalNotFound(format!("IMPOSSIBLE entry '{id}'")))?;
        entry.status = ImpossibleStatus::NewlySolvable;
        entry.model_baseline = new_model.into();
        entry.last_checked_at = Utc::now();
        let crutch = entry.crutch_asset_path.clone();
        self.save()?;
        Ok(crutch)
    }

    pub fn mark_crutch_removed(&mut self, id: &str) -> Result<(), CoreError> {
        let entry = self
            .entries
            .iter_mut()
            .find(|e| e.id == id)
            .ok_or_else(|| CoreError::ProposalNotFound(format!("IMPOSSIBLE entry '{id}'")))?;
        entry.status = ImpossibleStatus::CrutchRemoved;
        entry.last_checked_at = Utc::now();
        self.save()
    }

    pub fn crutch_removal_candidates(&self) -> Vec<&ImpossibleEntry> {
        self.entries
            .iter()
            .filter(|e| {
                e.status == ImpossibleStatus::NewlySolvable && e.crutch_asset_path.is_some()
            })
            .collect()
    }

    pub fn entries(&self) -> &[ImpossibleEntry] {
        &self.entries
    }

    pub fn save(&self) -> Result<(), CoreError> {
        let md = render_impossible_markdown(&self.entries);
        write_private_file(&self.path, &md)
    }
}

fn render_impossible_markdown(entries: &[ImpossibleEntry]) -> String {
    let mut out = String::from(
        "# IMPOSSIBLE.md — Capability Boundary Regression Checklist\n\n\
         > Re-test after every base model upgrade. When an item flips to `newly_solvable`, prune its associated harness crutch.\n\n\
         | ID | Title | Model Baseline | Status | Crutch Asset | Last Checked | Failure Symptom |\n\
         |---|---|---|---|---|---|---|\n",
    );
    for e in entries {
        let crutch = e.crutch_asset_path.as_deref().unwrap_or("-");
        out.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {} |\n",
            escape_cell(&e.id),
            escape_cell(&e.title),
            escape_cell(&e.model_baseline),
            e.status.as_tag(),
            escape_cell(crutch),
            e.last_checked_at.to_rfc3339(),
            escape_cell(&e.failure_symptom),
        ));
    }
    out
}

fn parse_impossible_markdown(raw: &str) -> Vec<ImpossibleEntry> {
    let mut entries = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('|') || trimmed.starts_with("| ID ") || trimmed.starts_with("|---")
        {
            continue;
        }
        let cols: Vec<&str> = trimmed
            .trim_matches('|')
            .split('|')
            .map(str::trim)
            .collect();
        if cols.len() < 7 {
            continue;
        }
        let crutch = if cols[4] == "-" || cols[4].is_empty() {
            None
        } else {
            Some(cols[4].to_string())
        };
        let last_checked_at = DateTime::parse_from_rfc3339(cols[5])
            .map(|dt| dt.with_timezone(&Utc))
            .unwrap_or_else(|_| Utc::now());
        entries.push(ImpossibleEntry {
            id: cols[0].to_string(),
            title: cols[1].to_string(),
            model_baseline: cols[2].to_string(),
            status: ImpossibleStatus::parse_tag(cols[3]),
            crutch_asset_path: crutch,
            last_checked_at,
            failure_symptom: cols[6].to_string(),
        });
    }
    entries
}

fn escape_cell(raw: &str) -> String {
    raw.replace('|', "/").replace('\n', " ")
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io;

    use tempfile::tempdir;

    use super::{ImpossibleRegistry, MAX_IMPOSSIBLE_FILE_BYTES};
    use crate::error::CoreError;

    #[test]
    fn rejects_oversized_impossible_file() {
        let tmp = tempdir().unwrap();
        let path = tmp.path().join("IMPOSSIBLE.md");
        fs::write(&path, vec![b'x'; MAX_IMPOSSIBLE_FILE_BYTES + 1]).unwrap();

        match ImpossibleRegistry::load(&path) {
            Err(CoreError::Io(err)) => assert_eq!(err.kind(), io::ErrorKind::InvalidData),
            other => panic!("expected InvalidData Io error, got {other:?}"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_impossible_file() {
        use std::os::unix::fs::symlink;

        let tmp = tempdir().unwrap();
        let target = tmp.path().join("target.md");
        fs::write(&target, "# target\n").unwrap();
        let link = tmp.path().join("IMPOSSIBLE.md");
        symlink(&target, &link).unwrap();

        match ImpossibleRegistry::load(&link) {
            Err(CoreError::Io(err)) => assert_eq!(err.kind(), io::ErrorKind::InvalidInput),
            other => panic!("expected InvalidInput Io error, got {other:?}"),
        }
    }
}
