package uiapp

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/egoist/mygo/ui"

	"github.com/veritaswiki/animus/desktop/internal/channel"
	"github.com/veritaswiki/animus/desktop/internal/daemon"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

func TestLiveConnectPurgesDemoDataHydratesRealSessionsAndPicksReadyAgent(t *testing.T) {
	var (
		mu               sync.Mutex
		deletedSessionID string
		returnEmpty      bool
	)

	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch {
		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/mesh/hosts":
			// Antigravity is degraded on headless host; Pi is Ready -> Studio must auto-select Pi.
			_, _ = w.Write([]byte(`{
				"localHostId": "ctyun-dev",
				"onlineHosts": 1,
				"totalAgents": 2,
				"hosts": [{
					"hostId": "ctyun-dev",
					"hostname": "ctyun",
					"os": "linux",
					"arch": "amd64",
					"channel": "dev",
					"version": "0.4.1",
					"online": true,
					"transport": "local",
					"agents": [
						{"agentId": "ctyun-dev:antigravity", "hostId": "ctyun-dev", "provider": "antigravity", "displayName": "Antigravity", "available": false, "status": "degraded"},
						{"agentId": "ctyun-dev:pi", "hostId": "ctyun-dev", "provider": "pi", "displayName": "Pi", "available": true, "status": "ready"}
					]
				}]
			}`))

		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/sessions":
			mu.Lock()
			empty := returnEmpty
			mu.Unlock()
			if empty {
				_, _ = w.Write([]byte(`{"sessions":[]}`))
				return
			}
			_, _ = w.Write([]byte(`{
				"sessions": [{
					"session_id": "sess-hist-99",
					"provider": "pi",
					"cwd": "/srv/workspaces/animus",
					"genui_mode": "plain",
					"turn": 1,
					"meter": {"session_id":"sess-hist-99","turn":1,"input_tokens":1200,"output_tokens":340,"cache_read_tokens":600,"context_window_tokens":200000},
					"messages": [
						{"turn": 1, "role": "user", "text": "Audit desktop startup flow", "timestamp": "2026-12-04T10:00:00Z"},
						{"turn": 1, "role": "assistant", "text": "Desktop startup verified cleanly.", "timestamp": "2026-12-04T10:00:04Z"}
					],
					"updated_at": "2026-12-04T10:00:04Z"
				}]
			}`))

		case r.Method == http.MethodDelete && r.URL.Path == "/api/v1/sessions/sess-hist-99":
			mu.Lock()
			deletedSessionID = "sess-hist-99"
			mu.Unlock()
			_, _ = w.Write([]byte(`{"deleted":true}`))

		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/approvals":
			_, _ = w.Write([]byte(`{"approvals":[]}`))

		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/evolve/self-improve":
			_, _ = w.Write([]byte(`{"runs":[],"diagnosedDefects":0,"dryRun":true}`))

		default:
			http.NotFound(w, r)
		}
	}))
	defer srv.Close()

	studio := newTestStudio(t, channel.Dev)
	defer func() {
		studio.Close()
		studio.asyncWg.Wait()
	}()
	studio.client.UseHTTP(srv.URL, daemon.ModeHTTP, "")

	studio.syncConnectedDaemonMetadata(context.Background())

	snap := studio.Snapshot()
	if snap.SelectedMeshProvider != protocol.AcpProviderPi {
		t.Fatalf("expected degraded Antigravity to auto-switch to ready Pi, got %q", snap.SelectedMeshProvider)
	}
	if snap.ActiveSessionID != "sess-hist-99" {
		t.Fatalf("expected hydrated real session sess-hist-99, got %q", snap.ActiveSessionID)
	}
	if len(studio.proposals) != 0 {
		t.Fatalf("expected offline fake evo-stop-001 purged on live connect, got %+v", studio.proposals)
	}

	tt := ui.NewTester(studio.View, 1360, 860)
	texts := strings.Join(tt.Texts(), "\n")
	for _, bannedDemo := range []string{"Workspace Bootstrap", "dag-release-01", "Turn Latency Sparkline", "148k"} {
		if strings.Contains(texts, bannedDemo) {
			t.Fatalf("fake offline demo text %q leaked into live connected UI", bannedDemo)
		}
	}
	if !tt.HasText("Audit desktop startup flow") || !tt.HasText("Desktop startup verified cleanly.") {
		t.Fatalf("hydrated historical session messages missing from canvas: %v", tt.Texts())
	}

	// Delete the hydrated session -> sends DELETE /api/v1/sessions/sess-hist-99 and opens Welcome Stage.
	studio.RunOnUI(func() {
		studio.deleteSession(0)
	})
	waitCondition(t, 2*time.Second, "DELETE /api/v1/sessions/sess-hist-99 received", func() bool {
		mu.Lock()
		defer mu.Unlock()
		return deletedSessionID == "sess-hist-99"
	})

	tt.Frame()
	if !tt.HasText("What should we work on?") || !tt.HasText("Check workspace Git status & recent commits") {
		t.Fatalf("expected centered Welcome Stage with executable quick-start items after deleting last session: %v", tt.Texts())
	}
}

