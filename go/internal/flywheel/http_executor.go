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
	"time"
)

const (
	defaultHTTPExecutorTimeout         = 10 * time.Second
	maxHTTPExecutorResponseBytes int64 = 1 << 20
	CircuitClosed                      = "closed"
	CircuitHalfOpen                    = "half_open"
	CircuitOpen                        = "open"
)

var (
	ErrNonLoopbackEndpoint      = errors.New("non-loopback executor endpoint rejected")
	ErrExecutorCircuitOpen      = errors.New("executor circuit is open")
	ErrExecutorResponseTooLarge = errors.New("executor response exceeds size cap")
	ErrEmptyRemoteID            = errors.New("remote execution id is required")
)

type HTTPExecutorConfig struct {
	EndpointURL      string
	BearerToken      string
	Timeout          time.Duration
	AllowNonLoopback bool
	MaxResponseBytes int64
	Client           *http.Client
}

type ExecutorPoolStatus struct {
	ActiveCount  int    `json:"activeCount"`
	QueuedCount  int    `json:"queuedCount"`
	MaxSlots     int    `json:"maxSlots"`
	CircuitState string `json:"circuitState"`
	Healthy      bool   `json:"healthy"`
	WindowBudget int    `json:"windowBudget,omitempty"`
	WindowUsed   int    `json:"windowUsed,omitempty"`
}

func (s ExecutorPoolStatus) IsCircuitOpen() bool {
	return NormalizeCircuitState(s.CircuitState) == CircuitOpen
}

func (s ExecutorPoolStatus) AvailableSlots() int {
	if s.MaxSlots <= 0 {
		return 0
	}
	avail := s.MaxSlots - s.ActiveCount
	if avail < 0 {
		return 0
	}
	return avail
}

func NormalizeCircuitState(raw string) string {
	switch strings.ToLower(strings.TrimSpace(raw)) {
	case "", "closed", "ok", "healthy", "ready":
		return CircuitClosed
	case "half_open", "half-open", "degraded", "probing":
		return CircuitHalfOpen
	case "open", "tripped", "halted", "broken", "circuit_open":
		return CircuitOpen
	default:
		return CircuitOpen
	}
}

func ValidateExecutorEndpointURL(rawURL string, allowNonLoopback bool) (*url.URL, error) {
	trimmed := strings.TrimSpace(rawURL)
	if trimmed == "" {
		return nil, ErrEmptyEndpointURL
	}
	parsed, err := url.Parse(trimmed)
	if err != nil || parsed.Host == "" {
		return nil, fmt.Errorf("%w: invalid endpoint URL", ErrEmptyEndpointURL)
	}
	if parsed.Scheme != "http" && parsed.Scheme != "https" {
		return nil, fmt.Errorf("%w: unsupported scheme %q", ErrEmptyEndpointURL, parsed.Scheme)
	}
	if parsed.User != nil {
		return nil, fmt.Errorf("%w: embedded URL credentials are forbidden", ErrEmptyEndpointURL)
	}
	hostname := parsed.Hostname()
	if hostname == "" {
		return nil, fmt.Errorf("%w: empty hostname", ErrEmptyEndpointURL)
	}
	if !isLoopbackHost(hostname) {
		if !allowNonLoopback {
			return nil, fmt.Errorf("%w: %s", ErrNonLoopbackEndpoint, hostname)
		}
		if parsed.Scheme != "https" {
			return nil, fmt.Errorf("%w: non-loopback endpoint requires https", ErrNonLoopbackEndpoint)
		}
	}
	parsed.Path = strings.TrimRight(parsed.Path, "/")
	parsed.RawQuery = ""
	parsed.Fragment = ""
	return parsed, nil
}

type HTTPExecutorProvider struct {
	baseURL      string
	bearerToken  string
	client       *http.Client
	maxRespBytes int64
}

func NewHTTPExecutorProvider(cfg HTTPExecutorConfig) (*HTTPExecutorProvider, error) {
	parsed, err := ValidateExecutorEndpointURL(cfg.EndpointURL, cfg.AllowNonLoopback)
	if err != nil {
		return nil, err
	}
	timeout := cfg.Timeout
	if timeout <= 0 {
		timeout = defaultHTTPExecutorTimeout
	}
	maxResp := cfg.MaxResponseBytes
	if maxResp <= 0 {
		maxResp = maxHTTPExecutorResponseBytes
	}
	var client *http.Client
	if cfg.Client != nil {
		cloned := *cfg.Client
		if cloned.Timeout <= 0 {
			cloned.Timeout = timeout
		}
		client = &cloned
	} else {
		client = &http.Client{Timeout: timeout}
	}
	return &HTTPExecutorProvider{
		baseURL:      parsed.String(),
		bearerToken:  strings.TrimSpace(cfg.BearerToken),
		client:       client,
		maxRespBytes: maxResp,
	}, nil
}

func (p *HTTPExecutorProvider) EndpointURL() string {
	return p.baseURL
}

func (p *HTTPExecutorProvider) Dispatch(ctx context.Context, spec ExecutionSpec) (ExecutionHandle, error) {
	if strings.TrimSpace(spec.TaskID) == "" || strings.TrimSpace(spec.Repo) == "" {
		return ExecutionHandle{}, ErrInvalidEvent
	}
	var handle ExecutionHandle
	if err := p.doJSON(ctx, http.MethodPost, "/dispatch", spec, &handle); err != nil {
		return ExecutionHandle{}, err
	}
	if strings.TrimSpace(handle.TaskID) == "" {
		handle.TaskID = spec.TaskID
	}
	if strings.TrimSpace(handle.RemoteID) == "" {
		return ExecutionHandle{}, errors.New("executor dispatch response missing remoteId")
	}
	return handle, nil
}

