// Package protocol defines Go wire types strictly aligned 1:1 with Rust
// crates/animus-protocol/src/{channel.rs,genui.rs,harness.rs,a2a.rs}.
package protocol

import (
	"encoding/json"
	"fmt"
	"math"
	"strings"
	"time"

	"github.com/veritaswiki/animus/desktop/internal/channel"
)

// --- Generative UI Contracts (crates/animus-protocol/src/genui.rs) ---

// GenUiMode controls Always-On Generative UI enforcement.
type GenUiMode string

const (
	GenUiModeStrict  GenUiMode = "strict_genui"
	GenUiModeCompact GenUiMode = "compact"
	GenUiModePlain   GenUiMode = "plain"
)

// DisplayLabel returns a human-readable label for UI selectors.
func (m GenUiMode) DisplayLabel() string {
	switch m {
	case GenUiModeStrict:
		return "Strict GenUI"
	case GenUiModeCompact:
		return "Compact"
	case GenUiModePlain:
		return "Plain"
	default:
		return string(m)
	}
}

type Severity string

const (
	SeverityInfo    Severity = "info"
	SeveritySuccess Severity = "success"
	SeverityWarning Severity = "warning"
	SeverityError   Severity = "error"
)

type KpiTone string

const (
	KpiToneNeutral  KpiTone = "neutral"
	KpiTonePositive KpiTone = "positive"
	KpiToneWarning  KpiTone = "warning"
	KpiToneNegative KpiTone = "negative"
)

type ActionStyle string

const (
	ActionStylePrimary   ActionStyle = "primary"
	ActionStyleSecondary ActionStyle = "secondary"
	ActionStyleDanger    ActionStyle = "danger"
	ActionStyleGhost     ActionStyle = "ghost"
)

type KpiItem struct {
	Label string  `json:"label"`
	Value string  `json:"value"`
	Delta *string `json:"delta,omitempty"`
	Tone  KpiTone `json:"tone"`
}

type DiffFileSummary struct {
	Path      string  `json:"path"`
	Additions uint32  `json:"additions"`
	Deletions uint32  `json:"deletions"`
	Preview   *string `json:"preview,omitempty"`
}

type DagNodeKind string

const (
	DagNodeKindAgent DagNodeKind = "agent"
	DagNodeKindCode  DagNodeKind = "code"
)

type DagNodeState string

const (
	DagNodeStatePending       DagNodeState = "pending"
	DagNodeStateRunning       DagNodeState = "running"
	DagNodeStateGateFailed    DagNodeState = "gate_failed"
	DagNodeStateSucceeded     DagNodeState = "succeeded"
	DagNodeStateCircuitBroken DagNodeState = "circuit_broken"
	DagNodeStateSkipped       DagNodeState = "skipped"
)

type DagNodeView struct {
	NodeID      string       `json:"node_id"`
	Label       string       `json:"label"`
	Kind        DagNodeKind  `json:"kind"`
	State       DagNodeState `json:"state"`
	ReworkRound uint8        `json:"rework_round"`
}

type ActionButton struct {
	ID      string          `json:"id"`
	Label   string          `json:"label"`
	Style   ActionStyle     `json:"style"`
	Payload json.RawMessage `json:"payload,omitempty"`
	Confirm bool            `json:"confirm"`
}

// CardBlockType discriminates the 7 Tier 1 native card primitives (`#[serde(tag = "type")]`).
type CardBlockType string

const (
	BlockTypeSummary      CardBlockType = "summary"
	BlockTypeKpiRow       CardBlockType = "kpi_row"
	BlockTypeCompareTable CardBlockType = "compare_table"
	BlockTypeDiffApproval CardBlockType = "diff_approval"
	BlockTypeDagStatus    CardBlockType = "dag_status"
	BlockTypeCodeBlock    CardBlockType = "code_block"
	BlockTypeActionBar    CardBlockType = "action_bar"
)

