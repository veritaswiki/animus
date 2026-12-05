//! Progressive L0/L1/L2 Skill Index Store (split from `stores.rs` for Gate 8 modularity).

#![forbid(unsafe_code)]

use std::collections::{BTreeSet, HashMap, HashSet};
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

#[derive(Debug, Clone)]
struct SkillMeta {
    name_l: String,
    summary_l: String,
    triggers_l: Vec<String>,
}

/// Layer 3 — Progressive L0/L1/L2 Skill / Tool index (`<profile>/memory/skill-index.json`).
#[derive(Debug, Clone)]
pub struct SkillIndexStore {
    path: PathBuf,
    skills: Vec<SkillIndexEntry>,
    meta: Vec<SkillMeta>,
    by_id: HashMap<String, usize>,
    by_name_lower: HashMap<String, usize>,
    token_index: HashMap<String, Vec<usize>>,
}

impl SkillIndexStore {
    fn compute_meta(skill: &SkillIndexEntry) -> SkillMeta {
        SkillMeta {
            name_l: skill.name.to_ascii_lowercase(),
            summary_l: skill.l0_summary.to_ascii_lowercase(),
            triggers_l: skill
                .triggers
                .iter()
                .map(|t| t.trim().to_ascii_lowercase())
                .filter(|t| !t.is_empty())
                .collect(),
        }
    }

    fn index_skill_tokens(
        meta: &SkillMeta,
        idx: usize,
        token_index: &mut HashMap<String, Vec<usize>>,
    ) {
        let mut seen = HashSet::new();
        for tok in tokenize(&meta.name_l)
            .into_iter()
            .chain(tokenize(&meta.summary_l))
            .chain(meta.triggers_l.iter().flat_map(|t| tokenize(t)))
        {
            if seen.insert(tok.clone()) {
                token_index.entry(tok).or_default().push(idx);
            }
        }
    }

    fn rebuild_indices(&mut self) {
        self.meta.clear();
        self.meta.reserve(self.skills.len());
        self.by_id.clear();
        self.by_id.reserve(self.skills.len());
        self.by_name_lower.clear();
        self.by_name_lower.reserve(self.skills.len());
        self.token_index.clear();

        for (idx, skill) in self.skills.iter().enumerate() {
            let m = Self::compute_meta(skill);
            self.by_id.insert(skill.skill_id.clone(), idx);
            self.by_name_lower.insert(m.name_l.clone(), idx);
            Self::index_skill_tokens(&m, idx, &mut self.token_index);
            self.meta.push(m);
        }
    }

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
        let mut store = Self {
            path,
            skills,
            meta: Vec::new(),
            by_id: HashMap::new(),
            by_name_lower: HashMap::new(),
            token_index: HashMap::new(),
        };
        store.rebuild_indices();
        Ok(store)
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

    fn upsert_in_memory(&mut self, mut entry: SkillIndexEntry) -> Result<usize, CoreError> {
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

        let name_l = entry.name.to_ascii_lowercase();
        let existing_idx = self
            .by_id
            .get(&entry.skill_id)
            .copied()
            .or_else(|| self.by_name_lower.get(&name_l).copied());

        if let Some(idx) = existing_idx {
            if let Some(existing) = self.skills.get_mut(idx) {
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
                let m = Self::compute_meta(existing);
                self.by_id.insert(existing.skill_id.clone(), idx);
                self.by_name_lower.insert(m.name_l.clone(), idx);
                Self::index_skill_tokens(&m, idx, &mut self.token_index);
                if let Some(slot) = self.meta.get_mut(idx) {
                    *slot = m;
                }
            }
            return Ok(idx);
        }

        let idx = self.skills.len();
        let m = Self::compute_meta(&entry);
        self.by_id.insert(entry.skill_id.clone(), idx);
        self.by_name_lower.insert(m.name_l.clone(), idx);
        Self::index_skill_tokens(&m, idx, &mut self.token_index);
        self.meta.push(m);
        self.skills.push(entry);
        Ok(idx)
    }

    /// Inserts or updates a progressive skill entry (bounding L0 summary length) and saves (`0600`).
    pub fn upsert_skill(&mut self, entry: SkillIndexEntry) -> Result<SkillIndexEntry, CoreError> {
        let idx = self.upsert_in_memory(entry)?;
        self.save()?;
        Ok(self.skills[idx].clone())
    }

