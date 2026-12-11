use serde::{Deserialize, Serialize};

use crate::ANIMUS_VERSION;

use super::evolution::{DraftStatus, EvolutionDraft};
use super::lock::LockLease;
use super::prefix_guard::{PrefixGuardStatus, DEFAULT_MIN_PREFIX_CACHE_RATIO};

pub const COCKPIT_EXTENSION_ID: &str = "animus.cockpit.v1";
pub const COCKPIT_SCHEMA_VERSION: u32 = 1;
pub const MAX_COCKPIT_RECEIPTS: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CockpitExtensionManifest {
    pub extension_id: String,
    pub schema_version: u32,
    pub version: String,
    pub mount_slots: Vec<String>,
    pub zero_fork: bool,
    pub read_endpoint: String,
    pub friction_endpoint: String,
    pub sweep_endpoint: String,
}

impl Default for CockpitExtensionManifest {
    fn default() -> Self {
        Self {
            extension_id: COCKPIT_EXTENSION_ID.to_string(),
            schema_version: COCKPIT_SCHEMA_VERSION,
            version: ANIMUS_VERSION.to_string(),
            mount_slots: vec![
                "flywheel".to_string(),
                "write_domain_locks".to_string(),
                "prefix_cache_gauge".to_string(),
                "guardrail_receipts".to_string(),
                "evolution_draft_queue".to_string(),
            ],
            zero_fork: true,
            read_endpoint: "/api/v1/cockpit".to_string(),
            friction_endpoint: "/api/v1/cockpit/friction".to_string(),
            sweep_endpoint: "/api/v1/cockpit/sweep".to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FlywheelHealth {
    #[default]
    Healthy,
    Degraded,
    Halted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct FlywheelStatus {
    pub health: FlywheelHealth,
    pub total_evaluations: u64,
    pub allowed_count: u64,
    pub denied_count: u64,
    pub friction_events: u64,
    pub auto_promoted_drafts: u64,
    pub active_sessions: usize,
    pub pending_approvals: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_sweep_at_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct WriteDomainLockStatus {
    pub active_count: usize,
    pub conflict_count: u64,
    #[serde(default)]
    pub active_locks: Vec<LockLease>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PrefixGaugeState {
    #[default]
    Healthy,
    Warning,
    Breach,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrefixCacheGauge {
    pub state: PrefixGaugeState,
    pub threshold: f64,
    pub aggregate_ratio: f64,
    pub tracked_sessions: usize,
    pub total_turns: u64,
    pub stable_turns: u64,
    pub drifted_turns: u64,
    pub breached_sessions: usize,
    #[serde(default)]
    pub sessions: Vec<PrefixGuardStatus>,
}

impl Default for PrefixCacheGauge {
    fn default() -> Self {
        Self::from_statuses(Vec::new(), DEFAULT_MIN_PREFIX_CACHE_RATIO)
    }
}

impl PrefixCacheGauge {
    pub fn from_statuses(sessions: Vec<PrefixGuardStatus>, threshold: f64) -> Self {
        let clean_threshold = if threshold.is_finite() {
            threshold.clamp(0.0, 1.0)
        } else {
            DEFAULT_MIN_PREFIX_CACHE_RATIO
        };
        let tracked_sessions = sessions.len();
        let mut total_turns = 0u64;
        let mut stable_turns = 0u64;
        let mut drifted_turns = 0u64;
        let mut breached_sessions = 0usize;

        for st in &sessions {
            total_turns = total_turns.saturating_add(st.total_turns);
            stable_turns = stable_turns.saturating_add(st.stable_turns);
            drifted_turns = drifted_turns.saturating_add(st.drifted_turns);
            if st.total_turns > 0 && st.cache_hit_ratio < clean_threshold {
                breached_sessions = breached_sessions.saturating_add(1);
            }
        }

        let aggregate_ratio = if total_turns == 0 {
            1.0
        } else {
            stable_turns as f64 / total_turns as f64
        };
        let warn_band = (clean_threshold + 0.02).min(1.0);
        let state =
            if (total_turns > 0 && aggregate_ratio < clean_threshold) || breached_sessions > 0 {
                PrefixGaugeState::Breach
            } else if total_turns > 0 && aggregate_ratio < warn_band {
                PrefixGaugeState::Warning
            } else {
                PrefixGaugeState::Healthy
            };

        Self {
            state,
            threshold: clean_threshold,
            aggregate_ratio,
            tracked_sessions,
            total_turns,
            stable_turns,
            drifted_turns,
            breached_sessions,
            sessions,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GuardrailReceiptEntry {
    pub receipt_id: String,
    pub timestamp_ms: u64,
    pub op: String,
    pub decision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest_sha256: Option<String>,
    pub signed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct EvolutionDraftQueueView {
    pub queued_count: usize,
    pub promoted_count: usize,
    pub pruned_count: usize,
    pub rejected_count: usize,
    #[serde(default)]
    pub drafts: Vec<EvolutionDraft>,
}

impl EvolutionDraftQueueView {
    pub fn from_drafts(drafts: Vec<EvolutionDraft>) -> Self {
        let mut queued_count = 0usize;
        let mut promoted_count = 0usize;
        let mut pruned_count = 0usize;
        let mut rejected_count = 0usize;
        for d in &drafts {
            match d.status {
                DraftStatus::Queued => queued_count += 1,
                DraftStatus::Promoted => promoted_count += 1,
                DraftStatus::Pruned | DraftStatus::Expired => pruned_count += 1,
                DraftStatus::Rejected => rejected_count += 1,
            }
        }
        Self {
            queued_count,
            promoted_count,
            pruned_count,
            rejected_count,
            drafts,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnimusCockpitProjection {
    pub schema_version: u32,
    pub generated_at_ms: u64,
    pub extension_manifest: CockpitExtensionManifest,
    pub flywheel: FlywheelStatus,
    pub write_domain_locks: WriteDomainLockStatus,
    pub prefix_cache_gauge: PrefixCacheGauge,
    #[serde(default)]
    pub guardrail_receipts: Vec<GuardrailReceiptEntry>,
    pub evolution_draft_queue: EvolutionDraftQueueView,
}
