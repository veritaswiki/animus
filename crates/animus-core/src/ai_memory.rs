//! AI-native 4-layer cognitive memory fabric:
//! - **Layer 1** ([`compile_attention_frame`]): Hot working attention frame compiler enforcing
//!   `<= 3072` byte hard ceiling and KV-cache-stable SHA-256 `prefix_hash` ordering.
//! - **Layer 2** ([`CausalGraphStore`]): Out-of-repo episodic causal memory graph with dedup/merge,
//!   hybrid recall, exponential half-life decay, and invariant protection (`0600` atomic JSON).
//! - **Layer 3** ([`SkillIndexStore`]): Progressive L0/L1/L2 skill/tool index avoiding prompt bloat.
//! - **Layer 4** ([`promote_to_federated`]): Zero-overlap federated memory writeback gate enforcing
//!   `AttributionVerdict::Attributed` + 3-field [`LearningEdge`] with zero hardcoded endpoints.

mod compiler;
mod skill_store;
mod stores;

use animus_protocol::{
    AiMemoryFrame, AttentionFrameSlot, CausalMemoryEdge, LearningEdge, MemoryConfig,
    MemoryGraphResponse, VarlockProxyConfig,
};
use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::memory::{
    validate_writeback_gate, GatedMemoryRouter, MemoryWriteCandidate, MemoryWriteOutcome,
};
use crate::secret_proxy::SecretStore;

pub use compiler::{
    build_active_goal_slot, build_causal_rule_slot, build_identity_slot, build_skill_pointer_slot,
    compile_attention_frame, render_attention_frame_text,
};
pub use stores::{
    is_protected_invariant, CausalGraphStore, SkillIndexStore, CAUSAL_GRAPH_FILENAME,
    SKILL_INDEX_FILENAME,
};

/// Minimum utility score required for a non-invariant edge to promote into Layer 4 federated memory.
pub const DEFAULT_FEDERATED_MIN_UTILITY: f64 = 0.50;

/// Validated Layer 4 federated memory writeback payload derived from a [`CausalMemoryEdge`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FederatedPromotionPayload {
    pub edge_id: String,
    pub learning_edge: LearningEdge,
    pub write_candidate: MemoryWriteCandidate,
    pub target_provider_ids: Vec<String>,
    pub promoted_at: String,
}

/// Validates and constructs a Layer 4 [`FederatedPromotionPayload`] from `edge` without mutating
/// external stores or hardcoding any external endpoints, IPs, ports, or accounts.
pub fn build_federated_payload(
    edge: &CausalMemoryEdge,
    memory_cfg: &MemoryConfig,
    space_id: Option<String>,
    min_utility: f64,
) -> Result<FederatedPromotionPayload, CoreError> {
    if !edge.is_eligible_for_federated_promotion() {
        return Err(CoreError::MemoryError(format!(
            "edge '{}' blocked from federated promotion: attribution verdict is {:?} (must be attributed)",
            edge.edge_id, edge.attribution_verdict
        )));
    }

    if !is_protected_invariant(edge) && edge.utility_score < min_utility {
        return Err(CoreError::MemoryError(format!(
            "edge '{}' blocked from federated promotion: utility_score {:.2} < minimum {:.2}",
            edge.edge_id, edge.utility_score, min_utility
        )));
    }

    let learning_edge = LearningEdge {
        failure_pattern: edge.symptom.trim().to_string(),
        root_cause: edge.root_cause.trim().to_string(),
        splitter_rule_update: edge.invariant.trim().to_string(),
    };
    learning_edge.validate()?;

    let evidence = if edge.verification.trim().is_empty() {
        format!(
            "hit_count={}, prevented_failures={}, blast_radius={}",
            edge.hit_count, edge.prevented_failures, edge.blast_radius
        )
    } else {
        format!(
            "{} (hits={}, prevented_failures={}, blast_radius={})",
            edge.verification.trim(),
            edge.hit_count,
            edge.prevented_failures,
            edge.blast_radius.trim()
        )
    };

    let write_candidate = MemoryWriteCandidate {
        title: format!("Causal Invariant: {}", edge.symptom.trim()),
        cue: edge.symptom.trim().to_string(),
        lesson: edge.invariant.trim().to_string(),
        evidence,
        confidence: edge.utility_score.clamp(0.0, 1.0),
        cas_hash: None,
        verdict: edge.attribution_verdict,
        learning_edge: Some(learning_edge.clone()),
        space_id,
        tags: vec!["animus".to_string(), "causal-edge".to_string()],
    };

    if let Err(reason) = validate_writeback_gate(&write_candidate) {
        return Err(CoreError::MemoryError(reason));
    }

    let target_provider_ids: Vec<String> = memory_cfg
        .providers
        .iter()
        .filter(|p| !p.read_only)
        .map(|p| p.id.clone())
        .collect();

    Ok(FederatedPromotionPayload {
        edge_id: edge.edge_id.clone(),
        learning_edge,
        write_candidate,
        target_provider_ids,
        promoted_at: Utc::now().to_rfc3339(),
    })
}

