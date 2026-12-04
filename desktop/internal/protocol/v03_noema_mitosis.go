package protocol

import (
	"errors"
	"fmt"
	"strings"
)

// --- Living Mitosis & NOEMA Control API DTOs (crates/animus-protocol/src/noema/mitosis.rs) ---

// MitosisStage identifies one finite-state stage of a Living Mitosis zero-downtime hot upgrade.
type MitosisStage string

const (
	MitosisStagePreparing           MitosisStage = "preparing"
	MitosisStageShadowSpawning      MitosisStage = "shadow_spawning"
	MitosisStageCheckpointStreaming MitosisStage = "checkpoint_streaming"
	MitosisStageShadowVerifying     MitosisStage = "shadow_verifying"
	MitosisStageShadowActingPrime   MitosisStage = "shadow_acting_prime"
	MitosisStagePrimaryUpgrading    MitosisStage = "primary_upgrading"
	MitosisStageDeltaSyncBack       MitosisStage = "delta_sync_back"
	MitosisStagePrimaryReclaimed    MitosisStage = "primary_reclaimed"
	MitosisStageRolledBackToShadow  MitosisStage = "rolled_back_to_shadow"
	MitosisStageAborted             MitosisStage = "aborted"
)

// AllMitosisStages returns all 10 canonical Living Mitosis stages in lifecycle order.
func AllMitosisStages() []MitosisStage {
	return []MitosisStage{
		MitosisStagePreparing,
		MitosisStageShadowSpawning,
		MitosisStageCheckpointStreaming,
		MitosisStageShadowVerifying,
		MitosisStageShadowActingPrime,
		MitosisStagePrimaryUpgrading,
		MitosisStageDeltaSyncBack,
		MitosisStagePrimaryReclaimed,
		MitosisStageRolledBackToShadow,
		MitosisStageAborted,
	}
}

// DisplayLabel returns a compact operator-facing label for timeline rendering.
func (s MitosisStage) DisplayLabel() string {
	switch s {
	case MitosisStagePreparing:
		return "Preparing"
	case MitosisStageShadowSpawning:
		return "Shadow Spawned"
	case MitosisStageCheckpointStreaming:
		return "Encrypted Checkpoint"
	case MitosisStageShadowVerifying:
		return "Shadow Verified"
	case MitosisStageShadowActingPrime:
		return "Acting Prime"
	case MitosisStagePrimaryUpgrading:
		return "Primary Upgraded"
	case MitosisStageDeltaSyncBack:
		return "Delta Sync"
	case MitosisStagePrimaryReclaimed:
		return "Reclaimed"
	case MitosisStageRolledBackToShadow:
		return "RolledBackToShadow"
	case MitosisStageAborted:
		return "Aborted"
	default:
		return string(s)
	}
}

// MitosisStepRecord records one timestamped state transition inside a MitosisUpgradeRun.
type MitosisStepRecord struct {
	Stage        MitosisStage `json:"stage"`
	Timestamp    string       `json:"timestamp"`
	Detail       string       `json:"detail"`
	FencingEpoch uint64       `json:"fencingEpoch"`
	DurationMs   uint64       `json:"durationMs"`
}

// MitosisUpgradeRequest mirrors POST /api/v1/noema/mitosis request body.
type MitosisUpgradeRequest struct {
	TargetVersion            *string `json:"targetVersion,omitempty"`
	TargetHostID             *string `json:"targetHostId,omitempty"`
	TargetBinaryPath         *string `json:"targetBinaryPath,omitempty"`
	SimulateCandidateFailure bool    `json:"simulateCandidateFailure"`
	KeepShadowStandby        bool    `json:"keepShadowStandby"`
	Reason                   *string `json:"reason,omitempty"`
}

// DefaultMitosisUpgradeRequest creates a MitosisUpgradeRequest matching Rust defaults.
func DefaultMitosisUpgradeRequest(reason string, simulateFailure bool) MitosisUpgradeRequest {
	req := MitosisUpgradeRequest{
		SimulateCandidateFailure: simulateFailure,
		KeepShadowStandby:        true,
	}
	if trimmed := strings.TrimSpace(reason); trimmed != "" {
		req.Reason = Ptr(trimmed)
	}
	return req
}

// MitosisUpgradeRun records the full audit trail of one Living Mitosis zero-downtime upgrade.
type MitosisUpgradeRun struct {
	RunID                  string              `json:"runId"`
	FieldRootID            string              `json:"fieldRootId"`
	Stage                  MitosisStage        `json:"stage"`
	PrimaryLocusID         string              `json:"primaryLocusId"`
	ShadowLocusID          *string             `json:"shadowLocusId,omitempty"`
	ActiveSovereignLocusID string              `json:"activeSovereignLocusId"`
	StartEpoch             uint64              `json:"startEpoch"`
	CurrentEpoch           uint64              `json:"currentEpoch"`
	CheckpointEnvelopeID   *string             `json:"checkpointEnvelopeId,omitempty"`
	DeltaEnvelopeID        *string             `json:"deltaEnvelopeId,omitempty"`
	DroppedRequests        uint64              `json:"droppedRequests"`
	HandoverLatencyMs      uint64              `json:"handoverLatencyMs"`
	RolledBack             bool                `json:"rolledBack"`
	Steps                  []MitosisStepRecord `json:"steps"`
	StartedAt              string              `json:"startedAt"`
	UpdatedAt              string              `json:"updatedAt"`
	Summary                string              `json:"summary"`
}

