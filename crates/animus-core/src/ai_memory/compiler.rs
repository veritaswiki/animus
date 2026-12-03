//! Layer 1 — Hot Working Attention Frame compiler.
//!
//! Enforces strict byte budgeting (default `<= 3072` bytes), places all
//! `stable_prefix == true` slots (`IdentityInvariant`, `ActiveGoal`) strictly at
//! the front with a deterministic SHA-256 `prefix_hash` for zero KV-cache churn,
//! and greedily packs remaining dynamic slots by `(priority, utility_score)`.

use std::cmp::Ordering;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

use animus_protocol::security::truncate_utf8_bytes;
use animus_protocol::{
    AiMemoryFrame, AttentionFrameSlot, CausalMemoryEdge, MemorySlotKind, SkillIndexEntry,
};
use chrono::Utc;

static FRAME_SEQ: AtomicU64 = AtomicU64::new(1);

/// Compiles an attention-budgeted [`AiMemoryFrame`] from candidate slots.
///
/// Hard invariants guaranteed on every returned frame:
/// 1. `frame.used_bytes <= frame.max_bytes` and cumulative slot `byte_len <= max_bytes`.
/// 2. All `stable_prefix == true` slots strictly precede any `stable_prefix == false` slots.
/// 3. `frame.prefix_hash` equals `frame.compute_stable_prefix_hash()` (SHA-256 over stable slots).
/// 4. `frame.validate_budget()` is unconditionally `true`.
pub fn compile_attention_frame(
    candidates: Vec<AttentionFrameSlot>,
    max_bytes: usize,
) -> AiMemoryFrame {
    let mut stable: Vec<AttentionFrameSlot> = Vec::new();
    let mut dynamic: Vec<AttentionFrameSlot> = Vec::new();

    for mut slot in candidates {
        slot.byte_len = slot.content.len();
        slot.utility_score = sanitize_score(slot.utility_score);
        if slot.stable_prefix {
            stable.push(slot);
        } else {
            dynamic.push(slot);
        }
    }

    stable.sort_by(cmp_stable_slot);
    dynamic.sort_by(cmp_dynamic_slot);

    let mut used_bytes = 0usize;
    let mut evicted_count = 0usize;
    let mut slots = Vec::with_capacity(stable.len() + dynamic.len());

    for slot in stable {
        if let Some(next_used) = used_bytes.checked_add(slot.byte_len) {
            if next_used <= max_bytes {
                used_bytes = next_used;
                slots.push(slot);
                continue;
            }
        }
        evicted_count = evicted_count.saturating_add(1);
    }

    for slot in dynamic {
        if let Some(next_used) = used_bytes.checked_add(slot.byte_len) {
            if next_used <= max_bytes {
                used_bytes = next_used;
                slots.push(slot);
                continue;
            }
        }
        evicted_count = evicted_count.saturating_add(1);
    }

    let now = Utc::now();
    let seq = FRAME_SEQ.fetch_add(1, AtomicOrdering::Relaxed);
    let mut frame = AiMemoryFrame {
        frame_id: format!("frm-{}-{seq}", now.format("%Y%m%d%H%M%S")),
        compiled_at: now.to_rfc3339(),
        max_bytes,
        used_bytes,
        prefix_hash: String::new(),
        slots,
        evicted_count,
    };
    frame.prefix_hash = frame.compute_stable_prefix_hash();
    frame
}

/// Builds a stable-prefix [`MemorySlotKind::IdentityInvariant`] slot.
pub fn build_identity_slot(
    slot_id: impl Into<String>,
    content: impl Into<String>,
    priority: u8,
    source_ref: Option<String>,
) -> AttentionFrameSlot {
    let content = content.into();
    let byte_len = content.len();
    AttentionFrameSlot {
        slot_id: slot_id.into(),
        kind: MemorySlotKind::IdentityInvariant,
        priority,
        utility_score: 1.0,
        byte_len,
        stable_prefix: true,
        content,
        source_ref,
    }
}

/// Builds a stable-prefix [`MemorySlotKind::ActiveGoal`] slot.
pub fn build_active_goal_slot(
    slot_id: impl Into<String>,
    goal: impl Into<String>,
    priority: u8,
    source_ref: Option<String>,
) -> AttentionFrameSlot {
    let content = goal.into();
    let byte_len = content.len();
    AttentionFrameSlot {
        slot_id: slot_id.into(),
        kind: MemorySlotKind::ActiveGoal,
        priority,
        utility_score: 0.95,
        byte_len,
        stable_prefix: true,
        content,
        source_ref,
    }
}

