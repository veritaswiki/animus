package protocol

import "encoding/json"

type Channel string

const (
	ChannelDev    Channel = "dev"
	ChannelStable Channel = "stable"

	EnvChannel    = "ANIMUS_CHANNEL"
	EnvProfileDir = "ANIMUS_PROFILE_DIR"

	DefaultMaxInlineHeightPx = 450
	MaxTier2HTMLBytes        = 262144
	Tier2IframeSandbox       = "allow-scripts"
	Tier2SrcdocCSP           = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; connect-src 'none'; form-action 'none';"

	ApprovalAttestationDomain = "animus-approval-attestation-v1\n"

	A2AWellKnownPath       = "/.well-known/agent-card.json"
	A2AHeaderVersion       = "A2A-Version"
	A2AHeaderExtensions    = "A2A-Extensions"
	A2AJSONRPCVersion      = "2.0"
	A2AMediaType           = "application/a2a+json"
	A2ASpecRelease         = "1.0.1"
	A2AWireVersion         = "1.0"
	A2AExtGenUIV1          = "https://animus.wiki/extensions/genui/v1"
	A2AExtGuardedApproval  = "https://animus.wiki/extensions/guarded-approval/v1"
	A2AExtOpsControl       = "https://animus.wiki/extensions/ops-control/v1"
	A2AExtBindingRelayWSV1 = "https://animus.wiki/bindings/relay-ws/v1"

	MediaTypeCard              = "application/vnd.animus.card+json"
	MediaTypeUITemplate        = "application/vnd.animus.ui-template+json"
	MediaTypeHTMLWidgetRef     = "application/vnd.animus.html-widget-ref+json"
	MediaTypeApprovalChallenge = "application/vnd.animus.approval-challenge+json"
	MediaTypeApprovalDecision  = "application/vnd.animus.approval-decision+json"

	A2AMethodSendMessage                = "SendMessage"
	A2AMethodSendStreamingMessage       = "SendStreamingMessage"
	A2AMethodGetTask                    = "GetTask"
	A2AMethodListTasks                  = "ListTasks"
	A2AMethodCancelTask                 = "CancelTask"
	A2AMethodSubscribeToTask            = "SubscribeToTask"
	A2AMethodGetExtendedAgentCard       = "GetExtendedAgentCard"
	A2AMethodCreatePushConfig           = "CreateTaskPushNotificationConfig"
	A2AMethodGetPushConfig              = "GetTaskPushNotificationConfig"
	A2AMethodListPushConfigs            = "ListTaskPushNotificationConfigs"
	A2AMethodDeletePushConfig           = "DeleteTaskPushNotificationConfig"
	A2AErrorJSONParse                   = -32700
	A2AErrorInvalidRequest              = -32600
	A2AErrorMethodNotFound              = -32601
	A2AErrorInvalidParams               = -32602
	A2AErrorInternal                    = -32603
	A2AErrorTaskNotFound                = -32001
	A2AErrorTaskNotCancelable           = -32002
	A2AErrorPushNotificationUnsupported = -32003
	A2AErrorUnsupportedOperation        = -32004
	A2AErrorContentTypeNotSupported     = -32005
	A2AErrorInvalidAgentResponse        = -32006
	A2AErrorExtendedCardNotConfigured   = -32007
	A2AErrorExtensionSupportRequired    = -32008
	A2AErrorVersionNotSupported         = -32009
	A2AErrorHarnessOffline              = -32010
	A2AErrorApprovalRequired            = -32011
)

type ChannelSpec struct {
	Channel          Channel `json:"channel"`
	ProfileDir       string  `json:"profile_dir"`
	ConfigFile       string  `json:"config_file"`
	RunDir           string  `json:"run_dir"`
	UDSSocketPath    string  `json:"uds_socket_path"`
	MCPUDSSocketPath string  `json:"mcp_uds_socket_path"`
	CASDir           string  `json:"cas_dir"`
	TracesDir        string  `json:"traces_dir"`
	PluginsDir       string  `json:"plugins_dir"`
	BackupsDir       string  `json:"backups_dir"`
	GeminiDir        string  `json:"gemini_dir"`
	AppDataDir       string  `json:"app_data_dir"`
	HTTPPort         int     `json:"http_port"`
	HTTPBindAddr     string  `json:"http_bind_addr"`
	DaemonBinaryName string  `json:"daemon_binary_name"`
	SystemdService   string  `json:"systemd_service"`
	LaunchdPlist     string  `json:"launchd_plist"`
	MacOSAppName     string  `json:"macos_app_name"`
	MacOSBundleID    string  `json:"macos_bundle_id"`
}

