//! AI-native 4-layer cognitive memory fabric contracts:
//! compiled KV-cache-stable [`AiMemoryFrame`], utility-scored [`CausalMemoryEdge`] graph,
//! progressive L0/L1/L2 [`SkillIndexEntry`] registry, and exponential decay/pruning reports.

use serde::{Deserialize, Serialize};

use crate::config::DEFAULT_ALWAYS_ON_MAX_BYTES;
use crate::harness::AttributionVerdict;
use crate::security::sha256_hex;

/// Default hard byte ceiling for a compiled [`AiMemoryFrame`] (`3072` bytes).
pub const DEFAULT_AI_MEMORY_FRAME_MAX_BYTES: usize = DEFAULT_ALWAYS_ON_MAX_BYTES;

/// Default utility half-life (in days) for causal memory decay evaluation.
pub const DEFAULT_MEMORY_DECAY_HALF_LIFE_DAYS: f64 = 14.0;

/// Default minimum utility score below which non-invariant edges are pruned.
pub const DEFAULT_MEMORY_DECAY_PRUNE_THRESHOLD: f64 = 0.15;

/// Semantic category of an [`AttentionFrameSlot`] inside a compiled [`AiMemoryFrame`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemorySlotKind {
    IdentityInvariant,
    ActiveGoal,
    CausalRule,
    SkillPointer,
    RecentOutcome,
    FederatedRecall,
}

impl MemorySlotKind {
    /// Canonical lowercase snake_case label used for hashing and diagnostics.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::IdentityInvariant => "identity_invariant",
            Self::ActiveGoal => "active_goal",
            Self::CausalRule => "causal_rule",
            Self::SkillPointer => "skill_pointer",
            Self::RecentOutcome => "recent_outcome",
            Self::FederatedRecall => "federated_recall",
        }
    }
}

/// Single budgeted slot packed into an [`AiMemoryFrame`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttentionFrameSlot {
    pub slot_id: String,
    pub kind: MemorySlotKind,
    pub priority: u8,
    pub utility_score: f64,
    pub byte_len: usize,
    pub stable_prefix: bool,
    pub content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_ref: Option<String>,
}

const fn default_frame_max_bytes() -> usize {
    DEFAULT_AI_MEMORY_FRAME_MAX_BYTES
}

/// Compiled attention-budgeted memory frame injected at session start / turn compilation.
///
/// Enforces two hard invariants via [`AiMemoryFrame::validate_budget`]:
/// 1. `used_bytes <= max_bytes` (and cumulative slot bytes `<= max_bytes`), keeping always-on
///    context compact.
/// 2. All `stable_prefix == true` slots strictly precede any `stable_prefix == false` slots,
///    preserving KV-cache prefix hits across turns.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiMemoryFrame {
    pub frame_id: String,
    pub compiled_at: String,
    #[serde(default = "default_frame_max_bytes")]
    pub max_bytes: usize,
    pub used_bytes: usize,
    pub prefix_hash: String,
    #[serde(default)]
    pub slots: Vec<AttentionFrameSlot>,
    #[serde(default)]
    pub evicted_count: usize,
}

impl AiMemoryFrame {
    /// Verifies that the frame fits within `max_bytes` AND that all `stable_prefix` slots
    /// appear strictly before any non-stable slots to preserve KV-cache prefix stability.
    pub fn validate_budget(&self) -> bool {
        if self.used_bytes > self.max_bytes {
            return false;
        }
        let Some(slot_bytes) = self
            .slots
            .iter()
            .try_fold(0usize, |acc, slot| acc.checked_add(slot.byte_len))
        else {
            return false;
        };
        if slot_bytes > self.max_bytes {
            return false;
        }
        let mut seen_dynamic = false;
        for slot in &self.slots {
            if slot.stable_prefix {
                if seen_dynamic {
                    return false;
                }
            } else {
                seen_dynamic = true;
            }
        }
        true
    }

    /// Computes a deterministic SHA-256 digest over the ordered `stable_prefix` slots.
    pub fn compute_stable_prefix_hash(&self) -> String {
        let mut buf = String::new();
        for slot in self.slots.iter().filter(|s| s.stable_prefix) {
            buf.push_str(&slot.slot_id);
            buf.push('\0');
            buf.push_str(slot.kind.as_str());
            buf.push('\0');
            buf.push_str(&slot.content);
            buf.push('\n');
        }
        sha256_hex(buf.as_bytes())
    }
}

/// Directed causal lesson edge stored in Animus's cognitive memory graph.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CausalMemoryEdge {
    pub edge_id: String,
    pub symptom: String,
    pub root_cause: String,
    pub invariant: String,
    pub verification: String,
    pub blast_radius: String,
    pub utility_score: f64,
    pub surprise_weight: f64,
    #[serde(default)]
    pub prevented_failures: u32,
    #[serde(default)]
    pub hit_count: u32,
    pub created_at: String,
    pub last_used_at: String,
    pub attribution_verdict: AttributionVerdict,
    #[serde(default)]
    pub promoted_to_federated: bool,
}

/// Default minimum utility score for L4 federated memory promotion (SSOT across core & UI).
pub const DEFAULT_FEDERATED_MIN_UTILITY: f64 = 0.50;

