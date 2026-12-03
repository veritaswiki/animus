package protocol

import (
	"fmt"
	"strings"

	"github.com/veritaswiki/animus/desktop/internal/channel"
)

// --- Multi-ACP Engine & Agent Mesh Contracts (crates/animus-protocol/src/mesh.rs) ---

// AcpProviderKind identifies supported ACP execution engine providers across Animus Mesh hosts.
type AcpProviderKind string

const (
	AcpProviderAntigravity AcpProviderKind = "antigravity"
	AcpProviderClaudeCode  AcpProviderKind = "claude-code"
	AcpProviderCodex       AcpProviderKind = "codex"
	AcpProviderPi          AcpProviderKind = "pi"
	AcpProviderOpenCode    AcpProviderKind = "opencode"
	AcpProviderCustom      AcpProviderKind = "custom"
)

// AllAcpProviders returns all 6 canonical ACP provider kinds in deterministic display order.
func AllAcpProviders() []AcpProviderKind {
	return []AcpProviderKind{
		AcpProviderAntigravity,
		AcpProviderClaudeCode,
		AcpProviderCodex,
		AcpProviderPi,
		AcpProviderOpenCode,
		AcpProviderCustom,
	}
}

// ForbidCustomAgentFlag returns true when custom agent CLI flags are strictly forbidden
// (always true for Antigravity to prevent quota-consumption traps).
func (p AcpProviderKind) ForbidCustomAgentFlag() bool {
	return p == AcpProviderAntigravity
}

// DisplayLabel returns a compact operator-facing label for UI badges and selectors.
func (p AcpProviderKind) DisplayLabel() string {
	switch p {
	case AcpProviderAntigravity:
		return "Antigravity"
	case AcpProviderClaudeCode:
		return "Claude Code"
	case AcpProviderCodex:
		return "Codex"
	case AcpProviderPi:
		return "Pi"
	case AcpProviderOpenCode:
		return "OpenCode"
	case AcpProviderCustom:
		return "Custom ACP"
	default:
		return string(p)
	}
}

// DefaultCapabilities returns baseline protocol capabilities matching Rust AcpProviderKind::default_capabilities.
func (p AcpProviderKind) DefaultCapabilities() AcpProviderCapabilities {
	switch p {
	case AcpProviderAntigravity:
		return AcpProviderCapabilities{
			Streaming:             true,
			McpHTTP:               true,
			JsonSchemaOutput:      true,
			InteractiveSteer:      true,
			ForkSession:           true,
			ForbidCustomAgentFlag: true,
		}
	case AcpProviderClaudeCode:
		return AcpProviderCapabilities{
			Streaming:             true,
			McpHTTP:               true,
			JsonSchemaOutput:      true,
			InteractiveSteer:      true,
			ForkSession:           true,
			ForbidCustomAgentFlag: false,
		}
	case AcpProviderCodex:
		return AcpProviderCapabilities{
			Streaming:             true,
			McpHTTP:               true,
			JsonSchemaOutput:      true,
			InteractiveSteer:      true,
			ForkSession:           false,
			ForbidCustomAgentFlag: false,
		}
	case AcpProviderPi:
		return AcpProviderCapabilities{
			Streaming:             true,
			McpHTTP:               false,
			JsonSchemaOutput:      true,
			InteractiveSteer:      true,
			ForkSession:           true,
			ForbidCustomAgentFlag: false,
		}
	case AcpProviderOpenCode:
		return AcpProviderCapabilities{
			Streaming:             true,
			McpHTTP:               true,
			JsonSchemaOutput:      true,
			InteractiveSteer:      true,
			ForkSession:           true,
			ForbidCustomAgentFlag: false,
		}
	default:
		return AcpProviderCapabilities{
			Streaming:             true,
			McpHTTP:               false,
			JsonSchemaOutput:      false,
			InteractiveSteer:      false,
			ForkSession:           false,
			ForbidCustomAgentFlag: false,
		}
	}
}

