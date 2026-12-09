package agent

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/veritaswiki/animus/go/internal/kguard"
	"github.com/veritaswiki/animus/go/internal/session"
)

func syntheticOpenAIKey() string {
	return "sk-" + strings.Repeat("A", 24)
}

func writeSSEChunk(w http.ResponseWriter, flusher http.Flusher, payload any) {
	raw, _ := json.Marshal(payload)
	_, _ = fmt.Fprintf(w, "data: %s\n\n", raw)
	flusher.Flush()
}

func TestMultiTurnToolLoopStaticPrefixAndSessionPersistence(t *testing.T) {
	workspace := t.TempDir()
	secretVal := syntheticOpenAIKey()
	targetContent := "alpha-line\nsecret=" + secretVal + "\nomega-line\n"
	if err := os.WriteFile(filepath.Join(workspace, "notes.txt"), []byte(targetContent), 0o600); err != nil {
		t.Fatalf("write workspace file: %v", err)
	}

	var mu sync.Mutex
	var recordedRequests []ChatRequest
	var callNum atomic.Int32

	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path != "/v1/chat/completions" {
			http.Error(w, "not found", http.StatusNotFound)
			return
		}
		var req ChatRequest
		if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
			http.Error(w, err.Error(), http.StatusBadRequest)
			return
		}
		mu.Lock()
		recordedRequests = append(recordedRequests, req)
		mu.Unlock()

		w.Header().Set("Content-Type", "text/event-stream")
		flusher, _ := w.(http.Flusher)

		n := callNum.Add(1)
		switch n {
		case 1:
			writeSSEChunk(w, flusher, map[string]any{
				"choices": []map[string]any{{
					"delta": map[string]any{
						"tool_calls": []map[string]any{{
							"index": 0,
							"id":    "call_1",
							"type":  "function",
							"function": map[string]any{
								"name":      "read_file",
								"arguments": `{"path":"`,
							},
						}},
					},
				}},
			})
			writeSSEChunk(w, flusher, map[string]any{
				"choices": []map[string]any{{
					"delta": map[string]any{
						"tool_calls": []map[string]any{{
							"index": 0,
							"function": map[string]any{
								"arguments": `notes.txt"}`,
							},
						}},
					},
					"finish_reason": "tool_calls",
				}},
			})
			_, _ = fmt.Fprint(w, "data: [DONE]\n\n")
			flusher.Flush()
		case 2:
			writeSSEChunk(w, flusher, map[string]any{
				"choices": []map[string]any{{"delta": map[string]any{"content": "Found alpha-line "}}},
			})
			writeSSEChunk(w, flusher, map[string]any{
				"choices": []map[string]any{{"delta": map[string]any{"content": "and omega-line."}, "finish_reason": "stop"}},
			})
			_, _ = fmt.Fprint(w, "data: [DONE]\n\n")
			flusher.Flush()
		default:
			writeSSEChunk(w, flusher, map[string]any{
				"choices": []map[string]any{{"delta": map[string]any{"content": "Follow-up acknowledged."}, "finish_reason": "stop"}},
			})
			_, _ = fmt.Fprint(w, "data: [DONE]\n\n")
			flusher.Flush()
		}
	}))
	defer srv.Close()

	client, err := NewClient(ClientConfig{
		BaseURL: srv.URL,
		Model:   "gemini-4-neon",
	})
	if err != nil {
		t.Fatalf("NewClient: %v", err)
	}
	reg, err := NewWorkspaceToolRegistry(ToolRegistryConfig{WorkspaceRoot: workspace})
	if err != nil {
		t.Fatalf("NewWorkspaceToolRegistry: %v", err)
	}
	storeDir := filepath.Join(t.TempDir(), "sessions")
	store, err := session.NewStore(storeDir)
	if err != nil {
		t.Fatalf("NewStore: %v", err)
	}
	runner, err := NewRunner(client, reg, store, "")
	if err != nil {
		t.Fatalf("NewRunner: %v", err)
	}

	var events []TurnEvent
	res1, err := runner.RunTurn(context.Background(), TurnRequest{
		Prompt:    "Inspect notes.txt",
		SessionID: "sess-1",
		OnEvent: func(ev TurnEvent) {
			events = append(events, ev)
		},
	})
	if err != nil {
		t.Fatalf("RunTurn 1: %v", err)
	}
	if res1.FinalText != "Found alpha-line and omega-line." {
		t.Fatalf("unexpected final text: %q", res1.FinalText)
	}
	if res1.Steps != 2 || res1.ToolCallsExecuted != 1 {
		t.Fatalf("expected 2 steps and 1 tool call, got steps=%d tools=%d", res1.Steps, res1.ToolCallsExecuted)
	}
	if len(events) < 4 {
		t.Fatalf("expected streaming events, got %d", len(events))
	}

	time.Sleep(10 * time.Millisecond)

	res2, err := runner.RunTurn(context.Background(), TurnRequest{
		Prompt:    "Summarize previous turn",
		SessionID: "sess-1",
	})
	if err != nil {
		t.Fatalf("RunTurn 2: %v", err)
	}
	if res2.FinalText != "Follow-up acknowledged." {
		t.Fatalf("unexpected turn 2 text: %q", res2.FinalText)
	}

	mu.Lock()
	defer mu.Unlock()
	if len(recordedRequests) != 3 {
		t.Fatalf("expected 3 HTTP requests, got %d", len(recordedRequests))
	}
	prefix0 := recordedRequests[0].Messages[0].Content
	prefix1 := recordedRequests[1].Messages[0].Content
	prefix2 := recordedRequests[2].Messages[0].Content
	if prefix0 != DefaultStaticSystemPrefix || prefix0 != prefix1 || prefix1 != prefix2 {
		t.Fatalf("static system prefix drifted across turns: %q vs %q vs %q", prefix0, prefix1, prefix2)
	}

	foundToolMsg := false
	for _, msg := range recordedRequests[1].Messages {
		if msg.Role == "tool" && msg.Name == "read_file" {
			foundToolMsg = true
			if strings.Contains(msg.Content, secretVal) {
				t.Fatalf("secret leaked unredacted to model in tool result: %q", msg.Content)
			}
			if !strings.Contains(msg.Content, "[REDACTED:openai-or-anthropic-key]") {
				t.Fatalf("expected redacted marker in tool result, got: %q", msg.Content)
			}
		}
	}
	if !foundToolMsg {
		t.Fatalf("expected read_file tool result message in second request")
	}

	loaded, err := store.Load("sess-1")
	if err != nil {
		t.Fatalf("store.Load: %v", err)
	}
	if len(loaded.Turns) != 4 {
		t.Fatalf("expected 4 persisted turns (2 turns x user+assistant), got %d", len(loaded.Turns))
	}
	if loaded.StaticPrefixHash != session.ComputeStaticPrefixHash(DefaultStaticSystemPrefix) {
		t.Fatalf("unexpected persisted static prefix hash: %s", loaded.StaticPrefixHash)
	}
}

