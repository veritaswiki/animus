//! Harness² `c1..c8` Content-Addressable Store (CAS) atomic gene tree, static validator,
//! `autotrigger` matcher, `<= 3 KB` always-on hot compiler with one-in-one-out conservation guard,
//! and one-click atomic rollback.
//!
//! Architectural invariant: *"The whole tree is carried, never a summary."*

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use animus_protocol::config::{DEFAULT_ALWAYS_ON_MAX_BYTES, MAX_CONTROL_PLANE_TOOLS};
use animus_protocol::GeneComponent;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::CoreError;
use crate::profile::{
    set_permissions_mode, write_private_bytes, write_private_file, DIR_MODE_PRIVATE,
};

/// Computes the canonical lowercase hexadecimal SHA-256 digest of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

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
    /// Enforces one-in-one-out conservation on always-on (`c1..c4`) entries once seeded.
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

/// SHA-256 Content-Addressable Store for Harness² `c1..c8` atomic gene trees.
#[derive(Debug, Clone)]
pub struct GeneStore {
    root: PathBuf,
}

impl GeneStore {
    /// Opens or initializes a CAS gene store at `cas_dir` with `0700` private permissions.
    pub fn open(cas_dir: impl AsRef<Path>) -> Result<Self, CoreError> {
        let root = cas_dir.as_ref().to_path_buf();
        for sub in ["objects", "manifests", "refs"] {
            let dir = root.join(sub);
            fs::create_dir_all(&dir)?;
            set_permissions_mode(&dir, DIR_MODE_PRIVATE)?;
        }
        set_permissions_mode(&root, DIR_MODE_PRIVATE)?;
        Ok(Self { root })
    }

    /// Root CAS directory path.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Stores raw bytes under their SHA-256 address atomically and returns the hex digest.
    pub fn put_blob(&self, bytes: &[u8]) -> Result<String, CoreError> {
        let hash = sha256_hex(bytes);
        let blob_path = self.blob_path(&hash);
        if blob_path.exists() {
            // Verify existing object integrity before trusting dedup hit.
            let existing = fs::read(&blob_path)?;
            let actual = sha256_hex(&existing);
            if actual != hash {
                return Err(CoreError::CasIntegrityMismatch {
                    expected: hash,
                    actual,
                });
            }
            return Ok(hash);
        }
        if let Some(parent) = blob_path.parent() {
            fs::create_dir_all(parent)?;
            set_permissions_mode(parent, DIR_MODE_PRIVATE)?;
        }
        write_private_bytes(&blob_path, bytes)?;
        Ok(hash)
    }

    /// Reads a content-addressed blob and verifies its SHA-256 digest before returning bytes.
    pub fn get_blob(&self, sha256: &str) -> Result<Vec<u8>, CoreError> {
        validate_sha256_hex(sha256)?;
        let blob_path = self.blob_path(sha256);
        if !blob_path.exists() {
            return Err(CoreError::CasNotFound(sha256.to_string()));
        }
        let bytes = fs::read(&blob_path)?;
        let actual = sha256_hex(&bytes);
        if actual != sha256 {
            return Err(CoreError::CasIntegrityMismatch {
                expected: sha256.to_string(),
                actual,
            });
        }
        Ok(bytes)
    }

