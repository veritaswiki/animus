mod engine;
mod impossible;
mod storage;
mod telemetry;
mod types;

#[cfg(test)]
mod engine_test;
#[cfg(test)]
mod evolution_test;

pub use engine::EvolutionEngine;
pub use impossible::{ImpossibleEntry, ImpossibleRegistry, ImpossibleStatus};
pub use telemetry::{RevertTelemetry, RevertTelemetryReport};
pub use types::{
    evaluate_attribution, AppliedOutcome, EvolutionTraceSample, ProposalDraft, ProposalRecord,
    ProposalStatus, PruneReport, ShadowReplayComparison, TraceOutcome,
};
