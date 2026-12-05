//! Progressive L0/L1/L2 Skill Index Store (split from `stores.rs` for Gate 8 modularity).

#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use animus_protocol::security::truncate_utf8_bytes;
use animus_protocol::{CausalMemoryEdge, SkillIndexEntry};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::stores::SKILL_INDEX_FILENAME;
use crate::context::SkillFrontMatter;
use crate::error::CoreError;
use crate::fs_util::{ensure_private_dir, sanitize_identifier, write_private_file};

const MAX_L0_SUMMARY_BYTES: usize = 240;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SkillIndexFile {
    version: u32,
    #[serde(default)]
    skills: Vec<SkillIndexEntry>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SkillIndexFileRef<'a> {
    version: u32,
    skills: &'a [SkillIndexEntry],
}

/// Layer 3 — Progressive L0/L1/L2 Skill / Tool index (`<profile>/memory/skill-index.json`).
#[derive(Debug, Clone)]
pub struct SkillIndexStore {
    path: PathBuf,
    skills: Vec<SkillIndexEntry>,
}

impl SkillIndexStore {
    /// Opens or initializes the progressive skill index under `memory_dir`.
    pub fn open(memory_dir: impl AsRef<Path>) -> Result<Self, CoreError> {
        let dir = memory_dir.as_ref();
        ensure_private_dir(dir)?;
        let path = dir.join(SKILL_INDEX_FILENAME);
        let skills = if path.exists() {
            let raw = fs::read_to_string(&path)?;
            if raw.trim().is_empty() {
                Vec::new()
            } else if let Ok(file) = serde_json::from_str::<SkillIndexFile>(&raw) {
                file.skills
            } else {
                serde_json::from_str::<Vec<SkillIndexEntry>>(&raw)?
            }
        } else {
            Vec::new()
        };
        Ok(Self { path, skills })
    }

    /// Backing JSON file path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Lists all registered skill entries.
    pub fn list_skills(&self) -> &[SkillIndexEntry] {
        &self.skills
    }

    /// Returns lightweight L0-only projections (zero L1/L2 body bloat) for always-on indexing.
    pub fn list_l0_summaries(&self) -> Vec<SkillIndexEntry> {
        self.skills
            .iter()
            .map(|s| SkillIndexEntry {
                skill_id: s.skill_id.clone(),
                name: s.name.clone(),
                l0_summary: s.l0_summary.clone(),
                triggers: s.triggers.clone(),
                l1_outline: None,
                l2_uri: None,
                tier_loaded: 0,
                usage_count: s.usage_count,
            })
            .collect()
    }

    /// Inserts or updates a progressive skill entry (bounding L0 summary length) and saves (`0600`).
    pub fn upsert_skill(
        &mut self,
        mut entry: SkillIndexEntry,
    ) -> Result<SkillIndexEntry, CoreError> {
        entry.name = entry.name.trim().to_string();
        entry.l0_summary = truncate_utf8_bytes(entry.l0_summary.trim(), MAX_L0_SUMMARY_BYTES)
            .trim()
            .to_string();
        if entry.name.is_empty() || entry.l0_summary.is_empty() {
            return Err(CoreError::MemoryError(
                "skill index entry requires non-empty name and l0_summary".to_string(),
            ));
        }
        if entry.skill_id.trim().is_empty() {
            entry.skill_id = format!("skill-{}", sanitize_identifier(&entry.name, "unnamed"));
        }
        entry.tier_loaded = entry.tier_loaded.min(2);

        if let Some(existing) = self
            .skills
            .iter_mut()
            .find(|s| s.skill_id == entry.skill_id || s.name.eq_ignore_ascii_case(&entry.name))
        {
            existing.name = entry.name;
            existing.l0_summary = entry.l0_summary;
            existing.triggers = entry.triggers;
            if entry.l1_outline.is_some() {
                existing.l1_outline = entry.l1_outline;
            }
            if entry.l2_uri.is_some() {
                existing.l2_uri = entry.l2_uri;
            }
            existing.tier_loaded = existing.tier_loaded.max(entry.tier_loaded);
            existing.usage_count = existing.usage_count.max(entry.usage_count);
            let updated = existing.clone();
            self.save()?;
            return Ok(updated);
        }

        let stored = entry.clone();
        self.skills.push(entry);
        self.save()?;
        Ok(stored)
    }

