//! Autonomous self-critique, isolated worktree patching, 4-layer verification gates,
//! and self-PR governance contracts (`POST/GET /api/v1/evolve/self-improve`).

use serde::{Deserialize, Serialize};

use crate::harness::AttributionVerdict;
use crate::mesh::AcpProviderKind;

/// Default upper bound on defects evaluated per autonomous self-improvement cycle.
pub const DEFAULT_SELF_IMPROVE_MAX_DEFECTS: usize = 3;

/// Mandatory 4-layer verification gates required before a [`SelfPrRun`] passes.
pub const REQUIRED_VERIFICATION_LAYERS: [VerificationLayerKind; 4] = [
    VerificationLayerKind::PrivacyScan,
    VerificationLayerKind::ArchCheck,
    VerificationLayerKind::UnitAndContractTests,
    VerificationLayerKind::ShadowReplay,
];

/// Signal source that surfaced a [`SelfCritiqueDefect`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DefectSource {
    TranscriptFailure,
    RevertTelemetry,
    ImpossibleLog,
    ArchGateViolation,
    LatencyRegression,
    ManualAudit,
}

/// Priority severity classification for a diagnosed defect (`p0` highest .. `p3` lowest).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DefectSeverity {
    #[serde(alias = "P0")]
    P0,
    #[serde(alias = "P1")]
    P1,
    #[serde(alias = "P2")]
    P2,
    #[serde(alias = "P3")]
    P3,
}

/// Actionable defect diagnosed by the self-critique loop prior to worktree patching.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelfCritiqueDefect {
    pub defect_id: String,
    pub source: DefectSource,
    pub severity: DefectSeverity,
    pub title: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_hint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_hint: Option<u32>,
    pub evidence_hash: String,
    pub definition_of_done: String,
    #[serde(default)]
    pub recurrence_count: u32,
    pub score: f64,
}

/// One of the four mandatory verification gates in the self-improvement pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationLayerKind {
    PrivacyScan,
    ArchCheck,
    UnitAndContractTests,
    ShadowReplay,
}

/// Recorded execution outcome of a single verification layer inside a [`SelfPrRun`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VerificationLayerResult {
    pub layer: VerificationLayerKind,
    pub passed: bool,
    pub duration_ms: u64,
    pub summary: String,
}

/// Lifecycle stage of an autonomous self-PR execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SelfPrStage {
    Diagnosing,
    WorktreeCreated,
    Patching,
    Verifying,
    PrOpened,
    AwaitingApproval,
    HotReloaded,
    AutoReverted,
    Rejected,
    DryRunComplete,
}

const fn default_true() -> bool {
    true
}

const fn default_max_defects() -> usize {
    DEFAULT_SELF_IMPROVE_MAX_DEFECTS
}

/// Request payload for `POST /api/v1/evolve/self-improve`.
///
/// Defaults to fail-safe `dry_run: true`, `auto_open_pr: false`, `provider: Antigravity`,
/// and `max_defects: 3`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelfImproveRequest {
    #[serde(default = "default_true")]
    pub dry_run: bool,
    #[serde(default)]
    pub auto_open_pr: bool,
    #[serde(default)]
    pub provider: AcpProviderKind,
    #[serde(default = "default_max_defects")]
    pub max_defects: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_defect_id: Option<String>,
}

impl Default for SelfImproveRequest {
    fn default() -> Self {
        Self {
            dry_run: true,
            auto_open_pr: false,
            provider: AcpProviderKind::Antigravity,
            max_defects: DEFAULT_SELF_IMPROVE_MAX_DEFECTS,
            target_defect_id: None,
        }
    }
}

/// Full audit record of a single autonomous self-improvement worktree run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelfPrRun {
    pub run_id: String,
    pub created_at: String,
    pub updated_at: String,
    pub stage: SelfPrStage,
    pub dry_run: bool,
    pub provider: AcpProviderKind,
    pub defect: SelfCritiqueDefect,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_sha256: Option<String>,
    pub attribution_verdict: AttributionVerdict,
    #[serde(default)]
    pub verification_layers: Vec<VerificationLayerResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_number: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kill_date: Option<String>,
    pub revert_rate_before: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revert_rate_after: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_challenge_id: Option<String>,
    pub summary: String,
}