// IsZeroDowntime returns true iff zero requests were dropped and sovereignty cleanly converged
// on either MitosisStagePrimaryReclaimed or MitosisStageRolledBackToShadow.
func (r MitosisUpgradeRun) IsZeroDowntime() bool {
	return r.DroppedRequests == 0 &&
		(r.Stage == MitosisStagePrimaryReclaimed || r.Stage == MitosisStageRolledBackToShadow)
}

// LocusSpawnRequest mirrors POST /api/v1/noema/loci/spawn request body.
type LocusSpawnRequest struct {
	Count          uint16               `json:"count"`
	Role           LocusRole            `json:"role"`
	TargetHostID   *string              `json:"targetHostId,omitempty"`
	ParentLocusID  *string              `json:"parentLocusId,omitempty"`
	SpawnOSProcess bool                 `json:"spawnOsProcess"`
	Capabilities   *LocusCapabilityMask `json:"capabilities,omitempty"`
}

// DefaultLocusSpawnRequest constructs a validated LocusSpawnRequest with safe defaults.
func DefaultLocusSpawnRequest(count uint16, role LocusRole) LocusSpawnRequest {
	if count < 1 {
		count = 1
	}
	if role == "" {
		role = LocusRoleFork
	}
	return LocusSpawnRequest{
		Count:          count,
		Role:           role,
		SpawnOSProcess: false,
	}
}

// Validate checks spawn parameters (count >= 1, valid role, unbounded parallel capacity).
func (r LocusSpawnRequest) Validate() error {
	if r.Count < 1 {
		return errors.New("NOEMA locus spawn count must be >= 1")
	}
	if r.Role != "" && !r.Role.Valid() {
		return fmt.Errorf("invalid NOEMA locus role %q", r.Role)
	}
	return nil
}

// LocusSpawnResponse mirrors POST /api/v1/noema/loci/spawn response body.
type LocusSpawnResponse struct {
	FieldRootID     string                 `json:"fieldRootId"`
	FencingEpoch    uint64                 `json:"fencingEpoch"`
	Spawned         []NoemaLocusDescriptor `json:"spawned"`
	TotalActiveLoci int                    `json:"totalActiveLoci"`
}

// LocusPromoteRequest mirrors POST /api/v1/noema/loci/{locusId}/promote request body.
type LocusPromoteRequest struct {
	Reason             *string `json:"reason,omitempty"`
	DrainPreviousPrime bool    `json:"drainPreviousPrime"`
}

// DefaultLocusPromoteRequest constructs a LocusPromoteRequest matching Rust defaults.
func DefaultLocusPromoteRequest(reason string) LocusPromoteRequest {
	req := LocusPromoteRequest{DrainPreviousPrime: true}
	if trimmed := strings.TrimSpace(reason); trimmed != "" {
		req.Reason = Ptr(trimmed)
	}
	return req
}

// LocusPromoteResponse mirrors POST /api/v1/noema/loci/{locusId}/promote response body.
type LocusPromoteResponse struct {
	Lease         SovereigntyLease      `json:"lease"`
	NewPrime      NoemaLocusDescriptor  `json:"newPrime"`
	PreviousPrime *NoemaLocusDescriptor `json:"previousPrime,omitempty"`
}

// LocusRetireRequest mirrors POST /api/v1/noema/loci/{locusId}/retire request body.
type LocusRetireRequest struct {
	Reason              *string `json:"reason,omitempty"`
	DrainActiveSessions bool    `json:"drainActiveSessions"`
}

// DefaultLocusRetireRequest constructs a LocusRetireRequest matching Rust defaults.
func DefaultLocusRetireRequest(reason string) LocusRetireRequest {
	req := LocusRetireRequest{DrainActiveSessions: true}
	if trimmed := strings.TrimSpace(reason); trimmed != "" {
		req.Reason = Ptr(trimmed)
	}
	return req
}

// LocusRetireResponse mirrors POST /api/v1/noema/loci/{locusId}/retire response body.
type LocusRetireResponse struct {
	Retired             NoemaLocusDescriptor `json:"retired"`
	FencingEpoch        uint64               `json:"fencingEpoch"`
	RemainingActiveLoci int                  `json:"remainingActiveLoci"`
}

// NoemaTopologyResponse mirrors GET /api/v1/noema/topology response body.
type NoemaTopologyResponse struct {
	EntityName          string                 `json:"entityName"`
	FieldRootID         string                 `json:"fieldRootId"`
	Protocol            string                 `json:"protocol"`
	CurrentFencingEpoch uint64                 `json:"currentFencingEpoch"`
	PrimeLocusID        string                 `json:"primeLocusId"`
	Loci                []NoemaLocusDescriptor `json:"loci"`
	ActiveLease         *SovereigntyLease      `json:"activeLease,omitempty"`
	MitosisRuns         []MitosisUpgradeRun    `json:"mitosisRuns"`
	TotalParallelLoci   int                    `json:"totalParallelLoci"`
	MaxLineageDepth     uint16                 `json:"maxLineageDepth"`
}
