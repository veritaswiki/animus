package daemon

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/url"
	"os"
	"path/filepath"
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

func buildUDSClients(socketPath string) (*http.Client, *http.Client, error) {
	info, err := os.Stat(socketPath)
	if err != nil {
		return nil, nil, fmt.Errorf("stat uds socket %q: %w", socketPath, err)
	}
	if info.Mode()&os.ModeSocket == 0 {
		return nil, nil, fmt.Errorf("path %q is not a unix socket", socketPath)
	}
	if runtime.GOOS != "windows" && info.Mode().Perm()&0o077 != 0 {
		return nil, nil, fmt.Errorf("refusing insecure UDS socket %q with mode %04o (require 0600)", socketPath, info.Mode().Perm())
	}

	dialer := &net.Dialer{Timeout: 3 * time.Second}
	mkTransport := func() *http.Transport {
		return &http.Transport{
			DialContext: func(ctx context.Context, _, _ string) (net.Conn, error) {
				return dialer.DialContext(ctx, "unix", socketPath)
			},
		}
	}
	return &http.Client{Transport: mkTransport(), Timeout: 8 * time.Second},
		&http.Client{Transport: mkTransport()},
		nil
}

func (c *Client) commitTransport(mode TransportMode, baseURL, bearerToken string, hc, sc *http.Client) {
	c.mu.Lock()
	oldHTTP, oldSSE := c.httpClient, c.sseClient
	c.mode = mode
	c.baseURL = baseURL
	c.bearerToken = bearerToken
	c.httpClient = hc
	c.sseClient = sc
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

// UseUDS configures the client to dial the channel-isolated Unix Domain Socket.
// On Unix systems it refuses group/other-accessible sockets (requiring 0600 or stricter).
func (c *Client) UseUDS(socketPath string) error {
	if socketPath == "" {
		socketPath = c.Spec().UDSSocketPath
	}
	hc, sc, err := buildUDSClients(socketPath)
	if err != nil {
		return err
	}
	c.commitTransport(ModeUDS, "http://animus-daemon.local", "", hc, sc)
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
	c.commitTransport(
		mode,
		trimmed,
		strings.TrimSpace(bearerToken),
		&http.Client{Timeout: 10 * time.Second},
		&http.Client{},
	)
}

// SetOffline resets the client to offline fallback state.
func (c *Client) SetOffline() {
	c.mu.Lock()
	c.mode = ModeOffline
	c.mu.Unlock()
}

// AutoDiscover probes local channel-isolated UDS first, then localhost HTTP bind port.
// Candidate transports are verified atomically before updating Client.mode so concurrent
// callers never observe unverified intermediate states.
func (c *Client) AutoDiscover(ctx context.Context) (TransportMode, *HealthResponse, error) {
	spec := c.Spec()

	// 1. Try local 0600 UDS for this channel only.
	if hc, sc, err := buildUDSClients(spec.UDSSocketPath); err == nil {
		health, hErr := c.probeCandidate(ctx, "UDS", ModeUDS, "http://animus-daemon.local", hc, sc)
		if hErr == nil {
			return ModeUDS, health, nil
		}
		if errors.Is(hErr, errChannelMismatch) {
			c.SetOffline()
			return ModeOffline, nil, hErr
		}
	}

	// 2. Fallback to channel-isolated localhost HTTP port (17421 dev / 17420 stable).
	httpBase := "http://" + spec.HTTPBindAddr
	hc := &http.Client{Timeout: 10 * time.Second}
	sc := &http.Client{}
	health, err := c.probeCandidate(ctx, "HTTP", ModeHTTP, httpBase, hc, sc)
	if err == nil {
		return ModeHTTP, health, nil
	}

	c.SetOffline()
	return ModeOffline, nil, err
}

var errChannelMismatch = errors.New("daemon channel mismatch")

// DaemonTokenPath returns the canonical per-boot bearer token path `<profile>/run/daemon.token`.
func DaemonTokenPath(spec channel.Spec) string {
	return filepath.Join(spec.RunDir, "daemon.token")
}

// ReadDaemonToken reads and trims the optional per-boot bearer token from `<profile>/run/daemon.token`.
// Missing or unreadable files silently return "" for full backwards compatibility.
func ReadDaemonToken(spec channel.Spec) string {
	if strings.TrimSpace(spec.RunDir) == "" {
		return ""
	}
	raw, err := os.ReadFile(DaemonTokenPath(spec))
	if err != nil {
		return ""
	}
	return strings.TrimSpace(string(raw))
}

// effectiveBearerToken returns an explicit token if configured, or lazily reads `<profile>/run/daemon.token`
// for local UDS/HTTP transports. Local daemon tokens are NEVER sent to remote ModeRelay endpoints.
func (c *Client) effectiveBearerToken(mode TransportMode, configured string) string {
	if tok := strings.TrimSpace(configured); tok != "" {
		return tok
	}
	if mode == ModeUDS || mode == ModeHTTP {
		return ReadDaemonToken(c.Spec())
	}
	return ""
}

func (c *Client) probeCandidate(
	ctx context.Context,
	label string,
	mode TransportMode,
	baseURL string,
	hc, sc *http.Client,
) (*HealthResponse, error) {
	var health HealthResponse
	tok := c.effectiveBearerToken(mode, "")
	if err := executeJSONRequest(ctx, hc, http.MethodGet, baseURL+"/api/v1/health", tok, nil, nil, 4<<20, "daemon GET /api/v1/health", &health); err != nil {
		closeIdle(hc, sc)
		return nil, err
	}
	if err := verifyChannelHealth(c.Spec().Channel, label, &health); err != nil {
		closeIdle(hc, sc)
		return nil, err
	}
	c.commitTransport(mode, baseURL, "", hc, sc)
	return &health, nil
}

func verifyChannelHealth(expected channel.Channel, transportLabel string, health *HealthResponse) error {
	if health != nil && health.Channel != "" && health.Channel != expected {
		return fmt.Errorf("%w on %s: expected %q, daemon reported %q", errChannelMismatch, transportLabel, expected, health.Channel)
	}
	return nil
}

func (c *Client) snapshotHTTP() (*http.Client, *http.Client, string, string, TransportMode) {
	c.mu.RLock()
	defer c.mu.RUnlock()
	return c.httpClient, c.sseClient, c.baseURL, c.bearerToken, c.mode
}

type jsonRequestOpts struct {
	method          string
	fullURL         string // if non-empty, dials fullURL directly (allowing offline check bypass only when explicit)
	path            string // appended to client baseURL when fullURL == ""
	headers         map[string]string
	body            any
	maxBytes        int64
	errPrefix       string
	noClientTimeout bool // use transport client without 8-10s timeout (ctx governs deadline)
}

// doJSON is the single canonical JSON HTTP/Auth/Error/Decode helper used by all daemon and A2A calls.
func (c *Client) doJSON(ctx context.Context, opts jsonRequestOpts, respOut any) error {
	hc, sc, baseURL, token, mode := c.snapshotHTTP()
	if opts.noClientTimeout && sc != nil {
		hc = sc
	}
	targetURL := strings.TrimSpace(opts.fullURL)
	if targetURL == "" {
		if mode == ModeOffline {
			return errors.New("daemon client is offline")
		}
		targetURL = baseURL + opts.path
		token = c.effectiveBearerToken(mode, token)
	} else {
		// Never leak local daemon.token or route external fullURLs over the local UDS socket.
		isSameBase := baseURL != "" && strings.HasPrefix(targetURL, baseURL)
		if isSameBase {
			token = c.effectiveBearerToken(mode, token)
		} else {
			if mode != ModeRelay {
				token = ""
			}
			if mode == ModeUDS {
				hc = &http.Client{Timeout: 10 * time.Second}
			}
		}
	}
	maxBytes := opts.maxBytes
	if maxBytes <= 0 {
		maxBytes = 4 << 20
	}
	prefix := opts.errPrefix
	if prefix == "" {
		prefix = fmt.Sprintf("daemon %s %s", opts.method, opts.path)
	}
	return executeJSONRequest(ctx, hc, opts.method, targetURL, token, opts.headers, opts.body, maxBytes, prefix, respOut)
}

func executeJSONRequest(
	ctx context.Context,
	hc *http.Client,
	method, targetURL, bearerToken string,
	extraHeaders map[string]string,
	reqBody any,
	maxBytes int64,
	errPrefix string,
	respOut any,
) error {
	var bodyReader io.Reader
	if reqBody != nil {
		raw, err := json.Marshal(reqBody)
		if err != nil {
			return fmt.Errorf("marshal request: %w", err)
		}
		bodyReader = bytes.NewReader(raw)
	}

	req, err := http.NewRequestWithContext(ctx, method, targetURL, bodyReader)
	if err != nil {
		return err
	}
	if reqBody != nil {
		req.Header.Set("Content-Type", "application/json")
	}
	req.Header.Set("Accept", "application/json")
	if bearerToken != "" {
		req.Header.Set("Authorization", "Bearer "+bearerToken)
	}
	for k, v := range extraHeaders {
		req.Header.Set(k, v)
	}

	resp, err := hc.Do(req)
	if err != nil {
		return err
	}
	defer resp.Body.Close()

	rawResp, err := io.ReadAll(io.LimitReader(resp.Body, maxBytes))
	if err != nil {
		return err
	}
	if resp.StatusCode < 200 || resp.StatusCode >= 300 {
		msg := strings.TrimSpace(string(rawResp))
		if len(msg) > 240 {
			msg = msg[:240]
		}
		return fmt.Errorf("%s returned HTTP %d: %s", errPrefix, resp.StatusCode, msg)
	}
	if respOut != nil && len(bytes.TrimSpace(rawResp)) > 0 {
		if err := json.Unmarshal(rawResp, respOut); err != nil {
			return fmt.Errorf("decode %s response: %w", errPrefix, err)
		}
	}
	return nil
}

// Health calls GET /api/v1/health.
func (c *Client) Health(ctx context.Context) (*HealthResponse, error) {
	var out HealthResponse
	if err := c.doJSON(ctx, jsonRequestOpts{method: http.MethodGet, path: "/api/v1/health"}, &out); err != nil {
		return nil, err
	}
	return &out, nil
}

// OpsStatus calls GET /api/v1/ops/status.
func (c *Client) OpsStatus(ctx context.Context) (*OpsStatusResponse, error) {
	var out OpsStatusResponse
	if err := c.doJSON(ctx, jsonRequestOpts{method: http.MethodGet, path: "/api/v1/ops/status"}, &out); err != nil {
		return nil, err
	}
	return &out, nil
}

// CreateSession calls POST /api/v1/sessions.
func (c *Client) CreateSession(ctx context.Context, mode protocol.GenUiMode) (*SessionInfo, error) {
	return c.CreateSessionWithOptions(ctx, mode, "", "")
}

// SendPrompt submits a user message to POST /api/v1/sessions/{sessionID}/prompt.
func (c *Client) SendPrompt(ctx context.Context, sessionID, text string, mode protocol.GenUiMode) error {
	_, err := c.SendPromptWithOptions(ctx, sessionID, text, mode, "")
	return err
}

// SetGenUiMode updates the active session's Always-On Generative UI mode.
func (c *Client) SetGenUiMode(ctx context.Context, sessionID string, mode protocol.GenUiMode) error {
	cleanID := strings.TrimSpace(sessionID)
	if cleanID == "" {
		return errors.New("session ID is required")
	}
	req := map[string]any{"genui_mode": mode}
	return c.doJSON(ctx, jsonRequestOpts{method: http.MethodPost, path: "/api/v1/sessions/" + url.PathEscape(cleanID) + "/genui-mode", body: req}, nil)
}

// TriggerRollover requests FreeHand-style Context Rollover on POST /api/v1/sessions/{sessionID}/rollover.
func (c *Client) TriggerRollover(ctx context.Context, sessionID string) (*RolloverResponse, error) {
	cleanID := strings.TrimSpace(sessionID)
	if cleanID == "" {
		return nil, errors.New("session ID is required")
	}
	var out RolloverResponse
	if err := c.doJSON(ctx, jsonRequestOpts{method: http.MethodPost, path: "/api/v1/sessions/" + url.PathEscape(cleanID) + "/rollover", body: RolloverRequest{}}, &out); err != nil {
		return nil, err
	}
	return &out, nil
}

// ListApprovals calls GET /api/v1/approvals to retrieve active ApprovalChallenges (real approvalId, diffSha256, nonce).
func (c *Client) ListApprovals(ctx context.Context) ([]ApprovalResponse, error) {
	var out struct {
		Approvals []ApprovalResponse `json:"approvals"`
	}
	if err := c.doJSON(ctx, jsonRequestOpts{method: http.MethodGet, path: "/api/v1/approvals"}, &out); err != nil {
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
	path := "/api/v1/approvals/" + url.PathEscape(approvalID) + "/decide"
	if err := c.doJSON(ctx, jsonRequestOpts{method: http.MethodPost, path: path, body: req}, &out); err != nil {
		return nil, err
	}
	return &out, nil
}

// SubmitWidgetAction forwards a Tier 2 untrusted widget interaction back to the daemon
// using the canonical camelCase `actionId` wire field matching contracts/golden/daemon-api.json.
func (c *Client) SubmitWidgetAction(ctx context.Context, artifactID, actionID string, payload json.RawMessage) (*WidgetActionResponse, error) {
	cleanArtifactID := strings.TrimSpace(artifactID)
	if cleanArtifactID == "" {
		return nil, errors.New("artifact ID is required")
	}
	if strings.TrimSpace(actionID) == "" {
		actionID = extractWidgetActionID(payload)
	}
	req := WidgetActionRequest{
		ActionID: actionID,
		Payload:  payload,
	}
	var out WidgetActionResponse
	if err := c.doJSON(ctx, jsonRequestOpts{method: http.MethodPost, path: "/api/v1/artifacts/" + url.PathEscape(cleanArtifactID) + "/action", body: req}, &out); err != nil {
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
		for _, cand := range []string{probe.ActionID, probe.ActionIDSnake, probe.Cmd} {
			if v := strings.TrimSpace(cand); v != "" {
				return v
			}
		}
	}
	return "widget_action"
}

// FetchAgentCard retrieves /.well-known/agent-card.json from baseURL (or the active daemon if empty).
func (c *Client) FetchAgentCard(ctx context.Context, baseURL string) (*protocol.AgentCard, error) {
	target := strings.TrimRight(strings.TrimSpace(baseURL), "/")
	opts := jsonRequestOpts{
		method:    http.MethodGet,
		path:      protocol.AgentCardWellKnownPath,
		headers:   map[string]string{protocol.A2AHeaderVersion: protocol.A2AWireVersion},
		maxBytes:  2 << 20,
		errPrefix: "agent-card fetch",
	}
	if target != "" {
		opts.fullURL = target + protocol.AgentCardWellKnownPath
	}
	var card protocol.AgentCard
	if err := c.doJSON(ctx, opts, &card); err != nil {
		return nil, err
	}
	return &card, nil
}

// SendA2AMessage dispatches a strict Google A2A v1.0.1 JSON-RPC 2.0 `SendMessage` request
// (PascalCase method, A2A-Version: 1.0, flat Part without kind) to a local daemon or relay harness.
// Local UDS/HTTP targets always POST to `{baseURL}/a2a`; only ModeRelay appends `/{targetHarnessID}`.
func (c *Client) SendA2AMessage(ctx context.Context, endpoint, targetHarnessID, promptText string, extensions []string) (*protocol.Task, error) {
	_, _, currentBase, _, mode := c.snapshotHTTP()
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

	headers := map[string]string{
		protocol.A2AHeaderVersion: protocol.A2AWireVersion,
	}
	if len(extensions) > 0 {
		headers[protocol.A2AHeaderExtensions] = strings.Join(extensions, ", ")
	}

	var rpcResp protocol.JSONRPCResponse
	if err := c.doJSON(ctx, jsonRequestOpts{
		method:    http.MethodPost,
		fullURL:   targetURL,
		headers:   headers,
		body:      rpcReq,
		errPrefix: "A2A SendMessage",
	}, &rpcResp); err != nil {
		return nil, err
	}
	if rpcResp.Error != nil {
		return nil, fmt.Errorf("A2A JSON-RPC error %d: %s", rpcResp.Error.Code, rpcResp.Error.Message)
	}

	// SendMessageResponse in A2A v1.0.1 is oneof {"task": ...} or {"message": ...}.
	var envelope protocol.SendMessageResponse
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