func TestCarbonModelRejectedFailClosedZeroHTTPRequests(t *testing.T) {
	var hits atomic.Int32
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		hits.Add(1)
		w.WriteHeader(http.StatusOK)
	}))
	defer srv.Close()

	bannedModels := []string{"", "   ", "gemini-4-carbon", "CARBON-PRO", "x-Carbon-2026"}
	for _, m := range bannedModels {
		if err := ValidateModelID(m); err == nil {
			t.Fatalf("expected ValidateModelID(%q) to fail", m)
		}
		if _, err := NewClient(ClientConfig{BaseURL: srv.URL, Model: m}); err == nil {
			t.Fatalf("expected NewClient with model %q to fail", m)
		}
	}

	validClient, err := NewClient(ClientConfig{BaseURL: srv.URL, Model: "gemini-4-neon"})
	if err != nil {
		t.Fatalf("NewClient valid: %v", err)
	}
	_, err = validClient.StreamChatCompletion(context.Background(), ChatRequest{
		Model:    "gemini-4-Carbon-override",
		Messages: []Message{{Role: "user", Content: "hi"}},
	}, nil)
	if !errors.Is(err, ErrBannedModelID) {
		t.Fatalf("expected ErrBannedModelID on request override, got %v", err)
	}
	if hits.Load() != 0 {
		t.Fatalf("expected 0 HTTP requests for banned model, got %d", hits.Load())
	}
}