impl CausalMemoryEdge {
    /// Only causally [`AttributionVerdict::Attributed`] edges may be promoted to federated memory.
    pub const fn is_eligible_for_federated_promotion(&self) -> bool {
        matches!(self.attribution_verdict, AttributionVerdict::Attributed)
    }

    /// Single source of truth for L2 decay-protection invariant predicate across `animus-core`
    /// and `animus-ui-gpui` (short-circuits `prevented_failures >= 2` before any string checks).
    pub fn is_protected_invariant(&self) -> bool {
        if self.prevented_failures >= 2 {
            return true;
        }
        if self
            .edge_id
            .as_bytes()
            .get(..4)
            .is_some_and(|p| p.eq_ignore_ascii_case(b"inv-"))
        {
            return true;
        }
        let contains_ci = |hay: &str, needle: &[u8]| -> bool {
            let hb = hay.as_bytes();
            let nlen = needle.len();
            if hb.len() < nlen {
                return false;
            }
            hb.windows(nlen).any(|w| w.eq_ignore_ascii_case(needle))
        };
        contains_ci(&self.blast_radius, b"identity_invariant")
            || contains_ci(&self.blast_radius, b"identity-invariant")
            || contains_ci(&self.invariant, b"identity_invariant")
            || contains_ci(&self.invariant, b"identity invariant")
    }
}

/// Progressive disclosure index entry (L0 summary -> L1 outline -> L2 full URI) for skills.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillIndexEntry {
    pub skill_id: String,
    pub name: String,
    pub l0_summary: String,
    #[serde(default)]
    pub triggers: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub l1_outline: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub l2_uri: Option<String>,
    #[serde(default)]
    pub tier_loaded: u8,
    #[serde(default)]
    pub usage_count: u32,
}

const fn default_half_life_days() -> f64 {
    DEFAULT_MEMORY_DECAY_HALF_LIFE_DAYS
}

const fn default_prune_threshold() -> f64 {
    DEFAULT_MEMORY_DECAY_PRUNE_THRESHOLD
}

/// Request payload for `POST /api/v1/memory/decay`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryDecayRequest {
    #[serde(default = "default_half_life_days")]
    pub half_life_days: f64,
    #[serde(default = "default_prune_threshold")]
    pub prune_threshold: f64,
    #[serde(default)]
    pub dry_run: bool,
}

impl Default for MemoryDecayRequest {
    fn default() -> Self {
        Self {
            half_life_days: DEFAULT_MEMORY_DECAY_HALF_LIFE_DAYS,
            prune_threshold: DEFAULT_MEMORY_DECAY_PRUNE_THRESHOLD,
            dry_run: false,
        }
    }
}

/// Summary report returned by `POST /api/v1/memory/decay`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryDecayReport {
    pub evaluated_edges: usize,
    pub decayed_edges: usize,
    pub pruned_edges: usize,
    pub preserved_invariants: usize,
    pub avg_utility_before: f64,
    pub avg_utility_after: f64,
    pub dry_run: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_slot(
        id: &str,
        kind: MemorySlotKind,
        stable_prefix: bool,
        byte_len: usize,
    ) -> AttentionFrameSlot {
        AttentionFrameSlot {
            slot_id: id.to_string(),
            kind,
            priority: if stable_prefix { 100 } else { 50 },
            utility_score: 0.9,
            byte_len,
            stable_prefix,
            content: "x".repeat(byte_len),
            source_ref: Some("memory://local/test".to_string()),
        }
    }

    #[test]
    fn ai_memory_frame_validates_budget_and_prefix_ordering() {
        let mut frame = AiMemoryFrame {
            frame_id: "frm-001".to_string(),
            compiled_at: "2026-06-01T12:00:00Z".to_string(),
            max_bytes: DEFAULT_AI_MEMORY_FRAME_MAX_BYTES,
            used_bytes: 180,
            prefix_hash: String::new(),
            slots: vec![
                sample_slot("s1", MemorySlotKind::IdentityInvariant, true, 80),
                sample_slot("s2", MemorySlotKind::CausalRule, true, 40),
                sample_slot("s3", MemorySlotKind::ActiveGoal, false, 60),
            ],
            evicted_count: 1,
        };
        frame.prefix_hash = frame.compute_stable_prefix_hash();
        assert!(frame.validate_budget());

        // Stable slot after non-stable slot violates KV-cache prefix ordering.
        let mut unordered = frame.clone();
        unordered.slots.swap(1, 2);
        assert!(!unordered.validate_budget());

        // Exceeding max_bytes violates attention budget.
        let mut over_budget = frame.clone();
        over_budget.used_bytes = DEFAULT_AI_MEMORY_FRAME_MAX_BYTES + 1;
        assert!(!over_budget.validate_budget());

        // Cumulative slot bytes exceeding max_bytes also fails validation.
        let mut slot_overflow = frame;
        slot_overflow.slots[0].byte_len = DEFAULT_AI_MEMORY_FRAME_MAX_BYTES + 10;
        assert!(!slot_overflow.validate_budget());
    }

    #[test]
    fn memory_decay_request_uses_expected_defaults() {
        let req: MemoryDecayRequest = serde_json::from_str("{}").unwrap();
        assert!((req.half_life_days - 14.0).abs() < f64::EPSILON);
        assert!((req.prune_threshold - 0.15).abs() < f64::EPSILON);
        assert!(!req.dry_run);
    }
}