/// Layer 4 gated bridge: validates that `edge_id` passes `AttributionVerdict::Attributed` +
/// 3-field [`LearningEdge`] (`symptom`, `root_cause`, `invariant`), marks the edge as
/// `promoted_to_federated = true` atomically in [`CausalGraphStore`], and returns the outbound
/// writeback payload ready for out-of-repo [`GatedMemoryRouter`] providers.
pub fn promote_to_federated(
    graph: &mut CausalGraphStore,
    edge_id: &str,
    memory_cfg: &MemoryConfig,
    space_id: Option<String>,
) -> Result<FederatedPromotionPayload, CoreError> {
    let edge = graph
        .get_edge(edge_id)
        .ok_or_else(|| CoreError::MemoryError(format!("causal edge '{edge_id}' not found")))?
        .clone();
    let payload =
        build_federated_payload(&edge, memory_cfg, space_id, DEFAULT_FEDERATED_MIN_UTILITY)?;
    let _ = graph.mark_promoted(edge_id)?;
    Ok(payload)
}

/// Dispatches a validated [`FederatedPromotionPayload`] through out-of-repo configured providers.
pub async fn dispatch_federated_promotion(
    payload: &FederatedPromotionPayload,
    memory_cfg: &MemoryConfig,
    varlock_cfg: &VarlockProxyConfig,
    secret_store: &SecretStore,
) -> Result<Vec<MemoryWriteOutcome>, CoreError> {
    let router = GatedMemoryRouter::from_configs(&memory_cfg.providers, varlock_cfg, secret_store)?;
    router.write_gated(&payload.write_candidate).await
}

/// Builds the canonical [`MemoryGraphResponse`] DTO shared by `GET /api/v1/memory/graph` and CLI.
pub fn build_memory_graph_response(
    graph: &CausalGraphStore,
    skills: &SkillIndexStore,
) -> MemoryGraphResponse {
    let edges = graph.list_edges().to_vec();
    let total_edges = edges.len();
    let federated_edges = edges.iter().filter(|e| e.promoted_to_federated).count();
    let avg_utility = if total_edges == 0 {
        0.0
    } else {
        edges
            .iter()
            .map(|e| {
                if e.utility_score.is_finite() {
                    e.utility_score.clamp(0.0, 1.0)
                } else {
                    0.0
                }
            })
            .sum::<f64>()
            / total_edges as f64
    };

    MemoryGraphResponse {
        edges,
        skills: skills.list_skills().to_vec(),
        total_edges,
        federated_edges,
        avg_utility,
    }
}