// CardBlock represents the internally-tagged Rust CardBlock enum.
type CardBlock struct {
	Type CardBlockType `json:"type"`

	// Summary fields
	Headline string    `json:"headline,omitempty"`
	Body     string    `json:"body,omitempty"`
	Severity *Severity `json:"severity,omitempty"`
	Badges   []string  `json:"badges,omitempty"`

	// KpiRow fields
	Items []KpiItem `json:"items,omitempty"`

	// CompareTable fields
	Columns         []string   `json:"columns,omitempty"`
	Rows            [][]string `json:"rows,omitempty"`
	HighlightColumn *int       `json:"highlight_column,omitempty"`
	Caption         *string    `json:"caption,omitempty"`

	// DiffApproval fields
	ProposalID      string            `json:"proposal_id,omitempty"`
	Title           string            `json:"title,omitempty"`
	Summary         string            `json:"summary,omitempty"`
	Lane            ApprovalLane      `json:"lane,omitempty"`
	Files           []DiffFileSummary `json:"files,omitempty"`
	ApproveActionID string            `json:"approve_action_id,omitempty"`
	RejectActionID  string            `json:"reject_action_id,omitempty"`

	// DagStatus fields
	DagID              string        `json:"dag_id,omitempty"`
	Nodes              []DagNodeView `json:"nodes,omitempty"`
	ActiveReworkRounds uint8         `json:"active_rework_rounds,omitempty"`

	// CodeBlock fields
	Language *string `json:"language,omitempty"`
	Filename *string `json:"filename,omitempty"`
	Code     string  `json:"code,omitempty"`
	MaxLines *int    `json:"max_lines,omitempty"`

	// ActionBar fields
	Actions []ActionButton `json:"actions,omitempty"`
}

// CardSchema is the Tier 1 declarative card tree rendered 100% natively on GPU.
type CardSchema struct {
	SchemaVersion string      `json:"schema_version"`
	Title         *string     `json:"title,omitempty"`
	Subtitle      *string     `json:"subtitle,omitempty"`
	Blocks        []CardBlock `json:"blocks"`
}

type Tier2WidgetKind string

const (
	Tier2KindUiTemplate Tier2WidgetKind = "ui_template"
	Tier2KindHtmlWidget Tier2WidgetKind = "html_widget"
)

// Tier2Widget represents `#[serde(tag = "kind", rename_all = "snake_case")]` Tier2Widget.
type Tier2Widget struct {
	Kind              Tier2WidgetKind `json:"kind"`
	TemplateURI       string          `json:"template_uri,omitempty"`
	Title             string          `json:"title"`
	StructuredContent json.RawMessage `json:"structured_content,omitempty"`
	HTML              string          `json:"html,omitempty"`
	MaxHeightPx       *uint32         `json:"max_height_px,omitempty"`
	Summary           string          `json:"summary,omitempty"`
}

// Validate enforces the exact same Tier 2 safety constraints as Rust Tier2Widget::validate.
func (w *Tier2Widget) Validate(maxInlineHeightPx uint32) error {
	if maxInlineHeightPx == 0 {
		maxInlineHeightPx = 450
	}
	if w.MaxHeightPx != nil && (*w.MaxHeightPx == 0 || *w.MaxHeightPx > maxInlineHeightPx*4) {
		return fmt.Errorf("widget height %dpx is out of allowed bounds", *w.MaxHeightPx)
	}
	switch w.Kind {
	case Tier2KindUiTemplate:
		if !strings.HasPrefix(w.TemplateURI, "ui://") {
			return fmt.Errorf("ui_template URI must start with 'ui://', got %q", w.TemplateURI)
		}
		return nil
	case Tier2KindHtmlWidget:
		if strings.TrimSpace(w.Summary) == "" {
			return fmt.Errorf("html_widget must provide a non-empty summary for UiArtifactRef")
		}
		return ValidateTier2HTML(w.HTML)
	default:
		return fmt.Errorf("unknown tier2 widget kind %q", w.Kind)
	}
}

