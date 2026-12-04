//! End-to-end encrypted cognitive state checkpointing for Living Mitosis
//! zero-downtime Shadow Locus state handoff.
//!
//! Bundles a locus's compiled [`AiMemoryFrame`], Layer 2 [`CausalMemoryEdge`]
//! graph, Layer 3 [`SkillIndexEntry`] registry, autonomous [`SelfPrRun`] audit
//! records, `fencing_epoch`, `cognitive_prefix_hash`, and `active_session_ids`,
//! seals them through an NSRP [`NoemaRatchetSession`], and atomically merges
//! verified checkpoints into a target Shadow [`CoreRuntime`] while deduplicating
//! causal edges to preserve the higher `utility_score`.

use animus_protocol::security::sha256_hex;
use animus_protocol::{
    is_hex_64, AiMemoryFrame, AttributionVerdict, CausalMemoryEdge, NoemaSealedEnvelope, SelfPrRun,
    SkillIndexEntry,
};
use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::fs_util::{ensure_private_dir, write_private_file};
use crate::noema::random_hex_id;
use crate::noema::ratchet::NoemaRatchetSession;
use crate::self_improve::SelfPrRunStore;
use crate::{profile, CoreRuntime};

/// Filename for the last verified checkpoint handoff metadata inside `<profile>/noema/`.
pub const LAST_CHECKPOINT_FILENAME: &str = "last-checkpoint.json";

/// Complete cognitive state snapshot transferred over NSRP E2EE during Living Mitosis.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoemaCognitiveCheckpoint {
    pub checkpoint_id: String,
    pub source_locus_id: String,
    pub field_root_id: String,
    pub fencing_epoch: u64,
    pub cognitive_prefix_hash: String,
    pub captured_at: String,
    pub memory_frame: AiMemoryFrame,
    #[serde(default)]
    pub causal_edges: Vec<CausalMemoryEdge>,
    #[serde(default)]
    pub skill_index: Vec<SkillIndexEntry>,
    #[serde(default)]
    pub self_pr_runs: Vec<SelfPrRun>,
    #[serde(default)]
    pub active_session_ids: Vec<String>,
}

/// Payload bundle passed into [`NoemaCognitiveCheckpoint::build`].
#[derive(Debug, Clone)]
pub struct CheckpointPayload {
    pub memory_frame: AiMemoryFrame,
    pub causal_edges: Vec<CausalMemoryEdge>,
    pub skill_index: Vec<SkillIndexEntry>,
    pub self_pr_runs: Vec<SelfPrRun>,
    pub active_session_ids: Vec<String>,
}

impl NoemaCognitiveCheckpoint {
    /// Constructs a validated checkpoint with a fresh random `checkpoint_id` and current UTC timestamp.
    pub fn build(
        source_locus_id: impl Into<String>,
        field_root_id: impl Into<String>,
        fencing_epoch: u64,
        payload: CheckpointPayload,
    ) -> Result<Self, CoreError> {
        let checkpoint_id = random_hex_id("ckpt-noema-", 10)?;
        let cognitive_prefix_hash = payload.memory_frame.prefix_hash.clone();
        let ckpt = Self {
            checkpoint_id,
            source_locus_id: source_locus_id.into(),
            field_root_id: field_root_id.into(),
            fencing_epoch,
            cognitive_prefix_hash,
            captured_at: Utc::now().to_rfc3339(),
            memory_frame: payload.memory_frame,
            causal_edges: payload.causal_edges,
            skill_index: payload.skill_index,
            self_pr_runs: payload.self_pr_runs,
            active_session_ids: payload.active_session_ids,
        };
        ckpt.validate()?;
        Ok(ckpt)
    }

    /// Validates structural integrity, frame budget, and `cognitive_prefix_hash` parity.
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.checkpoint_id.trim().is_empty()
            || self.source_locus_id.trim().is_empty()
            || self.field_root_id.trim().is_empty()
            || self.captured_at.trim().is_empty()
        {
            return Err(CoreError::NoemaCipherRejected(
                "cognitive checkpoint requires non-empty checkpointId, sourceLocusId, fieldRootId, and capturedAt"
                    .to_string(),
            ));
        }
        if !is_hex_64(&self.cognitive_prefix_hash) {
            return Err(CoreError::NoemaCipherRejected(
                "cognitive checkpoint cognitivePrefixHash must be a 64-character hex digest"
                    .to_string(),
            ));
        }
        if !self.memory_frame.validate_budget() {
            return Err(CoreError::NoemaCipherRejected(
                "cognitive checkpoint AiMemoryFrame violates attention budget or prefix ordering"
                    .to_string(),
            ));
        }
        if self.memory_frame.prefix_hash != self.cognitive_prefix_hash {
            return Err(CoreError::NoemaCipherRejected(format!(
                "cognitive checkpoint prefixHash '{}' disagrees with AiMemoryFrame prefixHash '{}'",
                self.cognitive_prefix_hash, self.memory_frame.prefix_hash
            )));
        }
        let recomputed = self.memory_frame.compute_stable_prefix_hash();
        if recomputed != self.cognitive_prefix_hash {
            return Err(CoreError::NoemaCipherRejected(format!(
                "cognitive checkpoint AiMemoryFrame stable prefix digest '{recomputed}' does not match declared '{}'",
                self.cognitive_prefix_hash
            )));
        }
        Ok(())
    }

    /// Deterministic SHA-256 task lineage digest bound into the NSRP envelope AAD.
    pub fn task_lineage_hash(&self) -> String {
        let input = format!(
            "noema-checkpoint-v1\n{}\n{}\n{}\n{}\n{}",
            self.checkpoint_id,
            self.field_root_id,
            self.source_locus_id,
            self.fencing_epoch,
            self.cognitive_prefix_hash
        );
        sha256_hex(input.as_bytes())
    }
}

