use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::channel::Channel;
use crate::error::ProtocolError;
use crate::genui::{CardSchema, GenUiMode, Tier2Widget, UiArtifactRef};

/// Maximum unit-level rework rounds before the Hanako circuit breaker escalates.
pub const MAX_UNIT_REWORK_ROUNDS: u8 = 3;

/// Minimum turns before low-KV-cache heuristics recommend rollover (protects short tasks).
pub const SHORT_TASK_TURN_PROTECTION: u32 = 15;

/// Default context window utilization ratio (`85%`) recommending rollover.
pub const DEFAULT_ROLLOVER_UTILIZATION_THRESHOLD: f64 = 0.85;

/// KV-cache hit ratio below which consecutive turns trigger [`RolloverReason::KvCacheCollapse`].
pub const DEFAULT_LOW_CACHE_HIT_THRESHOLD: f64 = 0.35;

/// Consecutive low-cache-hit turns required before triggering [`RolloverReason::KvCacheCollapse`].
pub const DEFAULT_LOW_CACHE_CONSECUTIVE_TURNS: u32 = 3;

/// Harness² atomic gene components (`c1..c8`).
///
/// Follows the Evolution Gravity Descent Law:
/// prefer `C7` (deterministic scripts/code nodes) and `C8` (hooks/gates) first,
/// then `C6` (on-demand skills), and keep always-on `C1..C4` capped under 3 KB.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GeneComponent {
    /// Core role and minimal invariant contract (always-on).
    C1,
    /// Project conventions & working rules (always-on).
    C2,
    /// Context and output policy (always-on).
    C3,
    /// Active autotrigger index (always-on).
    C4,
    /// Tool / MCP schema surface (control plane <= 2 tools).
    C5,
    /// On-demand progressive skills & playbooks.
    C6,
    /// Deterministic scripts & zero-model Rust Code Nodes.
    C7,
    /// Synchronous lifecycle hooks & hard validators.
    C8,
}

impl GeneComponent {
    /// Returns `true` if this component contributes to the always-on `<= 3 KB` prompt budget.
    pub const fn is_always_on(self) -> bool {
        matches!(self, Self::C1 | Self::C2 | Self::C3 | Self::C4)
    }

    /// Returns `true` if this component enforces deterministic, zero-token-tax logic.
    pub const fn is_deterministic_asset(self) -> bool {
        matches!(self, Self::C7 | Self::C8)
    }

    /// Lower number means higher evolution preference (Code & Hooks First, Always-On Last).
    pub const fn evolution_priority_rank(self) -> u8 {
        match self {
            Self::C7 | Self::C8 => 1,
            Self::C6 => 2,
            Self::C5 => 3,
            Self::C1 | Self::C2 | Self::C3 | Self::C4 => 4,
        }
    }
}

/// Blast-radius approval lane for self-evolution proposals and high-impact actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalLane {
    /// Low blast radius; may auto-apply after gates pass.
    Open,
    /// Requires explicit human Diff Approval (default for evolution outputs).
    #[default]
    Guarded,
    /// Forbidden from automated mutation; manual operator action only.
    Closed,
}

impl ApprovalLane {
    /// Steps down autonomy by one safety tier (`Open -> Guarded -> Closed`).
    pub const fn step_down(self) -> Self {
        match self {
            Self::Open => Self::Guarded,
            Self::Guarded | Self::Closed => Self::Closed,
        }
    }
}

/// Causal attribution gate verdict for slow-loop shadow replay reflections.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttributionVerdict {
    /// Improvement causally attributed to candidate change; eligible for promotion/writeback.
    Attributed,
    /// External/noisy confound detected; blocked from memory writeback.
    Confounded,
    /// No generalizable lesson; discard without polluting external memory.
    NoEntry,
}

