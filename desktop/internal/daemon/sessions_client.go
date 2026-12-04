package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"net/url"
	"strings"

	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

// SessionMessage represents one persisted user/assistant message returned by /api/v1/sessions.
type SessionMessage struct {
	Turn        uint32                  `json:"turn"`
	Role        string                  `json:"role"`
	Text        string                  `json:"text"`
	ArtifactRef *protocol.UiArtifactRef `json:"artifact_ref,omitempty"`
	Timestamp   string                  `json:"timestamp,omitempty"`
}

// SessionInfo represents a session descriptor and optional history returned by /api/v1/sessions.
type SessionInfo struct {
	SessionID string                   `json:"session_id"`
	Title     string                   `json:"title,omitempty"`
	Provider  protocol.AcpProviderKind `json:"provider,omitempty"`
	Cwd       string                   `json:"cwd,omitempty"`
	GenUiMode protocol.GenUiMode       `json:"genui_mode"`
	Turn      uint32                   `json:"turn,omitempty"`
	Meter     *protocol.ContextMeter   `json:"meter,omitempty"`
	Messages  []SessionMessage         `json:"messages,omitempty"`
	CreatedAt string                   `json:"created_at,omitempty"`
	UpdatedAt string                   `json:"updated_at,omitempty"`
}

// UnmarshalJSON accepts both canonical Rust snake_case and camelCase session payloads.
func (s *SessionInfo) UnmarshalJSON(data []byte) error {
	type rawSession struct {
		SessionID      string                   `json:"session_id"`
		SessionIDCamel string                   `json:"sessionId"`
		Title          string                   `json:"title"`
		Provider       protocol.AcpProviderKind `json:"provider"`
		Cwd            string                   `json:"cwd"`
		GenUiMode      protocol.GenUiMode       `json:"genui_mode"`
		GenUiModeCamel protocol.GenUiMode       `json:"genuiMode"`
		Turn           uint32                   `json:"turn"`
		Meter          *protocol.ContextMeter   `json:"meter"`
		Messages       []SessionMessage         `json:"messages"`
		CreatedAt      string                   `json:"created_at"`
		CreatedAtCamel string                   `json:"createdAt"`
		UpdatedAt      string                   `json:"updated_at"`
		UpdatedAtCamel string                   `json:"updatedAt"`
	}
	var raw rawSession
	if err := json.Unmarshal(data, &raw); err != nil {
		return err
	}
	id := raw.SessionID
	if id == "" {
		id = raw.SessionIDCamel
	}
	mode := raw.GenUiMode
	if mode == "" {
		mode = raw.GenUiModeCamel
	}
	created := raw.CreatedAt
	if created == "" {
		created = raw.CreatedAtCamel
	}
	updated := raw.UpdatedAt
	if updated == "" {
		updated = raw.UpdatedAtCamel
	}
	*s = SessionInfo{
		SessionID: id,
		Title:     raw.Title,
		Provider:  raw.Provider,
		Cwd:       raw.Cwd,
		GenUiMode: mode,
		Turn:      raw.Turn,
		Meter:     raw.Meter,
		Messages:  raw.Messages,
		CreatedAt: created,
		UpdatedAt: updated,
	}
	return nil
}

// PromptResponse mirrors the JSON payload returned by POST /api/v1/sessions/{id}/prompt.
type PromptResponse struct {
	SessionID  string       `json:"sessionId"`
	Turn       uint32       `json:"turn"`
	StopReason string       `json:"stopReason,omitempty"`
	Response   string       `json:"response,omitempty"`
	Session    *SessionInfo `json:"session,omitempty"`
}

// AssistantReply returns the best available assistant response text from the prompt response
// or the trailing assistant message in the returned session snapshot.
func (r *PromptResponse) AssistantReply() string {
	if r == nil {
		return ""
	}
	if txt := strings.TrimSpace(r.Response); txt != "" {
		return r.Response
	}
	if r.Session != nil {
		for i := len(r.Session.Messages) - 1; i >= 0; i-- {
			msg := r.Session.Messages[i]
			if strings.EqualFold(msg.Role, "assistant") && strings.TrimSpace(msg.Text) != "" {
				return msg.Text
			}
		}
	}
	return ""
}

// WorkspaceChangeFile describes one modified/untracked file returned by GET /api/v1/workspace/changes.
type WorkspaceChangeFile struct {
	Path      string `json:"path"`
	Status    string `json:"status"`
	Additions int    `json:"additions"`
	Deletions int    `json:"deletions"`
}

// WorkspaceChangesResponse mirrors GET /api/v1/workspace/changes.
type WorkspaceChangesResponse struct {
	Cwd       string                `json:"cwd"`
	IsGitRepo bool                  `json:"isGitRepo"`
	Branch    string                `json:"branch"`
	Files     []WorkspaceChangeFile `json:"files"`
}

// UnmarshalJSON accepts both camelCase (`isGitRepo`) and snake_case (`is_git_repo`) payloads.
func (w *WorkspaceChangesResponse) UnmarshalJSON(data []byte) error {
	type rawChanges struct {
		Cwd            string                `json:"cwd"`
		IsGitRepo      *bool                 `json:"isGitRepo"`
		IsGitRepoSnake *bool                 `json:"is_git_repo"`
		Branch         string                `json:"branch"`
		Files          []WorkspaceChangeFile `json:"files"`
	}
	var raw rawChanges
	if err := json.Unmarshal(data, &raw); err != nil {
		return err
	}
	isGit := false
	if raw.IsGitRepo != nil {
		isGit = *raw.IsGitRepo
	} else if raw.IsGitRepoSnake != nil {
		isGit = *raw.IsGitRepoSnake
	}
	*w = WorkspaceChangesResponse{
		Cwd:       raw.Cwd,
		IsGitRepo: isGit,
		Branch:    raw.Branch,
		Files:     raw.Files,
	}
	return nil
}