// AcpProviderCapabilities describes feature flags advertised by an ACP provider instance.
type AcpProviderCapabilities struct {
	Streaming             bool `json:"streaming"`
	McpHTTP               bool `json:"mcpHttp"`
	JsonSchemaOutput      bool `json:"jsonSchemaOutput"`
	InteractiveSteer      bool `json:"interactiveSteer"`
	ForkSession           bool `json:"forkSession"`
	ForbidCustomAgentFlag bool `json:"forbidCustomAgentFlag"`
}

// MeshAgentStatus represents operational readiness of a discovered ACP agent.
type MeshAgentStatus string

const (
	MeshAgentReady    MeshAgentStatus = "ready"
	MeshAgentBusy     MeshAgentStatus = "busy"
	MeshAgentOffline  MeshAgentStatus = "offline"
	MeshAgentDegraded MeshAgentStatus = "degraded"
)

// MeshTransportKind identifies the transport used to reach a Mesh host.
type MeshTransportKind string

const (
	MeshTransportLocal     MeshTransportKind = "local"
	MeshTransportRelayWS   MeshTransportKind = "relay_ws"
	MeshTransportDirectA2A MeshTransportKind = "direct_a2a"
)

// MeshControlAction represents interactive session control verbs across the Agent Mesh.
type MeshControlAction string

const (
	MeshActionPrompt    MeshControlAction = "prompt"
	MeshActionSteer     MeshControlAction = "steer"
	MeshActionInterrupt MeshControlAction = "interrupt"
	MeshActionFork      MeshControlAction = "fork"
	MeshActionAttach    MeshControlAction = "attach"
	MeshActionCancel    MeshControlAction = "cancel"
)

// AllMeshControlActions returns all 6 canonical Mesh control verbs.
func AllMeshControlActions() []MeshControlAction {
	return []MeshControlAction{
		MeshActionPrompt,
		MeshActionSteer,
		MeshActionInterrupt,
		MeshActionFork,
		MeshActionAttach,
		MeshActionCancel,
	}
}

// Valid reports whether a is one of the 6 canonical Mesh control verbs.
func (a MeshControlAction) Valid() bool {
	switch a {
	case MeshActionPrompt, MeshActionSteer, MeshActionInterrupt, MeshActionFork, MeshActionAttach, MeshActionCancel:
		return true
	default:
		return false
	}
}

// MeshDispatchStatus represents execution outcomes returned by Mesh dispatch/control endpoints.
type MeshDispatchStatus string

const (
	MeshDispatchAccepted  MeshDispatchStatus = "accepted"
	MeshDispatchRunning   MeshDispatchStatus = "running"
	MeshDispatchCompleted MeshDispatchStatus = "completed"
	MeshDispatchFailed    MeshDispatchStatus = "failed"
	MeshDispatchRejected  MeshDispatchStatus = "rejected"
)

// MeshAgentDescriptor describes a single discoverable ACP agent registered on a Mesh host.
type MeshAgentDescriptor struct {
	AgentID        string                  `json:"agentId"`
	HostID         string                  `json:"hostId"`
	Provider       AcpProviderKind         `json:"provider"`
	DisplayName    string                  `json:"displayName"`
	Version        string                  `json:"version"`
	Available      bool                    `json:"available"`
	Status         MeshAgentStatus         `json:"status"`
	ActiveSessions uint32                  `json:"activeSessions"`
	Capabilities   AcpProviderCapabilities `json:"capabilities"`
	Tags           []string                `json:"tags"`
}

