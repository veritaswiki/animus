mod compiler;

use std::sync::Arc;

use animus_protocol::{
    AiMemoryFrame, AttentionFrameSlot, CausalMemoryEdge, LearningEdge, MemoryConfig,
    MemoryGraphResponse, SkillIndexEntry, VarlockProxyConfig,
};
use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::memory::{
    validate_writeback_gate, MemoryRouter, MemoryWriteCandidate, MemoryWriteOutcome,
    SessionFrameProvider,
};
use crate::secret_proxy::SecretStore;

pub use compiler::{
    build_active_goal_slot, build_causal_rule_slot, build_identity_slot, build_skill_pointer_slot,
    compile_attention_frame, render_attention_frame_text, render_static_prefix_text,
};

pub const DEFAULT_FEDERATED_MIN_UTILITY: f64 = 0.50;

pub fn is_protected_invariant(edge: &CausalMemoryEdge) -> bool {
    edge.prevented_failures >= 3 || (edge.utility_score.is_finite() && edge.utility_score >= 0.85)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FederatedPromotionPayload {
    pub edge_id: String,
    pub learning_edge: LearningEdge,
    pub write_candidate: MemoryWriteCandidate,
    pub target_provider_ids: Vec<String>,
    pub promoted_at: String,
}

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

    let target_provider_ids = memory_cfg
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

pub async fn dispatch_federated_promotion(
    payload: &FederatedPromotionPayload,
    memory_cfg: &MemoryConfig,
    varlock_cfg: &VarlockProxyConfig,
    secret_store: &SecretStore,
) -> Result<MemoryWriteOutcome, CoreError> {
    let fallback = Arc::new(SessionFrameProvider::default());
    let router =
        MemoryRouter::from_configs(&memory_cfg.providers, varlock_cfg, secret_store, fallback)?;
    router.assert_learning(&payload.write_candidate).await
}

pub fn build_memory_graph_response(skills: Vec<SkillIndexEntry>) -> MemoryGraphResponse {
    MemoryGraphResponse {
        edges: Vec::new(),
        skills,
        total_edges: 0,
        federated_edges: 0,
        avg_utility: 0.0,
    }
}

pub fn compile_session_frame(
    identity_slots: Vec<AttentionFrameSlot>,
    active_goal: Option<&str>,
    skills: &[SkillIndexEntry],
    extra_dynamic_slots: Vec<AttentionFrameSlot>,
    max_bytes: usize,
) -> Result<AiMemoryFrame, CoreError> {
    let mut candidates = identity_slots;
    if let Some(goal) = active_goal.filter(|g| !g.trim().is_empty()) {
        candidates.push(build_active_goal_slot(
            "slot-active-goal",
            goal.trim(),
            95,
            Some("session://active-goal".to_string()),
        ));
    }

    let mut ordered_skills: Vec<&SkillIndexEntry> = skills.iter().collect();
    ordered_skills.sort_by(|a, b| {
        a.skill_id
            .cmp(&b.skill_id)
            .then_with(|| a.name.cmp(&b.name))
    });
    for (idx, skill) in ordered_skills.into_iter().take(4).enumerate() {
        let prio = 60u8.saturating_sub(u8::try_from(idx.min(10)).unwrap_or(10));
        candidates.push(build_skill_pointer_slot(skill, prio));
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
        AttributionVerdict, MemoryProviderConfig, MemoryProviderKind, MemorySlotKind,
        DEFAULT_AI_MEMORY_FRAME_MAX_BYTES,
    };

    use super::*;

    fn sample_edge(
        id: &str,
        symptom: &str,
        utility: f64,
        prevented: u32,
        verdict: AttributionVerdict,
    ) -> CausalMemoryEdge {
        let ts = Utc::now().to_rfc3339();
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
            build_active_goal_slot("goal-1", "Deliver hot-swappable memory SPI.", 95, None);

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
    fn build_federated_payload_enforces_attribution_and_utility_gates() {
        let cfg = MemoryConfig {
            always_on_max_bytes: DEFAULT_AI_MEMORY_FRAME_MAX_BYTES,
            rollover_fallback_tokens: 160_000,
            providers: vec![MemoryProviderConfig {
                id: "nmem".to_string(),
                kind: MemoryProviderKind::HttpMemory,
                endpoint: "http://127.0.0.1:14242".to_string(),
                max_active_rules: Some(15),
                session_start_max_bytes: Some(3072),
                read_only: false,
                extra: Default::default(),
            }],
        };

        let bad = sample_edge("e-bad", "flaky", 0.9, 1, AttributionVerdict::NoEntry);
        assert!(build_federated_payload(&bad, &cfg, None, DEFAULT_FEDERATED_MIN_UTILITY).is_err());

        let low = sample_edge("e-low", "minor", 0.2, 0, AttributionVerdict::Attributed);
        assert!(build_federated_payload(&low, &cfg, None, DEFAULT_FEDERATED_MIN_UTILITY).is_err());

        let good = sample_edge("e-good", "prefix", 0.9, 2, AttributionVerdict::Attributed);
        let payload = build_federated_payload(
            &good,
            &cfg,
            Some("ops-infra".to_string()),
            DEFAULT_FEDERATED_MIN_UTILITY,
        )
        .unwrap();
        assert_eq!(payload.edge_id, "e-good");
        assert_eq!(payload.target_provider_ids, vec!["nmem".to_string()]);
    }

    #[test]
    fn static_prefix_rendering_and_skill_ordering_are_kv_cache_invariant() {
        let s1 = SkillIndexEntry {
            skill_id: "skill-b".to_string(),
            name: "beta".to_string(),
            l0_summary: "Beta summary".to_string(),
            l1_outline: None,
            l2_uri: None,
            tier_loaded: 0,
            usage_count: 2,
            triggers: Vec::new(),
        };
        let s2 = SkillIndexEntry {
            skill_id: "skill-a".to_string(),
            name: "alpha".to_string(),
            l0_summary: "Alpha summary".to_string(),
            l1_outline: None,
            l2_uri: None,
            tier_loaded: 0,
            usage_count: 2,
            triggers: Vec::new(),
        };
        let id = build_identity_slot("id-kv", "Deterministic static prefix", 100, None);
        let dyn_1 = AttentionFrameSlot {
            slot_id: "dyn-1".to_string(),
            kind: MemorySlotKind::RecentOutcome,
            priority: 40,
            utility_score: 0.5,
            byte_len: 0,
            stable_prefix: false,
            content: "turn 1 dynamic output".to_string(),
            source_ref: None,
        };
        let dyn_2 = AttentionFrameSlot {
            slot_id: "dyn-2".to_string(),
            kind: MemorySlotKind::RecentOutcome,
            priority: 40,
            utility_score: 0.5,
            byte_len: 0,
            stable_prefix: false,
            content: "turn 2 totally different output".to_string(),
            source_ref: None,
        };

        let frame_a = compile_session_frame(
            vec![id.clone()],
            Some("Kernel K2"),
            &[s1.clone(), s2.clone()],
            vec![dyn_1],
            DEFAULT_AI_MEMORY_FRAME_MAX_BYTES,
        )
        .unwrap();
        let frame_b = compile_session_frame(
            vec![id],
            Some("Kernel K2"),
            &[s2, s1],
            vec![dyn_2],
            DEFAULT_AI_MEMORY_FRAME_MAX_BYTES,
        )
        .unwrap();

        assert_eq!(frame_a.prefix_hash, frame_b.prefix_hash);
        assert_eq!(
            render_static_prefix_text(&frame_a),
            render_static_prefix_text(&frame_b)
        );
        assert!(!render_static_prefix_text(&frame_a).contains("DYNAMIC"));
        let skill_ids_a: Vec<&str> = frame_a
            .slots
            .iter()
            .filter(|s| s.kind == MemorySlotKind::SkillPointer)
            .map(|s| s.slot_id.as_str())
            .collect();
        let skill_ids_b: Vec<&str> = frame_b
            .slots
            .iter()
            .filter(|s| s.kind == MemorySlotKind::SkillPointer)
            .map(|s| s.slot_id.as_str())
            .collect();
        assert_eq!(skill_ids_a, vec!["skill-skill-a", "skill-skill-b"]);
        assert_eq!(skill_ids_a, skill_ids_b);
    }
}