// ValidateTier2HTML performs deterministic static hygiene checks matching crates/animus-protocol/src/genui.rs.
func ValidateTier2HTML(html string) error {
	lower := strings.ToLower(html)
	forbidden := []struct {
		token  string
		reason string
	}{
		{"100vh", "viewport height '100vh' breaks embedded containers"},
		{"h-screen", "utility class 'h-screen' breaks embedded containers"},
		{"allow-same-origin", "'allow-same-origin' weakens untrusted sandbox isolation"},
		{"http://", "external HTTP resources are forbidden in offline Tier 2 widgets"},
		{"https://", "external HTTPS CDN resources are forbidden in offline Tier 2 widgets"},
	}
	for _, f := range forbidden {
		if strings.Contains(lower, f.token) {
			return fmt.Errorf("unsafe Tier 2 HTML: %s", f.reason)
		}
	}
	return nil
}

type UiArtifactKind string

const (
	UiArtifactKindCardSchema UiArtifactKind = "card_schema"
	UiArtifactKindUiTemplate UiArtifactKind = "ui_template"
	UiArtifactKindHtmlWidget UiArtifactKind = "html_widget"
)

// UiArtifactRef is the trajectory-safe out-of-band reference (NEVER contains raw HTML).
type UiArtifactRef struct {
	UiArtifactID  string          `json:"ui_artifact_id"`
	Summary       string          `json:"summary"`
	Kind          *UiArtifactKind `json:"kind,omitempty"`
	ContentSHA256 *string         `json:"content_sha256,omitempty"`
}

// --- Harness² & FreeHand Contracts (crates/animus-protocol/src/harness.rs) ---

const MaxUnitReworkRounds uint8 = 3

type GeneComponent string

const (
	GeneC1 GeneComponent = "c1"
	GeneC2 GeneComponent = "c2"
	GeneC3 GeneComponent = "c3"
	GeneC4 GeneComponent = "c4"
	GeneC5 GeneComponent = "c5"
	GeneC6 GeneComponent = "c6"
	GeneC7 GeneComponent = "c7"
	GeneC8 GeneComponent = "c8"
)

type ApprovalLane string

const (
	ApprovalLaneOpen    ApprovalLane = "open"
	ApprovalLaneGuarded ApprovalLane = "guarded"
	ApprovalLaneClosed  ApprovalLane = "closed"
)

type AttributionVerdict string

const (
	VerdictAttributed AttributionVerdict = "attributed"
	VerdictConfounded AttributionVerdict = "confounded"
	VerdictNoEntry    AttributionVerdict = "no_entry"
)

type EvolutionProposal struct {
	ProposalID       string             `json:"proposal_id"`
	Component        GeneComponent      `json:"component"`
	Title            string             `json:"title"`
	Rationale        string             `json:"rationale"`
	TargetPath       string             `json:"target_path"`
	UnifiedDiff      string             `json:"unified_diff"`
	Lane             ApprovalLane       `json:"lane"`
	Verdict          AttributionVerdict `json:"verdict"`
	Experimental     bool               `json:"experimental"`
	QuantifiedGoal   string             `json:"quantified_goal"`
	KillDate         time.Time          `json:"kill_date"`
	RevertRate       float64            `json:"revert_rate"`
	ParentCASHash    string             `json:"parent_cas_hash"`
	CandidateCASHash *string            `json:"candidate_cas_hash,omitempty"`
	CreatedAt        time.Time          `json:"created_at"`
}

// RequiresPrune matches Rust EvolutionProposal::requires_prune.
func (p *EvolutionProposal) RequiresPrune(now time.Time, maxRevertRate float64) bool {
	return (p.Experimental && !now.Before(p.KillDate)) || p.RevertRate > maxRevertRate
}

type UnitReworkTicket struct {
	UnitID         string `json:"unit_id"`
	FailedGate     string `json:"failed_gate"`
	Evidence       string `json:"evidence"`
	FixInstruction string `json:"fix_instruction"`
	Round          uint8  `json:"round"`
}

func (t UnitReworkTicket) IsCircuitBroken() bool {
	return t.Round >= MaxUnitReworkRounds
}

type LearningEdge struct {
	FailurePattern     string `json:"failure_pattern"`
	RootCause          string `json:"root_cause"`
	SplitterRuleUpdate string `json:"splitter_rule_update"`
}

