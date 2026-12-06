use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use animus_protocol::security::sha256_hex;
use animus_protocol::GeneComponent;
use chrono::Utc;

use crate::error::CoreError;
use crate::fs_util::{
    append_jsonl_private, read_jsonl_file, set_permissions_mode, write_private_bytes,
    write_private_file, DIR_MODE_PRIVATE,
};

use super::types::{
    AutoTriggerContext, CompiledPromptView, GeneAsset, GeneCommitPolicy, GeneHistoryEntry,
    GeneManifestEntry, GeneRollbackResult, GeneTreeManifest, SkillIndexRef,
};
use super::validation::{
    compute_tree_hash, format_always_on_sections, match_autotriggers, render_always_on_from_assets,
    validate_gene_assets, validate_relative_gene_path, validate_sha256_hex,
};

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
        read_jsonl_file(&self.history_path())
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
            message: format!(
                "atomic rollback to {}",
                resolved_target.get(..12).unwrap_or(&resolved_target)
            ),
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

        let mut items: Vec<(GeneComponent, String, String)> = Vec::new();
        for entry in manifest
            .entries
            .values()
            .filter(|e| e.component.is_always_on())
        {
            let bytes = self.get_blob(&entry.blob_sha256)?;
            let text = String::from_utf8(bytes).map_err(|e| {
                CoreError::ValidationFailed(vec![format!(
                    "always-on asset '{}' is not valid UTF-8: {e}",
                    entry.path
                )])
            })?;
            items.push((entry.component, entry.path.clone(), text));
        }

        let always_on_text = format_always_on_sections(items);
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
        self.root
            .join("objects")
            .join(sha256.get(..2).unwrap_or(sha256))
            .join(sha256)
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
        append_jsonl_private(&self.history_path(), entry)
    }
}