/// Compiles a complete [`AiMemoryFrame`] from identity invariants, optional active goal,
/// recalled causal edges, progressive skill pointers, and extra slots.
pub fn compile_cognitive_frame(
    identity_slots: Vec<AttentionFrameSlot>,
    active_goal: Option<&str>,
    graph: &CausalGraphStore,
    skills: &mut SkillIndexStore,
    task_hint: Option<&str>,
    extra_dynamic_slots: Vec<AttentionFrameSlot>,
    max_bytes: usize,
) -> Result<AiMemoryFrame, CoreError> {
    let mut candidates = Vec::new();
    candidates.extend(identity_slots);

    if let Some(goal) = active_goal.filter(|g| !g.trim().is_empty()) {
        candidates.push(build_active_goal_slot(
            "slot-active-goal",
            goal.trim(),
            95,
            Some("session://active-goal".to_string()),
        ));
    }

    let query = task_hint.unwrap_or("");
    for (idx, edge) in graph.recall_by_query(query, 8).iter().enumerate() {
        let prio = 85u8.saturating_sub(idx.min(20) as u8);
        candidates.push(build_causal_rule_slot(edge, prio));
    }

    if !query.trim().is_empty() {
        for (idx, skill) in skills.match_skills_l1(query, 4)?.iter().enumerate() {
            let prio = 70u8.saturating_sub(idx.min(10) as u8);
            candidates.push(build_skill_pointer_slot(skill, prio));
        }
    } else {
        for (idx, skill) in skills.list_l0_summaries().iter().take(4).enumerate() {
            let prio = 60u8.saturating_sub(idx.min(10) as u8);
            candidates.push(build_skill_pointer_slot(skill, prio));
        }
    }

    candidates.extend(extra_dynamic_slots);

    let frame = compile_attention_frame(candidates, max_bytes);
    if !frame.validate_budget() {
        return Err(CoreError::BudgetExceeded {
            actual_bytes: frame.used_bytes,
            max_bytes: frame.max_bytes,
        });
    }
    Ok(frame)
}

#[cfg(test)]
mod tests {
    use animus_protocol::{
        AttributionVerdict, MemoryDecayRequest, MemoryProviderConfig, MemoryProviderKind,
        MemorySlotKind, SkillIndexEntry, DEFAULT_AI_MEMORY_FRAME_MAX_BYTES,
    };
    use chrono::Duration;
    use tempfile::tempdir;

    use super::*;
    use crate::fs_util::read_permissions_mode;

    fn sample_edge(
        id: &str,
        symptom: &str,
        utility: f64,
        prevented: u32,
        verdict: AttributionVerdict,
        days_ago: i64,
    ) -> CausalMemoryEdge {
        let ts = (Utc::now() - Duration::days(days_ago)).to_rfc3339();
        CausalMemoryEdge {
            edge_id: id.to_string(),
            symptom: symptom.to_string(),
            root_cause: format!("root cause for {symptom}"),
            invariant: format!("enforce guard for {symptom}"),
            verification: "cargo test --workspace".to_string(),
            blast_radius: "crates/animus-core".to_string(),
            utility_score: utility,
            surprise_weight: 0.75,
            prevented_failures: prevented,
            hit_count: 1,
            created_at: ts.clone(),
            last_used_at: ts,
            attribution_verdict: verdict,
            promoted_to_federated: false,
        }
    }

    #[test]
    fn attention_frame_enforces_3kb_budget_and_stable_prefix_hash() {
        let stable_id = build_identity_slot("id-1", "Isolate dev and stable channels.", 100, None);
        let stable_goal =
            build_active_goal_slot("goal-1", "Deliver v0.2 cognitive memory.", 95, None);

        let dyn_a = AttentionFrameSlot {
            slot_id: "dyn-a".to_string(),
            kind: MemorySlotKind::CausalRule,
            priority: 80,
            utility_score: 0.9,
            byte_len: 0,
            stable_prefix: false,
            content: "Rule A: check prefix ordering.".to_string(),
            source_ref: None,
        };
        let dyn_b = AttentionFrameSlot {
            slot_id: "dyn-b".to_string(),
            kind: MemorySlotKind::RecentOutcome,
            priority: 50,
            utility_score: 0.6,
            byte_len: 0,
            stable_prefix: false,
            content: "x".repeat(4000),
            source_ref: None,
        };

        // Deliberately pass dynamic slots before stable slots to test reordering.
        let frame1 = compile_attention_frame(
            vec![dyn_b, dyn_a.clone(), stable_goal.clone(), stable_id.clone()],
            DEFAULT_AI_MEMORY_FRAME_MAX_BYTES,
        );
        assert!(frame1.validate_budget());
        assert!(frame1.used_bytes <= DEFAULT_AI_MEMORY_FRAME_MAX_BYTES);
        assert_eq!(frame1.evicted_count, 1);
        assert_eq!(frame1.slots[0].slot_id, "id-1");
        assert_eq!(frame1.slots[1].slot_id, "goal-1");
        assert_eq!(frame1.slots[2].slot_id, "dyn-a");

        // Changing dynamic slots MUST NOT change KV-cache prefix_hash!
        let dyn_c = AttentionFrameSlot {
            slot_id: "dyn-c".to_string(),
            kind: MemorySlotKind::FederatedRecall,
            priority: 70,
            utility_score: 0.85,
            byte_len: 0,
            stable_prefix: false,
            content: "Different dynamic federated recall payload.".to_string(),
            source_ref: None,
        };
        let frame2 = compile_attention_frame(
            vec![dyn_c, stable_id, stable_goal],
            DEFAULT_AI_MEMORY_FRAME_MAX_BYTES,
        );
        assert!(frame2.validate_budget());
        assert_eq!(frame1.prefix_hash, frame2.prefix_hash);
        assert_eq!(frame2.prefix_hash, frame2.compute_stable_prefix_hash());
    }