type GenUIMode string

const (
	GenUIModeStrict  GenUIMode = "strict_genui"
	GenUIModeCompact GenUIMode = "compact"
	GenUIModePlain   GenUIMode = "plain"
)

type KPIItem struct {
	Label string `json:"label"`
	Value string `json:"value"`
	Delta string `json:"delta,omitempty"`
	Tone  string `json:"tone,omitempty"`
}

type DiffFilePreview struct {
	Path      string `json:"path"`
	Additions int    `json:"additions"`
	Deletions int    `json:"deletions"`
	Preview   string `json:"preview"`
}

type DAGNode struct {
	NodeID      string `json:"node_id"`
	Label       string `json:"label"`
	Kind        string `json:"kind"`
	State       string `json:"state"`
	ReworkRound int    `json:"rework_round"`
}

type CardAction struct {
	ID      string         `json:"id"`
	Label   string         `json:"label"`
	Style   string         `json:"style,omitempty"`
	Confirm bool           `json:"confirm"`
	Payload map[string]any `json:"payload,omitempty"`
}

type GenUIBlock struct {
	Type               string            `json:"type"`
	Headline           string            `json:"headline,omitempty"`
	Body               string            `json:"body,omitempty"`
	Severity           string            `json:"severity,omitempty"`
	Badges             []string          `json:"badges,omitempty"`
	Items              []KPIItem         `json:"items,omitempty"`
	Caption            string            `json:"caption,omitempty"`
	Columns            []string          `json:"columns,omitempty"`
	Rows               [][]string        `json:"rows,omitempty"`
	HighlightColumn    *int              `json:"highlight_column,omitempty"`
	ProposalID         string            `json:"proposal_id,omitempty"`
	Title              string            `json:"title,omitempty"`
	Summary            string            `json:"summary,omitempty"`
	Lane               string            `json:"lane,omitempty"`
	ApproveActionID    string            `json:"approve_action_id,omitempty"`
	RejectActionID     string            `json:"reject_action_id,omitempty"`
	Files              []DiffFilePreview `json:"files,omitempty"`
	DAGID              string            `json:"dag_id,omitempty"`
	ActiveReworkRounds int               `json:"active_rework_rounds,omitempty"`
	Nodes              []DAGNode         `json:"nodes,omitempty"`
	Language           string            `json:"language,omitempty"`
	Filename           string            `json:"filename,omitempty"`
	Code               string            `json:"code,omitempty"`
	MaxLines           int               `json:"max_lines,omitempty"`
	Actions            []CardAction      `json:"actions,omitempty"`
}

type GenUICard struct {
	SchemaVersion string       `json:"schema_version"`
	Title         string       `json:"title,omitempty"`
	Subtitle      string       `json:"subtitle,omitempty"`
	Blocks        []GenUIBlock `json:"blocks"`
}

type UIArtifactRef struct {
	UIArtifactID  string `json:"ui_artifact_id"`
	Kind          string `json:"kind"`
	ContentSHA256 string `json:"content_sha256"`
	Summary       string `json:"summary"`
}

type Tier2Widget struct {
	Kind              string         `json:"kind"`
	Title             string         `json:"title"`
	TemplateURI       string         `json:"template_uri,omitempty"`
	StructuredContent map[string]any `json:"structured_content,omitempty"`
	HTML              string         `json:"html,omitempty"`
	Summary           string         `json:"summary,omitempty"`
	MaxHeightPx       *int           `json:"max_height_px,omitempty"`
}

type AgentProvider struct {
	Organization string `json:"organization"`
	URL          string `json:"url"`
}

