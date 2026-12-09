package flywheel

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"strings"
	"sync"
	"sync/atomic"
)

var (
	ErrBackpressureLimitExceeded = errors.New("backpressure limit exceeded")
	ErrEmptyEndpointURL          = errors.New("empty endpoint URL")
)

type ExecutionSpec struct {
	TaskID       string            `json:"taskId"`
	Repo         string            `json:"repo"`
	WriteDomains []string          `json:"writeDomains,omitempty"`
	Command      []string          `json:"command,omitempty"`
	Env          map[string]string `json:"env,omitempty"`
}

type ExecutionHandle struct {
	RemoteID string `json:"remoteId"`
	TaskID   string `json:"taskId"`
	Status   string `json:"status"`
}

type ExecutionStatus struct {
	RemoteID string `json:"remoteId"`
	State    string `json:"state"`
	ExitCode int    `json:"exitCode"`
	Done     bool   `json:"done"`
	Summary  string `json:"summary,omitempty"`
}

type ExecutorProvider interface {
	Submit(ctx context.Context, spec ExecutionSpec) (ExecutionHandle, error)
	Poll(ctx context.Context, remoteID string) (ExecutionStatus, error)
	Steer(ctx context.Context, remoteID string, instruction string) error
	Cancel(ctx context.Context, remoteID string) error
}

type AdmissionController struct {
	provider    ExecutorProvider
	maxInFlight int
	mu          sync.Mutex
	inFlight    map[string]struct{}
	pending     int
}

func NewAdmissionController(provider ExecutorProvider, maxInFlight int) (*AdmissionController, error) {
	if provider == nil {
		return nil, errors.New("executor provider is nil")
	}
	if maxInFlight <= 0 {
		return nil, errors.New("maxInFlight must be positive")
	}
	return &AdmissionController{
		provider:    provider,
		maxInFlight: maxInFlight,
		inFlight:    make(map[string]struct{}),
	}, nil
}

func (c *AdmissionController) Submit(ctx context.Context, spec ExecutionSpec) (ExecutionHandle, error) {
	c.mu.Lock()
	if len(c.inFlight)+c.pending >= c.maxInFlight {
		c.mu.Unlock()
		return ExecutionHandle{}, ErrBackpressureLimitExceeded
	}
	c.pending++
	c.mu.Unlock()

	handle, err := c.provider.Submit(ctx, spec)

	c.mu.Lock()
	c.pending--
	if err == nil && handle.RemoteID != "" {
		c.inFlight[handle.RemoteID] = struct{}{}
	}
	c.mu.Unlock()
	return handle, err
}

func (c *AdmissionController) Poll(ctx context.Context, remoteID string) (ExecutionStatus, error) {
	status, err := c.provider.Poll(ctx, remoteID)
	if err == nil && status.Done {
		c.mu.Lock()
		delete(c.inFlight, remoteID)
		c.mu.Unlock()
	}
	return status, err
}

func (c *AdmissionController) Steer(ctx context.Context, remoteID string, instruction string) error {
	return c.provider.Steer(ctx, remoteID, instruction)
}

func (c *AdmissionController) Cancel(ctx context.Context, remoteID string) error {
	err := c.provider.Cancel(ctx, remoteID)
	if err == nil {
		c.mu.Lock()
		delete(c.inFlight, remoteID)
		c.mu.Unlock()
	}
	return err
}

func (c *AdmissionController) InFlightCount() int {
	c.mu.Lock()
	defer c.mu.Unlock()
	return len(c.inFlight) + c.pending
}

type RemoteTaskExecutor struct {
	endpointURL string
	bearerToken string
	client      *http.Client
	reqSeq      atomic.Uint64
}

type jsonRPCRequest struct {
	JSONRPC string `json:"jsonrpc"`
	ID      uint64 `json:"id"`
	Method  string `json:"method"`
	Params  any    `json:"params,omitempty"`
}

type jsonRPCError struct {
	Code    int    `json:"code"`
	Message string `json:"message"`
}

