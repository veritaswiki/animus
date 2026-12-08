use std::collections::BTreeMap;
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Component, Path, PathBuf};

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

const MAX_GENE_BLOB_BYTES: usize = 16 * 1024 * 1024;
const MAX_GENE_MANIFEST_BYTES: usize = 4 * 1024 * 1024;
const MAX_HEAD_REF_BYTES: usize = 256;

fn invalid_data(message: String) -> CoreError {
    CoreError::Io(std::io::Error::new(ErrorKind::InvalidData, message))
}

fn read_regular_file_bounded(
    path: &Path,
    max_bytes: usize,
    label: &str,
) -> Result<Vec<u8>, CoreError> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(invalid_data(format!(
            "{label} at '{}' must be a regular file",
            path.display()
        )));
    }
    let file = fs::File::open(path)?;
    let mut buf = Vec::new();
    file.take((max_bytes as u64).saturating_add(1))
        .read_to_end(&mut buf)?;
    if buf.len() > max_bytes {
        return Err(invalid_data(format!(
            "{label} at '{}' exceeds {max_bytes} byte limit",
            path.display()
        )));
    }
    Ok(buf)
}

fn read_regular_string_bounded(
    path: &Path,
    max_bytes: usize,
    label: &str,
) -> Result<String, CoreError> {
    let bytes = read_regular_file_bounded(path, max_bytes, label)?;
    String::from_utf8(bytes).map_err(|err| {
        invalid_data(format!(
            "{label} at '{}' is not valid UTF-8: {err}",
            path.display()
        ))
    })
}

fn ensure_safe_materialization_path(
    dest_root: &Path,
    rel_path: &Path,
) -> Result<PathBuf, CoreError> {
    let mut current = dest_root.to_path_buf();
    let components: Vec<Component<'_>> = rel_path.components().collect();
    let last_idx = components.len().saturating_sub(1);
    for (idx, component) in components.into_iter().enumerate() {
        let part = match component {
            Component::Normal(part) => part,
            _ => {
                return Err(invalid_data(format!(
                    "materialization path '{}' contains non-normal component",
                    rel_path.display()
                )));
            }
        };
        current.push(part);
        match fs::symlink_metadata(&current) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(invalid_data(format!(
                        "refusing to traverse or overwrite symlink at '{}'",
                        current.display()
                    )));
                }
                if idx < last_idx && !meta.file_type().is_dir() {
                    return Err(invalid_data(format!(
                        "intermediate materialization path '{}' is not a directory",
                        current.display()
                    )));
                }
                if idx == last_idx && !meta.file_type().is_file() {
                    return Err(invalid_data(format!(
                        "target materialization path '{}' is not a regular file",
                        current.display()
                    )));
                }
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {}
            Err(err) => return Err(CoreError::Io(err)),
        }
    }
    Ok(current)
}

#[derive(Debug, Clone)]
pub struct GeneStore {
    root: PathBuf,
}

impl GeneStore {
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
        match fs::symlink_metadata(&blob_path) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                    return Err(invalid_data(format!(
                        "CAS blob at '{}' must be a regular file",
                        blob_path.display()
                    )));
                }
                let existing =
                    read_regular_file_bounded(&blob_path, MAX_GENE_BLOB_BYTES, "CAS blob")?;
                let actual = sha256_hex(&existing);
                if actual != hash {
                    return Err(CoreError::CasIntegrityMismatch {
                        expected: hash,
                        actual,
                    });
                }
                return Ok(hash);
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {}
            Err(err) => return Err(CoreError::Io(err)),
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
        let blob_path = self.blob_path(sha256);
        let meta = match fs::symlink_metadata(&blob_path) {
            Ok(meta) => meta,
            Err(err) if err.kind() == ErrorKind::NotFound => {
                return Err(CoreError::CasNotFound(sha256.to_string()));
            }
            Err(err) => return Err(CoreError::Io(err)),
        };
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            return Err(invalid_data(format!(
                "CAS blob at '{}' must be a regular file",
                blob_path.display()
            )));
        }
        let bytes = match read_regular_file_bounded(&blob_path, MAX_GENE_BLOB_BYTES, "CAS blob") {
            Ok(bytes) => bytes,
            Err(CoreError::Io(err)) if err.kind() == ErrorKind::NotFound => {
                return Err(CoreError::CasNotFound(sha256.to_string()));
            }
            Err(err) => return Err(err),
        };
        let actual = sha256_hex(&bytes);
        if actual != sha256 {
            return Err(CoreError::CasIntegrityMismatch {
                expected: sha256.to_string(),
                actual,
            });
        }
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

    pub fn head(&self) -> Result<Option<GeneTreeManifest>, CoreError> {
        let head_path = self.head_ref_path();
        let meta = match fs::symlink_metadata(&head_path) {
            Ok(meta) => meta,
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(CoreError::Io(err)),
        };
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            return Err(invalid_data(format!(
                "HEAD ref at '{}' must be a regular file",
                head_path.display()
            )));
        }
        let raw = match read_regular_string_bounded(&head_path, MAX_HEAD_REF_BYTES, "HEAD ref") {
            Ok(raw) => raw,
            Err(CoreError::Io(err)) if err.kind() == ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err),
        };
        let hash = raw.trim().to_string();
        if hash.is_empty() {
            return Ok(None);
        }
        Ok(Some(self.get_manifest(&hash)?))
    }

    pub fn get_manifest(&self, tree_hash: &str) -> Result<GeneTreeManifest, CoreError> {
        validate_sha256_hex(tree_hash)?;
        let path = self.manifest_path(tree_hash);
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(err) if err.kind() == ErrorKind::NotFound => {
                return Err(CoreError::CasNotFound(tree_hash.to_string()));
            }
            Err(err) => return Err(CoreError::Io(err)),
        };
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            return Err(invalid_data(format!(
                "gene manifest at '{}' must be a regular file",
                path.display()
            )));
        }
        let raw = match read_regular_string_bounded(&path, MAX_GENE_MANIFEST_BYTES, "gene manifest")
        {
            Ok(raw) => raw,
            Err(CoreError::Io(err)) if err.kind() == ErrorKind::NotFound => {
                return Err(CoreError::CasNotFound(tree_hash.to_string()));
            }
            Err(err) => return Err(err),
        };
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
        read_jsonl_file(&self.history_path())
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

    pub fn materialize_tree(
        &self,
        tree_hash: &str,
        dest_dir: impl AsRef<Path>,
    ) -> Result<Vec<PathBuf>, CoreError> {
        let manifest = self.get_manifest(tree_hash)?;
        let dest_root = dest_dir.as_ref();
        match fs::symlink_metadata(dest_root) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                    return Err(invalid_data(format!(
                        "materialization root '{}' must be a directory",
                        dest_root.display()
                    )));
                }
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {
                fs::create_dir_all(dest_root)?;
            }
            Err(err) => return Err(CoreError::Io(err)),
        }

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
