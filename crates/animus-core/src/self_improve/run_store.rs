//! Persistent `0600` JSON store for autonomous self-PR execution runs.

use std::fs;
use std::path::{Path, PathBuf};

use animus_protocol::SelfPrRun;
use serde::{Deserialize, Serialize};

use super::SELF_PR_RUNS_FILENAME;
use crate::error::CoreError;
use crate::fs_util::{ensure_private_dir, write_private_file};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SelfPrRunsFile {
    version: u32,
    #[serde(default)]
    runs: Vec<SelfPrRun>,
}

/// Persistent `0600` store of [`SelfPrRun`] records under `<profile>/evolution/self-pr-runs.json`.
#[derive(Debug, Clone)]
pub struct SelfPrRunStore {
    path: PathBuf,
    runs: Vec<SelfPrRun>,
}

impl SelfPrRunStore {
    /// Opens or initializes the self-PR runs store under `evolution_dir`.
    pub fn open(evolution_dir: impl AsRef<Path>) -> Result<Self, CoreError> {
        let dir = evolution_dir.as_ref();
        ensure_private_dir(dir)?;
        let path = dir.join(SELF_PR_RUNS_FILENAME);
        let runs = if path.exists() {
            let raw = fs::read_to_string(&path)?;
            if raw.trim().is_empty() {
                Vec::new()
            } else if let Ok(file) = serde_json::from_str::<SelfPrRunsFile>(&raw) {
                file.runs
            } else {
                serde_json::from_str::<Vec<SelfPrRun>>(&raw)?
            }
        } else {
            Vec::new()
        };
        Ok(Self { path, runs })
    }

    /// Backing JSON file path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Lists all persisted runs sorted newest-first.
    pub fn list_runs(&self) -> Vec<SelfPrRun> {
        let mut out = self.runs.clone();
        out.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| b.run_id.cmp(&a.run_id))
        });
        out
    }

    /// Fetches a single run by `run_id`.
    pub fn get_run(&self, run_id: &str) -> Option<&SelfPrRun> {
        self.runs.iter().find(|r| r.run_id == run_id)
    }

    /// Inserts or updates a [`SelfPrRun`] and saves atomically (`0600`).
    pub fn upsert_run(&mut self, run: SelfPrRun) -> Result<(), CoreError> {
        if let Some(existing) = self.runs.iter_mut().find(|r| r.run_id == run.run_id) {
            *existing = run;
        } else {
            self.runs.push(run);
        }
        self.save()
    }

    /// Atomically persists runs with `0600` permissions.
    pub fn save(&self) -> Result<(), CoreError> {
        let payload = SelfPrRunsFile {
            version: 1,
            runs: self.runs.clone(),
        };
        let json = serde_json::to_string_pretty(&payload)?;
        write_private_file(&self.path, &json)
    }
}