// ContextMeter mirrors FreeHand-style telemetry injected via PreInvocation.
type ContextMeter struct {
	SessionID           string `json:"session_id"`
	Turn                uint32 `json:"turn"`
	InputTokens         uint64 `json:"input_tokens"`
	OutputTokens        uint64 `json:"output_tokens"`
	CacheReadTokens     uint64 `json:"cache_read_tokens"`
	ContextWindowTokens uint64 `json:"context_window_tokens"`
	RolloverRecommended bool   `json:"rollover_recommended"`
}

func (m ContextMeter) UtilizationRatio() float64 {
	if m.ContextWindowTokens == 0 {
		return 0
	}
	return float64(m.InputTokens) / float64(m.ContextWindowTokens)
}

func (m ContextMeter) CacheHitRatio() float64 {
	if m.InputTokens == 0 {
		return 0
	}
	cached := m.CacheReadTokens
	if cached > m.InputTokens {
		cached = m.InputTokens
	}
	return float64(cached) / float64(m.InputTokens)
}

// FormatMeterLine matches Rust ContextMeter::format_meter_line verbatim.
func (m ContextMeter) FormatMeterLine() string {
	utilPct := uint64(math.Round(m.UtilizationRatio() * 100.0))
	cachePct := uint64(math.Round(m.CacheHitRatio() * 100.0))
	return fmt.Sprintf(
		"[animus-meter] turn=%d in=%d out=%d cache_hit=%d%% ctx=%d%% rollover=%t",
		m.Turn, m.InputTokens, m.OutputTokens, cachePct, utilPct, m.RolloverRecommended,
	)
}

// DaemonStreamEventType discriminates DaemonStreamEvent (`#[serde(tag = "event")]`).
type DaemonStreamEventType string

const (
	EventSessionStarted      DaemonStreamEventType = "session_started"
	EventTextDelta           DaemonStreamEventType = "text_delta"
	EventToolCallStarted     DaemonStreamEventType = "tool_call_started"
	EventToolCallCompleted   DaemonStreamEventType = "tool_call_completed"
	EventGenUiCard           DaemonStreamEventType = "gen_ui_card"
	EventGenUiWidget         DaemonStreamEventType = "gen_ui_widget"
	EventContextMeterUpdated DaemonStreamEventType = "context_meter_updated"
	EventApprovalRequested   DaemonStreamEventType = "approval_requested"
	EventUnitReworkIssued    DaemonStreamEventType = "unit_rework_issued"
	EventDagNodeUpdated      DaemonStreamEventType = "dag_node_updated"
	EventSessionRollover     DaemonStreamEventType = "session_rollover"
	EventError               DaemonStreamEventType = "error"
)

// DaemonStreamEvent mirrors crates/animus-protocol/src/harness.rs DaemonStreamEvent 1:1.
type DaemonStreamEvent struct {
	Event DaemonStreamEventType `json:"event"`

	SessionID   string          `json:"session_id,omitempty"`
	Channel     channel.Channel `json:"channel,omitempty"`
	GenUiMode   GenUiMode       `json:"genui_mode,omitempty"`
	Turn        uint32          `json:"turn,omitempty"`
	Delta       string          `json:"delta,omitempty"`
	ToolCallID  string          `json:"tool_call_id,omitempty"`
	ToolName    string          `json:"tool_name,omitempty"`
	OK          bool            `json:"ok,omitempty"`
	Summary     *string         `json:"summary,omitempty"`
	ArtifactRef *UiArtifactRef  `json:"artifact_ref,omitempty"`
	Card        *CardSchema     `json:"card,omitempty"`
	Widget      *Tier2Widget    `json:"widget,omitempty"`
	Meter       *ContextMeter   `json:"meter,omitempty"`
	Proposal    *EvolutionProposal `json:"proposal,omitempty"`
	Ticket      *UnitReworkTicket  `json:"ticket,omitempty"`
	DagID       string          `json:"dag_id,omitempty"`
	NodeID      string          `json:"node_id,omitempty"`
	State       DagNodeState    `json:"state,omitempty"`

	OldSessionID   string `json:"old_session_id,omitempty"`
	NewSessionID   string `json:"new_session_id,omitempty"`
	HandoffSummary string `json:"handoff_summary,omitempty"`

	Code    string `json:"code,omitempty"`
	Message string `json:"message,omitempty"`
}

