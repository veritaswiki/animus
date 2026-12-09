package protocol

type AcpProviderKind string

const (
	AcpProviderAntigravity  AcpProviderKind = "antigravity"
	AcpProviderClaudeCode   AcpProviderKind = "claude-code"
	AcpProviderCodex        AcpProviderKind = "codex"
	AcpProviderPi           AcpProviderKind = "pi"
	AcpProviderOpenCode     AcpProviderKind = "opencode"
	AcpProviderOpenAICompat AcpProviderKind = "openai-compat"
	AcpProviderCustom       AcpProviderKind = "custom"

	NoemaCipherProtocol         = "noema-cipher/v1"
	NoemaEntitySpecies          = "Animus"
	NoemaAEADNonceBytes         = 12
	NoemaEnvelopeAADDomain      = "noema-envelope-aad-v1"
	NoemaHandshakeInitDomain    = "noema-handshake-init-v1"
	NoemaHandshakeAckDomain     = "noema-handshake-ack-v1"
	NoemaLineageCertDomain      = "noema-lineage-cert-v1"
	NoemaSovereigntyLeaseDomain = "noema-sovereignty-lease-v1"
)

type AcpCapabilities struct {
	ForbidCustomAgentFlag bool `json:"forbidCustomAgentFlag"`
	ForkSession           bool `json:"forkSession"`
	InteractiveSteer      bool `json:"interactiveSteer"`
	JSONSchemaOutput      bool `json:"jsonSchemaOutput"`
	MCPHTTP               bool `json:"mcpHttp"`
	Streaming             bool `json:"streaming"`
}

type MeshAgentSummary struct {
	AgentID        string          `json:"agentId"`
	HostID         string          `json:"hostId"`
	Provider       AcpProviderKind `json:"provider"`
	DisplayName    string          `json:"displayName"`
	Version        string          `json:"version"`
	Status         string          `json:"status"`
	Available      bool            `json:"available"`
	ActiveSessions int             `json:"activeSessions"`
	Capabilities   AcpCapabilities `json:"capabilities"`
	Tags           []string        `json:"tags,omitempty"`
}

type MeshHostSummary struct {
	HostID             string             `json:"hostId"`
	Hostname           string             `json:"hostname"`
	Channel            Channel            `json:"channel"`
	Version            string             `json:"version"`
	OS                 string             `json:"os"`
	Arch               string             `json:"arch"`
	Transport          string             `json:"transport"`
	EndpointURL        string             `json:"endpointUrl"`
	Online             bool               `json:"online"`
	LastSeenAt         string             `json:"lastSeenAt"`
	ActiveSessionCount int                `json:"activeSessionCount"`
	Agents             []MeshAgentSummary `json:"agents"`
}

type AiMemorySlot struct {
	SlotID       string  `json:"slotId"`
	Kind         string  `json:"kind"`
	Content      string  `json:"content"`
	ByteLen      int     `json:"byteLen"`
	Priority     int     `json:"priority"`
	StablePrefix bool    `json:"stablePrefix"`
	SourceRef    string  `json:"sourceRef"`
	UtilityScore float64 `json:"utilityScore"`
}

type AiMemoryFrame struct {
	FrameID      string         `json:"frameId"`
	CompiledAt   string         `json:"compiledAt"`
	MaxBytes     int            `json:"maxBytes"`
	UsedBytes    int            `json:"usedBytes"`
	EvictedCount int            `json:"evictedCount"`
	PrefixHash   string         `json:"prefixHash"`
	Slots        []AiMemorySlot `json:"slots"`
}

type SelfCritiqueDefect struct {
	DefectID         string  `json:"defectId"`
	Source           string  `json:"source"`
	Severity         string  `json:"severity"`
	Title            string  `json:"title"`
	Description      string  `json:"description"`
	FileHint         string  `json:"fileHint,omitempty"`
	LineHint         *int    `json:"lineHint,omitempty"`
	EvidenceHash     string  `json:"evidenceHash"`
	DefinitionOfDone string  `json:"definitionOfDone"`
	RecurrenceCount  int     `json:"recurrenceCount"`
	Score            float64 `json:"score"`
}

type VerificationLayerResult struct {
	Layer      string `json:"layer"`
	Passed     bool   `json:"passed"`
	DurationMs int    `json:"durationMs"`
	Summary    string `json:"summary"`
}