/// Summary returned after atomically importing a verified [`NoemaCognitiveCheckpoint`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckpointMergeReport {
    pub checkpoint_id: String,
    pub source_locus_id: String,
    pub fencing_epoch: u64,
    pub cognitive_prefix_hash: String,
    pub causal_edges_added: usize,
    pub causal_edges_updated: usize,
    pub causal_edges_total: usize,
    pub skills_merged: usize,
    pub self_pr_runs_merged: usize,
    pub active_sessions_restored: usize,
}

/// Validates and end-to-end encrypts a [`NoemaCognitiveCheckpoint`] over an active
/// NSRP [`NoemaRatchetSession`].
pub fn seal_checkpoint(
    session: &mut NoemaRatchetSession,
    checkpoint: &NoemaCognitiveCheckpoint,
) -> Result<NoemaSealedEnvelope, CoreError> {
    checkpoint.validate()?;
    let payload = serde_json::to_vec(checkpoint)?;
    let task_lineage_hash = checkpoint.task_lineage_hash();
    session.seal(
        &payload,
        &checkpoint.cognitive_prefix_hash,
        &task_lineage_hash,
        checkpoint.fencing_epoch,
    )
}

/// Decrypts, authenticates, and validates an encrypted [`NoemaCognitiveCheckpoint`]
/// envelope, enforcing exact `expected_prefix_hash`, `min_epoch`, and inner/outer
/// envelope header parity.
pub fn open_checkpoint(
    session: &mut NoemaRatchetSession,
    envelope: &NoemaSealedEnvelope,
    expected_prefix_hash: &str,
    min_epoch: u64,
) -> Result<NoemaCognitiveCheckpoint, CoreError> {
    let plaintext = session.open(envelope, expected_prefix_hash, min_epoch)?;
    let checkpoint: NoemaCognitiveCheckpoint = serde_json::from_slice(&plaintext)?;
    checkpoint.validate()?;

    if checkpoint.cognitive_prefix_hash != expected_prefix_hash {
        return Err(CoreError::NoemaCipherRejected(
            "decrypted checkpoint cognitivePrefixHash does not match expected prefix".to_string(),
        ));
    }
    if checkpoint.fencing_epoch != envelope.fencing_epoch || checkpoint.fencing_epoch < min_epoch {
        return Err(CoreError::NoemaCipherRejected(format!(
            "decrypted checkpoint fencingEpoch {} inconsistent with envelope epoch {} / min {min_epoch}",
            checkpoint.fencing_epoch, envelope.fencing_epoch
        )));
    }
    if checkpoint.field_root_id != envelope.field_root_id {
        return Err(CoreError::NoemaCipherRejected(format!(
            "decrypted checkpoint fieldRootId '{}' does not match envelope '{}'",
            checkpoint.field_root_id, envelope.field_root_id
        )));
    }
    if checkpoint.task_lineage_hash() != envelope.task_lineage_hash {
        return Err(CoreError::NoemaCipherRejected(
            "decrypted checkpoint taskLineageHash does not match envelope AAD".to_string(),
        ));
    }
    Ok(checkpoint)
}

