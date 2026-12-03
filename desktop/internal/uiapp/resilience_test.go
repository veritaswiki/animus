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

func waitCondition(t *testing.T, timeout time.Duration, desc string, cond func() bool) {
	t.Helper()
	deadline := time.Now().Add(timeout)
	for time.Now().Before(deadline) {
		if cond() {
			return
		}
		time.Sleep(10 * time.Millisecond)
	}
	t.Fatalf("timed out waiting for %s", desc)
}

func TestHandleWidgetActionConcurrentModeSwitchNoRace(t *testing.T) {
	var actionCalls atomic.Int32
	var legacyFieldSeen atomic.Bool

	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Method == http.MethodPost && strings.HasPrefix(r.URL.Path, "/api/v1/artifacts/") && strings.HasSuffix(r.URL.Path, "/action") {
			var body map[string]any
			if err := json.NewDecoder(r.Body).Decode(&body); err == nil {
				if _, hasLegacy := body["artifact_id"]; hasLegacy {
					legacyFieldSeen.Store(true)
				}
				if body["actionId"] == "refresh_metrics" {
					actionCalls.Add(1)
				}
			}
			_, _ = w.Write([]byte(`{"accepted":true,"artifactId":"w-race-1"}`))
			return
		}
		http.NotFound(w, r)
	}))
	defer srv.Close()

	studio := newTestStudio(t, channel.Dev)
	defer func() {
		studio.Close()
		studio.asyncWg.Wait()
	}()

	studio.client.UseHTTP(srv.URL, daemon.ModeHTTP, "")

	var wg sync.WaitGroup
	// Goroutine group A: simulate widget:// background callbacks firing handleWidgetAction concurrently.
	for i := 0; i < 8; i++ {
		wg.Add(1)
		go func(idx int) {
			defer wg.Done()
			payload := []byte(`{"actionId":"refresh_metrics","seq":` + fmt.Sprintf("%d", idx) + `}`)
			for j := 0; j < 10; j++ {
				studio.handleWidgetAction("w-race-1", payload)
			}
		}(i)
	}

	// Goroutine B: concurrently toggle transport mode between HTTP and Offline.
	wg.Add(1)
	go func() {
		defer wg.Done()
		for i := 0; i < 20; i++ {
			if i%2 == 0 {
				studio.client.SetOffline()
			} else {
				studio.client.UseHTTP(srv.URL, daemon.ModeHTTP, "")
			}
			_ = studio.Snapshot()
		}
		studio.client.UseHTTP(srv.URL, daemon.ModeHTTP, "")
	}()

	// Goroutine C: headless UI renders concurrently.
	tt := ui.NewTester(studio.View, 1200, 800)
	for i := 0; i < 5; i++ {
		tt.Advance(16 * time.Millisecond)
	}

	wg.Wait()
	// Fire one guaranteed online action and wait for delivery.
	studio.client.UseHTTP(srv.URL, daemon.ModeHTTP, "")
	studio.handleWidgetAction("w-race-1", []byte(`{"actionId":"refresh_metrics"}`))
	waitCondition(t, 2*time.Second, "at least one widget action delivered", func() bool {
		return actionCalls.Load() >= 1
	})
	if legacyFieldSeen.Load() {
		t.Fatal("SubmitWidgetAction must never send legacy artifact_id field")
	}
}