/// Converts a high-value [`CausalMemoryEdge`] into a dynamic [`MemorySlotKind::CausalRule`] slot.
pub fn build_causal_rule_slot(edge: &CausalMemoryEdge, priority: u8) -> AttentionFrameSlot {
    let raw = format!(
        "[{}] If '{}' -> invariant: {} (verify: {})",
        edge.edge_id,
        edge.symptom.trim(),
        edge.invariant.trim(),
        edge.verification.trim()
    );
    let content = truncate_utf8_bytes(&raw, 360).to_string();
    let byte_len = content.len();
    AttentionFrameSlot {
        slot_id: format!("rule-{}", edge.edge_id),
        kind: MemorySlotKind::CausalRule,
        priority,
        utility_score: sanitize_score(edge.utility_score),
        byte_len,
        stable_prefix: false,
        content,
        source_ref: Some(format!("memory://edge/{}", edge.edge_id)),
    }
}

/// Converts a [`SkillIndexEntry`] into a compact L0/L1 [`MemorySlotKind::SkillPointer`] slot.
pub fn build_skill_pointer_slot(skill: &SkillIndexEntry, priority: u8) -> AttentionFrameSlot {
    let raw = match (&skill.l1_outline, skill.tier_loaded >= 1) {
        (Some(outline), true) if !outline.trim().is_empty() => format!(
            "skill:{} (L1): {} | {}",
            skill.name,
            skill.l0_summary.trim(),
            outline.trim()
        ),
        _ => format!("skill:{} (L0): {}", skill.name, skill.l0_summary.trim()),
    };
    let content = truncate_utf8_bytes(&raw, 280).to_string();
    let byte_len = content.len();
    let usage_bonus = (f64::from(skill.usage_count.min(20)) / 20.0) * 0.25;
    let base_utility = if skill.tier_loaded >= 1 { 0.72 } else { 0.55 };
    AttentionFrameSlot {
        slot_id: format!("skill-{}", skill.skill_id),
        kind: MemorySlotKind::SkillPointer,
        priority,
        utility_score: (base_utility + usage_bonus).min(1.0),
        byte_len,
        stable_prefix: false,
        content,
        source_ref: skill
            .l2_uri
            .clone()
            .or_else(|| Some(format!("memory://skill/{}", skill.skill_id))),
    }
}

/// Renders an [`AiMemoryFrame`] into a compact deterministic prompt block preserving prefix order.
pub fn render_attention_frame_text(frame: &AiMemoryFrame) -> String {
    let mut out = String::new();
    for slot in &frame.slots {
        let band = if slot.stable_prefix {
            "PREFIX"
        } else {
            "DYNAMIC"
        };
        out.push_str(&format!(
            "[{band}:{}] {}\n",
            slot.kind.as_str(),
            slot.content
        ));
    }
    out
}

fn sanitize_score(score: f64) -> f64 {
    if score.is_finite() {
        score.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

const fn kind_rank(kind: MemorySlotKind) -> u8 {
    match kind {
        MemorySlotKind::IdentityInvariant => 0,
        MemorySlotKind::ActiveGoal => 1,
        MemorySlotKind::CausalRule => 2,
        MemorySlotKind::SkillPointer => 3,
        MemorySlotKind::RecentOutcome => 4,
        MemorySlotKind::FederatedRecall => 5,
    }
}

fn cmp_stable_slot(a: &AttentionFrameSlot, b: &AttentionFrameSlot) -> Ordering {
    b.priority
        .cmp(&a.priority)
        .then_with(|| kind_rank(a.kind).cmp(&kind_rank(b.kind)))
        .then_with(|| b.utility_score.total_cmp(&a.utility_score))
        .then_with(|| a.slot_id.cmp(&b.slot_id))
}

fn cmp_dynamic_slot(a: &AttentionFrameSlot, b: &AttentionFrameSlot) -> Ordering {
    b.priority
        .cmp(&a.priority)
        .then_with(|| b.utility_score.total_cmp(&a.utility_score))
        .then_with(|| kind_rank(a.kind).cmp(&kind_rank(b.kind)))
        .then_with(|| a.slot_id.cmp(&b.slot_id))
}