// MeshHostSummary summarizes a host participating in the cross-machine Animus Agent Mesh.
type MeshHostSummary struct {
	HostID             string                `json:"hostId"`
	Hostname           string                `json:"hostname"`
	OS                 string                `json:"os"`
	Arch               string                `json:"arch"`
	Channel            channel.Channel       `json:"channel"`
	Version            string                `json:"version"`
	Online             bool                  `json:"online"`
	Transport          MeshTransportKind     `json:"transport"`
	EndpointURL        *string               `json:"endpointUrl,omitempty"`
	LastSeenAt         string                `json:"lastSeenAt"`
	Agents             []MeshAgentDescriptor `json:"agents"`
	ActiveSessionCount uint32                `json:"activeSessionCount"`
}

// MeshHostsResponse mirrors GET /api/v1/mesh/hosts.
type MeshHostsResponse struct {
	LocalHostID string            `json:"localHostId"`
	Hosts       []MeshHostSummary `json:"hosts"`
	TotalAgents int               `json:"totalAgents"`
	OnlineHosts int               `json:"onlineHosts"`
}

// MeshAgentsResponse mirrors GET /api/v1/mesh/hosts/{hostId}/agents.
type MeshAgentsResponse struct {
	HostID string                `json:"hostId"`
	Agents []MeshAgentDescriptor `json:"agents"`
}

// MeshDispatchRequest mirrors POST /api/v1/mesh/dispatch request body.
type MeshDispatchRequest struct {
	TargetHostID   string            `json:"targetHostId"`
	TargetProvider AcpProviderKind   `json:"targetProvider,omitempty"`
	TargetAgentID  *string           `json:"targetAgentId,omitempty"`
	SessionID      *string           `json:"sessionId,omitempty"`
	Action         MeshControlAction `json:"action,omitempty"`
	Prompt         *string           `json:"prompt,omitempty"`
	Cwd            *string           `json:"cwd,omitempty"`
	Metadata       map[string]any    `json:"metadata,omitempty"`
}

// MeshSessionControlRequest mirrors POST /api/v1/mesh/sessions/{hostId}/{sessionId}/{action} body.
type MeshSessionControlRequest struct {
	TargetProvider *AcpProviderKind `json:"targetProvider,omitempty"`
	TargetAgentID  *string          `json:"targetAgentId,omitempty"`
	Prompt         *string          `json:"prompt,omitempty"`
	Cwd            *string          `json:"cwd,omitempty"`
	Metadata       map[string]any   `json:"metadata,omitempty"`
}

// MeshDispatchResponse mirrors POST /api/v1/mesh/dispatch and session control response bodies.
type MeshDispatchResponse struct {
	DispatchID string             `json:"dispatchId"`
	HostID     string             `json:"hostId"`
	AgentID    string             `json:"agentId"`
	Provider   AcpProviderKind    `json:"provider"`
	SessionID  string             `json:"sessionId"`
	TaskID     *string            `json:"taskId,omitempty"`
	Status     MeshDispatchStatus `json:"status"`
	Reply      *string            `json:"reply,omitempty"`
	GenUiCards []CardSchema       `json:"genuiCards"`
	Error      *string            `json:"error,omitempty"`
	LatencyMs  uint64             `json:"latencyMs"`
}

// HotReloadRequest mirrors POST /api/v1/hot-reload request body.
type HotReloadRequest struct {
	Reason        *string `json:"reason,omitempty"`
	ReloadConfig  bool    `json:"reloadConfig"`
	ReloadHarness bool    `json:"reloadHarness"`
	ReloadMemory  bool    `json:"reloadMemory"`
}

// DefaultHotReloadRequest creates a HotReloadRequest reloading config, harness, and memory.
func DefaultHotReloadRequest(reason string) HotReloadRequest {
	req := HotReloadRequest{
		ReloadConfig:  true,
		ReloadHarness: true,
		ReloadMemory:  true,
	}
	if strings.TrimSpace(reason) != "" {
		req.Reason = Ptr(strings.TrimSpace(reason))
	}
	return req
}