impl SelfPrRun {
    /// Returns `true` ONLY when all 4 mandatory verification layers are present and passed
    /// (with zero failing layer results) AND `attribution_verdict == AttributionVerdict::Attributed`.
    pub fn all_gates_passed(&self) -> bool {
        if self.attribution_verdict != AttributionVerdict::Attributed {
            return false;
        }
        if self.verification_layers.iter().any(|entry| !entry.passed) {
            return false;
        }
        REQUIRED_VERIFICATION_LAYERS.iter().all(|required| {
            self.verification_layers
                .iter()
                .any(|entry| entry.layer == *required && entry.passed)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_run() -> SelfPrRun {
        SelfPrRun {
            run_id: "selfpr-001".to_string(),
            created_at: "2026-06-01T12:00:00Z".to_string(),
            updated_at: "2026-06-01T12:04:00Z".to_string(),
            stage: SelfPrStage::AwaitingApproval,
            dry_run: false,
            provider: AcpProviderKind::Antigravity,
            defect: SelfCritiqueDefect {
                defect_id: "def-001".to_string(),
                source: DefectSource::TranscriptFailure,
                severity: DefectSeverity::P1,
                title: "Eliminate stale retry jitter".to_string(),
                description: "Retry loop missed exponential backoff ceiling".to_string(),
                file_hint: Some("crates/animus-core/src/retry.rs".to_string()),
                line_hint: Some(42),
                evidence_hash: "a".repeat(64),
                definition_of_done: "Unit test proves bounded exponential backoff".to_string(),
                recurrence_count: 3,
                score: 0.91,
            },
            worktree_branch: Some("self-improve/def-001".to_string()),
            diff_sha256: Some("b".repeat(64)),
            attribution_verdict: AttributionVerdict::Attributed,
            verification_layers: vec![
                VerificationLayerResult {
                    layer: VerificationLayerKind::PrivacyScan,
                    passed: true,
                    duration_ms: 120,
                    summary: "0 violations".to_string(),
                },
                VerificationLayerResult {
                    layer: VerificationLayerKind::ArchCheck,
                    passed: true,
                    duration_ms: 480,
                    summary: "8/8 gates passed".to_string(),
                },
                VerificationLayerResult {
                    layer: VerificationLayerKind::UnitAndContractTests,
                    passed: true,
                    duration_ms: 3200,
                    summary: "All tests green".to_string(),
                },
                VerificationLayerResult {
                    layer: VerificationLayerKind::ShadowReplay,
                    passed: true,
                    duration_ms: 1950,
                    summary: "Causal attribution confirmed".to_string(),
                },
            ],
            pr_url: Some("https://git.example.com/animus/animus/pull/42".to_string()),
            pr_number: Some(42),
            kill_date: Some("2026-06-22T12:00:00Z".to_string()),
            revert_rate_before: 0.12,
            revert_rate_after: Some(0.03),
            approval_challenge_id: Some("apr-selfpr-001".to_string()),
            summary: "All 4 verification layers passed; awaiting Guarded approval".to_string(),
        }
    }

    #[test]
    fn self_pr_run_gate_verification_requires_all_four_layers_and_attribution() {
        let run = sample_run();
        assert!(run.all_gates_passed());

        // Missing ShadowReplay must fail.
        let mut missing_layer = run.clone();
        missing_layer.verification_layers.pop();
        assert!(!missing_layer.all_gates_passed());

        // Any failed layer must fail.
        let mut failed_layer = run.clone();
        failed_layer.verification_layers[1].passed = false;
        assert!(!failed_layer.all_gates_passed());

        // Non-attributed verdict must fail even when all 4 layers pass.
        let mut confounded = run;
        confounded.attribution_verdict = AttributionVerdict::Confounded;
        assert!(!confounded.all_gates_passed());
    }

    #[test]
    fn self_improve_request_defaults_are_fail_safe() {
        let req: SelfImproveRequest = serde_json::from_str("{}").unwrap();
        assert_eq!(req, SelfImproveRequest::default());
        assert!(req.dry_run);
        assert!(!req.auto_open_pr);
        assert_eq!(req.provider, AcpProviderKind::Antigravity);
        assert_eq!(req.max_defects, 3);
        assert!(req.target_defect_id.is_none());
    }

    #[test]
    fn defect_severity_accepts_upper_and_lower_case() {
        let lower: DefectSeverity = serde_json::from_str("\"p0\"").unwrap();
        let upper: DefectSeverity = serde_json::from_str("\"P0\"").unwrap();
        assert_eq!(lower, DefectSeverity::P0);
        assert_eq!(upper, DefectSeverity::P0);
        assert_eq!(
            serde_json::to_string(&DefectSeverity::P2).unwrap(),
            "\"p2\""
        );
    }
}
