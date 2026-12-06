use animus_protocol::ApprovalLane;
use serde::{Deserialize, Serialize};

use super::types::AppliedOutcome;

/// Addy Osmani primary slop-meter telemetry & automatic step-down report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RevertTelemetryReport {
    pub window_size: usize,
    pub total_changes: usize,
    pub reverted_changes: usize,
    pub revert_rate: f64,
    pub threshold: f64,
    pub first_half_rate: f64,
    pub second_half_rate: f64,
    pub trend_rising: bool,
    pub step_down_triggered: bool,
    pub recommended_lane: ApprovalLane,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alert: Option<String>,
}

/// Rolling revert-rate calculator with trend detection and automatic step-down alerting.
#[derive(Debug, Clone)]
pub struct RevertTelemetry {
    threshold: f64,
    window_size: usize,
    outcomes: Vec<AppliedOutcome>,
}

impl RevertTelemetry {
    /// Constructs a telemetry analyzer with `threshold` (`0.0..=1.0`) and rolling window size.
    pub fn new(threshold: f64, window_size: usize, outcomes: Vec<AppliedOutcome>) -> Self {
        Self {
            threshold,
            window_size: window_size.max(2),
            outcomes,
        }
    }

    /// Evaluates current revert rate, trend uptick, and whether to step down `current_lane`.
    pub fn evaluate(&self, current_lane: ApprovalLane) -> RevertTelemetryReport {
        let start = self.outcomes.len().saturating_sub(self.window_size);
        let slice = self.outcomes.get(start..).unwrap_or_default();
        let total_changes = slice.len();
        let reverted_changes = slice.iter().filter(|o| o.reverted).count();
        let revert_rate = if total_changes == 0 {
            0.0
        } else {
            reverted_changes as f64 / total_changes as f64
        };

        let (first_half_rate, second_half_rate, trend_rising) = if total_changes >= 4 {
            let mid = total_changes / 2;
            let (first, second) = slice.split_at(mid);
            let r1 = first.iter().filter(|o| o.reverted).count() as f64 / first.len() as f64;
            let r2 = second.iter().filter(|o| o.reverted).count() as f64 / second.len() as f64;
            (r1, r2, r2 > r1 + 0.05)
        } else {
            (revert_rate, revert_rate, false)
        };

        let breached_cap = revert_rate > self.threshold;
        let rising_near_cap = trend_rising && revert_rate >= self.threshold * 0.75;
        let step_down_triggered = breached_cap || rising_near_cap;

        let recommended_lane = if step_down_triggered {
            current_lane.step_down()
        } else {
            current_lane
        };

        let alert = if breached_cap {
            Some(format!(
                "REVERT_RATE_BREACH: {:.1}% > {:.1}% cap ({reverted_changes}/{total_changes}); stepping down lane {:?} -> {:?}",
                revert_rate * 100.0,
                self.threshold * 100.0,
                current_lane,
                recommended_lane
            ))
        } else if rising_near_cap {
            Some(format!(
                "REVERT_RATE_TREND_UPTICK: {:.1}% -> {:.1}% approaching {:.1}% cap; stepping down lane {:?} -> {:?}",
                first_half_rate * 100.0,
                second_half_rate * 100.0,
                self.threshold * 100.0,
                current_lane,
                recommended_lane
            ))
        } else {
            None
        };

        RevertTelemetryReport {
            window_size: self.window_size,
            total_changes,
            reverted_changes,
            revert_rate,
            threshold: self.threshold,
            first_half_rate,
            second_half_rate,
            trend_rising,
            step_down_triggered,
            recommended_lane,
            alert,
        }
    }
}
