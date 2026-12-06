//! Dual-speed self-evolution engine (Harness² + Addy Osmani governance):
//! - Fast Loop: zero-rollout trace & feedback capture (`fast_traces.jsonl`)
//! - Slow Loop proposals: Guarded [`animus_protocol::EvolutionProposal`] generation with mandatory `Kill Date`
//! - Causal attribution gate (`attributed` | `confounded` | `no_entry`)
//! - [`RevertTelemetry`]: rolling revert-rate calculation & automatic step-down alerting
//! - `Polish & Prune`: periodic retirement of expired or high-revert assets
//! - `IMPOSSIBLE.md`: capability-boundary regression registry for safe crutch deletion

mod engine;
mod impossible;
mod telemetry;
mod types;

#[cfg(test)]
mod evolution_test;

pub use engine::EvolutionEngine;
pub use impossible::{ImpossibleEntry, ImpossibleRegistry, ImpossibleStatus};
pub use telemetry::{RevertTelemetry, RevertTelemetryReport};
pub use types::{
    evaluate_attribution, AppliedOutcome, EvolutionTraceSample, ProposalDraft, ProposalRecord,
    ProposalStatus, PruneReport, ShadowReplayComparison, TraceOutcome,
};