/// Candidate Harness² evolution patch tracked with Addy Osmani's `Kill Date` & `Revert Rate`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EvolutionProposal {
    pub proposal_id: String,
    pub component: GeneComponent,
    pub title: String,
    pub rationale: String,
    pub target_path: String,
    pub unified_diff: String,
    pub lane: ApprovalLane,
    pub verdict: AttributionVerdict,
    /// New assets enter with `experimental = true` until proven low revert rate.
    pub experimental: bool,
    /// Measurable hypothesis justifying the gene change.
    pub quantified_goal: String,
    /// Mandatory review/prune horizon (Addy Osmani Kill Date).
    pub kill_date: DateTime<Utc>,
    /// Observed revert/rework ratio (`0.0..=1.0`).
    pub revert_rate: f64,
    pub parent_cas_hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate_cas_hash: Option<String>,
    pub created_at: DateTime<Utc>,
}

impl EvolutionProposal {
    /// Only causally attributed proposals may be written back to external long-term memory.
    pub const fn is_eligible_for_memory_writeback(&self) -> bool {
        matches!(self.verdict, AttributionVerdict::Attributed)
    }

    /// Returns `true` if the proposal exceeded its Kill Date or breached `max_revert_rate`.
    pub fn requires_prune(&self, now: DateTime<Utc>, max_revert_rate: f64) -> bool {
        (self.experimental && now >= self.kill_date) || self.revert_rate > max_revert_rate
    }
}

/// Strictly structured 5-field unit rework ticket (Hanako single-unit rework SOP).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnitReworkTicket {
    pub unit_id: String,
    pub failed_gate: String,
    pub evidence: String,
    pub fix_instruction: String,
    pub round: u8,
}

impl UnitReworkTicket {
    /// Returns `true` once the rework loop hits the 3-round circuit breaker.
    pub const fn is_circuit_broken(&self) -> bool {
        self.round >= MAX_UNIT_REWORK_ROUNDS
    }
}

/// Strictly structured 3-field learning edge feeding failure patterns back into DAG splitting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LearningEdge {
    pub failure_pattern: String,
    pub root_cause: String,
    pub splitter_rule_update: String,
}

impl LearningEdge {
    /// Validates that all 3 mandatory learning-edge fields are non-empty.
    pub fn validate(&self) -> Result<(), ProtocolError> {
        if self.failure_pattern.trim().is_empty()
            || self.root_cause.trim().is_empty()
            || self.splitter_rule_update.trim().is_empty()
        {
            return Err(ProtocolError::ConfigValidation(
                "LearningEdge requires non-empty failure_pattern, root_cause, and splitter_rule_update"
                    .to_string(),
            ));
        }
        Ok(())
    }
}

/// Reason a session context rollover was recommended or executed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RolloverReason {
    ModelAutonomous,
    FallbackTokenThreshold,
    ContextWindowPressure,
    KvCacheCollapse,
    OperatorRequested,
}

/// FreeHand-style context window & KV-cache telemetry injected via `PreInvocation`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextMeter {
    pub session_id: String,
    pub turn: u32,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub context_window_tokens: u64,
    pub rollover_recommended: bool,
}

impl ContextMeter {
    /// Fraction of context window currently consumed (`0.0..=1.0+`).
    pub fn utilization_ratio(&self) -> f64 {
        if self.context_window_tokens == 0 {
            return 0.0;
        }
        self.input_tokens as f64 / self.context_window_tokens as f64
    }

    /// Fraction of input tokens served from KV prompt cache (`0.0..=1.0`).
    pub fn cache_hit_ratio(&self) -> f64 {
        if self.input_tokens == 0 {
            return 0.0;
        }
        (self.cache_read_tokens.min(self.input_tokens)) as f64 / self.input_tokens as f64
    }

