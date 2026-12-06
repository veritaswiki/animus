use animus_protocol::ApprovalLane;
use serde::{Deserialize, Serialize};

/// Blast-radius risk attributes evaluated before executing a DAG unit.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlastRadiusSpec {
    #[serde(default)]
    pub touched_paths: Vec<String>,
    #[serde(default)]
    pub touches_security_or_secrets: bool,
    #[serde(default)]
    pub touches_public_api: bool,
    #[serde(default)]
    pub touches_always_on_rules: bool,
    #[serde(default)]
    pub touches_stable_channel_or_release: bool,
    #[serde(default)]
    pub external_side_effects: bool,
    /// Leg 1 of the Lethal Trifecta: unit reads private/sensitive local data or credentials.
    #[serde(default)]
    pub accesses_private_data: bool,
    /// Leg 2 of the Lethal Trifecta: unit ingests untrusted external input (web/MCP/third-party).
    #[serde(default)]
    pub processes_untrusted_input: bool,
}

impl BlastRadiusSpec {
    /// Returns `true` when all three legs of Simon Willison's Lethal Trifecta are present in
    /// the same execution frame: private/secret data + untrusted external input + external egress.
    pub const fn is_lethal_trifecta(&self) -> bool {
        (self.touches_security_or_secrets || self.accesses_private_data)
            && self.processes_untrusted_input
            && self.external_side_effects
    }
}

/// Output of the three-lane blast-radius classifier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlastRadiusDecision {
    pub lane: ApprovalLane,
    pub reasons: Vec<String>,
}

/// Three-lane blast-radius policy (`Open` | `Guarded` | `Closed`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlastRadiusPolicy {
    /// Maximum number of touched files allowed in the `Open` lane.
    pub open_max_files: usize,
    /// When `true` (e.g. RevertTelemetry step-down triggered), `Open -> Guarded` and `Guarded -> Closed`.
    pub step_down_active: bool,
}

impl Default for BlastRadiusPolicy {
    fn default() -> Self {
        Self {
            open_max_files: 3,
            step_down_active: false,
        }
    }
}

impl BlastRadiusPolicy {
    /// Classifies a unit's blast radius into `Open`, `Guarded`, or `Closed`.
    pub fn classify(&self, spec: &BlastRadiusSpec) -> BlastRadiusDecision {
        let mut reasons = Vec::new();
        let mut lane = ApprovalLane::Open;

        if spec.is_lethal_trifecta() {
            lane = ApprovalLane::Closed;
            reasons.push(
                "lethal trifecta detected (private/secret data + untrusted input + external egress): isolate egress via allowlisted proxy or break one leg".to_string(),
            );
        }
        if spec.touches_security_or_secrets {
            lane = ApprovalLane::Closed;
            reasons.push("touches security boundaries or secrets".to_string());
        }
        if spec.touches_stable_channel_or_release {
            lane = ApprovalLane::Closed;
            reasons.push("touches stable production channel or release pipeline".to_string());
        }

        if lane != ApprovalLane::Closed {
            if spec.touches_always_on_rules {
                lane = ApprovalLane::Guarded;
                reasons.push("modifies always-on c1..c4 rules".to_string());
            }
            if spec.touches_public_api {
                lane = ApprovalLane::Guarded;
                reasons.push("modifies public protocol or API surface".to_string());
            }
            if spec.external_side_effects {
                lane = ApprovalLane::Guarded;
                reasons.push("performs external side effects".to_string());
            }
            if spec.touched_paths.len() > self.open_max_files {
                lane = ApprovalLane::Guarded;
                reasons.push(format!(
                    "touches {} files (> {} Open lane limit)",
                    spec.touched_paths.len(),
                    self.open_max_files
                ));
            }
        }

        if self.step_down_active {
            let previous = lane;
            lane = lane.step_down();
            if lane != previous {
                reasons.push(format!(
                    "revert-rate step-down active ({previous:?} -> {lane:?})"
                ));
            }
        }

        if reasons.is_empty() {
            reasons.push("isolated low-blast-radius unit".to_string());
        }

        BlastRadiusDecision { lane, reasons }
    }
}