    /// Batch-upserts multiple skill entries in memory and performs a single atomic disk write,
    /// avoiding N+1 full-file rewrites during manifest synchronization.
    pub fn upsert_skills_batch<I>(&mut self, entries: I) -> Result<usize, CoreError>
    where
        I: IntoIterator<Item = SkillIndexEntry>,
    {
        let mut count = 0usize;
        for entry in entries {
            if let Some(existing) = self
                .skills
                .iter_mut()
                .find(|s| s.skill_id == entry.skill_id || s.name.eq_ignore_ascii_case(&entry.name))
            {
                existing.name = entry.name;
                existing.l0_summary = entry.l0_summary;
                existing.triggers = entry.triggers;
                if entry.l1_outline.is_some() {
                    existing.l1_outline = entry.l1_outline;
                }
                if entry.l2_uri.is_some() {
                    existing.l2_uri = entry.l2_uri;
                }
                existing.tier_loaded = existing.tier_loaded.max(entry.tier_loaded);
                existing.usage_count = existing.usage_count.max(entry.usage_count);
            } else {
                self.skills.push(entry);
            }
            count = count.saturating_add(1);
        }
        if count > 0 {
            self.save()?;
        }
        Ok(count)
    }

    /// Matches skills against `query` by trigger / name / L0 summary and progressively promotes
    /// matches from L0 -> L1 (`tier_loaded >= 1`), incrementing `usage_count`.
    pub fn match_skills_l1(
        &mut self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<SkillIndexEntry>, CoreError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let q_lower = query.trim().to_ascii_lowercase();
        let tokens = tokenize(&q_lower);

        let mut ranked: Vec<(f64, usize)> = self
            .skills
            .iter()
            .enumerate()
            .filter_map(|(idx, skill)| {
                let score = score_skill_match(&q_lower, &tokens, skill);
                if score > 0.0 {
                    Some((score, idx))
                } else {
                    None
                }
            })
            .collect();

        ranked.sort_by(|(sa, ia), (sb, ib)| {
            sb.total_cmp(sa)
                .then_with(|| {
                    self.skills[*ib]
                        .usage_count
                        .cmp(&self.skills[*ia].usage_count)
                })
                .then_with(|| self.skills[*ia].skill_id.cmp(&self.skills[*ib].skill_id))
        });

        let selected_indices: Vec<usize> = ranked.into_iter().take(limit).map(|(_, i)| i).collect();
        let mut results = Vec::with_capacity(selected_indices.len());
        let mut mutated = false;

        for idx in selected_indices {
            if let Some(skill) = self.skills.get_mut(idx) {
                skill.tier_loaded = skill.tier_loaded.max(1);
                skill.usage_count = skill.usage_count.saturating_add(1);
                mutated = true;
                results.push(SkillIndexEntry {
                    skill_id: skill.skill_id.clone(),
                    name: skill.name.clone(),
                    l0_summary: skill.l0_summary.clone(),
                    triggers: skill.triggers.clone(),
                    l1_outline: skill
                        .l1_outline
                        .clone()
                        .or_else(|| Some(format!("L1 summary: {}", skill.l0_summary))),
                    l2_uri: skill.l2_uri.clone(),
                    tier_loaded: skill.tier_loaded,
                    usage_count: skill.usage_count,
                });
            }
        }

        if mutated {
            self.save()?;
        }
        Ok(results)
    }