    /// Validates, content-addresses, and atomically commits a complete `c1..c8` gene tree.
    pub fn commit_tree(
        &self,
        assets: Vec<GeneAsset>,
        message: impl Into<String>,
        policy: &GeneCommitPolicy,
    ) -> Result<GeneTreeManifest, CoreError> {
        let message = message.into();
        let parent = self.head()?;

        // 1. Static tree validation (hygiene, safety guardrails, C5 tool cap).
        validate_gene_assets(&assets, policy)?;

        // 2. Enforce always-on <= 3 KB hard budget before committing.
        let compiled_preview = render_always_on_from_assets(&assets)?;
        if compiled_preview.len() > policy.always_on_max_bytes {
            return Err(CoreError::BudgetExceeded {
                actual_bytes: compiled_preview.len(),
                max_bytes: policy.always_on_max_bytes,
            });
        }

        // 3. Enforce "one-in-one-out" conservation guard on always-on (c1..c4) rules once seeded.
        if policy.enforce_one_in_one_out {
            if let Some(ref parent_manifest) = parent {
                let baseline_entries = parent_manifest.always_on_entry_count();
                let proposed_entries = assets.iter().filter(|a| a.component.is_always_on()).count();
                if baseline_entries > 0 && proposed_entries > baseline_entries {
                    return Err(CoreError::OneInOneOutRequired {
                        component: "c1..c4 (always-on)".to_string(),
                        baseline_entries,
                        proposed_entries,
                    });
                }
            }
        }

        // 4. Write all blobs atomically and construct deterministic sorted manifest.
        let mut entries = BTreeMap::new();
        for asset in assets {
            let blob_sha256 = self.put_blob(&asset.content)?;
            let entry = GeneManifestEntry {
                path: asset.path.clone(),
                component: asset.component,
                blob_sha256,
                size_bytes: asset.content.len(),
                autotrigger: asset.autotrigger,
                experimental: asset.experimental,
                kill_date: asset.kill_date,
                description: asset.description,
            };
            entries.insert(asset.path, entry);
        }

        let parent_hash = parent.as_ref().map(|p| p.tree_hash.clone());
        let tree_hash = compute_tree_hash(&entries, parent_hash.as_deref(), &message);
        let created_at = Utc::now();

        let manifest = GeneTreeManifest {
            manifest_version: 1,
            tree_hash: tree_hash.clone(),
            parent_hash: parent_hash.clone(),
            created_at,
            message: message.clone(),
            entries,
        };

        let manifest_path = self.manifest_path(&tree_hash);
        let manifest_json = serde_json::to_string_pretty(&manifest)?;
        write_private_file(&manifest_path, &manifest_json)?;
        write_private_file(&self.head_ref_path(), &format!("{tree_hash}\n"))?;

        self.append_history(&GeneHistoryEntry {
            action: "commit".to_string(),
            tree_hash,
            previous_hash: parent_hash,
            message,
            timestamp: created_at,
        })?;

        Ok(manifest)
    }

    /// Returns the current `HEAD` tree manifest, or `None` if the gene store is uninitialized.
    pub fn head(&self) -> Result<Option<GeneTreeManifest>, CoreError> {
        let head_path = self.head_ref_path();
        if !head_path.exists() {
            return Ok(None);
        }
        let hash = fs::read_to_string(head_path)?.trim().to_string();
        if hash.is_empty() {
            return Ok(None);
        }
        Ok(Some(self.get_manifest(&hash)?))
    }

    /// Loads a tree manifest by its SHA-256 `tree_hash`.
    pub fn get_manifest(&self, tree_hash: &str) -> Result<GeneTreeManifest, CoreError> {
        validate_sha256_hex(tree_hash)?;
        let path = self.manifest_path(tree_hash);
        if !path.exists() {
            return Err(CoreError::CasNotFound(tree_hash.to_string()));
        }
        let raw = fs::read_to_string(path)?;
        let manifest: GeneTreeManifest = serde_json::from_str(&raw)?;
        if manifest.tree_hash != tree_hash {
            return Err(CoreError::CasIntegrityMismatch {
                expected: tree_hash.to_string(),
                actual: manifest.tree_hash,
            });
        }
        Ok(manifest)
    }

    /// Returns the ordered audit history of commits and rollbacks.
    pub fn history(&self) -> Result<Vec<GeneHistoryEntry>, CoreError> {
        let path = self.history_path();
        if !path.exists() {
            return Ok(Vec::new());
        }
        let raw = fs::read_to_string(path)?;
        let mut entries = Vec::new();
        for line in raw.lines() {
            if line.trim().is_empty() {
                continue;
            }
            entries.push(serde_json::from_str(line)?);
        }
        Ok(entries)
    }