// HotReloadReport mirrors POST /api/v1/hot-reload response body.
type HotReloadReport struct {
	ReloadID           string   `json:"reloadId"`
	ReloadedAt         string   `json:"reloadedAt"`
	Generation         uint64   `json:"generation"`
	ReloadedComponents []string `json:"reloadedComponents"`
	ActiveGeneCount    int      `json:"activeGeneCount"`
	ActiveRuleCount    int      `json:"activeRuleCount"`
	AgentCardRebuilt   bool     `json:"agentCardRebuilt"`
	Warnings           []string `json:"warnings"`
}

// --- AI Cognitive Memory Fabric Contracts (crates/animus-protocol/src/ai_memory.rs) ---

const (
	DefaultAiMemoryFrameMaxBytes     = 3072
	DefaultMemoryDecayHalfLifeDays   = 14.0
	DefaultMemoryDecayPruneThreshold = 0.15
)

// MemorySlotKind classifies an AttentionFrameSlot inside a compiled AiMemoryFrame.
type MemorySlotKind string

const (
	MemorySlotIdentityInvariant MemorySlotKind = "identity_invariant"
	MemorySlotActiveGoal        MemorySlotKind = "active_goal"
	MemorySlotCausalRule        MemorySlotKind = "causal_rule"
	MemorySlotSkillPointer      MemorySlotKind = "skill_pointer"
	MemorySlotRecentOutcome     MemorySlotKind = "recent_outcome"
	MemorySlotFederatedRecall   MemorySlotKind = "federated_recall"
)

// AttentionFrameSlot represents a single budgeted slot packed into an AiMemoryFrame.
type AttentionFrameSlot struct {
	SlotID       string         `json:"slotId"`
	Kind         MemorySlotKind `json:"kind"`
	Priority     uint8          `json:"priority"`
	UtilityScore float64        `json:"utilityScore"`
	ByteLen      int            `json:"byteLen"`
	StablePrefix bool           `json:"stablePrefix"`
	Content      string         `json:"content"`
	SourceRef    *string        `json:"sourceRef,omitempty"`
}

// AiMemoryFrame represents a compiled KV-cache-stable working attention frame (default <= 3072 B).
type AiMemoryFrame struct {
	FrameID      string               `json:"frameId"`
	CompiledAt   string               `json:"compiledAt"`
	MaxBytes     int                  `json:"maxBytes"`
	UsedBytes    int                  `json:"usedBytes"`
	PrefixHash   string               `json:"prefixHash"`
	Slots        []AttentionFrameSlot `json:"slots"`
	EvictedCount int                  `json:"evictedCount"`
}

// ValidateBudget enforces the exact two invariants of Rust AiMemoryFrame::validate_budget:
//  1. usedBytes <= maxBytes and cumulative slot byteLen <= maxBytes.
//  2. All stablePrefix == true slots strictly precede any stablePrefix == false slots.
func (f AiMemoryFrame) ValidateBudget() bool {
	if f.MaxBytes < 0 || f.UsedBytes < 0 || f.UsedBytes > f.MaxBytes {
		return false
	}
	slotBytes := 0
	seenDynamic := false
	for _, slot := range f.Slots {
		if slot.ByteLen < 0 || slot.ByteLen > f.MaxBytes-slotBytes {
			return false
		}
		slotBytes += slot.ByteLen
		if slot.StablePrefix {
			if seenDynamic {
				return false
			}
		} else {
			seenDynamic = true
		}
	}
	return true
}

// ComputeStablePrefixHash computes the deterministic SHA-256 digest over ordered stablePrefix slots,
// matching Rust AiMemoryFrame::compute_stable_prefix_hash byte-for-byte.
func (f AiMemoryFrame) ComputeStablePrefixHash() string {
	var b strings.Builder
	for _, slot := range f.Slots {
		if !slot.StablePrefix {
			continue
		}
		b.WriteString(slot.SlotID)
		b.WriteByte(0)
		b.WriteString(string(slot.Kind))
		b.WriteByte(0)
		b.WriteString(slot.Content)
		b.WriteByte('\n')
	}
	return SHA256Hex([]byte(b.String()))
}