    /// Promotes a specific skill to L2 (`tier_loaded = 2`) and returns its full URI pointer.
    pub fn load_skill_l2(&mut self, skill_id: &str) -> Result<SkillIndexEntry, CoreError> {
        let Some(skill) = self
            .skills
            .iter_mut()
            .find(|s| s.skill_id == skill_id || s.name.eq_ignore_ascii_case(skill_id))
        else {
            return Err(CoreError::MemoryError(format!(
                "skill '{skill_id}' not found in skill index"
            )));
        };
        if skill.l2_uri.is_none() {
            return Err(CoreError::MemoryError(format!(
                "skill '{}' has no L2 URI configured",
                skill.skill_id
            )));
        }
        skill.tier_loaded = 2;
        skill.usage_count = skill.usage_count.saturating_add(1);
        let updated = skill.clone();
        self.save()?;
        Ok(updated)
    }

    /// Syncs parsed FreeHand [`SkillFrontMatter`] items into the L0/L1/L2 progressive skill index.
    pub fn sync_from_front_matters(
        &mut self,
        front_matters: &[SkillFrontMatter],
    ) -> Result<usize, CoreError> {
        let mut synced = 0usize;
        for fm in front_matters {
            let entry = SkillIndexEntry {
                skill_id: format!("skill-{}", sanitize_identifier(&fm.name, "skill")),
                name: fm.name.clone(),
                l0_summary: fm.description.clone(),
                triggers: fm.triggers.clone(),
                l1_outline: Some(format!(
                    "Triggers: {} | Tags: {}",
                    fm.triggers.join(", "),
                    fm.tags.join(", ")
                )),
                l2_uri: Some(format!("file://{}", fm.path.display())),
                tier_loaded: 0,
                usage_count: 0,
            };
            self.upsert_skill(entry)?;
            synced = synced.saturating_add(1);
        }
        Ok(synced)
    }

    /// Atomically persists the skill index with `0600` POSIX permissions (zero-clone serialization).
    pub fn save(&self) -> Result<(), CoreError> {
        let payload = SkillIndexFileRef {
            version: 1,
            skills: &self.skills,
        };
        let json = serde_json::to_string_pretty(&payload)?;
        write_private_file(&self.path, &json)
    }
}

pub(super) fn sanitize_unit(v: f64) -> f64 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

pub(super) fn edge_fingerprint(edge: &CausalMemoryEdge) -> String {
    format!(
        "{}\0{}\0{}",
        edge.symptom.trim().to_ascii_lowercase(),
        edge.root_cause.trim().to_ascii_lowercase(),
        edge.invariant.trim().to_ascii_lowercase()
    )
}

pub(super) fn parse_timestamp(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

pub(super) fn average_utility(edges: &[CausalMemoryEdge]) -> f64 {
    if edges.is_empty() {
        return 0.0;
    }
    let sum: f64 = edges.iter().map(|e| sanitize_unit(e.utility_score)).sum();
    sum / edges.len() as f64
}

pub(super) fn tokenize(input: &str) -> Vec<String> {
    let mut set = BTreeSet::new();
    for part in input.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-') {
        let lower = part.trim().to_ascii_lowercase();
        if lower.len() >= 2 {
            set.insert(lower);
        }
    }
    set.into_iter().collect()
}

fn score_skill_match(q_lower: &str, tokens: &[String], skill: &SkillIndexEntry) -> f64 {
    if q_lower.is_empty() {
        return 0.0;
    }
    let mut score = 0.0;
    for trigger in &skill.triggers {
        let t = trigger.trim().to_ascii_lowercase();
        if t.is_empty() {
            continue;
        }
        if q_lower == t || q_lower.contains(&t) {
            score += 3.0;
        } else if tokens.iter().any(|tok| t.contains(tok.as_str())) {
            score += 1.5;
        }
    }

    let name_l = skill.name.to_ascii_lowercase();
    if q_lower.contains(&name_l) || name_l.contains(q_lower) {
        score += 2.0;
    }

    let summary_l = skill.l0_summary.to_ascii_lowercase();
    for tok in tokens {
        if name_l.contains(tok.as_str()) {
            score += 1.0;
        }
        if summary_l.contains(tok.as_str()) {
            score += 0.5;
        }
    }

    if score > 0.0 {
        score + (f64::from(skill.usage_count.min(50)) * 0.01)
    } else {
        0.0
    }
}