    /// Atomically rolls back `HEAD` to either an explicit `target_hash` or the current `HEAD`'s
    /// parent commit. Verifies every blob in the target tree before switching `HEAD`.
    pub fn rollback(&self, target_hash: Option<&str>) -> Result<GeneRollbackResult, CoreError> {
        let current = self.head()?.ok_or_else(|| {
            CoreError::RollbackUnavailable("gene store has no committed HEAD".to_string())
        })?;

        let resolved_target = match target_hash {
            Some(hash) => hash.to_string(),
            None => current.parent_hash.clone().ok_or_else(|| {
                CoreError::RollbackUnavailable(format!(
                    "HEAD '{}' has no parent commit to roll back to",
                    current.tree_hash
                ))
            })?,
        };

        let target_manifest = self.get_manifest(&resolved_target)?;
        let mut verified_blobs = 0usize;
        for entry in target_manifest.entries.values() {
            let _ = self.get_blob(&entry.blob_sha256)?;
            verified_blobs += 1;
        }

        let restored_at = Utc::now();
        write_private_file(&self.head_ref_path(), &format!("{resolved_target}\n"))?;
        self.append_history(&GeneHistoryEntry {
            action: "rollback".to_string(),
            tree_hash: resolved_target.clone(),
            previous_hash: Some(current.tree_hash.clone()),
            message: format!("atomic rollback to {}", &resolved_target[..12]),
            timestamp: restored_at,
        })?;

        Ok(GeneRollbackResult {
            previous_hash: current.tree_hash,
            restored_hash: resolved_target,
            verified_blobs,
            restored_at,
        })
    }

    /// Materializes a complete verified gene tree into `dest_dir` ("whole tree carried").
    pub fn materialize_tree(
        &self,
        tree_hash: &str,
        dest_dir: impl AsRef<Path>,
    ) -> Result<Vec<PathBuf>, CoreError> {
        let manifest = self.get_manifest(tree_hash)?;
        let dest_root = dest_dir.as_ref();
        fs::create_dir_all(dest_root)?;

        let mut written = Vec::with_capacity(manifest.entries.len());
        for entry in manifest.entries.values() {
            validate_relative_gene_path(&entry.path)?;
            let bytes = self.get_blob(&entry.blob_sha256)?;
            let out_path = dest_root.join(&entry.path);
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(&out_path, &bytes)?;
            written.push(out_path);
        }
        Ok(written)
    }

    /// Hot-compiles the always-on (`c1..c4`) prompt view under a strict byte budget (`<= 3 KB`
    /// default) and evaluates `autotrigger` rules for on-demand `c6` skills and `c7`/`c8` assets.
    pub fn compile_always_on(
        &self,
        tree_hash: &str,
        ctx: &AutoTriggerContext,
        max_bytes: usize,
    ) -> Result<CompiledPromptView, CoreError> {
        let manifest = self.get_manifest(tree_hash)?;

        let mut always_on_entries: Vec<&GeneManifestEntry> = manifest
            .entries
            .values()
            .filter(|e| e.component.is_always_on())
            .collect();
        always_on_entries.sort_by(|a, b| {
            component_order(a.component)
                .cmp(&component_order(b.component))
                .then_with(|| a.path.cmp(&b.path))
        });

        let mut sections = Vec::with_capacity(always_on_entries.len());
        for entry in always_on_entries {
            let bytes = self.get_blob(&entry.blob_sha256)?;
            let text = String::from_utf8(bytes).map_err(|e| {
                CoreError::ValidationFailed(vec![format!(
                    "always-on asset '{}' is not valid UTF-8: {e}",
                    entry.path
                )])
            })?;
            sections.push(format!(
                "<!-- {}:{} -->\n{}",
                component_label(entry.component),
                entry.path,
                text.trim_end()
            ));
        }

        let always_on_text = sections.join("\n\n");
        let always_on_bytes = always_on_text.len();
        if always_on_bytes > max_bytes {
            return Err(CoreError::BudgetExceeded {
                actual_bytes: always_on_bytes,
                max_bytes,
            });
        }

        let matched = match_autotriggers(&manifest, ctx);
        let mut matched_skills = Vec::new();
        let mut active_deterministic_assets = Vec::new();

        for entry in matched {
            match entry.component {
                GeneComponent::C6 => {
                    matched_skills.push(SkillIndexRef {
                        path: entry.path.clone(),
                        component: entry.component,
                        description: entry
                            .description
                            .clone()
                            .unwrap_or_else(|| format!("On-demand skill at {}", entry.path)),
                        blob_sha256: entry.blob_sha256.clone(),
                    });
                }
                GeneComponent::C7 | GeneComponent::C8 => {
                    active_deterministic_assets.push(entry.path.clone());
                }
                _ => {}
            }
        }

        Ok(CompiledPromptView {
            tree_hash: manifest.tree_hash,
            always_on_text,
            always_on_bytes,
            max_bytes,
            matched_skills,
            active_deterministic_assets,
        })
    }