type SelfPrRun struct {
	RunID               string                    `json:"runId"`
	CreatedAt           string                    `json:"createdAt"`
	UpdatedAt           string                    `json:"updatedAt"`
	Stage               string                    `json:"stage"`
	DryRun              bool                      `json:"dryRun"`
	Provider            AcpProviderKind           `json:"provider"`
	Defect              SelfCritiqueDefect        `json:"defect"`
	WorktreeBranch      string                    `json:"worktreeBranch,omitempty"`
	DiffSHA256          string                    `json:"diffSha256,omitempty"`
	AttributionVerdict  string                    `json:"attributionVerdict"`
	VerificationLayers  []VerificationLayerResult `json:"verificationLayers"`
	PRURL               string                    `json:"prUrl,omitempty"`
	PRNumber            *uint64                   `json:"prNumber,omitempty"`
	KillDate            string                    `json:"killDate,omitempty"`
	RevertRateBefore    float64                   `json:"revertRateBefore"`
	RevertRateAfter     *float64                  `json:"revertRateAfter,omitempty"`
	ApprovalChallengeID string                    `json:"approvalChallengeId,omitempty"`
	Summary             string                    `json:"summary"`
}

type LocusCapabilities struct {
	CanReadMemory   bool `json:"canReadMemory"`
	CanMutateCode   bool `json:"canMutateCode"`
	CanSpawn        bool `json:"canSpawn"`
	CanPromotePrime bool `json:"canPromotePrime"`
	CanHotUpgrade   bool `json:"canHotUpgrade"`
}

type LocusLineageCert struct {
	CertID              string            `json:"certId"`
	FieldRootID         string            `json:"fieldRootId"`
	LocusID             string            `json:"locusId"`
	ParentLocusID       string            `json:"parentLocusId,omitempty"`
	LineageDepth        int               `json:"lineageDepth"`
	FencingEpoch        uint64            `json:"fencingEpoch"`
	RevocationEpoch     uint64            `json:"revocationEpoch"`
	Ed25519PublicKeyB64 string            `json:"ed25519PublicKeyB64"`
	X25519PublicKeyB64  string            `json:"x25519PublicKeyB64"`
	Capabilities        LocusCapabilities `json:"capabilities"`
	IssuedAt            string            `json:"issuedAt"`
	ExpiresAt           string            `json:"expiresAt"`
	IssuerSignatureB64  string            `json:"issuerSignatureB64"`
}

type NoemaHandshakeInit struct {
	Protocol              string             `json:"protocol"`
	SessionID             string             `json:"sessionId"`
	FieldRootID           string             `json:"fieldRootId"`
	InitiatorLocusID      string             `json:"initiatorLocusId"`
	ResponderLocusID      string             `json:"responderLocusId"`
	FencingEpoch          uint64             `json:"fencingEpoch"`
	CognitivePrefixHash   string             `json:"cognitivePrefixHash"`
	EphemeralX25519PkB64  string             `json:"ephemeralX25519PkB64"`
	NonceB64              string             `json:"nonceB64"`
	HybridPqKemSlot       string             `json:"hybridPqKemSlot,omitempty"`
	InitiatorLineageChain []LocusLineageCert `json:"initiatorLineageChain"`
	SignatureB64          string             `json:"signatureB64"`
}

type NoemaHandshakeAck struct {
	Protocol              string             `json:"protocol"`
	SessionID             string             `json:"sessionId"`
	FieldRootID           string             `json:"fieldRootId"`
	InitiatorLocusID      string             `json:"initiatorLocusId"`
	ResponderLocusID      string             `json:"responderLocusId"`
	FencingEpoch          uint64             `json:"fencingEpoch"`
	CognitivePrefixHash   string             `json:"cognitivePrefixHash"`
	EphemeralX25519PkB64  string             `json:"ephemeralX25519PkB64"`
	HybridPqKemSlot       string             `json:"hybridPqKemSlot,omitempty"`
	TranscriptHashHex     string             `json:"transcriptHashHex"`
	ResponderLineageChain []LocusLineageCert `json:"responderLineageChain"`
	SignatureB64          string             `json:"signatureB64"`
}

