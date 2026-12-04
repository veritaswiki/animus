package daemon

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"sync"
	"testing"
	"time"

	"github.com/veritaswiki/animus/desktop/internal/channel"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

func TestSessionLifecycleWorkspaceChangesAndCancelFallback(t *testing.T) {
	var (
		mu                 sync.Mutex
		createdBody        map[string]any
		promptBody         map[string]any
		deletedSessionID   string
		cancelCalls        int
		meshInterruptCalls int
		cancel404          bool
		changes404         bool
	)

	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch {
		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/sessions":
			_, _ = w.Write([]byte(`{
				"sessions": [{
					"session_id": "sess-real-1",
					"provider": "pi",
					"cwd": "/workspace/animus",
					"genui_mode": "plain",
					"turn": 2,
					"meter": {
						"session_id": "sess-real-1",
						"turn": 2,
						"input_tokens": 2400,
						"output_tokens": 512,
						"cache_read_tokens": 1200,
						"context_window_tokens": 200000
					},
					"messages": [
						{"turn": 1, "role": "user", "text": "Check git status", "timestamp": "2026-12-04T12:00:00Z"},
						{"turn": 1, "role": "assistant", "text": "Branch is clean.", "timestamp": "2026-12-04T12:00:05Z"}
					],
					"updated_at": "2026-12-04T12:00:05Z"
				}]
			}`))

		case r.Method == http.MethodPost && r.URL.Path == "/api/v1/sessions":
			var body map[string]any
			_ = json.NewDecoder(r.Body).Decode(&body)
			mu.Lock()
			createdBody = body
			mu.Unlock()
			w.WriteHeader(http.StatusCreated)
			_, _ = w.Write([]byte(`{"session_id":"sess-created-42","provider":"codex","cwd":"/workspace/animus","genui_mode":"plain","turn":0}`))

		case r.Method == http.MethodPost && r.URL.Path == "/api/v1/sessions/sess-created-42/prompt":
			var body map[string]any
			_ = json.NewDecoder(r.Body).Decode(&body)
			mu.Lock()
			promptBody = body
			mu.Unlock()
			_, _ = w.Write([]byte(`{
				"sessionId": "sess-created-42",
				"turn": 1,
				"stopReason": "end_turn",
				"response": "All tests pass.",
				"session": {
					"session_id": "sess-created-42",
					"provider": "codex",
					"genui_mode": "plain",
					"turn": 1,
					"messages": [
						{"turn": 1, "role": "user", "text": "Run tests"},
						{"turn": 1, "role": "assistant", "text": "All tests pass."}
					]
				}
			}`))

		case r.Method == http.MethodPost && r.URL.Path == "/api/v1/sessions/sess-created-42/cancel":
			mu.Lock()
			cancelCalls++
			fail404 := cancel404
			mu.Unlock()
			if fail404 {
				http.NotFound(w, r)
				return
			}
			_, _ = w.Write([]byte(`{"cancelled":true,"sessionId":"sess-created-42"}`))

		case r.Method == http.MethodPost && r.URL.Path == "/api/v1/mesh/sessions/local/sess-created-42/interrupt":
			mu.Lock()
			meshInterruptCalls++
			mu.Unlock()
			_, _ = w.Write([]byte(`{"dispatchId":"d-1","hostId":"local","agentId":"local:codex","provider":"codex","sessionId":"sess-created-42","status":"completed","genuiCards":[]}`))

		case r.Method == http.MethodDelete && r.URL.Path == "/api/v1/sessions/sess-created-42":
			mu.Lock()
			deletedSessionID = "sess-created-42"
			mu.Unlock()
			_, _ = w.Write([]byte(`{"deleted":true,"sessionId":"sess-created-42"}`))

		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/workspace/changes":
			mu.Lock()
			notFound := changes404
			mu.Unlock()
			if notFound {
				http.NotFound(w, r)
				return
			}
			_, _ = w.Write([]byte(`{
				"cwd": "/workspace/animus",
				"isGitRepo": true,
				"branch": "feat/v0.5-live-ux-redesign",
				"files": [
					{"path": "desktop/internal/uiapp/theme.go", "status": "M", "additions": 42, "deletions": 18}
				]
			}`))

		default:
			http.NotFound(w, r)
		}
	}))
	defer srv.Close()

	spec, err := channel.DeriveSpec(channel.Dev, filepath.Join(t.TempDir(), "home"))
	if err != nil {
		t.Fatalf("DeriveSpec: %v", err)
	}
	client := NewClient(spec)
	client.UseHTTP(srv.URL, ModeHTTP, "")

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()

	// 1. ListSessions hydrates history, provider, cwd, and meter.
	sessions, err := client.ListSessions(ctx)
	if err != nil || len(sessions) != 1 {
		t.Fatalf("ListSessions failed: sessions=%+v err=%v", sessions, err)
	}
	if sessions[0].SessionID != "sess-real-1" || sessions[0].Provider != protocol.AcpProviderPi ||
		len(sessions[0].Messages) != 2 || sessions[0].Meter == nil || sessions[0].Meter.InputTokens != 2400 {
		t.Fatalf("unexpected hydrated SessionInfo: %+v", sessions[0])
	}

	// 2. CreateSessionWithOptions passes genuiMode, provider, cwd.
	created, err := client.CreateSessionWithOptions(ctx, protocol.GenUiModePlain, protocol.AcpProviderCodex, "/workspace/animus")
	if err != nil || created == nil || created.SessionID != "sess-created-42" {
		t.Fatalf("CreateSessionWithOptions failed: created=%+v err=%v", created, err)
	}
	if createdBody["genuiMode"] != "plain" || createdBody["provider"] != "codex" || createdBody["cwd"] != "/workspace/animus" {
		t.Fatalf("unexpected CreateSessionWithOptions body: %+v", createdBody)
	}

	// 3. SendPromptWithOptions parses PromptResponse + fallback AssistantReply().
	pResp, err := client.SendPromptWithOptions(ctx, "sess-created-42", "Run tests", protocol.GenUiModePlain, protocol.AcpProviderCodex)
	if err != nil || pResp == nil || pResp.AssistantReply() != "All tests pass." {
		t.Fatalf("SendPromptWithOptions failed: resp=%+v err=%v", pResp, err)
	}
	if promptBody["prompt"] != "Run tests" || promptBody["genuiMode"] != "plain" || promptBody["provider"] != "codex" {
		t.Fatalf("unexpected SendPromptWithOptions body: %+v", promptBody)
	}

	// 4. CancelSession hits /cancel directly, and falls back to Mesh interrupt on 404.
	if err := client.CancelSession(ctx, "sess-created-42"); err != nil {
		t.Fatalf("CancelSession direct error: %v", err)
	}
	mu.Lock()
	cancel404 = true
	mu.Unlock()
	if err := client.CancelSession(ctx, "sess-created-42"); err != nil {
		t.Fatalf("CancelSession 404 fallback error: %v", err)
	}
	if cancelCalls != 2 || meshInterruptCalls != 1 {
		t.Fatalf("expected cancelCalls=2 meshInterruptCalls=1, got %d / %d", cancelCalls, meshInterruptCalls)
	}

	// 5. DeleteSession hits DELETE /api/v1/sessions/{id}.
	if err := client.DeleteSession(ctx, "sess-created-42"); err != nil || deletedSessionID != "sess-created-42" {
		t.Fatalf("DeleteSession failed: id=%q err=%v", deletedSessionID, err)
	}

	// 6. GetWorkspaceChanges parses live Git changes and handles 404 gracefully.
	ws, err := client.GetWorkspaceChanges(ctx, "sess-created-42", "/workspace/animus")
	if err != nil || ws == nil || !ws.IsGitRepo || ws.Branch != "feat/v0.5-live-ux-redesign" || len(ws.Files) != 1 {
		t.Fatalf("GetWorkspaceChanges failed: ws=%+v err=%v", ws, err)
	}
	mu.Lock()
	changes404 = true
	mu.Unlock()
	wsNil, err := client.GetWorkspaceChanges(ctx, "sess-created-42", "")
	if err != nil || wsNil != nil {
		t.Fatalf("GetWorkspaceChanges 404 should return (nil, nil), got (%+v, %v)", wsNil, err)
	}
}
