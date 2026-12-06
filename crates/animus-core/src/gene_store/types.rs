use std::collections::BTreeMap;

use animus_protocol::config::{DEFAULT_ALWAYS_ON_MAX_BYTES, MAX_CONTROL_PLANE_TOOLS};
use animus_protocol::GeneComponent;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Input gene asset to commit into a Harness² CAS tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeneAsset {
    /// Normalized relative POSIX path within the harness tree (e.g. `c1/role.md`, `c8/stop.toml`).
    pub path: String,
    pub component: GeneComponent,
    pub content: Vec<u8>,
    #[serde(default)]
    pub autotrigger: Vec<String>,
    #[serde(default)]
    pub experimental: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kill_date: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

impl GeneAsset {
    /// Convenience constructor for UTF-8 text gene assets.
    pub fn text(
        path: impl Into<String>,
        component: GeneComponent,
        content: impl Into<String>,
    ) -> Self {
        Self {
            path: path.into(),
            component,
            content: content.into().into_bytes(),
            autotrigger: Vec::new(),
            experimental: false,
            kill_date: None,
            description: None,
        }
    }

    /// Attaches autotrigger patterns (keywords, file extensions, path prefixes, or `tag:<name>`).
    pub fn with_autotriggers(mut self, triggers: Vec<String>) -> Self {
        self.autotrigger = triggers;
        self
    }

    /// Attaches a human-readable one-line description for progressive disclosure indexing.
    pub fn with_description(mut self, desc: impl Into<String>) -> Self {
        self.description = Some(desc.into());
        self
    }
}

/// Immutable manifest entry pointing to a SHA-256 content-addressed blob.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeneManifestEntry {
    pub path: String,
    pub component: GeneComponent,
    pub blob_sha256: String,
    pub size_bytes: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub autotrigger: Vec<String>,
    #[serde(default)]
    pub experimental: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kill_date: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// Complete atomic snapshot of a Harness² `c1..c8` gene tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeneTreeManifest {
    pub manifest_version: u32,
    pub tree_hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_hash: Option<String>,
    pub created_at: DateTime<Utc>,
    pub message: String,
    pub entries: BTreeMap<String, GeneManifestEntry>,
}

impl GeneTreeManifest {
    /// Counts entries contributing to the always-on (`c1..c4`) prompt budget.
    pub fn always_on_entry_count(&self) -> usize {
        self.entries
            .values()
            .filter(|e| e.component.is_always_on())
            .count()
    }

    /// Total raw byte size across all always-on (`c1..c4`) entries.
    pub fn always_on_raw_bytes(&self) -> usize {
        self.entries
            .values()
            .filter(|e| e.component.is_always_on())
            .map(|e| e.size_bytes)
            .sum()
    }
}

/// Governance policy enforced on every [`GeneStore::commit_tree`] operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeneCommitPolicy {
    /// Hard byte budget for compiled always-on (`c1..c4`) prompt instructions (default `3072`).
    pub always_on_max_bytes: usize,
    /// Enforces one-in-one-out conservation on always-on (`c1..c4`) entries once populated.
    pub enforce_one_in_one_out: bool,
    /// Maximum allowed Control Plane MCP tools declared in `c5` assets (hard cap `2`).
    pub max_control_plane_tools: usize,
}

impl Default for GeneCommitPolicy {
    fn default() -> Self {
        Self {
            always_on_max_bytes: DEFAULT_ALWAYS_ON_MAX_BYTES,
            enforce_one_in_one_out: true,
            max_control_plane_tools: MAX_CONTROL_PLANE_TOOLS,
        }
    }
}

/// Audit log record written to `<cas_dir>/refs/history.jsonl`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeneHistoryEntry {
    pub action: String,
    pub tree_hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_hash: Option<String>,
    pub message: String,
    pub timestamp: DateTime<Utc>,
}

/// Result returned by [`GeneStore::rollback`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeneRollbackResult {
    pub previous_hash: String,
    pub restored_hash: String,
    pub verified_blobs: usize,
    pub restored_at: DateTime<Utc>,
}

/// Signal context used to evaluate `autotrigger` rules across a gene tree.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoTriggerContext {
    pub prompt: String,
    pub active_files: Vec<String>,
    pub tags: Vec<String>,
}

/// Compact one-line skill reference emitted by the hot compiler (never full skill text).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillIndexRef {
    pub path: String,
    pub component: GeneComponent,
    pub description: String,
    pub blob_sha256: String,
}

/// Output of the always-on `<= 3 KB` hot compiler.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompiledPromptView {
    pub tree_hash: String,
    pub always_on_text: String,
    pub always_on_bytes: usize,
    pub max_bytes: usize,
    pub matched_skills: Vec<SkillIndexRef>,
    pub active_deterministic_assets: Vec<String>,
}
