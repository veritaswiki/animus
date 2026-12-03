package daemon

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"net"
	"net/http"
	"net/url"
	"os"
	"runtime"
	"strings"
	"sync"
	"time"

	"github.com/veritaswiki/animus/desktop/internal/channel"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

// TransportMode identifies how the desktop client reaches an Animus daemon or relay.
type TransportMode string

const (
	ModeUDS     TransportMode = "uds"
	ModeHTTP    TransportMode = "http"
	ModeRelay   TransportMode = "relay"
	ModeOffline TransportMode = "offline"
)

// Target describes a selectable harness connection endpoint.
type Target struct {
	ID          string          `json:"id"`
	Name        string          `json:"name"`
	Mode        TransportMode   `json:"mode"`
	Channel     channel.Channel `json:"channel"`
	Address     string          `json:"address"`
	BearerToken string          `json:"-"`
	Description string          `json:"description"`
}

// Canonical wire DTO aliases rooted in internal/protocol (matching crates/animus-protocol/src/daemon_api.rs).
type (
	HealthResponse       = protocol.HealthResponse
	OpsStatusResponse    = protocol.OpsStatusResponse
	RolloverRequest      = protocol.RolloverRequest
	RolloverResponse     = protocol.RolloverResponse
	WidgetActionRequest  = protocol.WidgetActionRequest
	WidgetActionResponse = protocol.WidgetActionResponse
	ApprovalRequest      = protocol.ApprovalDecideRequest
	ApprovalResponse     = protocol.ApprovalRecord
)

// SessionInfo represents a session descriptor returned by /api/v1/sessions.
type SessionInfo struct {
	SessionID string             `json:"session_id"`
	Title     string             `json:"title,omitempty"`
	GenUiMode protocol.GenUiMode `json:"genui_mode"`
	Turn      uint32             `json:"turn,omitempty"`
}

// Client communicates with a channel-isolated local animus-daemon (0600 UDS or localhost HTTP+SSE)
// or a remote daemon / app.animus.wiki A2A Relay.
type Client struct {
	mu          sync.RWMutex
	spec        channel.Spec
	mode        TransportMode
	baseURL     string
	bearerToken string
	httpClient  *http.Client
	sseClient   *http.Client
}

// NewClient creates a client configured for spec; call AutoDiscover to probe UDS -> HTTP.
func NewClient(spec channel.Spec) *Client {
	return &Client{
		spec:       spec,
		mode:       ModeOffline,
		baseURL:    "http://" + spec.HTTPBindAddr,
		httpClient: &http.Client{Timeout: 8 * time.Second},
		sseClient:  &http.Client{},
	}
}

// Spec returns the client's immutable channel isolation specification.
func (c *Client) Spec() channel.Spec {
	c.mu.RLock()
	defer c.mu.RUnlock()
	return c.spec
}

// Mode returns the currently active transport mode.
func (c *Client) Mode() TransportMode {
	c.mu.RLock()
	defer c.mu.RUnlock()
	return c.mode
}

// Endpoint returns a display string for the active transport endpoint.
func (c *Client) Endpoint() string {
	c.mu.RLock()
	defer c.mu.RUnlock()
	switch c.mode {
	case ModeUDS:
		return "unix://" + c.spec.UDSSocketPath
	case ModeHTTP, ModeRelay:
		return c.baseURL
	default:
		return "offline (" + c.spec.HTTPBindAddr + ")"
	}
}

