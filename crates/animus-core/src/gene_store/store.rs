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

use super::io::{
    ensure_materialization_root, ensure_safe_materialization_path, invalid_data,
    read_regular_file_optional, read_regular_string_optional, MAX_GENE_BLOB_BYTES,
    MAX_GENE_MANIFEST_BYTES, MAX_HEAD_REF_BYTES,
};
use super::types::{
    AutoTriggerContext, CompiledPromptView, GeneAsset, GeneCommitPolicy, GeneHistoryEntry,
    GeneManifestEntry, GeneRollbackResult, GeneTreeManifest, SkillIndexRef,
};
use super::validation::{
    compute_tree_hash, format_always_on_sections, match_autotriggers, render_always_on_from_assets,
    validate_gene_assets, validate_relative_gene_path, validate_sha256_hex,
};

fn verify_blob_hash(expected: &str, bytes: &[u8]) -> Result<(), CoreError> {
    let actual = sha256_hex(bytes);
    if actual != expected {
        return Err(CoreError::CasIntegrityMismatch {
            expected: expected.to_string(),
            actual,
        });
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct GeneStore {
    root: PathBuf,
}

impl GeneStore {
    pub fn open(cas_dir: impl AsRef<Path>) -> Result<Self, CoreError> {
        let root = cas_dir.as_ref().to_path_buf();
        for dir in [
            root.join("objects"),
            root.join("manifests"),
            root.join("refs"),
            root.clone(),
        ] {
            fs::create_dir_all(&dir)?;
            set_permissions_mode(&dir, DIR_MODE_PRIVATE)?;
        }
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn put_blob(&self, bytes: &[u8]) -> Result<String, CoreError> {
        if bytes.len() > MAX_GENE_BLOB_BYTES {
            return Err(invalid_data(format!(
                "CAS blob exceeds {MAX_GENE_BLOB_BYTES} byte limit ({} bytes)",
                bytes.len()
            )));
        }
        let hash = sha256_hex(bytes);
        let blob_path = self.blob_path(&hash);
        if let Some(existing) =
            read_regular_file_optional(&blob_path, MAX_GENE_BLOB_BYTES, "CAS blob")?
        {
            verify_blob_hash(&hash, &existing)?;
            return Ok(hash);
        }
        if let Some(parent) = blob_path.parent() {
            fs::create_dir_all(parent)?;
            set_permissions_mode(parent, DIR_MODE_PRIVATE)?;
        }
        write_private_bytes(&blob_path, bytes)?;
        Ok(hash)
    }

    pub fn get_blob(&self, sha256: &str) -> Result<Vec<u8>, CoreError> {
        validate_sha256_hex(sha256)?;
        let bytes =
            read_regular_file_optional(&self.blob_path(sha256), MAX_GENE_BLOB_BYTES, "CAS blob")?
                .ok_or_else(|| CoreError::CasNotFound(sha256.to_string()))?;
        verify_blob_hash(sha256, &bytes)?;
        Ok(bytes)
    }

    pub fn commit_tree(
        &self,
        assets: Vec<GeneAsset>,
        message: impl Into<String>,
        policy: &GeneCommitPolicy,
    ) -> Result<GeneTreeManifest, CoreError> {
        let message = message.into();
        let parent = self.head()?;
        validate_gene_assets(&assets, policy)?;

        let compiled_preview = render_always_on_from_assets(&assets)?;
        if compiled_preview.len() > policy.always_on_max_bytes {
            return Err(CoreError::BudgetExceeded {
                actual_bytes: compiled_preview.len(),
                max_bytes: policy.always_on_max_bytes,
            });
        }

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

        let mut entries = BTreeMap::new();
        for asset in assets {
            let blob_sha256 = self.put_blob(&asset.content)?;
            entries.insert(
                asset.path.clone(),
                GeneManifestEntry {
                    path: asset.path,
                    component: asset.component,
                    blob_sha256,
                    size_bytes: asset.content.len(),
                    autotrigger: asset.autotrigger,
                    experimental: asset.experimental,
                    kill_date: asset.kill_date,
                    description: asset.description,
                },
            );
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
        let manifest_path = self
            .root
            .join("manifests")
            .join(format!("{tree_hash}.json"));
        write_private_file(&manifest_path, &serde_json::to_string_pretty(&manifest)?)?;
        write_private_file(&self.root.join("refs/HEAD"), &format!("{tree_hash}\n"))?;
        append_jsonl_private(
            &self.root.join("refs/history.jsonl"),
            &GeneHistoryEntry {
                action: "commit".to_string(),
                tree_hash,
                previous_hash: parent_hash,
                message,
                timestamp: created_at,
            },
        )?;
        Ok(manifest)
    }

    pub fn head(&self) -> Result<Option<GeneTreeManifest>, CoreError> {
        let raw = read_regular_string_optional(
            &self.root.join("refs/HEAD"),
            MAX_HEAD_REF_BYTES,
            "HEAD ref",
        )?;
        raw.as_deref()
            .map(str::trim)
            .filter(|h| !h.is_empty())
            .map(|h| self.get_manifest(h))
            .transpose()
    }

    pub fn get_manifest(&self, tree_hash: &str) -> Result<GeneTreeManifest, CoreError> {
        validate_sha256_hex(tree_hash)?;
        let path = self
            .root
            .join("manifests")
            .join(format!("{tree_hash}.json"));
        let raw = read_regular_string_optional(&path, MAX_GENE_MANIFEST_BYTES, "gene manifest")?
            .ok_or_else(|| CoreError::CasNotFound(tree_hash.to_string()))?;
        let manifest: GeneTreeManifest = serde_json::from_str(&raw)?;
        if manifest.tree_hash != tree_hash {
            return Err(CoreError::CasIntegrityMismatch {
                expected: tree_hash.to_string(),
                actual: manifest.tree_hash,
            });
        }
        Ok(manifest)
    }

    pub fn history(&self) -> Result<Vec<GeneHistoryEntry>, CoreError> {
        read_jsonl_file(&self.root.join("refs/history.jsonl"))
    }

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
        for entry in target_manifest.entries.values() {
            let _ = self.get_blob(&entry.blob_sha256)?;
        }
        let verified_blobs = target_manifest.entries.len();

        let restored_at = Utc::now();
        write_private_file(
            &self.root.join("refs/HEAD"),
            &format!("{resolved_target}\n"),
        )?;
        append_jsonl_private(
            &self.root.join("refs/history.jsonl"),
            &GeneHistoryEntry {
                action: "rollback".to_string(),
                tree_hash: resolved_target.clone(),
                previous_hash: Some(current.tree_hash.clone()),
                message: format!(
                    "atomic rollback to {}",
                    resolved_target.get(..12).unwrap_or(&resolved_target)
                ),
                timestamp: restored_at,
            },
        )?;

        Ok(GeneRollbackResult {
            previous_hash: current.tree_hash,
            restored_hash: resolved_target,
            verified_blobs,
            restored_at,
        })
    }

    pub fn materialize_tree(
        &self,
        tree_hash: &str,
        dest_dir: impl AsRef<Path>,
    ) -> Result<Vec<PathBuf>, CoreError> {
        let manifest = self.get_manifest(tree_hash)?;
        let dest_root = dest_dir.as_ref();
        ensure_materialization_root(dest_root)?;

        let mut written = Vec::with_capacity(manifest.entries.len());
        for entry in manifest.entries.values() {
            validate_relative_gene_path(&entry.path)?;
            let out_path = ensure_safe_materialization_path(dest_root, Path::new(&entry.path))?;
            let bytes = self.get_blob(&entry.blob_sha256)?;
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)?;
            }
            write_private_bytes(&out_path, &bytes)?;
            written.push(out_path);
        }
        Ok(written)
    }

    pub fn compile_always_on(
        &self,
        tree_hash: &str,
        ctx: &AutoTriggerContext,
        max_bytes: usize,
    ) -> Result<CompiledPromptView, CoreError> {
        let manifest = self.get_manifest(tree_hash)?;
        let mut items = Vec::new();
        for entry in manifest
            .entries
            .values()
            .filter(|e| e.component.is_always_on())
        {
            let text = String::from_utf8(self.get_blob(&entry.blob_sha256)?).map_err(|e| {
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

        let (mut matched_skills, mut active_deterministic_assets) = (Vec::new(), Vec::new());
        for entry in match_autotriggers(&manifest, ctx) {
            match entry.component {
                GeneComponent::C6 => matched_skills.push(SkillIndexRef {
                    path: entry.path.clone(),
                    component: entry.component,
                    description: entry
                        .description
                        .clone()
                        .unwrap_or_else(|| format!("On-demand skill at {}", entry.path)),
                    blob_sha256: entry.blob_sha256.clone(),
                }),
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
}
