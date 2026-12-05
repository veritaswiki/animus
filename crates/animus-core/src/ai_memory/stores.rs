//! Layer 2 (`CausalGraphStore`) and Layer 3 (`SkillIndexStore`) out-of-repo stores.
//!
//! Both stores persist atomically with strict POSIX `0700`/`0600` permissions under
//! `<profile>/memory/{causal-graph.json,skill-index.json}`.

use std::collections::{BTreeSet, HashMap};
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

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CausalGraphFileRef<'a> {
    version: u32,
    edges: &'a [CausalMemoryEdge],
}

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

/// Precomputed per-edge index metadata avoiding repeated lowercase & RFC3339 parsing on hot paths.
#[derive(Debug, Clone, Copy)]
struct EdgeMeta {
    is_protected: bool,
    ref_unix_secs: Option<i64>,
}

fn compute_edge_meta(edge: &CausalMemoryEdge) -> EdgeMeta {
    let ref_unix_secs = parse_timestamp(&edge.last_used_at)
        .or_else(|| parse_timestamp(&edge.created_at))
        .map(|dt| dt.timestamp());
    EdgeMeta {
        is_protected: is_protected_invariant(edge),
        ref_unix_secs,
    }
}

fn index_edge_tokens(edge: &CausalMemoryEdge, idx: usize, token_index: &mut HashMap<String, Vec<usize>>) {
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for field in [
        edge.symptom.as_str(),
        edge.root_cause.as_str(),
        edge.invariant.as_str(),
        edge.verification.as_str(),
        edge.blast_radius.as_str(),
    ] {
        for part in field.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-') {
            let trimmed = part.trim();
            if trimmed.len() >= 2 {
                let lower = trimmed.to_ascii_lowercase();
                if seen.insert(lower.clone()) {
                    token_index.entry(lower).or_default().push(idx);
                }
            }
        }
    }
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
///
/// Maintains O(1) ID/fingerprint indices, pre-parsed decay metadata, and an inverted token index
/// for sub-millisecond recall over 10,000+ edges.
#[derive(Debug, Clone)]
pub struct CausalGraphStore {
    path: PathBuf,
    edges: Vec<CausalMemoryEdge>,
    meta: Vec<EdgeMeta>,
    by_id: HashMap<String, usize>,
    by_fp: HashMap<String, usize>,
    token_index: HashMap<String, Vec<usize>>,
}