// UseUDS configures the client to dial the channel-isolated Unix Domain Socket.
// On Unix systems it refuses group/other-accessible sockets (requiring 0600 or stricter).
func (c *Client) UseUDS(socketPath string) error {
	if socketPath == "" {
		socketPath = c.spec.UDSSocketPath
	}
	info, err := os.Stat(socketPath)
	if err != nil {
		return fmt.Errorf("stat uds socket %q: %w", socketPath, err)
	}
	if info.Mode()&os.ModeSocket == 0 {
		return fmt.Errorf("path %q is not a unix socket", socketPath)
	}
	if runtime.GOOS != "windows" && info.Mode().Perm()&0o077 != 0 {
		return fmt.Errorf("refusing insecure UDS socket %q with mode %04o (require 0600)", socketPath, info.Mode().Perm())
	}

	dialer := &net.Dialer{Timeout: 3 * time.Second}
	mkTransport := func() *http.Transport {
		return &http.Transport{
			DialContext: func(ctx context.Context, _, _ string) (net.Conn, error) {
				return dialer.DialContext(ctx, "unix", socketPath)
			},
		}
	}

	c.mu.Lock()
	oldHTTP, oldSSE := c.httpClient, c.sseClient
	c.mode = ModeUDS
	c.baseURL = "http://animus-daemon.local"
	c.bearerToken = ""
	c.httpClient = &http.Client{Transport: mkTransport(), Timeout: 8 * time.Second}
	c.sseClient = &http.Client{Transport: mkTransport()}
	c.mu.Unlock()
	closeIdle(oldHTTP, oldSSE)
	return nil
}

// UseHTTP configures the client to connect to an HTTP+SSE daemon or A2A Relay endpoint.
func (c *Client) UseHTTP(baseURL string, mode TransportMode, bearerToken string) {
	trimmed := strings.TrimRight(strings.TrimSpace(baseURL), "/")
	if trimmed == "" {
		trimmed = "http://" + c.Spec().HTTPBindAddr
	}
	if mode != ModeRelay {
		mode = ModeHTTP
	}

	c.mu.Lock()
	oldHTTP, oldSSE := c.httpClient, c.sseClient
	c.mode = mode
	c.baseURL = trimmed
	c.bearerToken = strings.TrimSpace(bearerToken)
	c.httpClient = &http.Client{Timeout: 10 * time.Second}
	c.sseClient = &http.Client{}
	c.mu.Unlock()
	closeIdle(oldHTTP, oldSSE)
}

func closeIdle(clients ...*http.Client) {
	for _, cl := range clients {
		if cl != nil {
			cl.CloseIdleConnections()
		}
	}
}

// SetOffline resets the client to offline fallback state.
func (c *Client) SetOffline() {
	c.mu.Lock()
	c.mode = ModeOffline
	c.mu.Unlock()
}

// AutoDiscover probes local channel-isolated UDS first, then localhost HTTP bind port.
// Returns the discovered TransportMode and HealthResponse (or ModeOffline when daemon is not running).
func (c *Client) AutoDiscover(ctx context.Context) (TransportMode, *HealthResponse, error) {
	// 1. Try local 0600 UDS for this channel only.
	if err := c.UseUDS(c.spec.UDSSocketPath); err == nil {
		health, hErr := c.Health(ctx)
		if hErr == nil {
			if health.Channel != "" && health.Channel != c.spec.Channel {
				c.SetOffline()
				return ModeOffline, nil, fmt.Errorf("channel mismatch on UDS: expected %q, daemon reported %q", c.spec.Channel, health.Channel)
			}
			return ModeUDS, health, nil
		}
	}

	// 2. Fallback to channel-isolated localhost HTTP port (17421 dev / 17420 stable).
	c.UseHTTP("http://"+c.spec.HTTPBindAddr, ModeHTTP, "")
	health, err := c.Health(ctx)
	if err == nil {
		if health.Channel != "" && health.Channel != c.spec.Channel {
			c.SetOffline()
			return ModeOffline, nil, fmt.Errorf("channel mismatch on HTTP: expected %q, daemon reported %q", c.spec.Channel, health.Channel)
		}
		return ModeHTTP, health, nil
	}

	c.SetOffline()
	return ModeOffline, nil, err
}

func (c *Client) snapshotHTTP() (*http.Client, *http.Client, string, string, TransportMode) {
	c.mu.RLock()
	defer c.mu.RUnlock()
	return c.httpClient, c.sseClient, c.baseURL, c.bearerToken, c.mode
}