    /// Canonical rollover recommendation algorithm shared by `animus-core`, `animus-acp`,
    /// and `animus-daemon`.
    ///
    /// Protects short tasks (`turn < 15`) from premature low-cache rollover unless the fallback
    /// token cap or `85%` context-window utilization threshold is reached.
    pub fn evaluate_rollover(
        &self,
        fallback_tokens: u64,
        consecutive_low_cache_turns: u32,
    ) -> Option<RolloverReason> {
        if self.input_tokens >= fallback_tokens {
            return Some(RolloverReason::FallbackTokenThreshold);
        }
        if self.utilization_ratio() >= DEFAULT_ROLLOVER_UTILIZATION_THRESHOLD {
            return Some(RolloverReason::ContextWindowPressure);
        }
        if self.turn >= SHORT_TASK_TURN_PROTECTION
            && consecutive_low_cache_turns >= DEFAULT_LOW_CACHE_CONSECUTIVE_TURNS
            && self.cache_hit_ratio() < DEFAULT_LOW_CACHE_HIT_THRESHOLD
        {
            return Some(RolloverReason::KvCacheCollapse);
        }
        None
    }

    /// Renders the single-line `[animus-meter]` trailer injected by `PreInvocation`.
    pub fn format_meter_line(&self) -> String {
        let util_pct = (self.utilization_ratio() * 100.0).round() as u64;
        let cache_pct = (self.cache_hit_ratio() * 100.0).round() as u64;
        format!(
            "[animus-meter] turn={} in={} out={} cache_hit={}% ctx={}% rollover={}",
            self.turn,
            self.input_tokens,
            self.output_tokens,
            cache_pct,
            util_pct,
            self.rollover_recommended
        )
    }
}

/// Execution node category inside Animus heterogeneous DAGs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DagNodeKind {
    /// LLM-driven ACP agent step.
    Agent,
    /// Zero-model deterministic Rust/script Code Node.
    Code,
}

/// Lifecycle state of a DAG node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DagNodeState {
    Pending,
    Running,
    GateFailed,
    Succeeded,
    CircuitBroken,
    Skipped,
}

/// Single structured step inside a [`DaemonStreamEvent::ToolActivityGroup`] timeline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolActivityStep {
    pub step_id: String,
    /// Canonical tool category: `"read"` | `"edit"` | `"exec"` | `"test"` | `"search"` | `"mesh"`.
    pub category: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// Canonical step state: `"running"` | `"completed"` | `"failed"` | `"awaiting_approval"`.
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_summary: Option<String>,
    pub duration_ms: u64,
}

/// Unified streaming event envelope emitted by `animus-daemon` over UDS, HTTP/2+SSE,
/// MyGo `*mygo.Channel[T]`, and the `app.animus.wiki` A2A Relay.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum DaemonStreamEvent {
    SessionStarted {
        session_id: String,
        channel: Channel,
        genui_mode: GenUiMode,
    },
    TextDelta {
        session_id: String,
        turn: u32,
        delta: String,
    },
    ToolCallStarted {
        session_id: String,
        turn: u32,
        tool_call_id: String,
        tool_name: String,
    },
    ToolCallCompleted {
        session_id: String,
        turn: u32,
        tool_call_id: String,
        ok: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        summary: Option<String>,
    },
    GenUiCard {
        session_id: String,
        turn: u32,
        artifact_ref: UiArtifactRef,
        card: CardSchema,
    },
    GenUiWidget {
        session_id: String,
        turn: u32,
        artifact_ref: UiArtifactRef,
        widget: Tier2Widget,
    },
    ContextMeterUpdated {
        meter: ContextMeter,
    },
    ApprovalRequested {
        proposal: Box<EvolutionProposal>,
    },
    UnitReworkIssued {
        ticket: UnitReworkTicket,
    },
    DagNodeUpdated {
        dag_id: String,
        node_id: String,
        state: DagNodeState,
    },
    SessionRollover {
        old_session_id: String,
        new_session_id: String,
        handoff_summary: String,
    },
    Error {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_id: Option<String>,
        code: String,
        message: String,
    },
    /// Incremental reasoning / thinking token stream for a turn.
    ThinkingDelta {
        session_id: String,
        turn_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        phase_label: Option<String>,
        delta: String,
        elapsed_ms: u64,
    },
    /// Compact Layer-1 summary emitted when a turn's reasoning phase concludes.
    ThinkingSummary {
        session_id: String,
        turn_id: String,
        summary: String,
        duration_ms: u64,
        full_text_len: usize,
    },
    /// Grouped semantic tool-execution timeline emitted for progressive Layer-2/3 UI disclosure.
    ToolActivityGroup {
        session_id: String,
        turn_id: String,
        group_id: String,
        status: String,
        semantic_label: String,
        completed_count: u32,
        total_count: u32,
        duration_ms: u64,
        #[serde(default)]
        steps: Vec<ToolActivityStep>,
    },
}

