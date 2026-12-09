package agent

import (
	"bufio"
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
	"sort"
	"strings"
	"time"

	"github.com/veritaswiki/animus/go/internal/crypto"
)

const (
	defaultClientTimeout         = 60 * time.Second
	defaultMaxSSELineBytes       = 64 * 1024
	defaultMaxStreamBytes  int64 = 8 << 20
	maxErrorBodyBytes      int64 = 4096
)

var (
	ErrEmptyModelID        = errors.New("model id is required")
	ErrBannedModelID       = errors.New("banned model id rejected by policy")
	ErrInvalidEndpointURL  = errors.New("invalid model endpoint url")
	ErrNonLoopbackEndpoint = errors.New("non-loopback model endpoint requires https and explicit opt-in")
	ErrMissingAPIKeyEnv    = errors.New("api key environment variable is unset or empty")
	ErrSSELineTooLarge     = errors.New("sse line exceeds byte limit")
	ErrSSEStreamTooLarge   = errors.New("sse stream exceeds byte limit")
)

type ClientConfig struct {
	BaseURL          string
	Model            string
	APIKeyEnv        string
	AllowNonLoopback bool
	Timeout          time.Duration
	MaxLineBytes     int
	MaxStreamBytes   int64
	HTTPClient       *http.Client
}

type Message struct {
	Role       string     `json:"role"`
	Content    string     `json:"content"`
	Name       string     `json:"name,omitempty"`
	ToolCallID string     `json:"tool_call_id,omitempty"`
	ToolCalls  []ToolCall `json:"tool_calls,omitempty"`
}

type ToolCall struct {
	ID       string           `json:"id"`
	Type     string           `json:"type"`
	Function ToolCallFunction `json:"function"`
}

type ToolCallFunction struct {
	Name      string `json:"name"`
	Arguments string `json:"arguments"`
}

type ToolSpec struct {
	Type     string           `json:"type"`
	Function ToolFunctionSpec `json:"function"`
}

type ToolFunctionSpec struct {
	Name        string         `json:"name"`
	Description string         `json:"description"`
	Parameters  map[string]any `json:"parameters"`
}

type ChatRequest struct {
	Model       string     `json:"model"`
	Messages    []Message  `json:"messages"`
	Tools       []ToolSpec `json:"tools,omitempty"`
	Stream      bool       `json:"stream"`
	Temperature *float64   `json:"temperature,omitempty"`
	MaxTokens   int        `json:"max_tokens,omitempty"`
}

type StreamDelta struct {
	Content      string
	FinishReason string
}

type ChatCompletionResult struct {
	Content      string
	ToolCalls    []ToolCall
	FinishReason string
}

type sseChunk struct {
	Choices []sseChoice `json:"choices"`
}

type sseChoice struct {
	Delta        sseDelta `json:"delta"`
	FinishReason string   `json:"finish_reason"`
}

type sseDelta struct {
	Content   string            `json:"content"`
	ToolCalls []sseToolCallPart `json:"tool_calls"`
}

type sseToolCallPart struct {
	Index    int              `json:"index"`
	ID       string           `json:"id"`
	Type     string           `json:"type"`
	Function ToolCallFunction `json:"function"`
}

type Client struct {
	endpointURL    string
	model          string
	apiKey         string
	httpClient     *http.Client
	maxLineBytes   int
	maxStreamBytes int64
}

func ValidateModelID(model string) error {
	trimmed := strings.TrimSpace(model)
	if trimmed == "" {
		return ErrEmptyModelID
	}
	if strings.ContainsAny(trimmed, "\r\n\x00") {
		return fmt.Errorf("%w: control characters forbidden", ErrBannedModelID)
	}
	if strings.Contains(strings.ToLower(trimmed), "carbon") {
		return fmt.Errorf("%w: %q matches banned model family", ErrBannedModelID, trimmed)
	}
	return nil
}