type AgentExtension struct {
	URI         string `json:"uri"`
	Description string `json:"description,omitempty"`
	Required    bool   `json:"required"`
}

type AgentCapabilities struct {
	Streaming         bool             `json:"streaming"`
	PushNotifications bool             `json:"pushNotifications"`
	ExtendedAgentCard bool             `json:"extendedAgentCard"`
	Extensions        []AgentExtension `json:"extensions,omitempty"`
}

type AgentInterface struct {
	URL             string `json:"url"`
	ProtocolBinding string `json:"protocolBinding"`
	ProtocolVersion string `json:"protocolVersion"`
	Tenant          string `json:"tenant,omitempty"`
}

type AgentSkill struct {
	ID          string   `json:"id"`
	Name        string   `json:"name"`
	Description string   `json:"description"`
	Tags        []string `json:"tags,omitempty"`
	Examples    []string `json:"examples,omitempty"`
	InputModes  []string `json:"inputModes,omitempty"`
	OutputModes []string `json:"outputModes,omitempty"`
}

type AgentCard struct {
	Name                 string                     `json:"name"`
	Description          string                     `json:"description"`
	Version              string                     `json:"version"`
	IconURL              string                     `json:"iconUrl,omitempty"`
	DocumentationURL     string                     `json:"documentationUrl,omitempty"`
	Provider             *AgentProvider             `json:"provider,omitempty"`
	Capabilities         AgentCapabilities          `json:"capabilities"`
	DefaultInputModes    []string                   `json:"defaultInputModes,omitempty"`
	DefaultOutputModes   []string                   `json:"defaultOutputModes,omitempty"`
	Skills               []AgentSkill               `json:"skills,omitempty"`
	SupportedInterfaces  []AgentInterface           `json:"supportedInterfaces,omitempty"`
	SecuritySchemes      map[string]json.RawMessage `json:"securitySchemes,omitempty"`
	SecurityRequirements []json.RawMessage          `json:"securityRequirements,omitempty"`
}

type A2APart struct {
	Text      string         `json:"text,omitempty"`
	Raw       string         `json:"raw,omitempty"`
	URL       string         `json:"url,omitempty"`
	Data      map[string]any `json:"data,omitempty"`
	Filename  string         `json:"filename,omitempty"`
	MediaType string         `json:"mediaType,omitempty"`
}

type A2AMessage struct {
	MessageID  string    `json:"messageId"`
	ContextID  string    `json:"contextId,omitempty"`
	TaskID     string    `json:"taskId,omitempty"`
	Role       string    `json:"role"`
	Parts      []A2APart `json:"parts"`
	Extensions []string  `json:"extensions,omitempty"`
}

type A2AArtifact struct {
	ArtifactID  string    `json:"artifactId"`
	Name        string    `json:"name,omitempty"`
	Description string    `json:"description,omitempty"`
	Parts       []A2APart `json:"parts"`
	Extensions  []string  `json:"extensions,omitempty"`
}

type A2ATaskStatus struct {
	State     string      `json:"state"`
	Message   *A2AMessage `json:"message,omitempty"`
	Timestamp string      `json:"timestamp,omitempty"`
}

type A2ATask struct {
	ID        string        `json:"id"`
	ContextID string        `json:"contextId,omitempty"`
	Status    A2ATaskStatus `json:"status"`
	History   []A2AMessage  `json:"history,omitempty"`
	Artifacts []A2AArtifact `json:"artifacts,omitempty"`
}

type SendMessageConfiguration struct {
	AcceptedOutputModes []string `json:"acceptedOutputModes,omitempty"`
	HistoryLength       int      `json:"historyLength,omitempty"`
	ReturnImmediately   bool     `json:"returnImmediately"`
}

type SendMessageRequest struct {
	Tenant        string                    `json:"tenant,omitempty"`
	Message       A2AMessage                `json:"message"`
	Configuration *SendMessageConfiguration `json:"configuration,omitempty"`
}

type SendMessageResponse struct {
	Task    *A2ATask    `json:"task,omitempty"`
	Message *A2AMessage `json:"message,omitempty"`
}

