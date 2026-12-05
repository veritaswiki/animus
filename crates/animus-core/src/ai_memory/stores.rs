//! Layer 2 (`CausalGraphStore`) and Layer 3 (`SkillIndexStore`) out-of-repo stores.
//!
//! Both stores persist atomically with strict POSIX `0700`/`0600` permissions under
//! `<profile>/memory/{causal-graph.json,skill-index.json}`.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use animus_protocol::security::sha256_hex;
use animus_protocol::{
    AttributionVerdict, CausalMemoryEdge, MemoryDecayReport, MemoryDecayRequest,
    DEFAULT_MEMORY_DECAY_PRUNE_THRESHOLD,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::skill_store::{
    average_utility, edge_fingerprint, parse_timestamp, sanitize_unit, tokenize,
};
use crate::error::CoreError;
use crate::fs_util::{ensure_private_dir, write_private_file};

/// Filename for the Layer 2 episodic causal memory graph inside `<profile>/memory/`.
pub const CAUSAL_GRAPH_FILENAME: &str = "causal-graph.json";

/// Filename for the Layer 3 progressive L0/L1/L2 skill index inside `<profile>/memory/`.
pub const SKILL_INDEX_FILENAME: &str = "skill-index.json";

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

fn index_edge_tokens(
    edge: &CausalMemoryEdge,
    idx: usize,
    token_index: &mut HashMap<String, Vec<usize>>,
) {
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

/// Returns `true` if a [`CausalMemoryEdge`] is protected from decay pruning (delegates to SSOT).
pub fn is_protected_invariant(edge: &CausalMemoryEdge) -> bool {
    edge.is_protected_invariant()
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
            edge.edge_id = format!("edge-{}", digest.get(..12).unwrap_or(&digest));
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
                let meta = self
                    .meta
                    .get(idx)
                    .copied()
                    .unwrap_or_else(|| compute_edge_meta(edge));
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

pub use super::skill_store::SkillIndexStore;