func TestZeroMsImmediateTurnLiveStopwatchAutoTitleAndFallbackReply(t *testing.T) {
	var (
		mu              sync.Mutex
		createCalls     int
		promptPath      string
		promptProvider  string
		meshCalls       int
		releasePrompt   = make(chan struct{})
		promptInFlight  = make(chan struct{}, 1)
	)

	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch {
		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/mesh/hosts":
			_, _ = w.Write([]byte(`{
				"localHostId": "local-dev",
				"onlineHosts": 1,
				"totalAgents": 1,
				"hosts": [{
					"hostId": "local-dev",
					"online": true,
					"channel": "dev",
					"agents": [{"agentId":"local-dev:pi","hostId":"local-dev","provider":"pi","available":true,"status":"ready"}]
				}]
			}`))
		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/sessions":
			_, _ = w.Write([]byte(`{"sessions":[]}`))
		case r.Method == http.MethodPost && r.URL.Path == "/api/v1/sessions":
			mu.Lock()
			createCalls++
			mu.Unlock()
			w.WriteHeader(http.StatusCreated)
			_, _ = w.Write([]byte(`{"session_id":"sess-live-777","provider":"pi","genui_mode":"plain","turn":0}`))
		case r.Method == http.MethodPost && r.URL.Path == "/api/v1/sessions/sess-live-777/prompt":
			var body map[string]any
			_ = json.NewDecoder(r.Body).Decode(&body)
			mu.Lock()
			promptPath = r.URL.Path
			if p, ok := body["provider"].(string); ok {
				promptProvider = p
			}
			mu.Unlock()
			select {
			case promptInFlight <- struct{}{}:
			default:
			}
			<-releasePrompt
			_, _ = w.Write([]byte(`{"sessionId":"sess-live-777","turn":1,"stopReason":"end_turn","response":"Fallback reply synced cleanly from prompt response."}`))
		case r.Method == http.MethodPost && r.URL.Path == "/api/v1/mesh/dispatch":
			mu.Lock()
			meshCalls++
			mu.Unlock()
			http.Error(w, "should not hijack local prompt to mesh dispatch", http.StatusInternalServerError)
		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/approvals":
			_, _ = w.Write([]byte(`{"approvals":[]}`))
		default:
			http.NotFound(w, r)
		}
	}))
	defer srv.Close()

	studio := newTestStudio(t, channel.Dev)
	defer func() {
		studio.Close()
		studio.asyncWg.Wait()
	}()
	studio.client.UseHTTP(srv.URL, daemon.ModeHTTP, "")
	studio.syncConnectedDaemonMetadata(context.Background())

	// Send long prompt on unsynced empty session -> 0ms immediate feedback + auto-title.
	longPrompt := "Please inspect all active Go packages and verify live stopwatch rendering"
	studio.RunOnUI(func() {
		studio.sendUserMessage(longPrompt)
	})

	// 0ms assertions BEFORE backend responds.
	var initialItems int
	var initialTitle string
	studio.RunOnUI(func() {
		sess := studio.activeSession()
		initialItems = len(sess.Items)
		initialTitle = sess.Title
	})
	if initialItems != 2 {
		t.Fatalf("expected 0ms user + immediate unfinished assistant item (len=2), got %d", initialItems)
	}
	if !strings.HasSuffix(initialTitle, "…") || len([]rune(initialTitle)) != 29 {
		t.Fatalf("expected auto-title truncated to 28 runes + ellipsis, got %q", initialTitle)
	}

	tt := ui.NewTester(studio.View, 1360, 860)
	if !tt.HasText("Stop") {
		t.Fatalf("expected prominent Stop button while turn is active: %v", tt.Texts())
	}

	// Wait for /prompt to be in-flight (which proves POST /sessions ran first and synced sess.ID)
	// and wait for 200ms ticker to tick at least once.
	select {
	case <-promptInFlight:
	case <-time.After(2 * time.Second):
		t.Fatal("timed out waiting for POST /api/v1/sessions/sess-live-777/prompt")
	}

	waitCondition(t, 2*time.Second, "200ms live ticker advances tickSeq", func() bool {
		var seq uint64
		studio.RunOnUI(func() {
			seq = studio.tickSeq
		})
		return seq >= 2
	})
	tt.Frame()
	if studio.Snapshot().ActiveSessionID != "sess-live-777" {
		t.Fatalf("expected synced session ID sess-live-777, got %q", studio.Snapshot().ActiveSessionID)
	}
	if meshCalls != 0 || createCalls != 1 || promptPath != "/api/v1/sessions/sess-live-777/prompt" || promptProvider != "pi" {
		t.Fatalf("local prompt routing mismatch: meshCalls=%d createCalls=%d path=%q provider=%q",
			meshCalls, createCalls, promptPath, promptProvider)
	}

	// Release prompt -> fallback reply syncs into assistant item and ticker stops.
	close(releasePrompt)
	waitCondition(t, 2*time.Second, "assistant turn completed with fallback reply", func() bool {
		return !studio.Snapshot().Streaming
	})

	tt.Frame()
	if !tt.HasText("Fallback reply synced cleanly from prompt response.") {
		t.Fatalf("expected fallback reply rendered in timeline: %v", tt.Texts())
	}
	if !tt.HasText("Send") {
		t.Fatalf("expected Send button restored after turn completion")
	}
}

