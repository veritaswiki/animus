//! Autonomous self-critique -> isolated git worktree patching -> 4-layer verification gates ->
//! self-PR & post-reload watchdog loop.
//!
//! All execution runs persist atomically with `0600` permissions to
//! `<profile>/evolution/self-pr-runs.json`.

mod executors;
mod orchestrator;
mod publisher;
mod run_store;
mod scanner;
mod ui_visual_gate;
mod watchdog;
mod worktree;

#[cfg(test)]
mod core_test;
#[cfg(test)]
mod ui_visual_gate_test;

pub use executors::{
    AcpHeadlessPatchExecutor, GateRunOutcome, GateRunner, MockGateRunner, MockPatchExecutor,
    PatchExecutionResult, PatchExecutor, WorkspaceGateRunner,
};
pub use orchestrator::SelfImproveOrchestrator;
pub use publisher::{
    format_pr_evidence_card, format_pr_evidence_card_with_visual_audit, GhPrPublisher,
    MockPrPublisher, PrPublisher, PublishedPr,
};
pub use run_store::SelfPrRunStore;
pub use scanner::{SelfCritiqueInput, SelfCritiqueScanner};
pub use ui_visual_gate::{
    extract_diff_changed_paths, format_ui_visual_audit_section, touches_ui_surface,
    validate_ui_visual_audit, validate_ui_visual_audit_v2, UiVisualAuditEvidence,
    APPROVED_TOP_TIER_REVIEWER_MODELS, MAX_UI_VISUAL_AUDIT_ROUNDS, REQUIRED_UI_LOCALES,
    REQUIRED_UI_THEMES, REQUIRED_UI_VIEWPORTS,
};
pub use watchdog::WatchdogEvaluation;

/// Filename for persisted autonomous self-PR execution runs inside `<profile>/evolution/`.
pub const SELF_PR_RUNS_FILENAME: &str = "self-pr-runs.json";

/// Default post-reload revert-rate regression delta triggering automatic rollback (`+5.0%`).
pub const DEFAULT_WATCHDOG_REVERT_THRESHOLD: f64 = 0.05;
