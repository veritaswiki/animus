package protocol

import (
	"encoding/json"
	"time"

	"github.com/veritaswiki/animus/desktop/internal/channel"
)

// --- Canonical Daemon REST API DTOs (crates/animus-protocol/src/daemon_api.rs) ---

// HealthResponse mirrors GET /api/v1/health from animus-daemon (camelCase wire contract).
type HealthResponse struct {
	Status           string          `json:"status"`
	Channel          channel.Channel `json:"channel"`
	Version          string          `json:"version,omitempty"`
	HarnessID        string          `json:"harnessId,omitempty"`
	BindAddr         string          `json:"bindAddr,omitempty"`
	UDSSocketPath    string          `json:"udsSocketPath,omitempty"`
	AcpPoolReady     int             `json:"acpPoolReady,omitempty"`
	ActiveSessions   int             `json:"activeSessions,omitempty"`
	ActiveTasks      uint32          `json:"activeTasks,omitempty"`
	PendingApprovals int             `json:"pendingApprovals,omitempty"`
	RelayConnected   bool            `json:"relayConnected,omitempty"`
	RelayEpoch       uint64          `json:"relayEpoch,omitempty"`
	UptimeSecs       int64           `json:"uptimeSecs,omitempty"`
}

// OpsStatusResponse mirrors GET /api/v1/ops/status from animus-daemon (camelCase wire contract).
type OpsStatusResponse struct {
	Channel          channel.Channel `json:"channel"`
	DaemonVersion    string          `json:"daemonVersion,omitempty"`
	HarnessID        string          `json:"harnessId,omitempty"`
	BindAddr         string          `json:"bindAddr,omitempty"`
	UDSSocketPath    string          `json:"udsSocketPath,omitempty"`
	SystemdService   string          `json:"systemdService,omitempty"`
	LaunchdPlist     string          `json:"launchdPlist,omitempty"`
	DaemonBinaryName string          `json:"daemonBinaryName,omitempty"`
	AcpPoolReady     int             `json:"acpPoolReady,omitempty"`
	ActiveSessions   int             `json:"activeSessions,omitempty"`
	ActiveTasks      int             `json:"activeTasks,omitempty"`
	PendingApprovals int             `json:"pendingApprovals,omitempty"`
	RelayConnected   bool            `json:"relayConnected,omitempty"`
	RelayEpoch       uint64          `json:"relayEpoch,omitempty"`
	RollbackBackups  []string        `json:"rollbackBackups,omitempty"`
	UptimeSecs       int64           `json:"uptimeSecs,omitempty"`
}

// RolloverRequest mirrors POST /api/v1/sessions/{id}/rollover request body.
type RolloverRequest struct {
	HandoffSummary string `json:"handoffSummary,omitempty"`
}

// RolloverResponse mirrors POST /api/v1/sessions/{id}/rollover response body.
type RolloverResponse struct {
	OldSessionID   string          `json:"oldSessionId"`
	NewSessionID   string          `json:"newSessionId"`
	HandoffSummary string          `json:"handoffSummary"`
	Session        json.RawMessage `json:"session,omitempty"`
}

// WidgetActionRequest mirrors POST /api/v1/artifacts/{id}/action request body.
type WidgetActionRequest struct {
	ActionID string          `json:"actionId,omitempty"`
	Payload  json.RawMessage `json:"payload,omitempty"`
}

// WidgetActionResponse mirrors POST /api/v1/artifacts/{id}/action response body.
type WidgetActionResponse struct {
	Accepted   bool   `json:"accepted"`
	ArtifactID string `json:"artifactId"`
}

// ApprovalDecideRequest mirrors POST /api/v1/approvals/{id}/decide request body.
// ApprovalID is carried in the URL path (excluded from JSON serialization via `json:"-"`).
type ApprovalDecideRequest struct {
	ApprovalID  string                  `json:"-"`
	Decision    string                  `json:"decision"` // "approve" | "reject"
	DiffSHA256  string                  `json:"diffSha256"`
	Nonce       string                  `json:"nonce,omitempty"`
	Approver    string                  `json:"approver,omitempty"`
	Reason      string                  `json:"reason,omitempty"`
	Attestation *HubApprovalAttestation `json:"attestation,omitempty"`
}

// ApprovalRecord mirrors daemon ApprovalRecord returned by GET /api/v1/approvals
// and POST /api/v1/approvals/{id}/decide.
type ApprovalRecord struct {
	Challenge *ApprovalChallenge `json:"challenge,omitempty"`
	Status    string             `json:"status"`
	DecidedBy *string            `json:"decided_by,omitempty"`
	DecidedAt *time.Time         `json:"decided_at,omitempty"`
	Reason    *string            `json:"reason,omitempty"`
}

// --- Channel-Isolated UI Preferences Contracts (GET/PATCH /api/v1/preferences) ---

// UiLanguage identifies the persisted user locale preference.
type UiLanguage string

const (
	UiLanguageSystem UiLanguage = "system"
	UiLanguageZhCN   UiLanguage = "zh-CN"
	UiLanguageEn     UiLanguage = "en"
)