func TestInlineApprovalCardRendersAndUnblocksViaApproveClick(t *testing.T) {
	fullCmd := `{"toolCall":{"name":"bash","rawInput":{"command":"git status -sb"}}}`
	diffSHA := protocol.SHA256Hex([]byte(fullCmd))
	var (
		mu             sync.Mutex
		decidedPath    string
		decidedPayload map[string]any
		approved       atomic.Bool
	)

	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch {
		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/sessions":
			_, _ = w.Write([]byte(`{"sessions":[]}`))
		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/approvals":
			if approved.Load() {
				_, _ = w.Write([]byte(`{"approvals":[]}`))
				return
			}
			_, _ = w.Write([]byte(fmt.Sprintf(`{
				"approvals": [{
					"challenge": {
						"approvalId": "apr-tool-001",
						"taskId": "sess-live-apr",
						"lane": "guarded",
						"channel": "dev",
						"action": "acp.permission.bash",
						"summary": "ACP tool permission request 'bash' (command: git status -sb)",
						"diffSha256": %q,
						"diffPreview": %q,
						"expiresAt": "2026-12-05T00:00:00Z",
						"nonce": "nonce-inline-123"
					},
					"status": "pending"
				}]
			}`, diffSHA, fullCmd)))
		case r.Method == http.MethodPost && r.URL.Path == "/api/v1/approvals/apr-tool-001/decide":
			var body map[string]any
			_ = json.NewDecoder(r.Body).Decode(&body)
			mu.Lock()
			decidedPath = r.URL.Path
			decidedPayload = body
			mu.Unlock()
			approved.Store(true)
			_, _ = w.Write([]byte(`{"status":"approved","challenge":{"approvalId":"apr-tool-001"}}`))
		default:
			http.NotFound(w, r)
		}
	}))
	defer srv.Close()

	studio := newTestStudio(t, channel.Dev)
	defer func() {
		studio.Close()
		studio.asyncWg.Wait()
	}()
	studio.client.UseHTTP(srv.URL, daemon.ModeHTTP, "")
	studio.syncConnectedDaemonMetadata(context.Background())

	// Simulate an active turn receiving an awaiting_approval tool group event.
	studio.RunOnUI(func() {
		sess := studio.activeSession()
		sess.ID = "sess-live-apr"
		sess.Synced = true
		sess.Items = []*TimelineItem{
			{ID: "u-1", Kind: TimelineMarkdown, IsUser: true, Author: "You", Markdown: "Check git status", Done: true},
			{ID: "a-1", Kind: TimelineMarkdown, Author: "Pi", StartedAt: time.Now(), PhaseLabel: "Running bash…", Done: false},
		}
		studio.streaming = true
		studio.ApplyStreamEvent(protocol.DaemonStreamEvent{
			Event:          protocol.EventToolActivityGroup,
			SessionID:      "sess-live-apr",
			TurnID:         "sess-live-apr:approval",
			GroupID:        "apr-tool-001",
			Status:         "awaiting_approval",
			SemanticLabel:  "Awaiting approval: bash",
			CompletedCount: protocol.Ptr(uint32(0)),
			TotalCount:     protocol.Ptr(uint32(1)),
			Steps: []protocol.ToolActivityStep{
				{StepID: "apr-tool-001", Category: "exec", Title: "bash", Target: protocol.Ptr("git status -sb"), Status: "awaiting_approval"},
			},
		})
	})

	waitCondition(t, 2*time.Second, "pending approval synced into Studio", func() bool {
		var n int
		studio.RunOnUI(func() {
			n = studio.pendingApprovalCount()
		})
		return n == 1
	})

	tt := ui.NewTester(studio.View, 1360, 1000)
	for _, want := range []string{"Approval required", "ACP tool permission request 'bash'", "Show details", "Approve", "Deny"} {
		if !tt.HasText(want) {
			t.Fatalf("inline approval card missing %q (texts: %v)", want, tt.Texts())
		}
	}

	// Expand details inline and verify command preview appears.
	if err := tt.Click("Show details"); err != nil {
		t.Fatalf("click Show details: %v", err)
	}
	if !tt.HasText("git status -sb") {
		t.Fatalf("expanded inline approval details missing command preview")
	}

	// Click Approve inline -> sends POST /api/v1/approvals/apr-tool-001/decide with real diffSha256 & nonce.
	if err := tt.Click("Approve"); err != nil {
		t.Fatalf("click inline Approve: %v", err)
	}
	waitCondition(t, 2*time.Second, "inline approval submitted to daemon", func() bool {
		mu.Lock()
		defer mu.Unlock()
		return decidedPath == "/api/v1/approvals/apr-tool-001/decide"
	})

	mu.Lock()
	defer mu.Unlock()
	if decidedPayload["decision"] != "approve" || decidedPayload["diffSha256"] != diffSHA || decidedPayload["nonce"] != "nonce-inline-123" {
		t.Fatalf("unexpected inline approval payload: %+v", decidedPayload)
	}
}