type jsonRPCResponse struct {
	JSONRPC string          `json:"jsonrpc"`
	ID      uint64          `json:"id"`
	Result  json.RawMessage `json:"result,omitempty"`
	Error   *jsonRPCError   `json:"error,omitempty"`
}

func NewRemoteTaskExecutor(endpointURL, bearerToken string, client *http.Client) (*RemoteTaskExecutor, error) {
	trimmed := strings.TrimSpace(endpointURL)
	if trimmed == "" {
		return nil, ErrEmptyEndpointURL
	}
	parsed, err := url.Parse(trimmed)
	if err != nil || (parsed.Scheme != "http" && parsed.Scheme != "https") || parsed.Host == "" {
		return nil, fmt.Errorf("%w: invalid endpoint scheme or host", ErrEmptyEndpointURL)
	}
	if client == nil {
		client = http.DefaultClient
	}
	return &RemoteTaskExecutor{
		endpointURL: trimmed,
		bearerToken: strings.TrimSpace(bearerToken),
		client:      client,
	}, nil
}

func (e *RemoteTaskExecutor) Submit(ctx context.Context, spec ExecutionSpec) (ExecutionHandle, error) {
	var handle ExecutionHandle
	if err := e.call(ctx, "executor.submit", spec, &handle); err != nil {
		return ExecutionHandle{}, err
	}
	return handle, nil
}

func (e *RemoteTaskExecutor) Poll(ctx context.Context, remoteID string) (ExecutionStatus, error) {
	var status ExecutionStatus
	params := map[string]string{"remoteId": strings.TrimSpace(remoteID)}
	if err := e.call(ctx, "executor.poll", params, &status); err != nil {
		return ExecutionStatus{}, err
	}
	return status, nil
}

func (e *RemoteTaskExecutor) Steer(ctx context.Context, remoteID string, instruction string) error {
	params := map[string]string{
		"remoteId":    strings.TrimSpace(remoteID),
		"instruction": instruction,
	}
	return e.call(ctx, "executor.steer", params, nil)
}

func (e *RemoteTaskExecutor) Cancel(ctx context.Context, remoteID string) error {
	params := map[string]string{"remoteId": strings.TrimSpace(remoteID)}
	return e.call(ctx, "executor.cancel", params, nil)
}

func (e *RemoteTaskExecutor) call(ctx context.Context, method string, params any, out any) error {
	payload := jsonRPCRequest{
		JSONRPC: "2.0",
		ID:      e.reqSeq.Add(1),
		Method:  method,
		Params:  params,
	}
	body, err := json.Marshal(payload)
	if err != nil {
		return fmt.Errorf("marshal rpc request: %w", err)
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, e.endpointURL, bytes.NewReader(body))
	if err != nil {
		return fmt.Errorf("create rpc request: %w", err)
	}
	req.Header.Set("Content-Type", "application/json")
	if e.bearerToken != "" {
		req.Header.Set("Authorization", "Bearer "+e.bearerToken)
	}
	resp, err := e.client.Do(req)
	if err != nil {
		return fmt.Errorf("rpc call %s: %w", method, err)
	}
	defer func() { _ = resp.Body.Close() }()
	raw, err := io.ReadAll(io.LimitReader(resp.Body, 4<<20))
	if err != nil {
		return fmt.Errorf("read rpc response: %w", err)
	}
	if resp.StatusCode < 200 || resp.StatusCode >= 300 {
		return fmt.Errorf("rpc call %s failed with status %d", method, resp.StatusCode)
	}
	var rpcResp jsonRPCResponse
	if err := json.Unmarshal(raw, &rpcResp); err != nil {
		return fmt.Errorf("decode rpc response: %w", err)
	}
	if rpcResp.Error != nil {
		return fmt.Errorf("rpc error %d: %s", rpcResp.Error.Code, rpcResp.Error.Message)
	}
	if out != nil && len(rpcResp.Result) > 0 {
		if err := json.Unmarshal(rpcResp.Result, out); err != nil {
			return fmt.Errorf("decode rpc result: %w", err)
		}
	}
	return nil
}
