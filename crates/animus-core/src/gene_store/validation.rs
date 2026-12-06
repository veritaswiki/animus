use std::collections::{BTreeMap, BTreeSet};

use animus_protocol::security::{contains_forbidden_agent_flag_in_text, sha256_hex};
use animus_protocol::GeneComponent;

use crate::error::CoreError;

use super::types::{
    AutoTriggerContext, GeneAsset, GeneCommitPolicy, GeneManifestEntry, GeneTreeManifest,
};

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
                && contains_forbidden_agent_flag_in_text(text).is_some()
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

pub(super) fn validate_relative_gene_path(path: &str) -> Result<(), CoreError> {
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

pub(super) fn validate_sha256_hex(hash: &str) -> Result<(), CoreError> {
    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(CoreError::CasNotFound(format!(
            "invalid SHA-256 digest '{hash}'"
        )));
    }
    Ok(())
}

pub(super) fn render_always_on_from_assets(assets: &[GeneAsset]) -> Result<String, CoreError> {
    let mut items = Vec::new();
    for asset in assets.iter().filter(|a| a.component.is_always_on()) {
        let text = std::str::from_utf8(&asset.content).map_err(|e| {
            CoreError::ValidationFailed(vec![format!(
                "always-on asset '{}' must be valid UTF-8: {e}",
                asset.path
            )])
        })?;
        items.push((asset.component, asset.path.clone(), text.to_string()));
    }
    Ok(format_always_on_sections(items))
}

pub(super) fn format_always_on_sections(mut items: Vec<(GeneComponent, String, String)>) -> String {
    items.sort_by(|a, b| {
        component_order(a.0)
            .cmp(&component_order(b.0))
            .then_with(|| a.1.cmp(&b.1))
    });
    let sections: Vec<String> = items
        .into_iter()
        .map(|(comp, path, text)| {
            format!(
                "<!-- {}:{} -->\n{}",
                component_label(comp),
                path,
                text.trim_end()
            )
        })
        .collect();
    sections.join("\n\n")
}

pub(super) fn compute_tree_hash(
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

pub(super) fn has_hardcoded_home_prefix(text: &str) -> bool {
    for prefix in ["/home/", "/Users/"] {
        for (idx, _) in text.match_indices(prefix) {
            if let Some((user_seg, _)) = text
                .get(idx + prefix.len()..)
                .and_then(|r| r.split_once('/'))
            {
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

pub(super) const fn component_order(c: GeneComponent) -> u8 {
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

pub(super) const fn component_label(c: GeneComponent) -> &'static str {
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