// CausalMemoryEdge represents a directed causal lesson edge in the cognitive memory graph.
type CausalMemoryEdge struct {
	EdgeID              string             `json:"edgeId"`
	Symptom             string             `json:"symptom"`
	RootCause           string             `json:"rootCause"`
	Invariant           string             `json:"invariant"`
	Verification        string             `json:"verification"`
	BlastRadius         string             `json:"blastRadius"`
	UtilityScore        float64            `json:"utilityScore"`
	SurpriseWeight      float64            `json:"surpriseWeight"`
	PreventedFailures   uint32             `json:"preventedFailures"`
	HitCount            uint32             `json:"hitCount"`
	CreatedAt           string             `json:"createdAt"`
	LastUsedAt          string             `json:"lastUsedAt"`
	AttributionVerdict  AttributionVerdict `json:"attributionVerdict"`
	PromotedToFederated bool               `json:"promotedToFederated"`
}

// IsEligibleForFederatedPromotion matches Rust CausalMemoryEdge::is_eligible_for_federated_promotion.
func (e CausalMemoryEdge) IsEligibleForFederatedPromotion() bool {
	return e.AttributionVerdict == VerdictAttributed
}

// SkillIndexEntry represents a progressive L0/L1/L2 skill index entry.
type SkillIndexEntry struct {
	SkillID    string   `json:"skillId"`
	Name       string   `json:"name"`
	L0Summary  string   `json:"l0Summary"`
	Triggers   []string `json:"triggers"`
	L1Outline  *string  `json:"l1Outline,omitempty"`
	L2URI      *string  `json:"l2Uri,omitempty"`
	TierLoaded uint8    `json:"tierLoaded"`
	UsageCount uint32   `json:"usageCount"`
}

// MemoryGraphResponse mirrors GET /api/v1/memory/graph.
type MemoryGraphResponse struct {
	Edges          []CausalMemoryEdge `json:"edges"`
	Skills         []SkillIndexEntry  `json:"skills"`
	TotalEdges     int                `json:"totalEdges"`
	FederatedEdges int                `json:"federatedEdges"`
	AvgUtility     float64            `json:"avgUtility"`
}

// MemoryDecayRequest mirrors POST /api/v1/memory/decay request body.
type MemoryDecayRequest struct {
	HalfLifeDays   float64 `json:"halfLifeDays"`
	PruneThreshold float64 `json:"pruneThreshold"`
	DryRun         bool    `json:"dryRun"`
}

// DefaultMemoryDecayRequest returns safe defaults matching Rust MemoryDecayRequest::default.
func DefaultMemoryDecayRequest(dryRun bool) MemoryDecayRequest {
	return MemoryDecayRequest{
		HalfLifeDays:   DefaultMemoryDecayHalfLifeDays,
		PruneThreshold: DefaultMemoryDecayPruneThreshold,
		DryRun:         dryRun,
	}
}

// MemoryDecayReport mirrors POST /api/v1/memory/decay response body.
type MemoryDecayReport struct {
	EvaluatedEdges      int     `json:"evaluatedEdges"`
	DecayedEdges        int     `json:"decayedEdges"`
	PrunedEdges         int     `json:"prunedEdges"`
	PreservedInvariants int     `json:"preservedInvariants"`
	AvgUtilityBefore    float64 `json:"avgUtilityBefore"`
	AvgUtilityAfter     float64 `json:"avgUtilityAfter"`
	DryRun              bool    `json:"dryRun"`
}

// --- Autonomous Self-Critique & Self-PR Contracts (crates/animus-protocol/src/self_improve.rs) ---

const DefaultSelfImproveMaxDefects = 3

// DefectSource identifies the telemetry source that surfaced a SelfCritiqueDefect.
type DefectSource string