#[cfg(test)]
mod tests {
    use chrono::Duration;

    use super::*;

    #[test]
    fn gene_component_evolution_priority_prefers_code_and_hooks() {
        assert!(GeneComponent::C7.is_deterministic_asset());
        assert!(GeneComponent::C8.is_deterministic_asset());
        assert!(GeneComponent::C1.is_always_on());
        assert!(GeneComponent::C4.is_always_on());
        assert!(!GeneComponent::C6.is_always_on());
        assert!(
            GeneComponent::C8.evolution_priority_rank()
                < GeneComponent::C6.evolution_priority_rank()
        );
        assert!(
            GeneComponent::C6.evolution_priority_rank()
                < GeneComponent::C1.evolution_priority_rank()
        );
    }

    #[test]
    fn evolution_proposal_writeback_and_prune_gates() {
        let now = Utc::now();
        let mut proposal = EvolutionProposal {
            proposal_id: "ev-1".to_string(),
            component: GeneComponent::C8,
            title: "Add Stop hook guard".to_string(),
            rationale: "Eliminate missed Tier 1 card turns".to_string(),
            target_path: "hooks/stop.toml".to_string(),
            unified_diff: "+enforce = true".to_string(),
            lane: ApprovalLane::Guarded,
            verdict: AttributionVerdict::Attributed,
            experimental: true,
            quantified_goal: "0% missed GenUI turns over 50 sessions".to_string(),
            kill_date: now + Duration::days(14),
            revert_rate: 0.05,
            parent_cas_hash: "sha256:aaa".to_string(),
            candidate_cas_hash: Some("sha256:bbb".to_string()),
            created_at: now,
        };

        assert!(proposal.is_eligible_for_memory_writeback());
        assert!(!proposal.requires_prune(now, 0.15));
        assert!(proposal.requires_prune(now + Duration::days(15), 0.15));

        proposal.revert_rate = 0.25;
        assert!(proposal.requires_prune(now, 0.15));

        proposal.verdict = AttributionVerdict::Confounded;
        assert!(!proposal.is_eligible_for_memory_writeback());
        proposal.verdict = AttributionVerdict::NoEntry;
        assert!(!proposal.is_eligible_for_memory_writeback());
    }

    #[test]
    fn unit_rework_ticket_and_learning_edge_and_meter() {
        let ticket = UnitReworkTicket {
            unit_id: "unit-auth".to_string(),
            failed_gate: "clippy".to_string(),
            evidence: "unused_variable at line 42".to_string(),
            fix_instruction: "Remove unused binding and re-run clippy".to_string(),
            round: 2,
        };
        assert!(!ticket.is_circuit_broken());

        let broken = UnitReworkTicket { round: 3, ..ticket };
        assert!(broken.is_circuit_broken());

        let edge = LearningEdge {
            failure_pattern: "Missing serde tag on enum".to_string(),
            root_cause: "Protocol schema omitted rename_all".to_string(),
            splitter_rule_update: "Always require serde roundtrip unit tests per unit".to_string(),
        };
        let edge_json = serde_json::to_string(&edge).unwrap();
        let edge_back: LearningEdge = serde_json::from_str(&edge_json).unwrap();
        assert_eq!(edge, edge_back);

        let meter = ContextMeter {
            session_id: "sess-1".to_string(),
            turn: 6,
            input_tokens: 100_000,
            output_tokens: 4_000,
            cache_read_tokens: 85_000,
            context_window_tokens: 1_000_000,
            rollover_recommended: false,
        };
        assert!((meter.utilization_ratio() - 0.10).abs() < 1e-9);
        assert!((meter.cache_hit_ratio() - 0.85).abs() < 1e-9);
        assert_eq!(
            meter.format_meter_line(),
            "[animus-meter] turn=6 in=100000 out=4000 cache_hit=85% ctx=10% rollover=false"
        );

        let event = DaemonStreamEvent::ContextMeterUpdated { meter };
        let encoded = serde_json::to_string(&event).unwrap();
        let decoded: DaemonStreamEvent = serde_json::from_str(&encoded).unwrap();
        assert_eq!(event, decoded);
    }

