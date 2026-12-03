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