impl CausalGraphStore {
    fn rebuild_indices(&mut self) {
        let n = self.edges.len();
        self.meta.clear();
        self.meta.reserve(n);
        self.by_id.clear();
        self.by_id.reserve(n);
        self.by_fp.clear();
        self.by_fp.reserve(n);
        self.token_index.clear();

        for (idx, edge) in self.edges.iter().enumerate() {
            self.meta.push(compute_edge_meta(edge));
            self.by_id.insert(edge.edge_id.clone(), idx);
            self.by_fp.insert(edge_fingerprint(edge), idx);
            if !matches!(
                edge.attribution_verdict,
                AttributionVerdict::Confounded | AttributionVerdict::NoEntry
            ) {
                index_edge_tokens(edge, idx, &mut self.token_index);
            }
        }
    }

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
        let mut store = Self {
            path,
            edges,
            meta: Vec::new(),
            by_id: HashMap::new(),
            by_fp: HashMap::new(),
            token_index: HashMap::new(),
        };
        store.rebuild_indices();
        Ok(store)
    }

    /// Backing JSON file path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Returns all stored causal memory edges.
    pub fn list_edges(&self) -> &[CausalMemoryEdge] {
        &self.edges
    }

    /// Looks up an edge by `edge_id` in O(1) time.
    pub fn get_edge(&self, edge_id: &str) -> Option<&CausalMemoryEdge> {
        self.by_id.get(edge_id).and_then(|&idx| self.edges.get(idx))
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
        let existing_idx = self
            .by_id
            .get(&edge.edge_id)
            .copied()
            .or_else(|| self.by_fp.get(&incoming_fp).copied());
        if let Some(idx) = existing_idx {
            if let Some(existing) = self.edges.get_mut(idx) {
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
                if let Some(m) = self.meta.get_mut(idx) {
                    *m = compute_edge_meta(&merged);
                }
                if !matches!(
                    merged.attribution_verdict,
                    AttributionVerdict::Confounded | AttributionVerdict::NoEntry
                ) {
                    index_edge_tokens(&merged, idx, &mut self.token_index);
                }
                self.save()?;
                return Ok(merged);
            }
        }

        if edge.hit_count == 0 {
            edge.hit_count = 1;
        }
        if edge.prevented_failures > 0 {
            let boost = (f64::from(edge.prevented_failures) * 0.05).min(0.25);
            edge.utility_score = (edge.utility_score + boost).clamp(0.0, 1.0);
        }

        let new_idx = self.edges.len();
        let meta = compute_edge_meta(&edge);
        let stored = edge.clone();
        self.by_id.insert(edge.edge_id.clone(), new_idx);
        self.by_fp.insert(incoming_fp, new_idx);
        if !matches!(
            edge.attribution_verdict,
            AttributionVerdict::Confounded | AttributionVerdict::NoEntry
        ) {
            index_edge_tokens(&edge, new_idx, &mut self.token_index);
        }
        self.meta.push(meta);
        self.edges.push(edge);
        self.save()?;
        Ok(stored)
    }

    /// Recalls matching causal edges ranked by hybrid `keyword + utility + surprise` score,
    /// using the prebuilt inverted token index and partial Top-K selection (`O(Q + M_cand + K log K)`).
    pub fn recall_by_query(&self, query: &str, limit: usize) -> Vec<CausalMemoryEdge> {
        if limit == 0 || self.edges.is_empty() {
            return Vec::new();
        }
        let tokens = tokenize(query);
        let mut scored: Vec<(f64, usize)> = Vec::new();

        if tokens.is_empty() {
            scored.reserve(self.edges.len().min(limit * 4));
            for (idx, edge) in self.edges.iter().enumerate() {
                if matches!(
                    edge.attribution_verdict,
                    AttributionVerdict::Confounded | AttributionVerdict::NoEntry
                ) {
                    continue;
                }
                let is_prot = self.meta.get(idx).is_some_and(|m| m.is_protected);
                if !is_prot && edge.utility_score < DEFAULT_MEMORY_DECAY_PRUNE_THRESHOLD {
                    continue;
                }
                let prevention_bonus = f64::from(edge.prevented_failures.min(5)) * 0.02;
                let hybrid = 0.50
                    + 0.35 * sanitize_unit(edge.utility_score)
                    + 0.15 * sanitize_unit(edge.surprise_weight)
                    + prevention_bonus;
                scored.push((hybrid, idx));
            }
        } else {
            let mut matched_counts = vec![0u16; self.edges.len()];
            let mut token_stamp = vec![0u16; self.edges.len()];
            let mut candidates: Vec<usize> = Vec::new();

            for (t_idx, tok) in tokens.iter().enumerate() {
                let stamp = (t_idx as u16).saturating_add(1);
                // O(1) exact token lookup fast path; fall back to substring scan only on miss.
                if let Some(posting) = self.token_index.get(tok.as_str()) {
                    for &edge_idx in posting {
                        if let Some(st) = token_stamp.get_mut(edge_idx) {
                            if *st != stamp {
                                *st = stamp;
                                if let Some(cnt) = matched_counts.get_mut(edge_idx) {
                                    if *cnt == 0 {
                                        candidates.push(edge_idx);
                                    }
                                    *cnt = cnt.saturating_add(1);
                                }
                            }
                        }
                    }
                } else {
                    for (vocab_key, posting) in &self.token_index {
                        if vocab_key.contains(tok.as_str()) {
                            for &edge_idx in posting {
                                if let Some(st) = token_stamp.get_mut(edge_idx) {
                                    if *st != stamp {
                                        *st = stamp;
                                        if let Some(cnt) = matched_counts.get_mut(edge_idx) {
                                            if *cnt == 0 {
                                                candidates.push(edge_idx);
                                            }
                                            *cnt = cnt.saturating_add(1);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            let denom = tokens.len() as f64;
            scored.reserve(candidates.len());
            for idx in candidates {
                let Some(edge) = self.edges.get(idx) else {
                    continue;
                };
                if matches!(
                    edge.attribution_verdict,
                    AttributionVerdict::Confounded | AttributionVerdict::NoEntry
                ) {
                    continue;
                }
                let is_prot = self.meta.get(idx).is_some_and(|m| m.is_protected);
                if !is_prot && edge.utility_score < DEFAULT_MEMORY_DECAY_PRUNE_THRESHOLD {
                    continue;
                }
                let hits = matched_counts.get(idx).copied().unwrap_or(0);
                if hits == 0 {
                    continue;
                }
                let kw_score = f64::from(hits) / denom;
                let prevention_bonus = f64::from(edge.prevented_failures.min(5)) * 0.02;
                let hybrid = 0.50 * kw_score
                    + 0.35 * sanitize_unit(edge.utility_score)
                    + 0.15 * sanitize_unit(edge.surprise_weight)
                    + prevention_bonus;
                scored.push((hybrid, idx));
            }
        }

        let cmp = |(sa, ia): &(f64, usize), (sb, ib): &(f64, usize)| {
            let ea = self.edges.get(*ia);
            let eb = self.edges.get(*ib);
            sb.total_cmp(sa).then_with(|| match (ea, eb) {
                (Some(a), Some(b)) => b
                    .utility_score
                    .total_cmp(&a.utility_score)
                    .then_with(|| a.edge_id.cmp(&b.edge_id)),
                _ => ia.cmp(ib),
            })
        };

        if scored.len() > limit {
            scored.select_nth_unstable_by(limit, cmp);
            scored.truncate(limit);
        }
        scored.sort_by(cmp);

        scored
            .into_iter()
            .filter_map(|(_, idx)| self.edges.get(idx).cloned())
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

        let now_secs = now.timestamp();
        let inv_half_life_secs = -1.0 / (req.half_life_days * 86_400.0);

        let mut decayed_edges = 0usize;
        let mut pruned_edges = 0usize;
        let mut preserved_invariants = 0usize;
        let mut kept_utility_sum = 0.0_f64;
        let mut kept_count = 0usize;

        if req.dry_run {
            // Zero-clone, zero-allocation dry-run decay evaluation using pre-parsed timestamps & exp2.
            for (idx, edge) in self.edges.iter().enumerate() {
                if edge.attribution_verdict == AttributionVerdict::Confounded {
                    pruned_edges = pruned_edges.saturating_add(1);
                    continue;
                }
                let meta = self.meta.get(idx).copied().unwrap_or_else(|| compute_edge_meta(edge));
                if meta.is_protected {
                    preserved_invariants = preserved_invariants.saturating_add(1);
                    kept_utility_sum += sanitize_unit(edge.utility_score);
                    kept_count = kept_count.saturating_add(1);
                    continue;
                }
                let elapsed_secs = now_secs
                    .saturating_sub(meta.ref_unix_secs.unwrap_or(now_secs))
                    .max(0) as f64;
                let decay_factor = (elapsed_secs * inv_half_life_secs).exp2();
                let decayed = (sanitize_unit(edge.utility_score) * decay_factor).clamp(0.0, 1.0);
                if decayed + 1e-9 < edge.utility_score {
                    decayed_edges = decayed_edges.saturating_add(1);
                }
                if decayed < req.prune_threshold {
                    pruned_edges = pruned_edges.saturating_add(1);
                } else {
                    kept_utility_sum += decayed;
                    kept_count = kept_count.saturating_add(1);
                }
            }
        } else {
            // In-place compaction: zero cloning of kept edges, O(N) single pass.
            let mut write_idx = 0usize;
            for read_idx in 0..self.edges.len() {
                let meta = self
                    .meta
                    .get(read_idx)
                    .copied()
                    .unwrap_or_else(|| compute_edge_meta(&self.edges[read_idx]));
                let keep = {
                    let edge = &mut self.edges[read_idx];
                    if edge.attribution_verdict == AttributionVerdict::Confounded {
                        pruned_edges = pruned_edges.saturating_add(1);
                        false
                    } else if meta.is_protected {
                        preserved_invariants = preserved_invariants.saturating_add(1);
                        kept_utility_sum += sanitize_unit(edge.utility_score);
                        kept_count = kept_count.saturating_add(1);
                        true
                    } else {
                        let elapsed_secs = now_secs
                            .saturating_sub(meta.ref_unix_secs.unwrap_or(now_secs))
                            .max(0) as f64;
                        let decay_factor = (elapsed_secs * inv_half_life_secs).exp2();
                        let decayed =
                            (sanitize_unit(edge.utility_score) * decay_factor).clamp(0.0, 1.0);
                        if decayed + 1e-9 < edge.utility_score {
                            decayed_edges = decayed_edges.saturating_add(1);
                        }
                        edge.utility_score = decayed;
                        if decayed < req.prune_threshold {
                            pruned_edges = pruned_edges.saturating_add(1);
                            false
                        } else {
                            kept_utility_sum += decayed;
                            kept_count = kept_count.saturating_add(1);
                            true
                        }
                    }
                };
                if keep {
                    if write_idx != read_idx {
                        self.edges.swap(write_idx, read_idx);
                    }
                    write_idx += 1;
                }
            }
            self.edges.truncate(write_idx);
            self.rebuild_indices();
            self.save()?;
        }

        let avg_utility_after = if kept_count == 0 {
            0.0
        } else {
            kept_utility_sum / kept_count as f64
        };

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

    /// Marks an edge as promoted to federated memory in O(1) lookup and persists atomically (`0600`).
    pub fn mark_promoted(&mut self, edge_id: &str) -> Result<CausalMemoryEdge, CoreError> {
        let Some(&idx) = self.by_id.get(edge_id) else {
            return Err(CoreError::MemoryError(format!(
                "causal memory edge '{edge_id}' not found"
            )));
        };
        let Some(edge) = self.edges.get_mut(idx) else {
            return Err(CoreError::MemoryError(format!(
                "causal memory edge '{edge_id}' not found"
            )));
        };
        edge.promoted_to_federated = true;
        let updated = edge.clone();
        self.save()?;
        Ok(updated)
    }

    /// Atomically replaces the stored causal edge collection, rebuilds indices, and persists (`0600`).
    pub fn replace_edges(&mut self, edges: Vec<CausalMemoryEdge>) -> Result<(), CoreError> {
        self.edges = edges;
        self.rebuild_indices();
        self.save()
    }

    /// Atomically persists the graph with `0600` POSIX permissions (zero-clone serialization).
    pub fn save(&self) -> Result<(), CoreError> {
        let payload = CausalGraphFileRef {
            version: 1,
            edges: &self.edges,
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