func (c *Client) doJSON(ctx context.Context, method, path string, reqBody any, respOut any) error {
	hc, _, baseURL, token, mode := c.snapshotHTTP()
	if mode == ModeOffline {
		return errors.New("daemon client is offline")
	}

	var bodyReader io.Reader
	if reqBody != nil {
		raw, err := json.Marshal(reqBody)
		if err != nil {
			return fmt.Errorf("marshal request: %w", err)
		}
		bodyReader = bytes.NewReader(raw)
	}

	req, err := http.NewRequestWithContext(ctx, method, baseURL+path, bodyReader)
	if err != nil {
		return err
	}
	if reqBody != nil {
		req.Header.Set("Content-Type", "application/json")
	}
	req.Header.Set("Accept", "application/json")
	if token != "" {
		req.Header.Set("Authorization", "Bearer "+token)
	}

	resp, err := hc.Do(req)
	if err != nil {
		return err
	}
	defer resp.Body.Close()

	rawResp, err := io.ReadAll(io.LimitReader(resp.Body, 4<<20))
	if err != nil {
		return err
	}
	if resp.StatusCode < 200 || resp.StatusCode >= 300 {
		msg := strings.TrimSpace(string(rawResp))
		if len(msg) > 240 {
			msg = msg[:240]
		}
		return fmt.Errorf("daemon %s %s returned HTTP %d: %s", method, path, resp.StatusCode, msg)
	}
	if respOut != nil && len(bytes.TrimSpace(rawResp)) > 0 {
		if err := json.Unmarshal(rawResp, respOut); err != nil {
			return fmt.Errorf("decode %s %s response: %w", method, path, err)
		}
	}
	return nil
}

// Health calls GET /api/v1/health.
func (c *Client) Health(ctx context.Context) (*HealthResponse, error) {
	var out HealthResponse
	if err := c.doJSON(ctx, http.MethodGet, "/api/v1/health", nil, &out); err != nil {
		return nil, err
	}
	return &out, nil
}

// OpsStatus calls GET /api/v1/ops/status.
func (c *Client) OpsStatus(ctx context.Context) (*OpsStatusResponse, error) {
	var out OpsStatusResponse
	if err := c.doJSON(ctx, http.MethodGet, "/api/v1/ops/status", nil, &out); err != nil {
		return nil, err
	}
	return &out, nil
}

// CreateSession calls POST /api/v1/sessions.
func (c *Client) CreateSession(ctx context.Context, mode protocol.GenUiMode) (*SessionInfo, error) {
	var out SessionInfo
	req := map[string]any{"genui_mode": mode}
	if err := c.doJSON(ctx, http.MethodPost, "/api/v1/sessions", req, &out); err != nil {
		return nil, err
	}
	return &out, nil
}

// SendPrompt submits a user message to POST /api/v1/sessions/{sessionID}/prompt.
func (c *Client) SendPrompt(ctx context.Context, sessionID, text string, mode protocol.GenUiMode) error {
	req := map[string]any{
		"prompt":     text,
		"genui_mode": mode,
	}
	return c.doJSON(ctx, http.MethodPost, "/api/v1/sessions/"+sessionID+"/prompt", req, nil)
}

// SetGenUiMode updates the active session's Always-On Generative UI mode.
func (c *Client) SetGenUiMode(ctx context.Context, sessionID string, mode protocol.GenUiMode) error {
	req := map[string]any{"genui_mode": mode}
	return c.doJSON(ctx, http.MethodPost, "/api/v1/sessions/"+sessionID+"/genui-mode", req, nil)
}

// TriggerRollover requests FreeHand-style Context Rollover on POST /api/v1/sessions/{sessionID}/rollover.
func (c *Client) TriggerRollover(ctx context.Context, sessionID string) (*RolloverResponse, error) {
	var out RolloverResponse
	if err := c.doJSON(ctx, http.MethodPost, "/api/v1/sessions/"+sessionID+"/rollover", map[string]any{}, &out); err != nil {
		return nil, err
	}
	return &out, nil
}

