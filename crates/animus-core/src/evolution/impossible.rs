use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::fs_util::write_private_file;

/// Status of an entry in `IMPOSSIBLE.md`.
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

/// Single capability-boundary regression entry tracked in `IMPOSSIBLE.md`.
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

/// Manages `IMPOSSIBLE.md` (Addy Osmani capability-boundary regression list) so obsolete harness
/// crutches are identified and pruned whenever base models improve.
#[derive(Debug, Clone)]
pub struct ImpossibleRegistry {
    path: PathBuf,
    entries: Vec<ImpossibleEntry>,
}

impl ImpossibleRegistry {
    /// Loads `IMPOSSIBLE.md` from disk if present, or starts an empty registry bound to `path`.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, CoreError> {
        let path = path.as_ref().to_path_buf();
        let entries = if path.exists() {
            let raw = fs::read_to_string(&path)?;
            parse_impossible_markdown(&raw)
        } else {
            Vec::new()
        };
        Ok(Self { path, entries })
    }

    /// Adds or replaces an entry by ID and persists `IMPOSSIBLE.md`.
    pub fn upsert(&mut self, entry: ImpossibleEntry) -> Result<(), CoreError> {
        if let Some(existing) = self.entries.iter_mut().find(|e| e.id == entry.id) {
            *existing = entry;
        } else {
            self.entries.push(entry);
        }
        self.save()
    }

    /// Marks a previously impossible boundary task as solvable under `new_model`, flagging any
    /// associated harness crutch as a safe-deletion candidate.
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

    /// Records that the associated crutch asset has been safely pruned.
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

    /// Lists entries now solvable by newer models whose harness crutches can be pruned.
    pub fn crutch_removal_candidates(&self) -> Vec<&ImpossibleEntry> {
        self.entries
            .iter()
            .filter(|e| {
                e.status == ImpossibleStatus::NewlySolvable && e.crutch_asset_path.is_some()
            })
            .collect()
    }

    /// Returns all entries.
    pub fn entries(&self) -> &[ImpossibleEntry] {
        &self.entries
    }

    /// Renders and atomically saves `IMPOSSIBLE.md`.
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
