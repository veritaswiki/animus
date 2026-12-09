package main

import (
	"bytes"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/veritaswiki/animus/go/internal/agent"
)

func TestAgentCLIRoundTripAndCarbonReject(t *testing.T) {
	workspace := t.TempDir()
	if err := os.WriteFile(filepath.Join(workspace, "hello.txt"), []byte("animus-v2-ok\n"), 0o600); err != nil {
		t.Fatalf("write file: %v", err)
	}

	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "text/event-stream")
		flusher, _ := w.(http.Flusher)
		chunk := map[string]any{
			"choices": []map[string]any{{"delta": map[string]any{"content": "CLI agent ok"}, "finish_reason": "stop"}},
		}
		raw, _ := json.Marshal(chunk)
		_, _ = fmt.Fprintf(w, "data: %s\n\ndata: [DONE]\n\n", raw)
		flusher.Flush()
	}))
	defer srv.Close()

	var stdout, stderr bytes.Buffer
	code := run([]string{
		"agent",
		"--model-url", srv.URL,
		"--model", "gemini-4-neon",
		"--workspace", workspace,
		"--session-dir", filepath.Join(t.TempDir(), "sessions"),
		"--session", "cli-1",
		"--prompt", "say ok",
		"--json",
	}, &stdout, &stderr)
	if code != 0 {
		t.Fatalf("agent cli failed (%d): %s", code, stderr.String())
	}
	var res agent.TurnResult
	if err := json.Unmarshal(stdout.Bytes(), &res); err != nil {
		t.Fatalf("decode agent cli json: %v", err)
	}
	if res.FinalText != "CLI agent ok" || res.SessionID != "cli-1" {
		t.Fatalf("unexpected cli result: %+v", res)
	}

	stdout.Reset()
	stderr.Reset()
	code = run([]string{
		"agent",
		"--model-url", srv.URL,
		"--model", "gemini-4-carbon",
		"--prompt", "blocked",
	}, &stdout, &stderr)
	if code == 0 || !strings.Contains(stderr.String(), "banned model") {
		t.Fatalf("expected carbon model rejection, code=%d stderr=%q", code, stderr.String())
	}
}