// --- Google A2A v1.0.1 Wire Contracts (crates/animus-protocol/src/a2a.rs) ---

const (
	AgentCardWellKnownPath = "/.well-known/agent-card.json"
	A2AWireVersion         = "1.0"
	A2AMediaType           = "application/a2a+json"
	A2AHeaderVersion       = "A2A-Version"
	A2AHeaderExtensions    = "A2A-Extensions"
	JSONRPCVersion         = "2.0"

	ExtGenUIV1          = "https://animus.wiki/extensions/genui/v1"
	ExtGuardedApproval  = "https://animus.wiki/extensions/guarded-approval/v1"
	ExtOpsControlV1     = "https://animus.wiki/extensions/ops-control/v1"
	ExtBindingRelayWSV1 = "https://animus.wiki/bindings/relay-ws/v1"

	MediaTypeCard              = "application/vnd.animus.card+json"
	MediaTypeUiTemplate        = "application/vnd.animus.ui-template+json"
	MediaTypeHtmlWidgetRef     = "application/vnd.animus.html-widget-ref+json"
	MediaTypeApprovalChallenge = "application/vnd.animus.approval-challenge+json"

	MethodSendMessage          = "SendMessage"
	MethodSendStreamingMessage = "SendStreamingMessage"
	MethodGetTask              = "GetTask"
	MethodListTasks            = "ListTasks"
	MethodCancelTask           = "CancelTask"
	MethodSubscribeToTask      = "SubscribeToTask"
	MethodGetExtendedAgentCard = "GetExtendedAgentCard"
)

type AgentInterface struct {
	URL             string  `json:"url"`
	ProtocolBinding string  `json:"protocolBinding"`
	ProtocolVersion string  `json:"protocolVersion"`
	Tenant          *string `json:"tenant,omitempty"`
}

type AgentProvider struct {
	Organization string `json:"organization"`
	URL          string `json:"url"`
}

type AgentExtension struct {
	URI         string         `json:"uri"`
	Description *string        `json:"description,omitempty"`
	Required    bool           `json:"required"`
	Params      map[string]any `json:"params,omitempty"`
}

type AgentCapabilities struct {
	Streaming         *bool            `json:"streaming,omitempty"`
	PushNotifications *bool            `json:"pushNotifications,omitempty"`
	ExtendedAgentCard *bool            `json:"extendedAgentCard,omitempty"`
	Extensions        []AgentExtension `json:"extensions,omitempty"`
}

type AgentSkill struct {
	ID          string   `json:"id"`
	Name        string   `json:"name"`
	Description string   `json:"description"`
	Tags        []string `json:"tags"`
	Examples    []string `json:"examples,omitempty"`
	InputModes  []string `json:"inputModes,omitempty"`
	OutputModes []string `json:"outputModes,omitempty"`
}

type AgentCard struct {
	Name                string            `json:"name"`
	Description         string            `json:"description"`
	SupportedInterfaces []AgentInterface  `json:"supportedInterfaces"`
	Provider            *AgentProvider    `json:"provider,omitempty"`
	Version             string            `json:"version"`
	DocumentationURL    *string           `json:"documentationUrl,omitempty"`
	IconURL             *string           `json:"iconUrl,omitempty"`
	Capabilities        AgentCapabilities `json:"capabilities"`
	DefaultInputModes   []string          `json:"defaultInputModes"`
	DefaultOutputModes  []string          `json:"defaultOutputModes"`
	Skills              []AgentSkill      `json:"skills"`
}

type TaskState string

const (
	TaskStateUnspecified   TaskState = "TASK_STATE_UNSPECIFIED"
	TaskStateSubmitted     TaskState = "TASK_STATE_SUBMITTED"
	TaskStateWorking       TaskState = "TASK_STATE_WORKING"
	TaskStateCompleted     TaskState = "TASK_STATE_COMPLETED"
	TaskStateFailed        TaskState = "TASK_STATE_FAILED"
	TaskStateCanceled      TaskState = "TASK_STATE_CANCELED"
	TaskStateInputRequired TaskState = "TASK_STATE_INPUT_REQUIRED"
	TaskStateRejected      TaskState = "TASK_STATE_REJECTED"
	TaskStateAuthRequired  TaskState = "TASK_STATE_AUTH_REQUIRED"
)