    #[test]
    fn structured_thinking_and_tool_activity_events_roundtrip_with_snake_case_tags() {
        let thinking_delta = DaemonStreamEvent::ThinkingDelta {
            session_id: "sess-1".to_string(),
            turn_id: "sess-1:turn-1".to_string(),
            phase_label: Some("Inspecting protocol contracts".to_string()),
            delta: "Comparing serde tags across Rust, Go, and TypeScript.".to_string(),
            elapsed_ms: 185,
        };
        let encoded_delta = serde_json::to_string(&thinking_delta).unwrap();
        assert!(encoded_delta.contains("\"event\":\"thinking_delta\""));
        assert!(encoded_delta.contains("\"turn_id\":\"sess-1:turn-1\""));
        assert!(encoded_delta.contains("\"phase_label\":\"Inspecting protocol contracts\""));
        let decoded_delta: DaemonStreamEvent = serde_json::from_str(&encoded_delta).unwrap();
        assert_eq!(thinking_delta, decoded_delta);

        let thinking_summary = DaemonStreamEvent::ThinkingSummary {
            session_id: "sess-1".to_string(),
            turn_id: "sess-1:turn-1".to_string(),
            summary: "Verified protocol tag compatibility across all clients.".to_string(),
            duration_ms: 940,
            full_text_len: 312,
        };
        let encoded_summary = serde_json::to_string(&thinking_summary).unwrap();
        assert!(encoded_summary.contains("\"event\":\"thinking_summary\""));
        let decoded_summary: DaemonStreamEvent = serde_json::from_str(&encoded_summary).unwrap();
        assert_eq!(thinking_summary, decoded_summary);

        let group = DaemonStreamEvent::ToolActivityGroup {
            session_id: "sess-1".to_string(),
            turn_id: "sess-1:turn-1".to_string(),
            group_id: "grp-1".to_string(),
            status: "completed".to_string(),
            semantic_label: "Read 1 file, ran 1 test".to_string(),
            completed_count: 2,
            total_count: 2,
            duration_ms: 620,
            steps: vec![
                ToolActivityStep {
                    step_id: "step-1".to_string(),
                    category: "read".to_string(),
                    title: "Read daemon_api.rs".to_string(),
                    target: Some("crates/animus-protocol/src/daemon_api.rs".to_string()),
                    status: "completed".to_string(),
                    exit_code: None,
                    diff_summary: None,
                    duration_ms: 45,
                },
                ToolActivityStep {
                    step_id: "step-2".to_string(),
                    category: "test".to_string(),
                    title: "Run cargo test -p animus-protocol".to_string(),
                    target: Some("animus-protocol".to_string()),
                    status: "completed".to_string(),
                    exit_code: Some(0),
                    diff_summary: Some("+48 -0".to_string()),
                    duration_ms: 575,
                },
            ],
        };
        let encoded_group = serde_json::to_string(&group).unwrap();
        assert!(encoded_group.contains("\"event\":\"tool_activity_group\""));
        assert!(encoded_group.contains("\"step_id\":\"step-1\""));
        assert!(!encoded_group.contains("\"exit_code\":null"));
        let decoded_group: DaemonStreamEvent = serde_json::from_str(&encoded_group).unwrap();
        assert_eq!(group, decoded_group);
    }
}