/// Atomically verifies and merges `checkpoint` into the target Shadow locus `runtime`.
///
/// Deduplication guarantees:
/// - Causal edges matching by `edge_id` or normalized `(symptom, root_cause, invariant)`
///   are merged lossless while preserving the higher `utility_score` (and monotonic
///   `prevented_failures`, `hit_count`, `surprise_weight`, and `Attributed` / `promoted` flags).
/// - Progressive skills are upserted idempotently via [`crate::ai_memory::SkillIndexStore`].
/// - Autonomous [`SelfPrRun`] entries keep the newest `updated_at` state per `run_id`.
/// - Verified checkpoint metadata + `active_session_ids` persist atomically (`0600`) to
///   `<profile>/noema/last-checkpoint.json`.
pub fn merge_checkpoint_into_runtime(
    runtime: &CoreRuntime,
    checkpoint: &NoemaCognitiveCheckpoint,
) -> Result<CheckpointMergeReport, CoreError> {
    checkpoint.validate()?;
    profile::ensure_outside_repo(&runtime.spec.profile_dir, None)?;

    // 1. Merge Layer 2 causal edges, deduplicating and retaining higher utility_score.
    let mut graph = runtime.open_causal_graph()?;
    let mut merged_edges = graph.list_edges().to_vec();
    let mut causal_edges_added = 0usize;
    let mut causal_edges_updated = 0usize;

    for incoming in &checkpoint.causal_edges {
        let incoming_fp = edge_fingerprint(incoming);
        if let Some(existing) = merged_edges
            .iter_mut()
            .find(|e| e.edge_id == incoming.edge_id || edge_fingerprint(e) == incoming_fp)
        {
            let next = merge_causal_edge_keep_higher_utility(existing, incoming);
            if *existing != next {
                *existing = next;
                causal_edges_updated = causal_edges_updated.saturating_add(1);
            }
        } else {
            merged_edges.push(incoming.clone());
            causal_edges_added = causal_edges_added.saturating_add(1);
        }
    }
    let causal_edges_total = merged_edges.len();
    graph.replace_edges(merged_edges)?;

    // 2. Merge Layer 3 progressive skill index entries.
    let mut skill_store = runtime.open_skill_index()?;
    let mut skills_merged = 0usize;
    for skill in &checkpoint.skill_index {
        skill_store.upsert_skill(skill.clone())?;
        skills_merged = skills_merged.saturating_add(1);
    }

    // 3. Merge autonomous SelfPrRun audit records.
    let mut run_store = SelfPrRunStore::open(profile::evolution_dir_for(&runtime.spec))?;
    let mut self_pr_runs_merged = 0usize;
    for incoming_run in &checkpoint.self_pr_runs {
        let should_apply = match run_store.get_run(&incoming_run.run_id) {
            Some(existing) => incoming_run.updated_at >= existing.updated_at,
            None => true,
        };
        if should_apply {
            run_store.upsert_run(incoming_run.clone())?;
            self_pr_runs_merged = self_pr_runs_merged.saturating_add(1);
        }
    }

    // 4. Persist verified checkpoint snapshot metadata atomically (0600).
    let noema_dir = profile::noema_dir_for(&runtime.spec);
    ensure_private_dir(&noema_dir)?;
    let last_ckpt_path = noema_dir.join(LAST_CHECKPOINT_FILENAME);
    let encoded = serde_json::to_string_pretty(checkpoint)?;
    write_private_file(&last_ckpt_path, &encoded)?;

    Ok(CheckpointMergeReport {
        checkpoint_id: checkpoint.checkpoint_id.clone(),
        source_locus_id: checkpoint.source_locus_id.clone(),
        fencing_epoch: checkpoint.fencing_epoch,
        cognitive_prefix_hash: checkpoint.cognitive_prefix_hash.clone(),
        causal_edges_added,
        causal_edges_updated,
        causal_edges_total,
        skills_merged,
        self_pr_runs_merged,
        active_sessions_restored: checkpoint.active_session_ids.len(),
    })
}

fn edge_fingerprint(edge: &CausalMemoryEdge) -> String {
    format!(
        "{}\0{}\0{}",
        edge.symptom.trim().to_ascii_lowercase(),
        edge.root_cause.trim().to_ascii_lowercase(),
        edge.invariant.trim().to_ascii_lowercase()
    )
}

fn sanitize_score(v: f64) -> f64 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn merge_causal_edge_keep_higher_utility(
    existing: &CausalMemoryEdge,
    incoming: &CausalMemoryEdge,
) -> CausalMemoryEdge {
    let existing_u = sanitize_score(existing.utility_score);
    let incoming_u = sanitize_score(incoming.utility_score);

    let (mut winner, loser) = if incoming_u > existing_u
        || ((incoming_u - existing_u).abs() <= f64::EPSILON
            && incoming.last_used_at > existing.last_used_at)
    {
        (incoming.clone(), existing)
    } else {
        (existing.clone(), incoming)
    };

    winner.utility_score = existing_u.max(incoming_u);
    winner.surprise_weight =
        sanitize_score(existing.surprise_weight).max(sanitize_score(incoming.surprise_weight));
    winner.prevented_failures = existing.prevented_failures.max(incoming.prevented_failures);
    winner.hit_count = existing.hit_count.max(incoming.hit_count);
    winner.promoted_to_federated = existing.promoted_to_federated || incoming.promoted_to_federated;
    if existing.attribution_verdict == AttributionVerdict::Attributed
        || incoming.attribution_verdict == AttributionVerdict::Attributed
    {
        winner.attribution_verdict = AttributionVerdict::Attributed;
    }
    if winner.verification.trim().is_empty() && !loser.verification.trim().is_empty() {
        winner.verification = loser.verification.clone();
    }
    if winner.blast_radius.trim().is_empty() && !loser.blast_radius.trim().is_empty() {
        winner.blast_radius = loser.blast_radius.clone();
    }
    if loser.last_used_at > winner.last_used_at {
        winner.last_used_at = loser.last_used_at.clone();
    }
    winner
}