func TestSSEReconnectWithExponentialBackoffAndRecovery(t *testing.T) {
	var healthCalls atomic.Int32
	var sseCalls atomic.Int32
	var sawReconnecting atomic.Bool

	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch r.URL.Path {
		case "/api/v1/health":
			n := healthCalls.Add(1)
			// Fail health on attempt 2 (daemon restarting) so backoff + reconnecting state is observed.
			if n == 2 {
				http.Error(w, "restarting", http.StatusServiceUnavailable)
				return
			}
			_, _ = w.Write([]byte(`{"status":"ok","channel":"dev","version":"0.1.1"}`))

		case "/api/v1/events":
			n := sseCalls.Add(1)
			w.Header().Set("Content-Type", "text/event-stream")
			flusher, _ := w.(http.Flusher)
			if n == 1 {
				// First stream sends one event then drops (EOF), simulating daemon restart.
				fmt.Fprintln(w, `data: {"event":"text_delta","session_id":"sess-welcome","turn":10,"delta":"before-restart"}`)
				fmt.Fprintln(w)
				if flusher != nil {
					flusher.Flush()
				}
				return
			}
			// Second stream delivers recovery event and stays open until canceled.
			fmt.Fprintln(w, `data: {"event":"text_delta","session_id":"sess-welcome","turn":11,"delta":"recovered-after-restart"}`)
			fmt.Fprintln(w)
			if flusher != nil {
				flusher.Flush()
			}
			<-r.Context().Done()

		case "/api/v1/approvals":
			_, _ = w.Write([]byte(`{"approvals":[]}`))

		case "/api/v1/ops/status":
			_, _ = w.Write([]byte(`{"channel":"dev","daemonVersion":"0.1.1","acpPoolReady":1,"relayConnected":true}`))

		default:
			http.NotFound(w, r)
		}
	}))
	defer srv.Close()

	studio := newTestStudio(t, channel.Dev)
	studio.sseBackoffBase = 25 * time.Millisecond
	studio.sseBackoffMax = 100 * time.Millisecond

	studio.selectFleetTarget(daemon.Target{
		ID:      "local-http",
		Mode:    daemon.ModeHTTP,
		Address: srv.URL,
	})

	waitCondition(t, 3*time.Second, "SSE reconnect and recovery event", func() bool {
		snap := studio.Snapshot()
		if snap.Reconnecting {
			sawReconnecting.Store(true)
		}
		var found bool
		studio.RunOnUI(func() {
			for _, it := range studio.activeSession().Items {
				if strings.Contains(it.Markdown, "recovered-after-restart") {
					found = true
				}
			}
		})
		return found && !snap.Reconnecting && sseCalls.Load() >= 2 && healthCalls.Load() >= 3
	})

	if !sawReconnecting.Load() && healthCalls.Load() < 3 {
		t.Fatalf("expected reconnect cycle after SSE drop; healthCalls=%d sseCalls=%d", healthCalls.Load(), sseCalls.Load())
	}

	// Verify Close() cancels the live SSE loop and drains all goroutines cleanly.
	studio.Close()
	done := make(chan struct{})
	go func() {
		studio.asyncWg.Wait()
		close(done)
	}()
	select {
	case <-done:
	case <-time.After(2 * time.Second):
		t.Fatal("Studio.Close() leaked background SSE/async goroutines")
	}
}

func TestSelectFleetTargetCancelsOldSSEAndCloseCancelsAsync(t *testing.T) {
	sse1Canceled := make(chan struct{}, 1)
	sse1Connected := make(chan struct{}, 1)
	slowPromptCanceled := make(chan struct{}, 1)
	slowPromptStarted := make(chan struct{}, 1)

	srv1 := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch r.URL.Path {
		case "/api/v1/health":
			_, _ = w.Write([]byte(`{"status":"ok","channel":"dev","version":"0.1.1"}`))
		case "/api/v1/events":
			w.Header().Set("Content-Type", "text/event-stream")
			if f, ok := w.(http.Flusher); ok {
				f.Flush()
			}
			select {
			case sse1Connected <- struct{}{}:
			default:
			}
			<-r.Context().Done()
			select {
			case sse1Canceled <- struct{}{}:
			default:
			}
		case "/api/v1/approvals":
			_, _ = w.Write([]byte(`{"approvals":[]}`))
		default:
			if strings.HasSuffix(r.URL.Path, "/prompt") {
				// Drain request body so net/http server starts background-read and detects client disconnect on ctx cancel.
				_, _ = io.Copy(io.Discard, r.Body)
				select {
				case slowPromptStarted <- struct{}{}:
				default:
				}
				<-r.Context().Done()
				select {
				case slowPromptCanceled <- struct{}{}:
				default:
				}
				return
			}
			http.NotFound(w, r)
		}
	}))
	defer srv1.Close()
	defer srv1.CloseClientConnections()

	studio := newTestStudio(t, channel.Dev)
	studio.sseBackoffBase = 20 * time.Millisecond
	studio.selectFleetTarget(daemon.Target{
		ID:      "local-http",
		Mode:    daemon.ModeHTTP,
		Address: srv1.URL,
	})

	select {
	case <-sse1Connected:
	case <-time.After(2 * time.Second):
		t.Fatal("timed out waiting for initial SSE connection")
	}

	// Kick off a slow prompt in-flight against srv1.
	studio.sendUserMessage("long running task")
	select {
	case <-slowPromptStarted:
	case <-time.After(2 * time.Second):
		t.Fatal("timed out waiting for slow prompt request")
	}

	// Switching target to Relay MUST explicitly cancel the old SSE context immediately.
	studio.selectFleetTarget(daemon.Target{
		ID:      "relay-app",
		Mode:    daemon.ModeRelay,
		Address: srv1.URL,
	})
	select {
	case <-sse1Canceled:
	case <-time.After(2 * time.Second):
		t.Fatal("selectFleetTarget failed to cancel previous SSE stream")
	}

	// Closing Studio MUST cancel all derived async goroutines (including slow prompt).
	studio.Close()
	select {
	case <-slowPromptCanceled:
	case <-time.After(2 * time.Second):
		t.Fatal("Studio.Close() failed to cancel derived async prompt goroutine")
	}

	done := make(chan struct{})
	go func() {
		studio.asyncWg.Wait()
		close(done)
	}()
	select {
	case <-done:
	case <-time.After(2 * time.Second):
		t.Fatal("Studio.Close() did not exit all goroutines cleanly")
	}
}