func TestWorkspaceToolsSymlinkAndTraversalFailClosed(t *testing.T) {
	outside := t.TempDir()
	outsideFile := filepath.Join(outside, "secret.txt")
	if err := os.WriteFile(outsideFile, []byte("outside-secret-data"), 0o600); err != nil {
		t.Fatalf("write outside file: %v", err)
	}

	workspace := t.TempDir()
	if err := os.WriteFile(filepath.Join(workspace, "safe.txt"), []byte("hello safe world\n"), 0o600); err != nil {
		t.Fatalf("write safe file: %v", err)
	}
	escapeLink := filepath.Join(workspace, "escape_link.txt")
	if err := os.Symlink(outsideFile, escapeLink); err != nil {
		t.Fatalf("create escape symlink: %v", err)
	}

	reg, err := NewWorkspaceToolRegistry(ToolRegistryConfig{WorkspaceRoot: workspace})
	if err != nil {
		t.Fatalf("NewWorkspaceToolRegistry: %v", err)
	}

	cases := []string{"../etc/passwd", "../secret.txt", "escape_link.txt", outsideFile}
	for _, target := range cases {
		args, _ := json.Marshal(map[string]string{"path": target})
		_, err := reg.Execute(context.Background(), "read_file", args, "")
		if err == nil || !strings.Contains(err.Error(), ErrWorkspaceEscape.Error()) {
			t.Fatalf("expected workspace escape rejection for %q, got %v", target, err)
		}
	}

	listed, err := reg.Execute(context.Background(), "list_files", json.RawMessage(`{}`), "")
	if err != nil {
		t.Fatalf("list_files: %v", err)
	}
	if strings.Contains(listed, "escape_link.txt") || !strings.Contains(listed, "safe.txt") {
		t.Fatalf("list_files leaked escaping symlink or missed safe.txt: %q", listed)
	}

	grepped, err := reg.Execute(context.Background(), "grep_files", json.RawMessage(`{"pattern":"secret"}`), "")
	if err != nil {
		t.Fatalf("grep_files: %v", err)
	}
	if strings.Contains(grepped, "outside-secret-data") {
		t.Fatalf("grep_files followed escaping symlink: %q", grepped)
	}
}

func TestMutatingToolRequiresKGuardAndApprovalToken(t *testing.T) {
	workspace := t.TempDir()
	env := kguard.DefaultPolicyEnvelopeV2()
	env.RequireSignedReceipt = false
	auth := kguard.NewReceiptAuthority(nil, nil)
	gate, err := kguard.NewAxiomReachabilityGate(env, auth, "")
	if err != nil {
		t.Fatalf("NewAxiomReachabilityGate: %v", err)
	}

	regNoGate, err := NewWorkspaceToolRegistry(ToolRegistryConfig{WorkspaceRoot: workspace})
	if err != nil {
		t.Fatalf("NewWorkspaceToolRegistry no gate: %v", err)
	}
	mutTool := ToolDefinition{
		Risk: RiskMutating,
		Spec: ToolSpec{
			Type:     "function",
			Function: ToolFunctionSpec{Name: "write_patch", Description: "mutating tool"},
		},
		Execute: func(_ context.Context, _ json.RawMessage) (string, error) {
			return "mutated", nil
		},
	}
	if err := regNoGate.Register(mutTool); err != nil {
		t.Fatalf("Register no gate: %v", err)
	}
	if _, err := regNoGate.Execute(context.Background(), "write_patch", json.RawMessage(`{"path":"a.go"}`), "tok-1"); !errors.Is(err, ErrMutatingToolGateMissing) {
		t.Fatalf("expected ErrMutatingToolGateMissing, got %v", err)
	}

	reg, err := NewWorkspaceToolRegistry(ToolRegistryConfig{
		WorkspaceRoot: workspace,
		Gate:          gate,
		Repo:          "animus",
	})
	if err != nil {
		t.Fatalf("NewWorkspaceToolRegistry with gate: %v", err)
	}
	if err := reg.Register(mutTool); err != nil {
		t.Fatalf("Register with gate: %v", err)
	}

	if _, err := reg.Execute(context.Background(), "write_patch", json.RawMessage(`{"path":"a.go"}`), ""); !errors.Is(err, ErrApprovalRequired) {
		t.Fatalf("expected ErrApprovalRequired, got %v", err)
	}
	if _, err := reg.Execute(context.Background(), "write_patch", json.RawMessage(`{"path":"go/go.mod"}`), "tok-1"); !errors.Is(err, ErrMutatingToolDenied) {
		t.Fatalf("expected ErrMutatingToolDenied for locked build file, got %v", err)
	}
	out, err := reg.Execute(context.Background(), "write_patch", json.RawMessage(`{"path":"go/internal/agent/x.go"}`), "tok-1")
	if err != nil || out != "mutated" {
		t.Fatalf("expected approved safe mutating tool to succeed, got out=%q err=%v", out, err)
	}
}