// Valid reports whether l is a canonical UiLanguage value.
func (l UiLanguage) Valid() bool {
	return l == UiLanguageSystem || l == UiLanguageZhCN || l == UiLanguageEn
}

// ThinkingDisplayMode controls progressive disclosure of model reasoning streams.
type ThinkingDisplayMode string

const (
	ThinkingDisplayAutoCollapse ThinkingDisplayMode = "auto_collapse"
	ThinkingDisplayAlwaysHide   ThinkingDisplayMode = "always_hide"
	ThinkingDisplayAlwaysExpand ThinkingDisplayMode = "always_expand"
)

// Valid reports whether m is a canonical ThinkingDisplayMode value.
func (m ThinkingDisplayMode) Valid() bool {
	return m == ThinkingDisplayAutoCollapse || m == ThinkingDisplayAlwaysHide || m == ThinkingDisplayAlwaysExpand
}

// Next cycles through the 3 thinking display preferences.
func (m ThinkingDisplayMode) Next() ThinkingDisplayMode {
	switch m {
	case ThinkingDisplayAutoCollapse:
		return ThinkingDisplayAlwaysHide
	case ThinkingDisplayAlwaysHide:
		return ThinkingDisplayAlwaysExpand
	default:
		return ThinkingDisplayAutoCollapse
	}
}

// UiThemeMode identifies the persisted color theme preference.
type UiThemeMode string

const (
	UiThemeSystem UiThemeMode = "system"
	UiThemeDark   UiThemeMode = "dark"
	UiThemeLight  UiThemeMode = "light"
)

// Valid reports whether m is a canonical UiThemeMode value.
func (m UiThemeMode) Valid() bool {
	return m == UiThemeSystem || m == UiThemeDark || m == UiThemeLight
}

// UiPreferences mirrors GET /api/v1/preferences and <profile>/preferences.json.
type UiPreferences struct {
	Language         UiLanguage          `json:"language"`
	ThinkingDisplay  ThinkingDisplayMode `json:"thinkingDisplay"`
	Theme            UiThemeMode         `json:"theme"`
	InspectorVisible bool                `json:"inspectorVisible"`
	UpdatedAt        *string             `json:"updatedAt,omitempty"`
}

// DefaultUiPreferences returns the canonical defaults matching crates/animus-protocol.
func DefaultUiPreferences() UiPreferences {
	return UiPreferences{
		Language:         UiLanguageSystem,
		ThinkingDisplay:  ThinkingDisplayAutoCollapse,
		Theme:            UiThemeSystem,
		InspectorVisible: true,
	}
}

// UnmarshalJSON applies canonical defaults for omitted fields (notably inspectorVisible=true).
func (p *UiPreferences) UnmarshalJSON(data []byte) error {
	type wirePrefs struct {
		Language         *UiLanguage          `json:"language"`
		ThinkingDisplay  *ThinkingDisplayMode `json:"thinkingDisplay"`
		Theme            *UiThemeMode         `json:"theme"`
		InspectorVisible *bool                `json:"inspectorVisible"`
		UpdatedAt        *string              `json:"updatedAt"`
	}
	var raw wirePrefs
	if err := json.Unmarshal(data, &raw); err != nil {
		return err
	}
	def := DefaultUiPreferences()
	if raw.Language != nil && raw.Language.Valid() {
		def.Language = *raw.Language
	}
	if raw.ThinkingDisplay != nil && raw.ThinkingDisplay.Valid() {
		def.ThinkingDisplay = *raw.ThinkingDisplay
	}
	if raw.Theme != nil && raw.Theme.Valid() {
		def.Theme = *raw.Theme
	}
	if raw.InspectorVisible != nil {
		def.InspectorVisible = *raw.InspectorVisible
	}
	def.UpdatedAt = raw.UpdatedAt
	*p = def
	return nil
}

// UiPreferencesPatch mirrors PATCH /api/v1/preferences partial update payload.
type UiPreferencesPatch struct {
	Language         *UiLanguage          `json:"language,omitempty"`
	ThinkingDisplay  *ThinkingDisplayMode `json:"thinkingDisplay,omitempty"`
	Theme            *UiThemeMode         `json:"theme,omitempty"`
	InspectorVisible *bool                `json:"inspectorVisible,omitempty"`
}

// ApplyPatch merges non-nil patch fields onto p and stamps updatedAt.
func (p *UiPreferences) ApplyPatch(patch UiPreferencesPatch, updatedAt string) {
	if patch.Language != nil && patch.Language.Valid() {
		p.Language = *patch.Language
	}
	if patch.ThinkingDisplay != nil && patch.ThinkingDisplay.Valid() {
		p.ThinkingDisplay = *patch.ThinkingDisplay
	}
	if patch.Theme != nil && patch.Theme.Valid() {
		p.Theme = *patch.Theme
	}
	if patch.InspectorVisible != nil {
		p.InspectorVisible = *patch.InspectorVisible
	}
	if updatedAt != "" {
		p.UpdatedAt = Ptr(updatedAt)
	}
}