func TestMultipleAnimusCardFencesRenderWithUniqueKeys(t *testing.T) {
	studio := newTestStudio(t, channel.Dev)
	defer studio.Close()

	card1 := `{"schema_version":"1.0","title":"Fence Card Alpha","blocks":[{"type":"summary","headline":"Alpha Headline","body":"First inline fence card."},{"type":"compare_table","columns":["Key","Val"],"rows":[["a","1"]]}]}`
	card2 := `{"schema_version":"1.0","title":"Fence Card Beta","blocks":[{"type":"summary","headline":"Beta Headline","body":"Second inline fence card in same message."},{"type":"compare_table","columns":["Key","Val"],"rows":[["b","2"]]}]}`
	card3 := `{"schema_version":"1.0","title":"Fence Card Gamma","blocks":[{"type":"summary","headline":"Gamma Headline","body":"Third fence card in second message."},{"type":"compare_table","columns":["Key","Val"],"rows":[["c","3"]]}]}`

	sess := studio.activeSession()
	sess.Items = []*TimelineItem{
		{
			ID:        "multi-fence-1",
			Kind:      TimelineMarkdown,
			Author:    "Animus",
			Timestamp: "12:00",
			Markdown:  "Intro:\n\n```animus-card\n" + card1 + "\n```\n\nMiddle:\n\n```animus-card\n" + card2 + "\n```\n",
			Done:      true,
		},
		{
			ID:        "multi-fence-2",
			Kind:      TimelineMarkdown,
			Author:    "Animus",
			Timestamp: "12:01",
			Markdown:  "Second message:\n\n```animus-card\n" + card3 + "\n```\n",
			Done:      true,
		},
	}

	tt := ui.NewTester(studio.View, 1360, 1400)
	tt.Advance(300 * time.Millisecond)

	for _, want := range []string{"Fence Card Alpha", "Fence Card Beta", "Fence Card Gamma"} {
		if !tt.HasText(want) {
			t.Fatalf("missing rendered animus-card fence %q", want)
		}
	}
	// Each of the 3 compare_table blocks inside the 3 animus-card fences MUST get its own unique table state key.
	if len(studio.cardState.tables) != 3 {
		t.Fatalf("expected 3 distinct CompareTable keys for 3 animus-card fences (no static fence-card collision), got %d keys: %v",
			len(studio.cardState.tables), studio.cardState.tableOrder)
	}
}