func ValidateEndpointURL(rawURL string, allowNonLoopback bool) (string, error) {
	trimmed := strings.TrimSpace(rawURL)
	if trimmed == "" {
		return "", fmt.Errorf("%w: empty url", ErrInvalidEndpointURL)
	}
	parsed, err := url.Parse(trimmed)
	if err != nil || parsed.Host == "" {
		return "", fmt.Errorf("%w: malformed url", ErrInvalidEndpointURL)
	}
	if parsed.Scheme != "http" && parsed.Scheme != "https" {
		return "", fmt.Errorf("%w: unsupported scheme %q", ErrInvalidEndpointURL, parsed.Scheme)
	}
	if parsed.User != nil {
		return "", fmt.Errorf("%w: embedded credentials forbidden", ErrInvalidEndpointURL)
	}
	hostname := parsed.Hostname()
	if hostname == "" {
		return "", fmt.Errorf("%w: empty hostname", ErrInvalidEndpointURL)
	}
	if !isLoopbackHost(hostname) {
		if !allowNonLoopback || parsed.Scheme != "https" {
			return "", fmt.Errorf("%w: %s", ErrNonLoopbackEndpoint, hostname)
		}
	}
	cleanPath := strings.TrimRight(parsed.Path, "/")
	switch {
	case strings.HasSuffix(cleanPath, "/v1/chat/completions"):
		parsed.Path = cleanPath
	case strings.HasSuffix(cleanPath, "/v1"):
		parsed.Path = cleanPath + "/chat/completions"
	default:
		parsed.Path = cleanPath + "/v1/chat/completions"
	}
	parsed.RawQuery = ""
	parsed.Fragment = ""
	return parsed.String(), nil
}

func isLoopbackHost(host string) bool {
	h := strings.ToLower(strings.TrimSpace(host))
	if h == "localhost" {
		return true
	}
	ip := net.ParseIP(h)
	return ip != nil && ip.IsLoopback()
}

func NewClient(cfg ClientConfig) (*Client, error) {
	endpoint, err := ValidateEndpointURL(cfg.BaseURL, cfg.AllowNonLoopback)
	if err != nil {
		return nil, err
	}
	model := strings.TrimSpace(cfg.Model)
	if err := ValidateModelID(model); err != nil {
		return nil, err
	}
	var apiKey string
	if envName := strings.TrimSpace(cfg.APIKeyEnv); envName != "" {
		apiKey = strings.TrimSpace(os.Getenv(envName))
		if apiKey == "" {
			return nil, fmt.Errorf("%w: %s", ErrMissingAPIKeyEnv, envName)
		}
	}
	timeout := cfg.Timeout
	if timeout <= 0 {
		timeout = defaultClientTimeout
	}
	maxLine := cfg.MaxLineBytes
	if maxLine <= 0 {
		maxLine = defaultMaxSSELineBytes
	}
	maxStream := cfg.MaxStreamBytes
	if maxStream <= 0 {
		maxStream = defaultMaxStreamBytes
	}
	var hc *http.Client
	if cfg.HTTPClient != nil {
		cloned := *cfg.HTTPClient
		if cloned.Timeout <= 0 {
			cloned.Timeout = timeout
		}
		hc = &cloned
	} else {
		hc = &http.Client{Timeout: timeout}
	}
	return &Client{
		endpointURL:    endpoint,
		model:          model,
		apiKey:         apiKey,
		httpClient:     hc,
		maxLineBytes:   maxLine,
		maxStreamBytes: maxStream,
	}, nil
}

func (c *Client) Model() string {
	return c.model
}

func (c *Client) EndpointURL() string {
	return c.endpointURL
}

func (c *Client) StreamChatCompletion(
	ctx context.Context,
	req ChatRequest,
	onDelta func(StreamDelta) error,
) (ChatCompletionResult, error) {
	if ctx == nil {
		ctx = context.Background()
	}
	if strings.TrimSpace(req.Model) == "" {
		req.Model = c.model
	}
	if err := ValidateModelID(req.Model); err != nil {
		return ChatCompletionResult{}, err
	}
	req.Stream = true

	payload, err := json.Marshal(req)
	if err != nil {
		return ChatCompletionResult{}, fmt.Errorf("marshal chat request: %w", err)
	}
	httpReq, err := http.NewRequestWithContext(ctx, http.MethodPost, c.endpointURL, bytes.NewReader(payload))
	if err != nil {
		return ChatCompletionResult{}, fmt.Errorf("create chat request: %w", err)
	}
	httpReq.Header.Set("Content-Type", "application/json")
	httpReq.Header.Set("Accept", "text/event-stream")
	if c.apiKey != "" {
		httpReq.Header.Set("Authorization", "Bearer "+c.apiKey)
	}

	resp, err := c.httpClient.Do(httpReq)
	if err != nil {
		return ChatCompletionResult{}, fmt.Errorf("chat request failed: %w", err)
	}
	defer func() { _ = resp.Body.Close() }()

	if resp.StatusCode < 200 || resp.StatusCode >= 300 {
		errBody, _ := io.ReadAll(io.LimitReader(resp.Body, maxErrorBodyBytes))
		redacted, _ := crypto.RedactSensitive(strings.TrimSpace(string(errBody)))
		return ChatCompletionResult{}, fmt.Errorf("model endpoint returned http %d: %s", resp.StatusCode, redacted)
	}

	return c.parseSSEStream(ctx, resp.Body, onDelta)
}

