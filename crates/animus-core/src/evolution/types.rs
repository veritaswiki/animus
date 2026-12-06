use animus_protocol::{ApprovalLane, AttributionVerdict, EvolutionProposal, GeneComponent};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Execution outcome captured in the zero-rollout fast loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TraceOutcome {
    Succeeded,
    Failed,
    Reverted,
}

/// Fast-loop trace record persisted append-only to `<evolution_dir>/fast_traces.jsonl`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvolutionTraceSample {
    pub sample_id: String,
    pub session_id: String,
    pub timestamp: DateTime<Utc>,
    pub task_summary: String,
    pub outcome: TraceOutcome,
    pub rework_rounds: u8,
    #[serde(default)]
    pub failed_gates: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_feedback: Option<String>,
    pub cas_tree_hash: String,
    pub cost_tokens: u64,
}

/// Shadow-replay evaluation metrics fed into the causal attribution gate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShadowReplayComparison {
    pub baseline_pass_rate: f64,
    pub candidate_pass_rate: f64,
    pub sample_count: usize,
    pub external_confounders_detected: bool,
    pub effect_reproducible: bool,
}

/// Evaluates shadow-replay results into an [`AttributionVerdict`].
///
/// Strict causal attribution rules:
/// - Any detected external confounder (model drift, environment change, flaky dep) -> `Confounded`
/// - Zero samples, non-positive delta, or non-reproducible lift -> `NoEntry`
/// - Reproducible positive lift without confounders -> `Attributed`
pub fn evaluate_attribution(cmp: &ShadowReplayComparison) -> AttributionVerdict {
    if cmp.external_confounders_detected {
        return AttributionVerdict::Confounded;
    }
    if cmp.sample_count == 0
        || !cmp.effect_reproducible
        || cmp.candidate_pass_rate <= cmp.baseline_pass_rate
    {
        return AttributionVerdict::NoEntry;
    }
    AttributionVerdict::Attributed
}

/// Input draft used to generate a Guarded [`EvolutionProposal`] with mandatory `Kill Date`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProposalDraft {
    pub component: GeneComponent,
    pub title: String,
    pub rationale: String,
    pub target_path: String,
    pub unified_diff: String,
    pub quantified_goal: String,
    pub parent_cas_hash: String,
    pub candidate_cas_hash: Option<String>,
    pub replay: ShadowReplayComparison,
    /// Optional explicit lane request; always-on (`c1..c4`) and closed targets are upgraded safely.
    pub requested_lane: Option<ApprovalLane>,
    /// Optional explicit kill-date horizon in days (defaults to `EvolutionConfig::default_kill_date_days`).
    pub kill_date_days: Option<u32>,
}

/// Lifecycle state of an evolution proposal on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProposalStatus {
    Pending,
    Approved,
    Rejected,
    Applied,
    Pruned,
    RolledBack,
}

/// Persistent governance record wrapping [`EvolutionProposal`] with tamper-evident `diff_sha256`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProposalRecord {
    pub proposal: EvolutionProposal,
    pub status: ProposalStatus,
    pub diff_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision_note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<DateTime<Utc>>,
}

impl ProposalRecord {
    /// Returns `true` only when the proposal is causally attributed and eligible for memory writeback.
    pub const fn can_writeback_memory(&self) -> bool {
        self.proposal.is_eligible_for_memory_writeback()
    }
}

/// Single applied-change outcome tracked by [`RevertTelemetry`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliedOutcome {
    pub outcome_id: String,
    pub proposal_id: String,
    pub component: GeneComponent,
    pub reverted: bool,
    pub recorded_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Summary produced by [`EvolutionEngine::polish_and_prune`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PruneReport {
    pub evaluated_at: DateTime<Utc>,
    pub pruned_ids: Vec<String>,
    pub retained_ids: Vec<String>,
    pub reasons: Vec<(String, String)>,
}