    #[test]
    fn causal_graph_dedup_recall_decay_protect_and_prune() {
        let tmp = tempdir().unwrap();
        let mem_dir = tmp.path().join("memory");
        let mut store = CausalGraphStore::open(&mem_dir).unwrap();

        // Record and deduplicate/merge with prevented_failures boost.
        let e1 = store
            .record_edge(sample_edge(
                "edge-nonce",
                "nonce replay failure",
                0.70,
                1,
                AttributionVerdict::Attributed,
                1,
            ))
            .unwrap();
        let merged = store
            .record_edge(sample_edge(
                "",
                "nonce replay failure",
                0.72,
                2,
                AttributionVerdict::Attributed,
                0,
            ))
            .unwrap();
        assert_eq!(merged.edge_id, e1.edge_id);
        assert_eq!(merged.prevented_failures, 3);
        assert!(merged.utility_score > e1.utility_score);

        #[cfg(unix)]
        assert_eq!(read_permissions_mode(store.path()).unwrap(), Some(0o600));

        // Add stale low-utility edge, confounded edge, and IdentityInvariant edge.
        store
            .record_edge(sample_edge(
                "edge-stale",
                "stale timeout flake",
                0.25,
                0,
                AttributionVerdict::Attributed,
                60,
            ))
            .unwrap();
        store
            .record_edge(sample_edge(
                "edge-conf",
                "confounded nonce noise",
                0.90,
                0,
                AttributionVerdict::Confounded,
                0,
            ))
            .unwrap();
        let mut id_inv = sample_edge(
            "inv-isolation",
            "cross-channel path drift",
            0.85,
            0,
            AttributionVerdict::Attributed,
            90,
        );
        id_inv.blast_radius = "identity_invariant".to_string();
        store.record_edge(id_inv).unwrap();

        // Hybrid recall skips confounded edge and ranks nonce edge first.
        let recalled = store.recall_by_query("nonce replay", 5);
        assert_eq!(recalled.len(), 1);
        assert_eq!(recalled[0].edge_id, "edge-nonce");

        // Dry-run decay computes exact counts without mutating disk/memory.
        let dry = store
            .run_decay_and_prune(&MemoryDecayRequest {
                half_life_days: 14.0,
                prune_threshold: 0.15,
                dry_run: true,
            })
            .unwrap();
        assert!(dry.dry_run);
        assert_eq!(dry.evaluated_edges, 4);
        assert_eq!(dry.preserved_invariants, 2); // edge-nonce (prevented>=2) + inv-isolation
        assert_eq!(dry.pruned_edges, 2); // edge-stale + edge-conf
        assert_eq!(store.list_edges().len(), 4);

        // Real decay prunes stale & confounded while preserving protected invariants.
        let real = store
            .run_decay_and_prune(&MemoryDecayRequest {
                half_life_days: 14.0,
                prune_threshold: 0.15,
                dry_run: false,
            })
            .unwrap();
        assert!(!real.dry_run);
        assert_eq!(real.pruned_edges, 2);
        assert_eq!(real.preserved_invariants, 2);
        assert_eq!(store.list_edges().len(), 2);

        // Reload from disk verifies persistence.
        let reloaded = CausalGraphStore::open(&mem_dir).unwrap();
        assert_eq!(reloaded.list_edges().len(), 2);
    }