// ListApprovals calls GET /api/v1/approvals to retrieve active ApprovalChallenges (real approvalId, diffSha256, nonce).
func (c *Client) ListApprovals(ctx context.Context) ([]ApprovalResponse, error) {
	var out struct {
		Approvals []ApprovalResponse `json:"approvals"`
	}
	if err := c.doJSON(ctx, http.MethodGet, "/api/v1/approvals", nil, &out); err != nil {
		return nil, err
	}
	return out.Approvals, nil
}

// SubmitApproval sends an approve/reject verdict to POST /api/v1/approvals/{id}/decide.
func (c *Client) SubmitApproval(ctx context.Context, req ApprovalRequest) (*ApprovalResponse, error) {
	approvalID := strings.TrimSpace(req.ApprovalID)
	if approvalID == "" {
		return nil, errors.New("approval ID is required")
	}
	var out ApprovalResponse
	path := "/api/v1/approvals/" + approvalID + "/decide"
	if err := c.doJSON(ctx, http.MethodPost, path, req, &out); err != nil {
		return nil, err
	}
	return &out, nil
}

// SubmitWidgetAction forwards a Tier 2 untrusted widget interaction back to the daemon
// using the canonical camelCase `actionId` wire field matching contracts/golden/daemon-api.json.
func (c *Client) SubmitWidgetAction(ctx context.Context, artifactID, actionID string, payload json.RawMessage) (*WidgetActionResponse, error) {
	if strings.TrimSpace(actionID) == "" {
		actionID = extractWidgetActionID(payload)
	}
	req := WidgetActionRequest{
		ActionID: actionID,
		Payload:  payload,
	}
	var out WidgetActionResponse
	if err := c.doJSON(ctx, http.MethodPost, "/api/v1/artifacts/"+artifactID+"/action", req, &out); err != nil {
		return nil, err
	}
	return &out, nil
}

func extractWidgetActionID(payload json.RawMessage) string {
	var probe struct {
		ActionID      string `json:"actionId"`
		ActionIDSnake string `json:"action_id"`
		Cmd           string `json:"cmd"`
	}
	if err := json.Unmarshal(payload, &probe); err == nil {
		if v := strings.TrimSpace(probe.ActionID); v != "" {
			return v
		}
		if v := strings.TrimSpace(probe.ActionIDSnake); v != "" {
			return v
		}
		if v := strings.TrimSpace(probe.Cmd); v != "" {
			return v
		}
	}
	return "widget_action"
}

// FetchAgentCard retrieves /.well-known/agent-card.json from baseURL (or the active daemon if empty).
func (c *Client) FetchAgentCard(ctx context.Context, baseURL string) (*protocol.AgentCard, error) {
	hc, _, currentBase, token, mode := c.snapshotHTTP()
	target := strings.TrimRight(strings.TrimSpace(baseURL), "/")
	if target == "" {
		if mode == ModeOffline {
			return nil, errors.New("daemon client is offline")
		}
		target = currentBase
	}

	req, err := http.NewRequestWithContext(ctx, http.MethodGet, target+protocol.AgentCardWellKnownPath, nil)
	if err != nil {
		return nil, err
	}
	req.Header.Set("Accept", "application/json")
	req.Header.Set(protocol.A2AHeaderVersion, protocol.A2AWireVersion)
	if token != "" {
		req.Header.Set("Authorization", "Bearer "+token)
	}

	resp, err := hc.Do(req)
	if err != nil {
		return nil, err
	}
	defer resp.Body.Close()
	if resp.StatusCode < 200 || resp.StatusCode >= 300 {
		return nil, fmt.Errorf("agent-card fetch returned HTTP %d", resp.StatusCode)
	}
	var card protocol.AgentCard
	if err := json.NewDecoder(io.LimitReader(resp.Body, 2<<20)).Decode(&card); err != nil {
		return nil, fmt.Errorf("decode AgentCard: %w", err)
	}
	return &card, nil
}