// ListSessions calls GET /api/v1/sessions to hydrate real daemon sessions and history.
func (c *Client) ListSessions(ctx context.Context) ([]SessionInfo, error) {
	var out struct {
		Sessions []SessionInfo `json:"sessions"`
	}
	if err := c.doJSON(ctx, jsonRequestOpts{
		method: http.MethodGet,
		path:   "/api/v1/sessions",
	}, &out); err != nil {
		return nil, err
	}
	return out.Sessions, nil
}

// CreateSessionWithOptions calls POST /api/v1/sessions with optional genuiMode, provider, and cwd.
func (c *Client) CreateSessionWithOptions(
	ctx context.Context,
	mode protocol.GenUiMode,
	provider protocol.AcpProviderKind,
	cwd string,
) (*SessionInfo, error) {
	req := map[string]any{}
	if mode != "" {
		req["genuiMode"] = mode
	}
	if provider != "" {
		req["provider"] = provider
	}
	if trimmed := strings.TrimSpace(cwd); trimmed != "" {
		req["cwd"] = trimmed
	}
	var out SessionInfo
	if err := c.doJSON(ctx, jsonRequestOpts{
		method: http.MethodPost,
		path:   "/api/v1/sessions",
		body:   req,
	}, &out); err != nil {
		return nil, err
	}
	return &out, nil
}

// SendPromptWithOptions calls POST /api/v1/sessions/{id}/prompt without a short client timeout
// (governed strictly by ctx) and returns the parsed PromptResponse for fallback sync.
func (c *Client) SendPromptWithOptions(
	ctx context.Context,
	sessionID, prompt string,
	mode protocol.GenUiMode,
	provider protocol.AcpProviderKind,
) (*PromptResponse, error) {
	sessionID = strings.TrimSpace(sessionID)
	if sessionID == "" {
		return nil, errors.New("sessionID is required")
	}
	req := map[string]any{
		"prompt": prompt,
	}
	if mode != "" {
		req["genuiMode"] = mode
	}
	if provider != "" {
		req["provider"] = provider
	}
	var out PromptResponse
	path := "/api/v1/sessions/" + url.PathEscape(sessionID) + "/prompt"
	if err := c.doJSON(ctx, jsonRequestOpts{
		method:          http.MethodPost,
		path:            path,
		body:            req,
		maxBytes:        16 << 20,
		noClientTimeout: true,
	}, &out); err != nil {
		return nil, err
	}
	return &out, nil
}

// CancelSession calls POST /api/v1/sessions/{id}/cancel to stop an active turn on the daemon.
// On HTTP 404/405 (older daemon), falls back automatically to Mesh interrupt on the local host.
func (c *Client) CancelSession(ctx context.Context, sessionID string) error {
	sessionID = strings.TrimSpace(sessionID)
	if sessionID == "" {
		return errors.New("sessionID is required")
	}
	path := "/api/v1/sessions/" + url.PathEscape(sessionID) + "/cancel"
	err := c.doJSON(ctx, jsonRequestOpts{
		method: http.MethodPost,
		path:   path,
		body:   map[string]any{},
	}, nil)
	if err != nil && isHTTPNotFoundOrMethodNotAllowed(err) {
		_, mErr := c.ControlMeshSession(ctx, "local", sessionID, protocol.MeshActionInterrupt, nil)
		return mErr
	}
	return err
}

// DeleteSession calls DELETE /api/v1/sessions/{id}.
func (c *Client) DeleteSession(ctx context.Context, sessionID string) error {
	sessionID = strings.TrimSpace(sessionID)
	if sessionID == "" {
		return errors.New("sessionID is required")
	}
	path := "/api/v1/sessions/" + url.PathEscape(sessionID)
	return c.doJSON(ctx, jsonRequestOpts{
		method: http.MethodDelete,
		path:   path,
	}, nil)
}

// GetWorkspaceChanges calls GET /api/v1/workspace/changes?sessionId=...&cwd=...
// Returns (nil, nil) gracefully if the daemon responds with HTTP 404/405.
func (c *Client) GetWorkspaceChanges(ctx context.Context, sessionID, cwd string) (*WorkspaceChangesResponse, error) {
	q := url.Values{}
	if sid := strings.TrimSpace(sessionID); sid != "" {
		q.Set("sessionId", sid)
	}
	if dir := strings.TrimSpace(cwd); dir != "" {
		q.Set("cwd", dir)
	}
	path := "/api/v1/workspace/changes"
	if encoded := q.Encode(); encoded != "" {
		path += "?" + encoded
	}
	var out WorkspaceChangesResponse
	if err := c.doJSON(ctx, jsonRequestOpts{
		method: http.MethodGet,
		path:   path,
	}, &out); err != nil {
		if isHTTPNotFoundOrMethodNotAllowed(err) {
			return nil, nil
		}
		return nil, err
	}
	return &out, nil
}

func isHTTPNotFoundOrMethodNotAllowed(err error) bool {
	if err == nil {
		return false
	}
	msg := err.Error()
	return strings.Contains(msg, "HTTP 404") || strings.Contains(msg, "HTTP 405")
}