func TestOversizedSSEChunk5xxAndTimeoutNoGoroutineLeaks(t *testing.T) {
	t.Run("oversized_sse_line", func(t *testing.T) {
		srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
			w.Header().Set("Content-Type", "text/event-stream")
			_, _ = fmt.Fprintf(w, "data: %s\n\n", strings.Repeat("x", 2048))
		}))
		defer srv.Close()

		client, err := NewClient(ClientConfig{
			BaseURL:      srv.URL,
			Model:        "gemini-4-neon",
			MaxLineBytes: 256,
		})
		if err != nil {
			t.Fatalf("NewClient: %v", err)
		}
		_, err = client.StreamChatCompletion(context.Background(), ChatRequest{
			Messages: []Message{{Role: "user", Content: "hi"}},
		}, nil)
		if !errors.Is(err, ErrSSELineTooLarge) {
			t.Fatalf("expected ErrSSELineTooLarge, got %v", err)
		}
	})

	t.Run("http_5xx_redacts_secret", func(t *testing.T) {
		secretVal := syntheticOpenAIKey()
		srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
			w.WriteHeader(http.StatusInternalServerError)
			_, _ = fmt.Fprintf(w, "upstream failure token=%s", secretVal)
		}))
		defer srv.Close()

		client, err := NewClient(ClientConfig{BaseURL: srv.URL, Model: "gemini-4-neon"})
		if err != nil {
			t.Fatalf("NewClient: %v", err)
		}
		_, err = client.StreamChatCompletion(context.Background(), ChatRequest{
			Messages: []Message{{Role: "user", Content: "hi"}},
		}, nil)
		if err == nil {
			t.Fatalf("expected 500 error")
		}
		if strings.Contains(err.Error(), secretVal) {
			t.Fatalf("error leaked secret: %v", err)
		}
	})

	t.Run("timeout_and_zero_goroutine_leak", func(t *testing.T) {
		release := make(chan struct{})
		srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			w.Header().Set("Content-Type", "text/event-stream")
			flusher, _ := w.(http.Flusher)
			writeSSEChunk(w, flusher, map[string]any{
				"choices": []map[string]any{{"delta": map[string]any{"content": "partial"}}},
			})
			select {
			case <-r.Context().Done():
			case <-release:
			}
		}))
		defer func() {
			close(release)
			srv.Close()
		}()

		baseGoroutines := runtime.NumGoroutine()
		client, err := NewClient(ClientConfig{
			BaseURL: srv.URL,
			Model:   "gemini-4-neon",
			Timeout: 5 * time.Second,
		})
		if err != nil {
			t.Fatalf("NewClient: %v", err)
		}
		ctx, cancel := context.WithTimeout(context.Background(), 60*time.Millisecond)
		defer cancel()

		_, err = client.StreamChatCompletion(ctx, ChatRequest{
			Messages: []Message{{Role: "user", Content: "slow"}},
		}, nil)
		if err == nil {
			t.Fatalf("expected timeout error")
		}
		client.httpClient.CloseIdleConnections()

		deadline := time.Now().Add(500 * time.Millisecond)
		for time.Now().Before(deadline) {
			if runtime.NumGoroutine() <= baseGoroutines+2 {
				return
			}
			time.Sleep(15 * time.Millisecond)
		}
		t.Fatalf("potential goroutine leak: before=%d after=%d", baseGoroutines, runtime.NumGoroutine())
	})
}

func TestEndpointURLPolicy(t *testing.T) {
	if _, err := ValidateEndpointURL("http://127.0.0.1:8080", false); err != nil {
		t.Fatalf("expected loopback http allowed, got %v", err)
	}
	if _, err := ValidateEndpointURL("https://api.example.com", false); !errors.Is(err, ErrNonLoopbackEndpoint) {
		t.Fatalf("expected non-loopback rejected without opt-in, got %v", err)
	}
	if _, err := ValidateEndpointURL("http://api.example.com", true); !errors.Is(err, ErrNonLoopbackEndpoint) {
		t.Fatalf("expected non-loopback http rejected even with opt-in, got %v", err)
	}
	got, err := ValidateEndpointURL("https://api.example.com", true)
	if err != nil || got != "https://api.example.com/v1/chat/completions" {
		t.Fatalf("unexpected allowed non-loopback url: got=%q err=%v", got, err)
	}
}
