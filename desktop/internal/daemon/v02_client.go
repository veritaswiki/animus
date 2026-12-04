package daemon

import (
	"context"
	"errors"
	"fmt"
	"net/http"
	"net/url"
	"strconv"
	"strings"

	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

// Canonical v0.2.0 Mesh, AI Memory, Self-Improve & Hot-Reload wire DTO aliases rooted in internal/protocol.
type (
	AcpProviderKind           = protocol.AcpProviderKind
	AcpProviderCapabilities   = protocol.AcpProviderCapabilities
	MeshAgentStatus           = protocol.MeshAgentStatus
	MeshTransportKind         = protocol.MeshTransportKind
	MeshControlAction         = protocol.MeshControlAction
	MeshDispatchStatus        = protocol.MeshDispatchStatus
	MeshAgentDescriptor       = protocol.MeshAgentDescriptor
	MeshHostSummary           = protocol.MeshHostSummary
	MeshHostsResponse         = protocol.MeshHostsResponse
	MeshAgentsResponse        = protocol.MeshAgentsResponse
	MeshDispatchRequest       = protocol.MeshDispatchRequest
	MeshSessionControlRequest = protocol.MeshSessionControlRequest
	MeshDispatchResponse      = protocol.MeshDispatchResponse
	HotReloadRequest          = protocol.HotReloadRequest
	HotReloadReport           = protocol.HotReloadReport

	MemorySlotKind      = protocol.MemorySlotKind
	AttentionFrameSlot  = protocol.AttentionFrameSlot
	AiMemoryFrame       = protocol.AiMemoryFrame
	CausalMemoryEdge    = protocol.CausalMemoryEdge
	SkillIndexEntry     = protocol.SkillIndexEntry
	MemoryGraphResponse = protocol.MemoryGraphResponse
	MemoryDecayRequest  = protocol.MemoryDecayRequest
	MemoryDecayReport   = protocol.MemoryDecayReport

	DefectSource            = protocol.DefectSource
	DefectSeverity          = protocol.DefectSeverity
	SelfCritiqueDefect      = protocol.SelfCritiqueDefect
	VerificationLayerKind   = protocol.VerificationLayerKind
	VerificationLayerResult = protocol.VerificationLayerResult
	SelfPrStage             = protocol.SelfPrStage
	SelfImproveRequest      = protocol.SelfImproveRequest
	SelfPrRun               = protocol.SelfPrRun
	SelfImproveResponse     = protocol.SelfImproveResponse
)

// ListMeshHosts calls GET /api/v1/mesh/hosts to discover all connected local and remote Mesh hosts.
func (c *Client) ListMeshHosts(ctx context.Context) (*MeshHostsResponse, error) {
	var out MeshHostsResponse
	if err := c.doJSON(ctx, jsonRequestOpts{
		method: http.MethodGet,
		path:   "/api/v1/mesh/hosts",
	}, &out); err != nil {
		return nil, err
	}
	return &out, nil
}

// ListHostAgents calls GET /api/v1/mesh/hosts/{hostId}/agents to discover ACP agents on a specific host.
func (c *Client) ListHostAgents(ctx context.Context, hostID string) (*MeshAgentsResponse, error) {
	hostID = strings.TrimSpace(hostID)
	if hostID == "" {
		return nil, errors.New("hostID is required")
	}
	var out MeshAgentsResponse
	path := "/api/v1/mesh/hosts/" + url.PathEscape(hostID) + "/agents"
	if err := c.doJSON(ctx, jsonRequestOpts{
		method: http.MethodGet,
		path:   path,
	}, &out); err != nil {
		return nil, err
	}
	return &out, nil
}

// DispatchMesh calls POST /api/v1/mesh/dispatch to invoke or control any ACP agent across the Mesh.
func (c *Client) DispatchMesh(ctx context.Context, req MeshDispatchRequest) (*MeshDispatchResponse, error) {
	req.TargetHostID = strings.TrimSpace(req.TargetHostID)
	if req.TargetHostID == "" {
		return nil, errors.New("targetHostId is required")
	}
	if req.TargetProvider == "" {
		req.TargetProvider = protocol.AcpProviderAntigravity
	}
	if req.Action == "" {
		req.Action = protocol.MeshActionPrompt
	}
	if !req.Action.Valid() {
		return nil, fmt.Errorf("invalid mesh control action %q", req.Action)
	}
	var out MeshDispatchResponse
	if err := c.doJSON(ctx, jsonRequestOpts{
		method:          http.MethodPost,
		path:            "/api/v1/mesh/dispatch",
		body:            req,
		noClientTimeout: true,
	}, &out); err != nil {
		return nil, err
	}
	return &out, nil
}

// ControlMeshSession calls POST /api/v1/mesh/sessions/{hostId}/{sessionId}/{action} for interactive
// session control verbs (prompt, steer, interrupt, fork, attach, cancel).
func (c *Client) ControlMeshSession(
	ctx context.Context,
	hostID, sessionID string,
	action MeshControlAction,
	req *MeshSessionControlRequest,
) (*MeshDispatchResponse, error) {
	hostID = strings.TrimSpace(hostID)
	sessionID = strings.TrimSpace(sessionID)
	if hostID == "" {
		return nil, errors.New("hostID is required")
	}
	if sessionID == "" {
		return nil, errors.New("sessionID is required")
	}
	if !action.Valid() {
		return nil, fmt.Errorf("invalid mesh control action %q", action)
	}
	var body any
	if req != nil {
		body = req
	} else {
		body = MeshSessionControlRequest{}
	}
	var out MeshDispatchResponse
	path := fmt.Sprintf("/api/v1/mesh/sessions/%s/%s/%s",
		url.PathEscape(hostID),
		url.PathEscape(sessionID),
		url.PathEscape(string(action)),
	)
	if err := c.doJSON(ctx, jsonRequestOpts{
		method:          http.MethodPost,
		path:            path,
		body:            body,
		noClientTimeout: true,
	}, &out); err != nil {
		return nil, err
	}
	return &out, nil
}

// GetMemoryFrame calls GET /api/v1/memory/frame to fetch the compiled KV-cache-stable attention frame.
func (c *Client) GetMemoryFrame(ctx context.Context, maxBytes int, taskHint string) (*AiMemoryFrame, error) {
	path := "/api/v1/memory/frame"
	q := url.Values{}
	if maxBytes > 0 {
		q.Set("maxBytes", strconv.Itoa(maxBytes))
	}
	if hint := strings.TrimSpace(taskHint); hint != "" {
		q.Set("taskHint", hint)
	}
	if encoded := q.Encode(); encoded != "" {
		path += "?" + encoded
	}
	var out AiMemoryFrame
	if err := c.doJSON(ctx, jsonRequestOpts{
		method: http.MethodGet,
		path:   path,
	}, &out); err != nil {
		return nil, err
	}
	return &out, nil
}

// GetMemoryGraph calls GET /api/v1/memory/graph to inspect causal memory edges and L0/L1/L2 skills.
func (c *Client) GetMemoryGraph(ctx context.Context) (*MemoryGraphResponse, error) {
	var out MemoryGraphResponse
	if err := c.doJSON(ctx, jsonRequestOpts{
		method: http.MethodGet,
		path:   "/api/v1/memory/graph",
	}, &out); err != nil {
		return nil, err
	}
	return &out, nil
}

// TriggerMemoryDecay calls POST /api/v1/memory/decay to apply half-life decay and prune stale edges.
func (c *Client) TriggerMemoryDecay(ctx context.Context, req MemoryDecayRequest) (*MemoryDecayReport, error) {
	if req.HalfLifeDays <= 0 {
		req.HalfLifeDays = protocol.DefaultMemoryDecayHalfLifeDays
	}
	var out MemoryDecayReport
	if err := c.doJSON(ctx, jsonRequestOpts{
		method: http.MethodPost,
		path:   "/api/v1/memory/decay",
		body:   req,
	}, &out); err != nil {
		return nil, err
	}
	return &out, nil
}

// ListSelfImproveRuns calls GET /api/v1/evolve/self-improve to list autonomous self-critique & self-PR runs.
func (c *Client) ListSelfImproveRuns(ctx context.Context) (*SelfImproveResponse, error) {
	var out SelfImproveResponse
	if err := c.doJSON(ctx, jsonRequestOpts{
		method: http.MethodGet,
		path:   "/api/v1/evolve/self-improve",
	}, &out); err != nil {
		return nil, err
	}
	return &out, nil
}

// TriggerSelfImprove calls POST /api/v1/evolve/self-improve to launch self-critique & 4-layer gate verification.
func (c *Client) TriggerSelfImprove(ctx context.Context, req SelfImproveRequest) (*SelfImproveResponse, error) {
	if req.Provider == "" {
		req.Provider = protocol.AcpProviderAntigravity
	}
	if req.MaxDefects <= 0 {
		req.MaxDefects = protocol.DefaultSelfImproveMaxDefects
	}
	var out SelfImproveResponse
	if err := c.doJSON(ctx, jsonRequestOpts{
		method:          http.MethodPost,
		path:            "/api/v1/evolve/self-improve",
		body:            req,
		noClientTimeout: true,
	}, &out); err != nil {
		return nil, err
	}
	return &out, nil
}

// TriggerHotReload calls POST /api/v1/hot-reload to live-reload config, Harness² genes/hooks, and memory indexes.
func (c *Client) TriggerHotReload(ctx context.Context, req HotReloadRequest) (*HotReloadReport, error) {
	var out HotReloadReport
	if err := c.doJSON(ctx, jsonRequestOpts{
		method: http.MethodPost,
		path:   "/api/v1/hot-reload",
		body:   req,
	}, &out); err != nil {
		return nil, err
	}
	return &out, nil
}