const (
	DefectSourceTranscriptFailure DefectSource = "transcript_failure"
	DefectSourceRevertTelemetry   DefectSource = "revert_telemetry"
	DefectSourceImpossibleLog     DefectSource = "impossible_log"
	DefectSourceArchGateViolation DefectSource = "arch_gate_violation"
	DefectSourceLatencyRegression DefectSource = "latency_regression"
	DefectSourceManualAudit       DefectSource = "manual_audit"
)

// DefectSeverity classifies defect priority from p0 (highest) to p3 (lowest).
type DefectSeverity string

const (
	DefectSeverityP0 DefectSeverity = "p0"
	DefectSeverityP1 DefectSeverity = "p1"
	DefectSeverityP2 DefectSeverity = "p2"
	DefectSeverityP3 DefectSeverity = "p3"
)

// SelfCritiqueDefect describes an actionable defect diagnosed prior to worktree patching.
type SelfCritiqueDefect struct {
	DefectID         string         `json:"defectId"`
	Source           DefectSource   `json:"source"`
	Severity         DefectSeverity `json:"severity"`
	Title            string         `json:"title"`
	Description      string         `json:"description"`
	FileHint         *string        `json:"fileHint,omitempty"`
	LineHint         *uint32        `json:"lineHint,omitempty"`
	EvidenceHash     string         `json:"evidenceHash"`
	DefinitionOfDone string         `json:"definitionOfDone"`
	RecurrenceCount  uint32         `json:"recurrenceCount"`
	Score            float64        `json:"score"`
}

// VerificationLayerKind identifies the 4 mandatory verification gates in the self-PR pipeline.
type VerificationLayerKind string

const (
	LayerPrivacyScan          VerificationLayerKind = "privacy_scan"
	LayerArchCheck            VerificationLayerKind = "arch_check"
	LayerUnitAndContractTests VerificationLayerKind = "unit_and_contract_tests"
	LayerShadowReplay         VerificationLayerKind = "shadow_replay"
)

// RequiredVerificationLayers lists all 4 mandatory gates in canonical order.
var RequiredVerificationLayers = []VerificationLayerKind{
	LayerPrivacyScan,
	LayerArchCheck,
	LayerUnitAndContractTests,
	LayerShadowReplay,
}

// ShortLabel returns a concise UI display label for a verification gate layer.
func (k VerificationLayerKind) ShortLabel() string {
	switch k {
	case LayerPrivacyScan:
		return "Privacy"
	case LayerArchCheck:
		return "Arch"
	case LayerUnitAndContractTests:
		return "Tests"
	case LayerShadowReplay:
		return "Shadow Replay"
	default:
		return string(k)
	}
}

// VerificationLayerResult records the outcome of one automated gate layer in a SelfPrRun.
type VerificationLayerResult struct {
	Layer      VerificationLayerKind `json:"layer"`
	Passed     bool                  `json:"passed"`
	DurationMs uint64                `json:"durationMs"`
	Summary    string                `json:"summary"`
}

// SelfPrStage represents the lifecycle state machine of an autonomous self-PR execution.
type SelfPrStage string

const (
	SelfPrStageDiagnosing       SelfPrStage = "diagnosing"
	SelfPrStageWorktreeCreated  SelfPrStage = "worktree_created"
	SelfPrStagePatching         SelfPrStage = "patching"
	SelfPrStageVerifying        SelfPrStage = "verifying"
	SelfPrStagePrOpened         SelfPrStage = "pr_opened"
	SelfPrStageAwaitingApproval SelfPrStage = "awaiting_approval"
	SelfPrStageHotReloaded      SelfPrStage = "hot_reloaded"
	SelfPrStageAutoReverted     SelfPrStage = "auto_reverted"
	SelfPrStageRejected         SelfPrStage = "rejected"
	SelfPrStageDryRunComplete   SelfPrStage = "dry_run_complete"
)