func TestRealStopCancelsInflightPromptAndCallsBackendCancel(t *testing.T) {
	promptStarted := make(chan struct{}, 1)
	promptCanceled := make(chan struct{}, 1)
	cancelCalled := make(chan string, 1)

	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch {
		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/sessions":
			_, _ = w.Write([]byte(`{"sessions":[]}`))
		case r.Method == http.MethodPost && r.URL.Path == "/api/v1/sessions":
			w.WriteHeader(http.StatusCreated)
			_, _ = w.Write([]byte(`{"session_id":"sess-stop-42","genui_mode":"plain"}`))
		case r.Method == http.MethodPost && r.URL.Path == "/api/v1/sessions/sess-stop-42/prompt":
			_, _ = io.Copy(io.Discard, r.Body)
			select {
			case promptStarted <- struct{}{}:
			default:
			}
			<-r.Context().Done()
			select {
			case promptCanceled <- struct{}{}:
			default:
			}
		case r.Method == http.MethodPost && r.URL.Path == "/api/v1/sessions/sess-stop-42/cancel":
			select {
			case cancelCalled <- r.URL.Path:
			default:
			}
			_, _ = w.Write([]byte(`{"cancelled":true}`))
		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/approvals":
			_, _ = w.Write([]byte(`{"approvals":[]}`))
		default:
			http.NotFound(w, r)
		}
	}))
	defer srv.Close()
	defer srv.CloseClientConnections()

	studio := newTestStudio(t, channel.Dev)
	defer func() {
		studio.Close()
		studio.asyncWg.Wait()
	}()
	studio.client.UseHTTP(srv.URL, daemon.ModeHTTP, "")
	studio.syncConnectedDaemonMetadata(context.Background())

	studio.RunOnUI(func() {
		studio.sendUserMessage("Run a long diagnostic")
	})

	select {
	case <-promptStarted:
	case <-time.After(2 * time.Second):
		t.Fatal("timed out waiting for prompt to start")
	}

	tt := ui.NewTester(studio.View, 1360, 860)
	if err := tt.Click("Stop"); err != nil {
		t.Fatalf("click Stop button: %v", err)
	}

	select {
	case <-promptCanceled:
	case <-time.After(2 * time.Second):
		t.Fatal("Stop button did not cancel in-flight /prompt request")
	}
	select {
	case p := <-cancelCalled:
		if p != "/api/v1/sessions/sess-stop-42/cancel" {
			t.Fatalf("unexpected cancel path %q", p)
		}
	case <-time.After(2 * time.Second):
		t.Fatal("Stop button did not call backend POST /api/v1/sessions/{id}/cancel")
	}

	tt.Frame()
	if studio.Snapshot().Streaming {
		t.Fatal("expected streaming == false after Stop")
	}
	if !tt.HasText("Stopped by user") {
		t.Fatalf("expected Stopped by user indicator after Stop: %v", tt.Texts())
	}
}