    fn blob_path(&self, sha256: &str) -> PathBuf {
        self.root.join("objects").join(&sha256[..2]).join(sha256)
    }

    fn manifest_path(&self, tree_hash: &str) -> PathBuf {
        self.root
            .join("manifests")
            .join(format!("{tree_hash}.json"))
    }

    fn head_ref_path(&self) -> PathBuf {
        self.root.join("refs").join("HEAD")
    }

    fn history_path(&self) -> PathBuf {
        self.root.join("refs").join("history.jsonl")
    }

    fn append_history(&self, entry: &GeneHistoryEntry) -> Result<(), CoreError> {
        let path = self.history_path();
        let line = serde_json::to_string(entry)?;
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)?;
        writeln!(file, "{line}")?;
        file.sync_all()?;
        Ok(())
    }
}

/// Evaluates `autotrigger` rules against `ctx` and returns matching entries sorted by Evolution
/// Gravity priority (`C7/C8` deterministic first, then `C6` on-demand skills, then `C5`, then `C1..C4`).
pub fn match_autotriggers<'a>(
    manifest: &'a GeneTreeManifest,
    ctx: &AutoTriggerContext,
) -> Vec<&'a GeneManifestEntry> {
    let prompt_lc = ctx.prompt.to_ascii_lowercase();
    let files_lc: Vec<String> = ctx
        .active_files
        .iter()
        .map(|f| f.to_ascii_lowercase())
        .collect();
    let tags_lc: BTreeSet<String> = ctx.tags.iter().map(|t| t.to_ascii_lowercase()).collect();

    let mut matched: Vec<&GeneManifestEntry> = manifest
        .entries
        .values()
        .filter(|entry| {
            if entry.autotrigger.is_empty() {
                return false;
            }
            entry.autotrigger.iter().any(|pattern| {
                let pat = pattern.trim().to_ascii_lowercase();
                if pat.is_empty() {
                    return false;
                }
                if let Some(tag) = pat.strip_prefix("tag:") {
                    return tags_lc.contains(tag.trim());
                }
                if let Some(ext) = pat.strip_prefix("*.") {
                    let suffix = format!(".{ext}");
                    return files_lc.iter().any(|f| f.ends_with(&suffix));
                }
                if let Some(prefix) = pat.strip_prefix("path:") {
                    let p = prefix.trim();
                    return files_lc.iter().any(|f| f.starts_with(p));
                }
                prompt_lc.contains(&pat) || files_lc.iter().any(|f| f.contains(&pat))
            })
        })
        .collect();

    matched.sort_by(|a, b| {
        a.component
            .evolution_priority_rank()
            .cmp(&b.component.evolution_priority_rank())
            .then_with(|| a.path.cmp(&b.path))
    });
    matched
}

