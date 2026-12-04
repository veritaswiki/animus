//! Living Mitosis zero-downtime hot-upgrade state machine and Animus Polycentric
//! Field Control API request/response DTOs (`/api/v1/field/*` & `/api/v1/noema/*`).

use std::fmt;

use serde::{Deserialize, Serialize};

use super::{
    default_cipher_protocol, default_entity_name, default_spawn_count, default_true,
    LocusCapabilityMask, LocusRole, NoemaLocusDescriptor, SovereigntyLease,
};

/// Finite-state lifecycle stage for a Living Mitosis zero-downtime hot upgrade.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MitosisStage {
    Preparing,
    ShadowSpawning,
    CheckpointStreaming,
    ShadowVerifying,
    ShadowActingPrime,
    PrimaryUpgrading,
    DeltaSyncBack,
    PrimaryReclaimed,
    RolledBackToShadow,
    Aborted,
}

impl MitosisStage {
    /// All canonical Living Mitosis lifecycle stages.
    pub const ALL: [Self; 10] = [
        Self::Preparing,
        Self::ShadowSpawning,
        Self::CheckpointStreaming,
        Self::ShadowVerifying,
        Self::ShadowActingPrime,
        Self::PrimaryUpgrading,
        Self::DeltaSyncBack,
        Self::PrimaryReclaimed,
        Self::RolledBackToShadow,
        Self::Aborted,
    ];

    /// Canonical snake_case wire label.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Preparing => "preparing",
            Self::ShadowSpawning => "shadow_spawning",
            Self::CheckpointStreaming => "checkpoint_streaming",
            Self::ShadowVerifying => "shadow_verifying",
            Self::ShadowActingPrime => "shadow_acting_prime",
            Self::PrimaryUpgrading => "primary_upgrading",
            Self::DeltaSyncBack => "delta_sync_back",
            Self::PrimaryReclaimed => "primary_reclaimed",
            Self::RolledBackToShadow => "rolled_back_to_shadow",
            Self::Aborted => "aborted",
        }
    }
}

impl fmt::Display for MitosisStage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Auditable timestamped transition record inside a [`MitosisUpgradeRun`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MitosisStepRecord {
    pub stage: MitosisStage,
    pub timestamp: String,
    pub detail: String,
    pub fencing_epoch: u64,
    pub duration_ms: u64,
}

/// Request body for `POST /api/v1/field/mitosis` (and `/api/v1/noema/mitosis`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MitosisUpgradeRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_host_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_binary_path: Option<String>,
    #[serde(default)]
    pub simulate_candidate_failure: bool,
    #[serde(default = "default_true")]
    pub keep_shadow_standby: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl Default for MitosisUpgradeRequest {
    fn default() -> Self {
        Self {
            target_version: None,
            target_host_id: None,
            target_binary_path: None,
            simulate_candidate_failure: false,
            keep_shadow_standby: true,
            reason: None,
        }
    }
}

/// Full execution audit record for a Living Mitosis zero-downtime hot upgrade.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MitosisUpgradeRun {
    pub run_id: String,
    pub field_root_id: String,
    pub stage: MitosisStage,
    pub primary_locus_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow_locus_id: Option<String>,
    pub active_sovereign_locus_id: String,
    pub start_epoch: u64,
    pub current_epoch: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkpoint_envelope_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delta_envelope_id: Option<String>,
    #[serde(default)]
    pub dropped_requests: u64,
    #[serde(default)]
    pub handover_latency_ms: u64,
    #[serde(default)]
    pub rolled_back: bool,
    #[serde(default)]
    pub steps: Vec<MitosisStepRecord>,
    pub started_at: String,
    pub updated_at: String,
    pub summary: String,
}

impl MitosisUpgradeRun {
    /// Returns `true` iff zero requests were dropped and sovereignty cleanly converged
    /// on either [`MitosisStage::PrimaryReclaimed`] or [`MitosisStage::RolledBackToShadow`].
    pub const fn is_zero_downtime(&self) -> bool {
        self.dropped_requests == 0
            && matches!(
                self.stage,
                MitosisStage::PrimaryReclaimed | MitosisStage::RolledBackToShadow
            )
    }
}

/// Request body for `POST /api/v1/field/loci/spawn` (and `/api/v1/noema/loci/spawn`).
///
/// Supports unbounded parallel spawning (`count >= 1`, no hardcoded small ceiling).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocusSpawnRequest {
    #[serde(default = "default_spawn_count")]
    pub count: u16,
    #[serde(default)]
    pub role: LocusRole,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_host_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_locus_id: Option<String>,
    #[serde(default)]
    pub spawn_os_process: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<LocusCapabilityMask>,
}

impl Default for LocusSpawnRequest {
    fn default() -> Self {
        Self {
            count: 1,
            role: LocusRole::Fork,
            target_host_id: None,
            parent_locus_id: None,
            spawn_os_process: false,
            capabilities: None,
        }
    }
}

impl LocusSpawnRequest {
    /// Validates spawn request parameters (`count >= 1`, with no artificial small cap).
    pub fn validate(&self) -> Result<(), String> {
        if self.count < 1 {
            return Err("NOEMA locus spawn count must be >= 1".to_string());
        }
        Ok(())
    }
}

/// Response body returned by `POST /api/v1/field/loci/spawn` (and `/api/v1/noema/loci/spawn`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocusSpawnResponse {
    pub field_root_id: String,
    pub fencing_epoch: u64,
    #[serde(default)]
    pub spawned: Vec<NoemaLocusDescriptor>,
    pub total_active_loci: usize,
}

/// Request body for `POST /api/v1/field/loci/{locusId}/promote` (and `/api/v1/noema/loci/{locusId}/promote`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocusPromoteRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default = "default_true")]
    pub drain_previous_prime: bool,
}

impl Default for LocusPromoteRequest {
    fn default() -> Self {
        Self {
            reason: None,
            drain_previous_prime: true,
        }
    }
}

/// Response body returned by `POST /api/v1/field/loci/{locusId}/promote` (and `/api/v1/noema/loci/{locusId}/promote`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocusPromoteResponse {
    pub lease: SovereigntyLease,
    pub new_prime: NoemaLocusDescriptor,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_prime: Option<NoemaLocusDescriptor>,
}

/// Request body for `POST /api/v1/field/loci/{locusId}/retire` (and `/api/v1/noema/loci/{locusId}/retire`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocusRetireRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default = "default_true")]
    pub drain_active_sessions: bool,
}

impl Default for LocusRetireRequest {
    fn default() -> Self {
        Self {
            reason: None,
            drain_active_sessions: true,
        }
    }
}

/// Response body returned by `POST /api/v1/field/loci/{locusId}/retire` (and `/api/v1/noema/loci/{locusId}/retire`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocusRetireResponse {
    pub retired: NoemaLocusDescriptor,
    pub fencing_epoch: u64,
    pub remaining_active_loci: usize,
}

/// Response body returned by `GET /api/v1/field/topology` (and `/api/v1/noema/topology`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoemaTopologyResponse {
    #[serde(default = "default_entity_name")]
    pub entity_name: String,
    pub field_root_id: String,
    #[serde(default = "default_cipher_protocol")]
    pub protocol: String,
    pub current_fencing_epoch: u64,
    pub prime_locus_id: String,
    #[serde(default)]
    pub loci: Vec<NoemaLocusDescriptor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_lease: Option<SovereigntyLease>,
    #[serde(default)]
    pub mitosis_runs: Vec<MitosisUpgradeRun>,
    pub total_parallel_loci: usize,
    pub max_lineage_depth: u16,
}