type TaskStatusUpdateEvent struct {
	TaskID    string        `json:"taskId"`
	ContextID string        `json:"contextId,omitempty"`
	Status    A2ATaskStatus `json:"status"`
}

type TaskArtifactUpdateEvent struct {
	TaskID    string      `json:"taskId"`
	ContextID string      `json:"contextId,omitempty"`
	Artifact  A2AArtifact `json:"artifact"`
	Append    bool        `json:"append"`
	LastChunk bool        `json:"lastChunk"`
}

type StreamResponse struct {
	Task           *A2ATask                 `json:"task,omitempty"`
	Message        *A2AMessage              `json:"message,omitempty"`
	StatusUpdate   *TaskStatusUpdateEvent   `json:"statusUpdate,omitempty"`
	ArtifactUpdate *TaskArtifactUpdateEvent `json:"artifactUpdate,omitempty"`
}

type ApprovalChallenge struct {
	ApprovalID  string  `json:"approvalId"`
	TaskID      string  `json:"taskId"`
	Channel     Channel `json:"channel"`
	Lane        string  `json:"lane"`
	Action      string  `json:"action"`
	Summary     string  `json:"summary"`
	DiffPreview string  `json:"diffPreview"`
	DiffSHA256  string  `json:"diffSha256"`
	Nonce       string  `json:"nonce"`
	ExpiresAt   string  `json:"expiresAt"`
}

type HealthResponse struct {
	Status           string  `json:"status"`
	Version          string  `json:"version"`
	Channel          Channel `json:"channel"`
	HarnessID        string  `json:"harnessId"`
	BindAddr         string  `json:"bindAddr"`
	UDSSocketPath    string  `json:"udsSocketPath"`
	UptimeSecs       uint64  `json:"uptimeSecs"`
	ActiveSessions   int     `json:"activeSessions"`
	ActiveTasks      int     `json:"activeTasks"`
	PendingApprovals int     `json:"pendingApprovals"`
	ACPPoolReady     int     `json:"acpPoolReady"`
	RelayConnected   bool    `json:"relayConnected"`
	RelayEpoch       uint64  `json:"relayEpoch"`
}

type OpsStatusResponse struct {
	Channel          Channel  `json:"channel"`
	HarnessID        string   `json:"harnessId"`
	DaemonVersion    string   `json:"daemonVersion"`
	DaemonBinaryName string   `json:"daemonBinaryName"`
	BindAddr         string   `json:"bindAddr"`
	UDSSocketPath    string   `json:"udsSocketPath"`
	SystemdService   string   `json:"systemdService"`
	LaunchdPlist     string   `json:"launchdPlist"`
	UptimeSecs       uint64   `json:"uptimeSecs"`
	ActiveSessions   int      `json:"activeSessions"`
	ActiveTasks      int      `json:"activeTasks"`
	PendingApprovals int      `json:"pendingApprovals"`
	ACPPoolReady     int      `json:"acpPoolReady"`
	RelayConnected   bool     `json:"relayConnected"`
	RelayEpoch       uint64   `json:"relayEpoch"`
	RollbackBackups  []string `json:"rollbackBackups,omitempty"`
}

type ApprovalAttestationPayload struct {
	ApprovalID  string `json:"approvalId"`
	ApproverSub string `json:"approverSub"`
	Decision    string `json:"decision"`
	DiffSHA256  string `json:"diffSha256"`
	ExpiresAt   string `json:"expiresAt"`
	IssuedAt    string `json:"issuedAt"`
	Nonce       string `json:"nonce"`
	TaskID      string `json:"taskId"`
}

type ApprovalAttestation struct {
	Alg       string                     `json:"alg"`
	KeyID     string                     `json:"keyId"`
	Payload   ApprovalAttestationPayload `json:"payload"`
	Signature string                     `json:"signature"`
}

type ApprovalDecideRequest struct {
	Decision    string               `json:"decision"`
	Approver    string               `json:"approver"`
	DiffSHA256  string               `json:"diffSha256"`
	Nonce       string               `json:"nonce"`
	Reason      string               `json:"reason,omitempty"`
	Attestation *ApprovalAttestation `json:"attestation,omitempty"`
}