/// Runs deterministic static validation on candidate gene tree assets before CAS commit.
pub fn validate_gene_assets(
    assets: &[GeneAsset],
    policy: &GeneCommitPolicy,
) -> Result<(), CoreError> {
    let mut errors = Vec::new();
    let mut seen_paths = BTreeSet::new();
    let mut c5_declared_tools = 0usize;

    if assets.is_empty() {
        errors.push("gene tree cannot be empty".to_string());
    }

    for asset in assets {
        if let Err(CoreError::ValidationFailed(mut path_errs)) =
            validate_relative_gene_path(&asset.path)
        {
            errors.append(&mut path_errs);
        }
        if !seen_paths.insert(asset.path.clone()) {
            errors.push(format!("duplicate gene asset path '{}'", asset.path));
        }
        if asset.content.is_empty() {
            errors.push(format!("gene asset '{}' cannot be empty", asset.path));
        }

        if let Ok(text) = std::str::from_utf8(&asset.content) {
            // Guard against ACP `--agent` custom flag trap in deterministic scripts/hooks.
            if asset.component.is_deterministic_asset()
                && (text.contains("--agent ") || text.contains("--agent="))
            {
                errors.push(format!(
                    "asset '{}' references forbidden '--agent' CLI flag",
                    asset.path
                ));
            }
            // Guard against hardcoded machine-specific paths inside gene assets.
            if has_hardcoded_home_prefix(text) {
                errors.push(format!(
                    "asset '{}' contains hardcoded user home path; use profile-relative paths",
                    asset.path
                ));
            }
            // Control Plane MCP schema surface cap (<= 2 tools).
            if asset.component == GeneComponent::C5 {
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(text) {
                    if let Some(arr) = val.get("tools").and_then(|v| v.as_array()) {
                        c5_declared_tools += arr.len();
                    }
                }
            }
        }
    }

    if c5_declared_tools > policy.max_control_plane_tools {
        errors.push(format!(
            "c5 control plane declares {c5_declared_tools} tools, exceeding hard cap {}",
            policy.max_control_plane_tools
        ));
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(CoreError::ValidationFailed(errors))
    }
}

fn validate_relative_gene_path(path: &str) -> Result<(), CoreError> {
    if path.trim().is_empty() {
        return Err(CoreError::ValidationFailed(vec![
            "gene asset path cannot be empty".to_string(),
        ]));
    }
    if path.starts_with('/') || path.contains('\\') {
        return Err(CoreError::ValidationFailed(vec![format!(
            "gene asset path '{path}' must be relative POSIX path"
        )]));
    }
    if path
        .split('/')
        .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return Err(CoreError::ValidationFailed(vec![format!(
            "gene asset path '{path}' contains invalid path traversal segment"
        )]));
    }
    Ok(())
}

fn validate_sha256_hex(hash: &str) -> Result<(), CoreError> {
    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(CoreError::CasNotFound(format!(
            "invalid SHA-256 digest '{hash}'"
        )));
    }
    Ok(())
}

fn render_always_on_from_assets(assets: &[GeneAsset]) -> Result<String, CoreError> {
    let mut always_on: Vec<&GeneAsset> = assets
        .iter()
        .filter(|a| a.component.is_always_on())
        .collect();
    always_on.sort_by(|a, b| {
        component_order(a.component)
            .cmp(&component_order(b.component))
            .then_with(|| a.path.cmp(&b.path))
    });
    let mut sections = Vec::with_capacity(always_on.len());
    for asset in always_on {
        let text = std::str::from_utf8(&asset.content).map_err(|e| {
            CoreError::ValidationFailed(vec![format!(
                "always-on asset '{}' must be valid UTF-8: {e}",
                asset.path
            )])
        })?;
        sections.push(format!(
            "<!-- {}:{} -->\n{}",
            component_label(asset.component),
            asset.path,
            text.trim_end()
        ));
    }
    Ok(sections.join("\n\n"))
}

fn compute_tree_hash(
    entries: &BTreeMap<String, GeneManifestEntry>,
    parent_hash: Option<&str>,
    message: &str,
) -> String {
    let mut canonical = String::new();
    canonical.push_str("animus-gene-tree-v1\n");
    if let Some(parent) = parent_hash {
        canonical.push_str("parent:");
        canonical.push_str(parent);
        canonical.push('\n');
    }
    canonical.push_str("message:");
    canonical.push_str(message);
    canonical.push('\n');
    for (path, entry) in entries {
        canonical.push_str(component_label(entry.component));
        canonical.push(' ');
        canonical.push_str(&entry.blob_sha256);
        canonical.push(' ');
        canonical.push_str(path);
        canonical.push('\n');
    }
    sha256_hex(canonical.as_bytes())
}