func TestApprovalUsesRealChallengeRefusesTruncatedAndRollsBackOnError(t *testing.T) {
	// 1. Truncated preview ("..." suffix) must NEVER compute a bogus SHA-256.
	st := NewCardRenderState()
	trunc := st.diffEntry("k-trunc", "prop-trunc", "big.rs", "-old\n+new...", true)
	if trunc.diffSHA256 != "" || !trunc.truncated {
		t.Fatalf("truncated preview must not be hashed, got sha=%q truncated=%v", trunc.diffSHA256, trunc.truncated)
	}

	// 2. Online submitApproval resolves real apr-* approvalId, full diffSha256, and nonce via GET /api/v1/approvals,
	//    and rolls back optimistic UI verdict on daemon error.
	fullDiff := "--- a/stop.rs\n+++ b/stop.rs\n@@ -1 +1 @@\n-old\n+new\n"
	fullSHA := protocol.SHA256Hex([]byte(fullDiff))
	var gotPath string
	var gotBody map[string]any
	var shouldFail atomic.Bool

	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch {
		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/approvals":
			_, _ = w.Write([]byte(fmt.Sprintf(`{
				"approvals": [{
					"challenge": {
						"approvalId": "apr-real-999",
						"taskId": "prop-real-1",
						"lane": "guarded",
						"channel": "dev",
						"action": "evolution.apply",
						"summary": "Real Guarded Patch",
						"diffSha256": %q,
						"expiresAt": "2026-12-04T00:00:00Z",
						"nonce": "nonce-real-777"
					},
					"status": "pending"
				}]
			}`, fullSHA)))

		case r.Method == http.MethodPost && strings.HasPrefix(r.URL.Path, "/api/v1/approvals/") && strings.HasSuffix(r.URL.Path, "/decide"):
			gotPath = r.URL.Path
			_ = json.NewDecoder(r.Body).Decode(&gotBody)
			if shouldFail.Load() {
				http.Error(w, "conflict", http.StatusConflict)
				return
			}
			_, _ = w.Write([]byte(`{"status":"approved","challenge":{"approvalId":"apr-real-999"}}`))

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

	// First test rollback on daemon 409 error.
	shouldFail.Store(true)
	studio.submitApproval("prop-real-1", "approve:prop-real-1", "approve", "")
	waitCondition(t, 2*time.Second, "approval verdict rollback on 409", func() bool {
		return studio.Snapshot().NoticeLevel == ToneDanger
	})
	studio.RunOnUI(func() {
		if got := studio.cardState.ApprovalVerdict("prop-real-1"); got != "" {
			t.Fatalf("expected optimistic verdict rolled back on daemon error, got %q", got)
		}
	})

	// Now succeed and verify exact wire path, diffSha256, and nonce.
	shouldFail.Store(false)
	studio.submitApproval("prop-real-1", "approve:prop-real-1", "approve", "")
	waitCondition(t, 2*time.Second, "approval success recorded", func() bool {
		return studio.Snapshot().NoticeLevel == ToneSuccess
	})
	if gotPath != "/api/v1/approvals/apr-real-999/decide" {
		t.Fatalf("approval POST path = %q, want /api/v1/approvals/apr-real-999/decide", gotPath)
	}
	if gotBody["diffSha256"] != fullSHA || gotBody["nonce"] != "nonce-real-777" || gotBody["decision"] != "approve" {
		t.Fatalf("unexpected approval decide payload: %+v", gotBody)
	}
}

func TestStreamEventsUnitReworkDagUpdateAndPerSessionMeter(t *testing.T) {
	studio := newTestStudio(t, channel.Dev)
	defer studio.Close()

	// Create second session and verify per-session ContextMeter isolation.
	studio.ApplyStreamEvent(protocol.DaemonStreamEvent{
		Event:     protocol.EventSessionStarted,
		SessionID: "sess-second",
		GenUiMode: protocol.GenUiModeCompact,
	})
	studio.ApplyStreamEvent(protocol.DaemonStreamEvent{
		Event: protocol.EventContextMeterUpdated,
		Meter: &protocol.ContextMeter{
			SessionID:           "sess-second",
			Turn:                9,
			InputTokens:         300_000,
			ContextWindowTokens: 1_000_000,
		},
	})
	if studio.activeMeter().SessionID != "sess-second" || studio.activeMeter().InputTokens != 300_000 {
		t.Fatalf("unexpected sess-second meter: %+v", studio.activeMeter())
	}
	welcome := studio.findSessionByID("sess-welcome")
	if welcome == nil || welcome.Meter.InputTokens == 300_000 {
		t.Fatalf("sess-welcome meter must remain isolated from sess-second: %+v", welcome)
	}

	// Switch back to welcome session and test EventDagNodeUpdated + EventUnitReworkIssued.
	studio.findOrCreateSession("sess-welcome", "")
	studio.ApplyStreamEvent(protocol.DaemonStreamEvent{
		Event:  protocol.EventDagNodeUpdated,
		DagID:  "dag-release-01",
		NodeID: "n3",
		State:  protocol.DagNodeStateSucceeded,
	})
	var n3State protocol.DagNodeState
	for _, it := range studio.activeSession().Items {
		if it.Kind == TimelineCard && it.Card != nil {
			for _, blk := range it.Card.Blocks {
				if blk.Type == protocol.BlockTypeDagStatus && blk.DagID == "dag-release-01" {
					for _, nd := range blk.Nodes {
						if nd.NodeID == "n3" {
							n3State = nd.State
						}
					}
				}
			}
		}
	}
	if n3State != protocol.DagNodeStateSucceeded {
		t.Fatalf("expected DAG node n3 updated to succeeded, got %q", n3State)
	}

	studio.ApplyStreamEvent(protocol.DaemonStreamEvent{
		Event: protocol.EventUnitReworkIssued,
		Ticket: &protocol.UnitReworkTicket{
			UnitID:         "unit-desktop",
			FailedGate:     "mygo-vet",
			FixInstruction: "Add c.Key inside loop",
			Round:          3,
		},
	})
	if snap := studio.Snapshot(); snap.NoticeLevel != ToneDanger || !strings.Contains(snap.StatusMessage, "unit-desktop") {
		t.Fatalf("expected circuit-broken rework notice at ToneDanger, got %+v", snap)
	}

	// Ensure context cancellation works cleanly on unused helper calls.
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	if sleepContext(ctx, time.Second) {
		t.Fatal("sleepContext should return false immediately on canceled context")
	}
}