func (c *Client) parseSSEStream(
	ctx context.Context,
	body io.Reader,
	onDelta func(StreamDelta) error,
) (ChatCompletionResult, error) {
	limited := io.LimitReader(body, c.maxStreamBytes+1)
	br := bufio.NewReaderSize(limited, c.maxLineBytes+1)
	var totalBytes int64
	var contentBuf strings.Builder
	toolMap := make(map[int]*ToolCall)
	var finishReason string

	for {
		if err := ctx.Err(); err != nil {
			return ChatCompletionResult{}, err
		}
		line, err := readBoundedLine(br, c.maxLineBytes)
		totalBytes += int64(len(line))
		if totalBytes > c.maxStreamBytes {
			return ChatCompletionResult{}, ErrSSEStreamTooLarge
		}
		if len(line) > 0 {
			done, parseErr := handleSSELine(line, &contentBuf, toolMap, &finishReason, onDelta)
			if parseErr != nil {
				return ChatCompletionResult{}, parseErr
			}
			if done {
				break
			}
		}
		if err != nil {
			if errors.Is(err, io.EOF) {
				break
			}
			return ChatCompletionResult{}, err
		}
	}

	return ChatCompletionResult{
		Content:      contentBuf.String(),
		ToolCalls:    orderedToolCalls(toolMap),
		FinishReason: finishReason,
	}, nil
}

func readBoundedLine(br *bufio.Reader, maxBytes int) ([]byte, error) {
	slice, err := br.ReadSlice('\n')
	if errors.Is(err, bufio.ErrBufferFull) {
		return nil, ErrSSELineTooLarge
	}
	if len(slice) > maxBytes {
		return nil, ErrSSELineTooLarge
	}
	out := make([]byte, len(slice))
	copy(out, slice)
	return out, err
}

func handleSSELine(
	rawLine []byte,
	contentBuf *strings.Builder,
	toolMap map[int]*ToolCall,
	finishReason *string,
	onDelta func(StreamDelta) error,
) (bool, error) {
	line := strings.TrimSpace(string(rawLine))
	if line == "" || strings.HasPrefix(line, ":") {
		return false, nil
	}
	if !strings.HasPrefix(line, "data:") {
		return false, nil
	}
	data := strings.TrimSpace(strings.TrimPrefix(line, "data:"))
	if data == "" {
		return false, nil
	}
	if data == "[DONE]" {
		return true, nil
	}
	var chunk sseChunk
	if err := json.Unmarshal([]byte(data), &chunk); err != nil {
		return false, fmt.Errorf("decode sse chunk: %w", err)
	}
	for _, choice := range chunk.Choices {
		if choice.FinishReason != "" {
			*finishReason = choice.FinishReason
		}
		if choice.Delta.Content != "" {
			contentBuf.WriteString(choice.Delta.Content)
			if onDelta != nil {
				if err := onDelta(StreamDelta{
					Content:      choice.Delta.Content,
					FinishReason: choice.FinishReason,
				}); err != nil {
					return false, err
				}
			}
		}
		for _, tc := range choice.Delta.ToolCalls {
			entry, exists := toolMap[tc.Index]
			if !exists {
				entry = &ToolCall{Type: "function"}
				toolMap[tc.Index] = entry
			}
			if tc.ID != "" {
				entry.ID = tc.ID
			}
			if tc.Type != "" {
				entry.Type = tc.Type
			}
			if tc.Function.Name != "" {
				entry.Function.Name += tc.Function.Name
			}
			if tc.Function.Arguments != "" {
				entry.Function.Arguments += tc.Function.Arguments
			}
		}
	}
	return false, nil
}

func orderedToolCalls(toolMap map[int]*ToolCall) []ToolCall {
	if len(toolMap) == 0 {
		return nil
	}
	keys := make([]int, 0, len(toolMap))
	for idx := range toolMap {
		keys = append(keys, idx)
	}
	sort.Ints(keys)
	out := make([]ToolCall, 0, len(keys))
	for _, idx := range keys {
		out = append(out, *toolMap[idx])
	}
	return out
}