fn has_hardcoded_home_prefix(text: &str) -> bool {
    for prefix in ["/home/", "/Users/"] {
        for (idx, _) in text.match_indices(prefix) {
            let rest = &text[idx + prefix.len()..];
            if let Some(slash_pos) = rest.find('/') {
                let user_seg = &rest[..slash_pos];
                if !user_seg.is_empty()
                    && user_seg
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
                {
                    return true;
                }
            }
        }
    }
    false
}

const fn component_order(c: GeneComponent) -> u8 {
    match c {
        GeneComponent::C1 => 1,
        GeneComponent::C2 => 2,
        GeneComponent::C3 => 3,
        GeneComponent::C4 => 4,
        GeneComponent::C5 => 5,
        GeneComponent::C6 => 6,
        GeneComponent::C7 => 7,
        GeneComponent::C8 => 8,
    }
}

const fn component_label(c: GeneComponent) -> &'static str {
    match c {
        GeneComponent::C1 => "c1",
        GeneComponent::C2 => "c2",
        GeneComponent::C3 => "c3",
        GeneComponent::C4 => "c4",
        GeneComponent::C5 => "c5",
        GeneComponent::C6 => "c6",
        GeneComponent::C7 => "c7",
        GeneComponent::C8 => "c8",
    }
}

#[cfg(test)]
mod tests {
    use tempfile::tempdir;

    use super::*;

    fn seed_assets() -> Vec<GeneAsset> {
        vec![
            GeneAsset::text(
                "c1/role.md",
                GeneComponent::C1,
                "Emit Tier 1/2 GenUI via animus_render_ui; never duplicate card prose.",
            ),
            GeneAsset::text(
                "c2/conventions.md",
                GeneComponent::C2,
                "Prefer deterministic code nodes and hooks before adding prompt rules.",
            ),
            GeneAsset::text(
                "c6/rust-perf/SKILL.md",
                GeneComponent::C6,
                "# Rust Performance Playbook\nUse zero-copy slices.",
            )
            .with_autotriggers(vec!["*.rs".to_string(), "latency".to_string()])
            .with_description("Zero-allocation Rust latency optimization playbook"),
            GeneAsset::text(
                "c7/check_fmt.sh",
                GeneComponent::C7,
                "#!/usr/bin/env bash\ncargo fmt --check\n",
            )
            .with_autotriggers(vec!["*.rs".to_string()]),
            GeneAsset::text(
                "c8/stop_guard.toml",
                GeneComponent::C8,
                "enforce_genui = true\nmax_continuations = 1\n",
            )
            .with_autotriggers(vec!["tag:genui".to_string()]),
        ]
    }