type ContextMeter struct {
	SessionID           string `json:"session_id"`
	Turn                int    `json:"turn"`
	InputTokens         int    `json:"input_tokens"`
	OutputTokens        int    `json:"output_tokens"`
	CacheReadTokens     int    `json:"cache_read_tokens"`
	ContextWindowTokens int    `json:"context_window_tokens"`
	RolloverRecommended bool   `json:"rollover_recommended"`
}

type ApprovalProposal struct {
	ProposalID       string  `json:"proposal_id"`
	Title            string  `json:"title"`
	Component        string  `json:"component"`
	Lane             string  `json:"lane"`
	TargetPath       string  `json:"target_path"`
	UnifiedDiff      string  `json:"unified_diff"`
	Rationale        string  `json:"rationale"`
	QuantifiedGoal   string  `json:"quantified_goal"`
	ParentCASHash    string  `json:"parent_cas_hash"`
	CandidateCASHash string  `json:"candidate_cas_hash"`
	Experimental     bool    `json:"experimental"`
	KillDate         string  `json:"kill_date,omitempty"`
	RevertRate       float64 `json:"revert_rate"`
	Verdict          string  `json:"verdict"`
	CreatedAt        string  `json:"created_at"`
}

type ReworkTicket struct {
	UnitID         string `json:"unit_id"`
	Round          int    `json:"round"`
	FailedGate     string `json:"failed_gate"`
	Evidence       string `json:"evidence"`
	FixInstruction string `json:"fix_instruction"`
}

type ToolActivityStep struct {
	StepID      string `json:"step_id"`
	Title       string `json:"title"`
	Category    string `json:"category"`
	Target      string `json:"target"`
	Status      string `json:"status"`
	DurationMs  int    `json:"duration_ms"`
	ExitCode    *int   `json:"exit_code,omitempty"`
	DiffSummary string `json:"diff_summary,omitempty"`
}

type DaemonStreamEvent struct {
	Event          string             `json:"event"`
	SessionID      string             `json:"session_id,omitempty"`
	Channel        Channel            `json:"channel,omitempty"`
	GenUIMode      GenUIMode          `json:"genui_mode,omitempty"`
	Turn           int                `json:"turn,omitempty"`
	TurnID         string             `json:"turn_id,omitempty"`
	Delta          string             `json:"delta,omitempty"`
	ToolCallID     string             `json:"tool_call_id,omitempty"`
	ToolName       string             `json:"tool_name,omitempty"`
	OK             *bool              `json:"ok,omitempty"`
	Summary        string             `json:"summary,omitempty"`
	Card           *GenUICard         `json:"card,omitempty"`
	Widget         *Tier2Widget       `json:"widget,omitempty"`
	ArtifactRef    *UIArtifactRef     `json:"artifact_ref,omitempty"`
	Meter          *ContextMeter      `json:"meter,omitempty"`
	Proposal       *ApprovalProposal  `json:"proposal,omitempty"`
	Ticket         *ReworkTicket      `json:"ticket,omitempty"`
	DAGID          string             `json:"dag_id,omitempty"`
	NodeID         string             `json:"node_id,omitempty"`
	State          string             `json:"state,omitempty"`
	OldSessionID   string             `json:"old_session_id,omitempty"`
	NewSessionID   string             `json:"new_session_id,omitempty"`
	HandoffSummary string             `json:"handoff_summary,omitempty"`
	Code           string             `json:"code,omitempty"`
	Message        string             `json:"message,omitempty"`
	PhaseLabel     string             `json:"phase_label,omitempty"`
	ElapsedMs      int                `json:"elapsed_ms,omitempty"`
	DurationMs     int                `json:"duration_ms,omitempty"`
	FullTextLen    int                `json:"full_text_len,omitempty"`
	GroupID        string             `json:"group_id,omitempty"`
	SemanticLabel  string             `json:"semantic_label,omitempty"`
	Status         string             `json:"status,omitempty"`
	CompletedCount int                `json:"completed_count,omitempty"`
	TotalCount     int                `json:"total_count,omitempty"`
	Steps          []ToolActivityStep `json:"steps,omitempty"`
}