// SelfImproveRequest mirrors POST /api/v1/evolve/self-improve request body.
type SelfImproveRequest struct {
	DryRun         bool            `json:"dryRun"`
	AutoOpenPR     bool            `json:"autoOpenPr"`
	Provider       AcpProviderKind `json:"provider,omitempty"`
	MaxDefects     int             `json:"maxDefects"`
	TargetDefectID *string         `json:"targetDefectId,omitempty"`
}

// DefaultSelfImproveRequest returns fail-safe defaults matching Rust SelfImproveRequest::default.
func DefaultSelfImproveRequest() SelfImproveRequest {
	return SelfImproveRequest{
		DryRun:     true,
		AutoOpenPR: false,
		Provider:   AcpProviderAntigravity,
		MaxDefects: DefaultSelfImproveMaxDefects,
	}
}

// SelfPrRun records the full audit trail of one autonomous self-improvement run.
type SelfPrRun struct {
	RunID               string                    `json:"runId"`
	CreatedAt           string                    `json:"createdAt"`
	UpdatedAt           string                    `json:"updatedAt"`
	Stage               SelfPrStage               `json:"stage"`
	DryRun              bool                      `json:"dryRun"`
	Provider            AcpProviderKind           `json:"provider"`
	Defect              SelfCritiqueDefect        `json:"defect"`
	WorktreeBranch      *string                   `json:"worktreeBranch,omitempty"`
	DiffSHA256          *string                   `json:"diffSha256,omitempty"`
	AttributionVerdict  AttributionVerdict        `json:"attributionVerdict"`
	VerificationLayers  []VerificationLayerResult `json:"verificationLayers"`
	PRURL               *string                   `json:"prUrl,omitempty"`
	PRNumber            *uint64                   `json:"prNumber,omitempty"`
	KillDate            *string                   `json:"killDate,omitempty"`
	RevertRateBefore    float64                   `json:"revertRateBefore"`
	RevertRateAfter     *float64                  `json:"revertRateAfter,omitempty"`
	ApprovalChallengeID *string                   `json:"approvalChallengeId,omitempty"`
	Summary             string                    `json:"summary"`
}

// AllGatesPassed returns true ONLY when all 4 mandatory verification layers are present and passed
// (with zero failing results) AND attributionVerdict == attributed, matching Rust SelfPrRun::all_gates_passed.
func (r SelfPrRun) AllGatesPassed() bool {
	if r.AttributionVerdict != VerdictAttributed {
		return false
	}
	passedByLayer := make(map[VerificationLayerKind]bool, len(r.VerificationLayers))
	for _, entry := range r.VerificationLayers {
		if !entry.Passed {
			return false
		}
		passedByLayer[entry.Layer] = true
	}
	for _, req := range RequiredVerificationLayers {
		if !passedByLayer[req] {
			return false
		}
	}
	return true
}

// FindLayerResult returns the VerificationLayerResult for layer, if recorded.
func (r SelfPrRun) FindLayerResult(layer VerificationLayerKind) (VerificationLayerResult, bool) {
	for _, entry := range r.VerificationLayers {
		if entry.Layer == layer {
			return entry, true
		}
	}
	return VerificationLayerResult{}, false
}

// SelfImproveResponse mirrors GET/POST /api/v1/evolve/self-improve response body.
type SelfImproveResponse struct {
	Runs             []SelfPrRun `json:"runs"`
	DiagnosedDefects int         `json:"diagnosedDefects"`
	DryRun           bool        `json:"dryRun"`
}

// FormatRevertComparison renders a compact before/after revert-rate delta string for UI display.
func (r SelfPrRun) FormatRevertComparison() string {
	beforePct := r.RevertRateBefore * 100
	if r.RevertRateAfter == nil {
		return fmt.Sprintf("%.1f%% -> pending", beforePct)
	}
	afterPct := *r.RevertRateAfter * 100
	delta := afterPct - beforePct
	return fmt.Sprintf("%.1f%% -> %.1f%% (%+.1f%%)", beforePct, afterPct, delta)
}