    #[test]
    fn cas_commit_compile_autotrigger_and_atomic_rollback() {
        let tmp = tempdir().unwrap();
        let store = GeneStore::open(tmp.path().join("cas")).unwrap();
        let policy = GeneCommitPolicy::default();

        let m1 = store
            .commit_tree(seed_assets(), "initial seed", &policy)
            .expect("seed commit");
        assert_eq!(m1.always_on_entry_count(), 2);
        assert!(m1.parent_hash.is_none());

        // Hot compiler enforces <= 3 KB and ranks C7/C8 before C6.
        let ctx = AutoTriggerContext {
            prompt: "Investigate latency regression".to_string(),
            active_files: vec!["crates/animus-core/src/lib.rs".to_string()],
            tags: vec!["genui".to_string()],
        };
        let compiled = store
            .compile_always_on(&m1.tree_hash, &ctx, DEFAULT_ALWAYS_ON_MAX_BYTES)
            .expect("hot compile");
        assert!(compiled.always_on_bytes <= DEFAULT_ALWAYS_ON_MAX_BYTES);
        assert!(compiled.always_on_text.contains("animus_render_ui"));
        assert!(!compiled
            .always_on_text
            .contains("Rust Performance Playbook"));
        assert_eq!(compiled.matched_skills.len(), 1);
        assert_eq!(compiled.matched_skills[0].path, "c6/rust-perf/SKILL.md");
        assert_eq!(
            compiled.active_deterministic_assets,
            vec!["c7/check_fmt.sh", "c8/stop_guard.toml"]
        );

        // One-in-one-out guard blocks adding a 3rd always-on entry without removing one.
        let mut expanded = seed_assets();
        expanded.push(GeneAsset::text(
            "c3/extra_rule.md",
            GeneComponent::C3,
            "Extra always-on prose.",
        ));
        let err = store
            .commit_tree(expanded, "bloated rule", &policy)
            .expect_err("one-in-one-out must reject net new always-on entry");
        assert!(matches!(err, CoreError::OneInOneOutRequired { .. }));

        // Replacing an existing always-on entry (one-in-one-out satisfied) succeeds.
        let mut replaced = seed_assets();
        replaced.retain(|a| a.path != "c2/conventions.md");
        replaced.push(GeneAsset::text(
            "c3/output_policy.md",
            GeneComponent::C3,
            "Spill tool output > 8KB to .animus/outputs/ before middle truncation.",
        ));
        let m2 = store
            .commit_tree(replaced, "swap c2 for c3", &policy)
            .expect("one-in-one-out commit should succeed");
        assert_eq!(m2.parent_hash.as_deref(), Some(m1.tree_hash.as_str()));

        // Materialize whole tree and verify files exist.
        let mat_dir = tmp.path().join("materialized");
        let files = store.materialize_tree(&m2.tree_hash, &mat_dir).unwrap();
        assert_eq!(files.len(), 5);
        assert!(mat_dir.join("c3/output_policy.md").exists());

        // One-click atomic rollback restores m1 cleanly.
        let rb = store.rollback(None).expect("rollback to parent");
        assert_eq!(rb.previous_hash, m2.tree_hash);
        assert_eq!(rb.restored_hash, m1.tree_hash);
        assert_eq!(rb.verified_blobs, 5);
        assert_eq!(store.head().unwrap().unwrap().tree_hash, m1.tree_hash);
        assert_eq!(store.history().unwrap().len(), 3);
    }

    #[test]
    fn enforces_3kb_budget_and_static_validator_rules() {
        let tmp = tempdir().unwrap();
        let store = GeneStore::open(tmp.path().join("cas")).unwrap();
        let policy = GeneCommitPolicy::default();

        // Exceeding 3072-byte always-on hard budget fails.
        let huge = vec![GeneAsset::text(
            "c1/too_big.md",
            GeneComponent::C1,
            "x".repeat(3100),
        )];
        let err = store
            .commit_tree(huge, "exceed budget", &policy)
            .expect_err("budget overflow must fail");
        assert!(matches!(err, CoreError::BudgetExceeded { .. }));

        // Static validator catches --agent flag in C7 script and C5 > 2 tools.
        let bad_assets = vec![
            GeneAsset::text(
                "c7/bad_runner.sh",
                GeneComponent::C7,
                "agy acp --agent custom-profile",
            ),
            GeneAsset::text(
                "c5/tools.json",
                GeneComponent::C5,
                r#"{"tools": ["animus_render_ui", "animus_control", "illegal_third"]}"#,
            ),
        ];
        let val_err = store
            .commit_tree(bad_assets, "bad tree", &policy)
            .expect_err("static validator must fail");
        assert!(matches!(val_err, CoreError::ValidationFailed(_)));
    }

    #[test]
    fn detects_corrupted_cas_blob_integrity_mismatch() {
        let tmp = tempdir().unwrap();
        let store = GeneStore::open(tmp.path().join("cas")).unwrap();
        let hash = store.put_blob(b"immutable gene content").unwrap();
        let blob_path = store.root().join("objects").join(&hash[..2]).join(&hash);
        fs::write(&blob_path, b"tampered content").unwrap();

        let err = store
            .get_blob(&hash)
            .expect_err("corrupted blob must fail SHA-256 verification");
        assert!(matches!(err, CoreError::CasIntegrityMismatch { .. }));
    }
}