    #[test]
    fn skill_index_progressive_l0_to_l1_to_l2_disclosure() {
        let tmp = tempdir().unwrap();
        let mem_dir = tmp.path().join("memory");
        let mut idx = SkillIndexStore::open(&mem_dir).unwrap();

        idx.upsert_skill(SkillIndexEntry {
            skill_id: "skill-golden".to_string(),
            name: "golden-contract-sync".to_string(),
            l0_summary: "Synchronize cross-language golden contract fixtures".to_string(),
            triggers: vec!["golden".to_string(), "openapi".to_string()],
            l1_outline: Some("1. Update protocol 2. Refresh JSON 3. Run arch-check".to_string()),
            l2_uri: Some("https://example.com/skills/golden.md".to_string()),
            tier_loaded: 0,
            usage_count: 0,
        })
        .unwrap();

        let l0 = idx.list_l0_summaries();
        assert_eq!(l0.len(), 1);
        assert_eq!(l0[0].tier_loaded, 0);
        assert!(l0[0].l1_outline.is_none());
        assert!(l0[0].l2_uri.is_none());

        // Trigger match elevates L0 -> L1 on demand.
        let matched = idx.match_skills_l1("update openapi spec", 5).unwrap();
        assert_eq!(matched.len(), 1);
        assert_eq!(matched[0].tier_loaded, 1);
        assert!(matched[0].l1_outline.is_some());
        assert_eq!(matched[0].usage_count, 1);

        // Explicit L2 promotion loads full URI pointer.
        let l2 = idx.load_skill_l2("skill-golden").unwrap();
        assert_eq!(l2.tier_loaded, 2);
        assert_eq!(
            l2.l2_uri.as_deref(),
            Some("https://example.com/skills/golden.md")
        );
    }

    #[test]
    fn federated_promotion_enforces_attribution_and_three_field_learning_edge() {
        let tmp = tempdir().unwrap();
        let mem_dir = tmp.path().join("memory");
        let mut graph = CausalGraphStore::open(&mem_dir).unwrap();

        let cfg = MemoryConfig {
            providers: vec![MemoryProviderConfig {
                id: "ext-mem".to_string(),
                kind: MemoryProviderKind::HttpMemory,
                endpoint: "https://memory.example.com".to_string(),
                max_active_rules: Some(15),
                session_start_max_bytes: Some(3072),
                read_only: false,
                extra: Default::default(),
            }],
            ..MemoryConfig::default()
        };

        // Confounded edge must be rejected.
        graph
            .record_edge(sample_edge(
                "edge-bad",
                "flaky network",
                0.85,
                0,
                AttributionVerdict::Confounded,
                0,
            ))
            .unwrap();
        assert!(promote_to_federated(&mut graph, "edge-bad", &cfg, None).is_err());

        // Attributed edge with empty root_cause must fail 3-field LearningEdge gate.
        let mut missing_rc = sample_edge(
            "edge-incomplete",
            "missing field",
            0.85,
            0,
            AttributionVerdict::Attributed,
            0,
        );
        missing_rc.root_cause.clear();
        graph.record_edge(missing_rc).unwrap();
        assert!(promote_to_federated(&mut graph, "edge-incomplete", &cfg, None).is_err());

        // Valid Attributed edge with complete 3-field LearningEdge succeeds and marks promoted.
        graph
            .record_edge(sample_edge(
                "edge-good",
                "prefix cache miss",
                0.92,
                2,
                AttributionVerdict::Attributed,
                0,
            ))
            .unwrap();
        let payload =
            promote_to_federated(&mut graph, "edge-good", &cfg, Some("ops-infra".to_string()))
                .unwrap();
        assert_eq!(payload.edge_id, "edge-good");
        assert_eq!(payload.target_provider_ids, vec!["ext-mem"]);
        assert!(graph.get_edge("edge-good").unwrap().promoted_to_federated);
    }
}