    /// Batch-upserts multiple skill entries in O(N) memory time and performs a single atomic disk write,
    /// avoiding both N+1 full-file rewrites and O(N^2) linear scans during manifest synchronization.
    pub fn upsert_skills_batch<I>(&mut self, entries: I) -> Result<usize, CoreError>
    where
        I: IntoIterator<Item = SkillIndexEntry>,
    {
        let mut count = 0usize;
        for entry in entries {
            let _ = self.upsert_in_memory(entry)?;
            count = count.saturating_add(1);
        }
        if count > 0 {
            self.save()?;
        }
        Ok(count)
    }

    /// Matches skills against `query` by trigger / name / L0 summary using the inverted token index
    /// (O(K) candidate scoring instead of O(N*L) full-table scans) and promotes matches to L1.
    pub fn match_skills_l1(
        &mut self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<SkillIndexEntry>, CoreError> {
        if limit == 0 || self.skills.is_empty() {
            return Ok(Vec::new());
        }
        let q_lower = query.trim().to_ascii_lowercase();
        if q_lower.is_empty() {
            return Ok(Vec::new());
        }
        let tokens = tokenize(&q_lower);

        let mut ranked: Vec<(f64, usize)> = Vec::new();
        if !tokens.is_empty() {
            let mut candidates: Vec<usize> = Vec::new();
            let mut seen: HashSet<usize> = HashSet::new();
            for tok in &tokens {
                if let Some(postings) = self.token_index.get(tok) {
                    for &idx in postings {
                        if seen.insert(idx) {
                            candidates.push(idx);
                        }
                    }
                }
            }
            for idx in candidates {
                let score = score_skill_meta(
                    &q_lower,
                    &tokens,
                    &self.meta[idx],
                    self.skills[idx].usage_count,
                );
                if score > 0.0 {
                    ranked.push((score, idx));
                }
            }
        }

        // Substring fallback only when inverted token index yields zero hits (e.g., partial token prefix).
        if ranked.is_empty() {
            for (idx, meta) in self.meta.iter().enumerate() {
                let score = score_skill_meta(&q_lower, &tokens, meta, self.skills[idx].usage_count);
                if score > 0.0 {
                    ranked.push((score, idx));
                }
            }
        }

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

    /// Promotes a specific skill to L2 (`tier_loaded = 2`) in O(1) lookup time.
    pub fn load_skill_l2(&mut self, skill_id: &str) -> Result<SkillIndexEntry, CoreError> {
        let idx = self.by_id.get(skill_id).copied().or_else(|| {
            self.by_name_lower
                .get(&skill_id.to_ascii_lowercase())
                .copied()
        });
        let Some(skill) = idx.and_then(|i| self.skills.get_mut(i)) else {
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

    /// Syncs parsed FreeHand [`SkillFrontMatter`] items in O(N) with a single atomic save.
    pub fn sync_from_front_matters(
        &mut self,
        front_matters: &[SkillFrontMatter],
    ) -> Result<usize, CoreError> {
        let entries = front_matters.iter().map(|fm| SkillIndexEntry {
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
        });
        self.upsert_skills_batch(entries)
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

fn score_skill_meta(q_lower: &str, tokens: &[String], meta: &SkillMeta, usage_count: u32) -> f64 {
    if q_lower.is_empty() {
        return 0.0;
    }
    let mut score = 0.0;
    for t in &meta.triggers_l {
        if q_lower == t || q_lower.contains(t.as_str()) {
            score += 3.0;
        } else if tokens.iter().any(|tok| t.contains(tok.as_str())) {
            score += 1.5;
        }
    }

    if q_lower.contains(meta.name_l.as_str()) || meta.name_l.contains(q_lower) {
        score += 2.0;
    }

    for tok in tokens {
        if meta.name_l.contains(tok.as_str()) {
            score += 1.0;
        }
        if meta.summary_l.contains(tok.as_str()) {
            score += 0.5;
        }
    }

    if score > 0.0 {
        score + (f64::from(usage_count.min(50)) * 0.01)
    } else {
        0.0
    }
}