func TestRealWorkspaceChangesRendersInChangesPanel(t *testing.T) {
	var changesCalls atomic.Int32

	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch {
		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/sessions":
			_, _ = w.Write([]byte(`{"sessions":[]}`))
		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/approvals":
			_, _ = w.Write([]byte(`{"approvals":[]}`))
		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/workspace/changes":
			changesCalls.Add(1)
			_, _ = w.Write([]byte(`{
				"cwd": "/srv/workspaces/animus",
				"isGitRepo": true,
				"branch": "feat/v0.5-live-ux-redesign",
				"files": [
					{"path": "desktop/internal/uiapp/theme.go", "status": "M", "additions": 45, "deletions": 46},
					{"path": "desktop/internal/uiapp/welcome_view.go", "status": "A", "additions": 280, "deletions": 0}
				]
			}`))
		default:
			http.NotFound(w, r)
		}
	}))
	defer srv.Close()

	studio := newTestStudio(t, channel.Dev)
	defer func() {
		studio.Close()
		studio.asyncWg.Wait()
	}()
	studio.client.UseHTTP(srv.URL, daemon.ModeHTTP, "")

	studio.syncConnectedDaemonMetadata(context.Background())

	tt := ui.NewTester(studio.View, 1360, 1000)
	if err := tt.Click("Changes"); err != nil {
		t.Fatalf("click Changes tab: %v", err)
	}

	for _, want := range []string{
		"feat/v0.5-live-ux-redesign",
		"/srv/workspaces/animus",
		"desktop/internal/uiapp/theme.go",
		"+45 -46",
		"desktop/internal/uiapp/welcome_view.go",
		"+280 -0",
	} {
		if !tt.HasText(want) {
			t.Fatalf("Changes panel missing real workspace change %q (texts: %v)", want, tt.Texts())
		}
	}

	before := changesCalls.Load()
	if err := tt.Click("Refresh"); err != nil {
		t.Fatalf("click Refresh in Changes panel: %v", err)
	}
	waitCondition(t, 2*time.Second, "Refresh button re-queries /api/v1/workspace/changes", func() bool {
		return changesCalls.Load() > before
	})
}