// SendA2AMessage dispatches a strict Google A2A v1.0.1 JSON-RPC 2.0 `SendMessage` request
// (PascalCase method, A2A-Version: 1.0, flat Part without kind) to a local daemon or relay harness.
// Local UDS/HTTP targets always POST to `{baseURL}/a2a`; only ModeRelay appends `/{targetHarnessID}`.
func (c *Client) SendA2AMessage(ctx context.Context, endpoint, targetHarnessID, promptText string, extensions []string) (*protocol.Task, error) {
	hc, _, currentBase, token, mode := c.snapshotHTTP()
	rawURL := strings.TrimRight(strings.TrimSpace(endpoint), "/")
	if rawURL == "" {
		if mode == ModeOffline {
			return nil, errors.New("daemon client is offline")
		}
		rawURL = currentBase
	}
	targetURL := resolveA2AEndpoint(rawURL, mode, targetHarnessID)

	msgID := fmt.Sprintf("msg-%d", time.Now().UnixNano())
	params := protocol.SendMessageRequest{
		Message: protocol.Message{
			MessageID:  msgID,
			Role:       protocol.RoleUser,
			Parts:      []protocol.Part{protocol.TextPart(promptText)},
			Extensions: extensions,
		},
	}
	if targetHarnessID != "" {
		params.Tenant = &targetHarnessID
	}

	rpcReq := protocol.JSONRPCRequest{
		JSONRPC: protocol.JSONRPCVersion,
		ID:      msgID,
		Method:  protocol.MethodSendMessage,
		Params:  params,
	}
	rawBody, err := json.Marshal(rpcReq)
	if err != nil {
		return nil, err
	}

	req, err := http.NewRequestWithContext(ctx, http.MethodPost, targetURL, bytes.NewReader(rawBody))
	if err != nil {
		return nil, err
	}
	req.Header.Set("Content-Type", "application/json")
	req.Header.Set("Accept", "application/json")
	req.Header.Set(protocol.A2AHeaderVersion, protocol.A2AWireVersion)
	if len(extensions) > 0 {
		req.Header.Set(protocol.A2AHeaderExtensions, strings.Join(extensions, ", "))
	}
	if token != "" {
		req.Header.Set("Authorization", "Bearer "+token)
	}

	resp, err := hc.Do(req)
	if err != nil {
		return nil, err
	}
	defer resp.Body.Close()
	if resp.StatusCode < 200 || resp.StatusCode >= 300 {
		raw, _ := io.ReadAll(io.LimitReader(resp.Body, 4096))
		return nil, fmt.Errorf("A2A SendMessage HTTP %d: %s", resp.StatusCode, strings.TrimSpace(string(raw)))
	}

	var rpcResp protocol.JSONRPCResponse
	if err := json.NewDecoder(io.LimitReader(resp.Body, 4<<20)).Decode(&rpcResp); err != nil {
		return nil, fmt.Errorf("decode A2A JSON-RPC response: %w", err)
	}
	if rpcResp.Error != nil {
		return nil, fmt.Errorf("A2A JSON-RPC error %d: %s", rpcResp.Error.Code, rpcResp.Error.Message)
	}

	// SendMessageResponse in A2A v1.0.1 is oneof {"task": ...} or {"message": ...}.
	var envelope struct {
		Task    *protocol.Task    `json:"task"`
		Message *protocol.Message `json:"message"`
	}
	if err := json.Unmarshal(rpcResp.Result, &envelope); err == nil && envelope.Task != nil {
		return envelope.Task, nil
	}
	var directTask protocol.Task
	if err := json.Unmarshal(rpcResp.Result, &directTask); err == nil && directTask.ID != "" {
		return &directTask, nil
	}
	return &protocol.Task{
		ID: msgID,
		Status: protocol.TaskStatus{
			State:   protocol.TaskStateCompleted,
			Message: envelope.Message,
		},
	}, nil
}

