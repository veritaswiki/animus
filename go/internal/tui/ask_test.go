package tui

import (
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"strings"
	"testing"

	"github.com/veritaswiki/animus/go/internal/agent"
	"github.com/veritaswiki/animus/go/internal/flywheel"
	"github.com/veritaswiki/animus/go/internal/kguard"
)

func TestTUIAskCommandSanitizesANSIAndRedactsSecrets(t *testing.T) {
	secret := "sk-" + strings.Repeat("Z", 24)
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		w.Header().Set("Content-Type", "text/event-stream")
		flusher, _ := w.(http.Flusher)
		chunk := map[string]any{
			"choices": []map[string]any{{
				"delta":         map[string]any{"content": "\x1b[31mALERT\x1b[0m key=" + secret},
				"finish_reason": "stop",
			}},
		}
		raw, _ := json.Marshal(chunk)
		_, _ = fmt.Fprintf(w, "data: %s\n\ndata: [DONE]\n\n", raw)
		flusher.Flush()
	}))
	defer srv.Close()

	gate, err := kguard.NewAxiomReachabilityGate(kguard.DefaultPolicyEnvelopeV2(), kguard.NewReceiptAuthority(nil, nil), "")
	if err != nil {
		t.Fatalf("NewAxiomReachabilityGate: %v", err)
	}
	cp, err := flywheel.NewControlPlane(filepath.Join(t.TempDir(), "flywheel.jsonl"), gate)
	if err != nil {
		t.Fatalf("NewControlPlane: %v", err)
	}
	defer func() { _ = cp.Close() }()

	client, err := agent.NewClient(agent.ClientConfig{BaseURL: srv.URL, Model: "gemini-4-neon"})
	if err != nil {
		t.Fatalf("NewClient: %v", err)
	}
	reg, err := agent.NewWorkspaceToolRegistry(agent.ToolRegistryConfig{WorkspaceRoot: t.TempDir(), Gate: gate})
	if err != nil {
		t.Fatalf("NewWorkspaceToolRegistry: %v", err)
	}
	runner, err := agent.NewRunner(client, reg, nil, "")
	if err != nil {
		t.Fatalf("NewRunner: %v", err)
	}

	ctrl, err := NewController(Config{
		ControlPlane: cp,
		SessionDir:   filepath.Join(t.TempDir(), "sessions"),
		AgentRunner:  runner,
	})
	if err != nil {
		t.Fatalf("NewController: %v", err)
	}

	st, err := ctrl.ExecuteCommand("/ask check status")
	if err != nil {
		t.Fatalf("ExecuteCommand /ask: %v", err)
	}
	if strings.Contains(st.StatusLine, "\x1b[") {
		t.Fatalf("status line leaked raw ANSI escape: %q", st.StatusLine)
	}
	if strings.Contains(st.StatusLine, secret) {
		t.Fatalf("status line leaked secret: %q", st.StatusLine)
	}
	if !strings.Contains(st.StatusLine, "ALERT") || !strings.Contains(st.StatusLine, "[REDACTED:openai-or-anthropic-key]") {
		t.Fatalf("unexpected sanitized status line: %q", st.StatusLine)
	}
}