type Role string

const (
	RoleUnspecified Role = "ROLE_UNSPECIFIED"
	RoleUser        Role = "ROLE_USER"
	RoleAgent       Role = "ROLE_AGENT"
)

// Part is the unified flat A2A v1.0.1 Part (oneof text|raw|url|data, ZERO kind field).
type Part struct {
	Text      *string         `json:"text,omitempty"`
	Raw       *string         `json:"raw,omitempty"`
	URL       *string         `json:"url,omitempty"`
	Data      json.RawMessage `json:"data,omitempty"`
	Metadata  map[string]any  `json:"metadata,omitempty"`
	Filename  *string         `json:"filename,omitempty"`
	MediaType *string         `json:"mediaType,omitempty"`
}

func TextPart(text string) Part {
	mt := "text/plain"
	return Part{Text: &text, MediaType: &mt}
}

type Message struct {
	MessageID        string         `json:"messageId"`
	ContextID        *string        `json:"contextId,omitempty"`
	TaskID           *string        `json:"taskId,omitempty"`
	Role             Role           `json:"role"`
	Parts            []Part         `json:"parts"`
	Metadata         map[string]any `json:"metadata,omitempty"`
	Extensions       []string       `json:"extensions,omitempty"`
	ReferenceTaskIDs []string       `json:"referenceTaskIds,omitempty"`
}

type TaskStatus struct {
	State     TaskState  `json:"state"`
	Message   *Message   `json:"message,omitempty"`
	Timestamp *time.Time `json:"timestamp,omitempty"`
}

type Artifact struct {
	ArtifactID  string         `json:"artifactId"`
	Name        *string        `json:"name,omitempty"`
	Description *string        `json:"description,omitempty"`
	Parts       []Part         `json:"parts"`
	Metadata    map[string]any `json:"metadata,omitempty"`
	Extensions  []string       `json:"extensions,omitempty"`
}

type Task struct {
	ID        string         `json:"id"`
	ContextID *string        `json:"contextId,omitempty"`
	Status    TaskStatus     `json:"status"`
	Artifacts []Artifact     `json:"artifacts,omitempty"`
	History   []Message      `json:"history,omitempty"`
	Metadata  map[string]any `json:"metadata,omitempty"`
}

type SendMessageRequest struct {
	Tenant   *string        `json:"tenant,omitempty"`
	Message  Message        `json:"message"`
	Metadata map[string]any `json:"metadata,omitempty"`
}

type JSONRPCRequest struct {
	JSONRPC string `json:"jsonrpc"`
	ID      any    `json:"id,omitempty"`
	Method  string `json:"method"`
	Params  any    `json:"params,omitempty"`
}

type JSONRPCError struct {
	Code    int             `json:"code"`
	Message string          `json:"message"`
	Data    json.RawMessage `json:"data,omitempty"`
}

type JSONRPCResponse struct {
	JSONRPC string          `json:"jsonrpc"`
	ID      any             `json:"id"`
	Result  json.RawMessage `json:"result,omitempty"`
	Error   *JSONRPCError   `json:"error,omitempty"`
}

type HarnessHealth struct {
	AcpPoolReady  bool     `json:"acpPoolReady"`
	ActiveTasks   uint32   `json:"activeTasks"`
	RevertRate    *float64 `json:"revertRate,omitempty"`
	DaemonVersion string   `json:"daemonVersion"`
}

type ApprovalChallenge struct {
	ApprovalID  string          `json:"approvalId"`
	TaskID      string          `json:"taskId"`
	Lane        ApprovalLane    `json:"lane"`
	Channel     channel.Channel `json:"channel"`
	Action      string          `json:"action"`
	Summary     string          `json:"summary"`
	DiffSHA256  string          `json:"diffSha256"`
	DiffPreview *string         `json:"diffPreview,omitempty"`
	ExpiresAt   time.Time       `json:"expiresAt"`
	Nonce       string          `json:"nonce"`
}

// Ptr is a small generic helper for constructing optional fields.
func Ptr[T any](v T) *T { return &v }