func (p *HTTPExecutorProvider) Submit(ctx context.Context, spec ExecutionSpec) (ExecutionHandle, error) {
	return p.Dispatch(ctx, spec)
}

func (p *HTTPExecutorProvider) Poll(ctx context.Context, remoteID string) (ExecutionStatus, error) {
	id := strings.TrimSpace(remoteID)
	if id == "" {
		return ExecutionStatus{}, ErrEmptyRemoteID
	}
	var status ExecutionStatus
	endpoint := "/tasks/" + url.PathEscape(id)
	if err := p.doJSON(ctx, http.MethodGet, endpoint, nil, &status); err != nil {
		return ExecutionStatus{}, err
	}
	if strings.TrimSpace(status.RemoteID) == "" {
		status.RemoteID = id
	}
	return status, nil
}

func (p *HTTPExecutorProvider) Steer(ctx context.Context, remoteID string, instruction string) error {
	id := strings.TrimSpace(remoteID)
	if id == "" {
		return ErrEmptyRemoteID
	}
	body := map[string]string{"instruction": instruction}
	return p.doJSON(ctx, http.MethodPost, "/tasks/"+url.PathEscape(id)+"/steer", body, nil)
}

func (p *HTTPExecutorProvider) Cancel(ctx context.Context, remoteID string) error {
	id := strings.TrimSpace(remoteID)
	if id == "" {
		return ErrEmptyRemoteID
	}
	return p.doJSON(ctx, http.MethodPost, "/tasks/"+url.PathEscape(id)+"/cancel", nil, nil)
}

func (p *HTTPExecutorProvider) Status(ctx context.Context) (ExecutorPoolStatus, error) {
	var raw map[string]any
	if err := p.doJSON(ctx, http.MethodGet, "/status", nil, &raw); err != nil {
		return ExecutorPoolStatus{}, err
	}
	if raw == nil {
		return ExecutorPoolStatus{CircuitState: CircuitOpen, Healthy: false}, nil
	}
	circuit := firstString(raw, "circuitState", "circuit_state", "circuit", "status")
	if circuit == "" {
		if cm, ok := raw["circuit"].(map[string]any); ok {
			circuit = firstString(cm, "state", "status")
		}
	}
	normCircuit := NormalizeCircuitState(circuit)
	if open, ok := firstBool(raw, "circuitOpen", "circuit_open", "halted"); ok && open {
		normCircuit = CircuitOpen
	}
	healthy := normCircuit == CircuitClosed
	if h, ok := firstBool(raw, "healthy", "ok"); ok {
		healthy = h && normCircuit != CircuitOpen
	}
	return ExecutorPoolStatus{
		ActiveCount:  firstInt(raw, "activeCount", "active_count", "inFlight", "in_flight"),
		QueuedCount:  firstInt(raw, "queuedCount", "queued_count"),
		MaxSlots:     firstInt(raw, "maxSlots", "max_slots", "maxConcurrency", "max_concurrency"),
		CircuitState: normCircuit,
		Healthy:      healthy,
		WindowBudget: firstInt(raw, "windowBudget", "window_budget"),
		WindowUsed:   firstInt(raw, "windowUsed", "window_used"),
	}, nil
}

func (p *HTTPExecutorProvider) doJSON(ctx context.Context, method, pathSuffix string, payload any, out any) error {
	var reqBody io.Reader
	if payload != nil {
		encoded, err := json.Marshal(payload)
		if err != nil {
			return fmt.Errorf("marshal executor request: %w", err)
		}
		reqBody = bytes.NewReader(encoded)
	}
	req, err := http.NewRequestWithContext(ctx, method, p.baseURL+pathSuffix, reqBody)
	if err != nil {
		return fmt.Errorf("create executor request: %w", err)
	}
	if payload != nil {
		req.Header.Set("Content-Type", "application/json")
	}
	req.Header.Set("Accept", "application/json")
	if p.bearerToken != "" {
		req.Header.Set("Authorization", "Bearer "+p.bearerToken)
	}
	resp, err := p.client.Do(req)
	if err != nil {
		return fmt.Errorf("executor %s %s: %w", method, pathSuffix, err)
	}
	defer func() { _ = resp.Body.Close() }()

	raw, err := io.ReadAll(io.LimitReader(resp.Body, p.maxRespBytes+1))
	if err != nil {
		return fmt.Errorf("read executor response: %w", err)
	}
	if int64(len(raw)) > p.maxRespBytes {
		return fmt.Errorf("%w (%d bytes)", ErrExecutorResponseTooLarge, p.maxRespBytes)
	}
	if resp.StatusCode == http.StatusServiceUnavailable {
		return fmt.Errorf("%w: http 503", ErrExecutorCircuitOpen)
	}
	if resp.StatusCode < 200 || resp.StatusCode >= 300 {
		return fmt.Errorf("executor %s %s failed with status %d", method, pathSuffix, resp.StatusCode)
	}
	if out != nil && len(bytes.TrimSpace(raw)) > 0 {
		if err := json.Unmarshal(raw, out); err != nil {
			return fmt.Errorf("decode executor response: %w", err)
		}
	}
	return nil
}
