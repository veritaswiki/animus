//! Layer 2 (`CausalGraphStore`) and Layer 3 (`SkillIndexStore`) out-of-repo stores.
//!
//! Both stores persist atomically with strict POSIX `0700`/`0600` permissions under
//! `<profile>/memory/{causal-graph.json,skill-index.json}`.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use animus_protocol::security::{sha256_hex, truncate_utf8_bytes};
use animus_protocol::{
    AttributionVerdict, CausalMemoryEdge, MemoryDecayReport, MemoryDecayRequest, SkillIndexEntry,
    DEFAULT_MEMORY_DECAY_PRUNE_THRESHOLD,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::context::SkillFrontMatter;
use crate::error::CoreError;
use crate::fs_util::{ensure_private_dir, sanitize_identifier, write_private_file};

/// Filename for the Layer 2 episodic causal memory graph inside `<profile>/memory/`.
pub const CAUSAL_GRAPH_FILENAME: &str = "causal-graph.json";

/// Filename for the Layer 3 progressive L0/L1/L2 skill index inside `<profile>/memory/`.
pub const SKILL_INDEX_FILENAME: &str = "skill-index.json";

const MAX_L0_SUMMARY_BYTES: usize = 240;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CausalGraphFile {
    version: u32,
    #[serde(default)]
    edges: Vec<CausalMemoryEdge>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SkillIndexFile {
    version: u32,
    #[serde(default)]
    skills: Vec<SkillIndexEntry>,
}

/// Returns `true` if a [`CausalMemoryEdge`] is protected from decay pruning because it has
/// prevented multiple failures (`prevented_failures >= 2`) or represents an `IdentityInvariant`.
pub fn is_protected_invariant(edge: &CausalMemoryEdge) -> bool {
    if edge.prevented_failures >= 2 {
        return true;
    }
    let blast = edge.blast_radius.to_ascii_lowercase();
    let inv = edge.invariant.to_ascii_lowercase();
    let id = edge.edge_id.to_ascii_lowercase();
    blast.contains("identity_invariant")
        || blast.contains("identity-invariant")
        || inv.contains("identity_invariant")
        || inv.contains("identity invariant")
        || id.starts_with("inv-")
}

/// Layer 2 — Persistent episodic causal memory graph (`<profile>/memory/causal-graph.json`).
#[derive(Debug, Clone)]
pub struct CausalGraphStore {
    path: PathBuf,
    edges: Vec<CausalMemoryEdge>,
}

impl CausalGraphStore {
    /// Opens or initializes the causal graph store under `memory_dir` (`0700` dir, `0600` file).
    pub fn open(memory_dir: impl AsRef<Path>) -> Result<Self, CoreError> {
        let dir = memory_dir.as_ref();
        ensure_private_dir(dir)?;
        let path = dir.join(CAUSAL_GRAPH_FILENAME);
        let edges = if path.exists() {
            let raw = fs::read_to_string(&path)?;
            if raw.trim().is_empty() {
                Vec::new()
            } else if let Ok(file) = serde_json::from_str::<CausalGraphFile>(&raw) {
                if file.version > 1 {
                    return Err(CoreError::MemoryError(format!(
                        "unsupported causal graph schema version {} (max supported: 1)",
                        file.version
                    )));
                }
                file.edges
            } else {
                serde_json::from_str::<Vec<CausalMemoryEdge>>(&raw)?
            }
        } else {
            Vec::new()
        };
        Ok(Self { path, edges })
    }

    /// Backing JSON file path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Returns all stored causal memory edges.
    pub fn list_edges(&self) -> &[CausalMemoryEdge] {
        &self.edges
    }

    /// Looks up an edge by `edge_id`.
    pub fn get_edge(&self, edge_id: &str) -> Option<&CausalMemoryEdge> {
        self.edges.iter().find(|e| e.edge_id == edge_id)
    }

    /// Records a new [`CausalMemoryEdge`] or deduplicates and merges into an existing matching
    /// edge (applying a prevented-failure utility boost) and atomically persists (`0600`).
    pub fn record_edge(
        &mut self,
        mut edge: CausalMemoryEdge,
    ) -> Result<CausalMemoryEdge, CoreError> {
        let now = Utc::now().to_rfc3339();
        edge.symptom = edge.symptom.trim().to_string();
        edge.root_cause = edge.root_cause.trim().to_string();
        edge.invariant = edge.invariant.trim().to_string();
        edge.verification = edge.verification.trim().to_string();
        edge.blast_radius = edge.blast_radius.trim().to_string();
        edge.utility_score = sanitize_unit(edge.utility_score);
        edge.surprise_weight = sanitize_unit(edge.surprise_weight);

        if edge.symptom.is_empty() || edge.invariant.is_empty() {
            return Err(CoreError::MemoryError(
                "causal edge requires non-empty symptom and invariant".to_string(),
            ));
        }

        if edge.edge_id.trim().is_empty() {
            let fp = edge_fingerprint(&edge);
            let digest = sha256_hex(fp.as_bytes());
            edge.edge_id = format!("edge-{}", &digest[..12]);
        }
        if edge.created_at.trim().is_empty() {
            edge.created_at = now.clone();
        }
        if edge.last_used_at.trim().is_empty() {
            edge.last_used_at = now.clone();
        }

        let incoming_fp = edge_fingerprint(&edge);
        if let Some(existing) = self
            .edges
            .iter_mut()
            .find(|e| e.edge_id == edge.edge_id || edge_fingerprint(e) == incoming_fp)
        {
            let added_hits = edge.hit_count.max(1);
            existing.hit_count = existing.hit_count.saturating_add(added_hits);
            existing.prevented_failures = existing
                .prevented_failures
                .saturating_add(edge.prevented_failures);

            let prevention_boost = f64::from(edge.prevented_failures) * 0.08;
            let hit_boost = 0.03;
            existing.utility_score =
                (existing.utility_score.max(edge.utility_score) + prevention_boost + hit_boost)
                    .clamp(0.0, 1.0);
            existing.surprise_weight = existing
                .surprise_weight
                .max(edge.surprise_weight)
                .clamp(0.0, 1.0);
            existing.last_used_at = now;

            if !edge.verification.is_empty() {
                existing.verification = edge.verification;
            }
            if !edge.blast_radius.is_empty() {
                existing.blast_radius = edge.blast_radius;
            }
            if edge.attribution_verdict == AttributionVerdict::Attributed {
                existing.attribution_verdict = AttributionVerdict::Attributed;
            }
            if edge.promoted_to_federated {
                existing.promoted_to_federated = true;
            }

            let merged = existing.clone();
            self.save()?;
            return Ok(merged);
        }

        if edge.hit_count == 0 {
            edge.hit_count = 1;
        }
        if edge.prevented_failures > 0 {
            let boost = (f64::from(edge.prevented_failures) * 0.05).min(0.25);
            edge.utility_score = (edge.utility_score + boost).clamp(0.0, 1.0);
        }

        let stored = edge.clone();
        self.edges.push(edge);
        self.save()?;
        Ok(stored)
    }

    /// Recalls matching causal edges ranked by hybrid `keyword + utility + surprise` score,
    /// automatically skipping `Confounded` / `NoEntry` edges and low-utility non-invariant edges.
    pub fn recall_by_query(&self, query: &str, limit: usize) -> Vec<CausalMemoryEdge> {
        if limit == 0 {
            return Vec::new();
        }
        let tokens = tokenize(query);
        let mut scored: Vec<(f64, &CausalMemoryEdge)> = self
            .edges
            .iter()
            .filter_map(|edge| {
                if matches!(
                    edge.attribution_verdict,
                    AttributionVerdict::Confounded | AttributionVerdict::NoEntry
                ) {
                    return None;
                }
                if !is_protected_invariant(edge)
                    && edge.utility_score < DEFAULT_MEMORY_DECAY_PRUNE_THRESHOLD
                {
                    return None;
                }
                let kw_score = if tokens.is_empty() {
                    1.0
                } else {
                    keyword_overlap_score(&tokens, edge)
                };
                if !tokens.is_empty() && kw_score <= 0.0 {
                    return None;
                }
                let prevention_bonus = f64::from(edge.prevented_failures.min(5)) * 0.02;
                let hybrid = 0.50 * kw_score
                    + 0.35 * sanitize_unit(edge.utility_score)
                    + 0.15 * sanitize_unit(edge.surprise_weight)
                    + prevention_bonus;
                Some((hybrid, edge))
            })
            .collect();

        scored.sort_by(|(sa, ea), (sb, eb)| {
            sb.total_cmp(sa)
                .then_with(|| eb.utility_score.total_cmp(&ea.utility_score))
                .then_with(|| ea.edge_id.cmp(&eb.edge_id))
        });

        scored
            .into_iter()
            .take(limit)
            .map(|(_, edge)| edge.clone())
            .collect()
    }

    /// Recalls edges matching `query`, bumping `hit_count` and `last_used_at` for recalled hits.
    pub fn recall_and_touch(
        &mut self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<CausalMemoryEdge>, CoreError> {
        let recalled = self.recall_by_query(query, limit);
        if recalled.is_empty() {
            return Ok(recalled);
        }
        let now = Utc::now().to_rfc3339();
        let hit_ids: BTreeSet<String> = recalled.iter().map(|e| e.edge_id.clone()).collect();
        for edge in &mut self.edges {
            if hit_ids.contains(&edge.edge_id) {
                edge.hit_count = edge.hit_count.saturating_add(1);
                edge.last_used_at = now.clone();
            }
        }
        self.save()?;
        Ok(self
            .edges
            .iter()
            .filter(|e| hit_ids.contains(&e.edge_id))
            .cloned()
            .collect())
    }

    /// Runs exponential half-life utility decay and prunes confounded / stale edges (respecting
    /// `dry_run` and protecting invariants with `prevented_failures >= 2` or `IdentityInvariant`).
    pub fn run_decay_and_prune(
        &mut self,
        req: &MemoryDecayRequest,
    ) -> Result<MemoryDecayReport, CoreError> {
        self.run_decay_and_prune_at(req, Utc::now())
    }

    /// Deterministic clock-injected variant of [`Self::run_decay_and_prune`].
    pub fn run_decay_and_prune_at(
        &mut self,
        req: &MemoryDecayRequest,
        now: DateTime<Utc>,
    ) -> Result<MemoryDecayReport, CoreError> {
        if !req.half_life_days.is_finite() || req.half_life_days <= 0.0 {
            return Err(CoreError::MemoryError(
                "half_life_days must be a finite positive number".to_string(),
            ));
        }
        if !req.prune_threshold.is_finite() || !(0.0..=1.0).contains(&req.prune_threshold) {
            return Err(CoreError::MemoryError(
                "prune_threshold must be between 0.0 and 1.0".to_string(),
            ));
        }

        let evaluated_edges = self.edges.len();
        let avg_utility_before = average_utility(&self.edges);

        let mut decayed_edges = 0usize;
        let mut pruned_edges = 0usize;
        let mut preserved_invariants = 0usize;
        let mut kept: Vec<CausalMemoryEdge> = Vec::with_capacity(evaluated_edges);

        for edge in &self.edges {
            let mut next = edge.clone();

            // Confounded edges are always pruned regardless of utility.
            if next.attribution_verdict == AttributionVerdict::Confounded {
                pruned_edges = pruned_edges.saturating_add(1);
                continue;
            }

            if is_protected_invariant(&next) {
                preserved_invariants = preserved_invariants.saturating_add(1);
                kept.push(next);
                continue;
            }

            let reference_time = parse_timestamp(&next.last_used_at)
                .or_else(|| parse_timestamp(&next.created_at))
                .unwrap_or(now);
            let elapsed_secs = (now - reference_time).num_seconds().max(0) as f64;
            let elapsed_days = elapsed_secs / 86_400.0;
            let decay_factor = 0.5_f64.powf(elapsed_days / req.half_life_days);
            let decayed = (sanitize_unit(next.utility_score) * decay_factor).clamp(0.0, 1.0);

            if decayed + 1e-9 < next.utility_score {
                decayed_edges = decayed_edges.saturating_add(1);
            }
            next.utility_score = decayed;

            if next.utility_score < req.prune_threshold {
                pruned_edges = pruned_edges.saturating_add(1);
            } else {
                kept.push(next);
            }
        }

        let avg_utility_after = average_utility(&kept);

        if !req.dry_run {
            self.edges = kept;
            self.save()?;
        }

        Ok(MemoryDecayReport {
            evaluated_edges,
            decayed_edges,
            pruned_edges,
            preserved_invariants,
            avg_utility_before,
            avg_utility_after,
            dry_run: req.dry_run,
        })
    }

    /// Marks an edge as promoted to federated memory and persists atomically (`0600`).
    pub fn mark_promoted(&mut self, edge_id: &str) -> Result<CausalMemoryEdge, CoreError> {
        let Some(edge) = self.edges.iter_mut().find(|e| e.edge_id == edge_id) else {
            return Err(CoreError::MemoryError(format!(
                "causal memory edge '{edge_id}' not found"
            )));
        };
        edge.promoted_to_federated = true;
        let updated = edge.clone();
        self.save()?;
        Ok(updated)
    }

    /// Atomically replaces the stored causal edge collection and persists (`0600`).
    pub fn replace_edges(&mut self, edges: Vec<CausalMemoryEdge>) -> Result<(), CoreError> {
        self.edges = edges;
        self.save()
    }

    /// Atomically persists the graph with `0600` POSIX permissions.
    pub fn save(&self) -> Result<(), CoreError> {
        let payload = CausalGraphFile {
            version: 1,
            edges: self.edges.clone(),
        };
        let json = serde_json::to_string_pretty(&payload)?;
        write_private_file(&self.path, &json)
    }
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

    /// Atomically persists the skill index with `0600` POSIX permissions.
    pub fn save(&self) -> Result<(), CoreError> {
        let payload = SkillIndexFile {
            version: 1,
            skills: self.skills.clone(),
        };
        let json = serde_json::to_string_pretty(&payload)?;
        write_private_file(&self.path, &json)
    }
}

fn sanitize_unit(v: f64) -> f64 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn edge_fingerprint(edge: &CausalMemoryEdge) -> String {
    format!(
        "{}\0{}\0{}",
        edge.symptom.trim().to_ascii_lowercase(),
        edge.root_cause.trim().to_ascii_lowercase(),
        edge.invariant.trim().to_ascii_lowercase()
    )
}

fn parse_timestamp(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

fn average_utility(edges: &[CausalMemoryEdge]) -> f64 {
    if edges.is_empty() {
        return 0.0;
    }
    let sum: f64 = edges.iter().map(|e| sanitize_unit(e.utility_score)).sum();
    sum / edges.len() as f64
}

fn tokenize(input: &str) -> Vec<String> {
    let mut set = BTreeSet::new();
    for part in input.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-') {
        let lower = part.trim().to_ascii_lowercase();
        if lower.len() >= 2 {
            set.insert(lower);
        }
    }
    set.into_iter().collect()
}

fn keyword_overlap_score(tokens: &[String], edge: &CausalMemoryEdge) -> f64 {
    let haystack = format!(
        "{} {} {} {} {}",
        edge.symptom, edge.root_cause, edge.invariant, edge.verification, edge.blast_radius
    )
    .to_ascii_lowercase();
    let matched = tokens
        .iter()
        .filter(|tok| haystack.contains(tok.as_str()))
        .count();
    if matched == 0 {
        0.0
    } else {
        matched as f64 / tokens.len() as f64
    }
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