type NoemaSealedEnvelope struct {
	Protocol            string `json:"protocol"`
	EnvelopeID          string `json:"envelopeId"`
	FieldRootID         string `json:"fieldRootId"`
	SessionID           string `json:"sessionId"`
	SenderLocusID       string `json:"senderLocusId"`
	ReceiverLocusID     string `json:"receiverLocusId"`
	FencingEpoch        uint64 `json:"fencingEpoch"`
	RatchetStep         uint64 `json:"ratchetStep"`
	DHRatchetPkB64      string `json:"dhRatchetPkB64,omitempty"`
	CognitivePrefixHash string `json:"cognitivePrefixHash"`
	TaskLineageHash     string `json:"taskLineageHash"`
	NonceB64            string `json:"nonceB64"`
	CiphertextB64       string `json:"ciphertextB64"`
	AADDigestHex        string `json:"aadDigestHex"`
	SentAt              string `json:"sentAt"`
}

type MitosisStepRecord struct {
	Stage        string `json:"stage"`
	Timestamp    string `json:"timestamp"`
	Detail       string `json:"detail"`
	FencingEpoch uint64 `json:"fencingEpoch"`
	DurationMs   uint64 `json:"durationMs"`
}

type MitosisUpgradeRun struct {
	RunID                  string              `json:"runId"`
	FieldRootID            string              `json:"fieldRootId"`
	Stage                  string              `json:"stage"`
	PrimaryLocusID         string              `json:"primaryLocusId"`
	ShadowLocusID          string              `json:"shadowLocusId,omitempty"`
	ActiveSovereignLocusID string              `json:"activeSovereignLocusId"`
	StartEpoch             uint64              `json:"startEpoch"`
	CurrentEpoch           uint64              `json:"currentEpoch"`
	CheckpointEnvelopeID   string              `json:"checkpointEnvelopeId,omitempty"`
	DeltaEnvelopeID        string              `json:"deltaEnvelopeId,omitempty"`
	DroppedRequests        uint64              `json:"droppedRequests"`
	HandoverLatencyMs      uint64              `json:"handoverLatencyMs"`
	RolledBack             bool                `json:"rolledBack"`
	Steps                  []MitosisStepRecord `json:"steps"`
	StartedAt              string              `json:"startedAt"`
	UpdatedAt              string              `json:"updatedAt"`
	Summary                string              `json:"summary"`
}

type HookEvent string

const (
	HookSessionStart   HookEvent = "session-start"
	HookPreInvocation  HookEvent = "pre-invocation"
	HookPreToolUse     HookEvent = "pre-tool-use"
	HookPostToolUse    HookEvent = "post-tool-use"
	HookPostInvocation HookEvent = "post-invocation"
	HookStop           HookEvent = "stop"
)

type HookToolCall struct {
	ID   string         `json:"id"`
	Name string         `json:"name"`
	Args map[string]any `json:"args,omitempty"`
}

type HookInput struct {
	ConversationID        string        `json:"conversationId,omitempty"`
	WorkspacePaths        []string      `json:"workspacePaths,omitempty"`
	TranscriptPath        string        `json:"transcriptPath,omitempty"`
	ArtifactDirectoryPath string        `json:"artifactDirectoryPath,omitempty"`
	ModelName             string        `json:"modelName,omitempty"`
	LastUserInput         string        `json:"lastUserInput,omitempty"`
	HookEventName         string        `json:"hookEventName,omitempty"`
	Cwd                   string        `json:"cwd,omitempty"`
	InvocationNum         *int          `json:"invocationNum,omitempty"`
	InitialNumSteps       *int          `json:"initialNumSteps,omitempty"`
	StepIdx               *int          `json:"stepIdx,omitempty"`
	ToolCall              *HookToolCall `json:"toolCall,omitempty"`
	Error                 string        `json:"error,omitempty"`
	ExecutionNum          *int          `json:"executionNum,omitempty"`
	TerminationReason     string        `json:"terminationReason,omitempty"`
	FullyIdle             *bool         `json:"fullyIdle,omitempty"`
	ContinuationActive    *bool         `json:"continuationActive,omitempty"`
}

type HookDecision string

const (
	HookDecisionAllow    HookDecision = "allow"
	HookDecisionDeny     HookDecision = "deny"
	HookDecisionContinue HookDecision = "continue"
)

type HookOutput struct {
	Decision            HookDecision     `json:"decision,omitempty"`
	Reason              string           `json:"reason,omitempty"`
	OverwriteResult     string           `json:"overwriteResult,omitempty"`
	TerminationBehavior string           `json:"terminationBehavior,omitempty"`
	InjectSteps         []map[string]any `json:"injectSteps,omitempty"`
}