// SubscribeEvents streams Server-Sent Events from GET /api/v1/events (over UDS or HTTP/HTTPS)
// and invokes onEvent for each decoded protocol.DaemonStreamEvent.
// Callers must marshal UI mutations onto the main thread using win.Update(func()).
func (c *Client) SubscribeEvents(ctx context.Context, onEvent func(protocol.DaemonStreamEvent)) error {
	_, sseClient, baseURL, token, mode := c.snapshotHTTP()
	if mode == ModeOffline {
		return errors.New("daemon client is offline")
	}

	req, err := http.NewRequestWithContext(ctx, http.MethodGet, baseURL+"/api/v1/events", nil)
	if err != nil {
		return err
	}
	req.Header.Set("Accept", "text/event-stream")
	req.Header.Set("Cache-Control", "no-cache")
	if token != "" {
		req.Header.Set("Authorization", "Bearer "+token)
	}

	resp, err := sseClient.Do(req)
	if err != nil {
		return err
	}
	defer resp.Body.Close()

	if resp.StatusCode != http.StatusOK {
		return fmt.Errorf("SSE /api/v1/events returned HTTP %d", resp.StatusCode)
	}
	return ParseSSEStream(resp.Body, onEvent)
}

// ParseSSEStream reads a standard text/event-stream body and emits decoded DaemonStreamEvents.
func ParseSSEStream(r io.Reader, onEvent func(protocol.DaemonStreamEvent)) error {
	scanner := bufio.NewScanner(r)
	// Allow large GenUI cards / diffs up to 2 MiB per SSE line.
	scanner.Buffer(make([]byte, 64*1024), 2*1024*1024)

	var (
		eventName string
		dataLines []string
	)

	flush := func() {
		if len(dataLines) == 0 {
			eventName = ""
			return
		}
		payload := strings.Join(dataLines, "\n")
		dataLines = dataLines[:0]

		var ev protocol.DaemonStreamEvent
		if err := json.Unmarshal([]byte(payload), &ev); err != nil {
			slog.Warn("ignoring malformed SSE DaemonStreamEvent frame", "err", err)
		} else {
			if ev.Event == "" && eventName != "" {
				ev.Event = protocol.DaemonStreamEventType(eventName)
			}
			if ev.Event != "" && onEvent != nil {
				onEvent(ev)
			}
		}
		eventName = ""
	}

	for scanner.Scan() {
		line := scanner.Text()
		if line == "" {
			flush()
			continue
		}
		if strings.HasPrefix(line, ":") {
			continue // SSE heartbeat comment
		}
		if after, ok := strings.CutPrefix(line, "event:"); ok {
			eventName = strings.TrimSpace(after)
		} else if after, ok := strings.CutPrefix(line, "data:"); ok {
			dataLines = append(dataLines, strings.TrimPrefix(after, " "))
		}
	}
	flush()
	return scanner.Err()
}

func resolveA2AEndpoint(base string, mode TransportMode, targetHarnessID string) string {
	target := strings.TrimSpace(targetHarnessID)
	parsed, err := url.Parse(base)
	if err != nil {
		if !strings.Contains(base, "/a2a") {
			if mode == ModeRelay && target != "" {
				return base + "/a2a/" + target
			}
			return base + "/a2a"
		}
		return base
	}
	path := strings.TrimRight(parsed.Path, "/")
	switch {
	case path == "/a2a":
		if mode == ModeRelay && target != "" {
			parsed.Path = "/a2a/" + target
		}
	case strings.HasPrefix(path, "/a2a/"):
		// Caller provided an explicit tenant path.
	default:
		if mode == ModeRelay && target != "" {
			parsed.Path = path + "/a2a/" + target
		} else {
			parsed.Path = path + "/a2a"
		}
	}
	return parsed.String()
}
