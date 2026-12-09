package tui

import (
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/veritaswiki/animus/go/internal/flywheel"
	"github.com/veritaswiki/animus/go/internal/kguard"
	"github.com/veritaswiki/animus/go/internal/session"
)

func writeTempQueue(t *testing.T, dir, name string, items []flywheel.FrontierQueueItem) string {
	t.Helper()
	raw, err := json.MarshalIndent(map[string]any{"items": items}, "", "  ")
	if err != nil {
		t.Fatalf("marshal queue: %v", err)
	}
	fullPath := filepath.Join(dir, name)
	if err := os.WriteFile(fullPath, raw, 0o600); err != nil {
		t.Fatalf("write queue: %v", err)
	}
	return fullPath
}

func TestLiveAutoPumpAndExecutorStatusMetrics(t *testing.T) {
	var dispatchedCount atomic.Int32
	execSrv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		switch {
		case r.Method == http.MethodGet && r.URL.Path == "/status":
			_ = json.NewEncoder(w).Encode(flywheel.ExecutorPoolStatus{
				ActiveCount:  int(dispatchedCount.Load()),
				QueuedCount:  1,
				MaxSlots:     4,
				CircuitState: flywheel.CircuitClosed,
				Healthy:      true,
				WindowBudget: 20,
				WindowUsed:   int(dispatchedCount.Load()),
			})
		case r.Method == http.MethodPost && r.URL.Path == "/dispatch":
			var spec flywheel.ExecutionSpec
			_ = json.NewDecoder(r.Body).Decode(&spec)
			dispatchedCount.Add(1)
			_ = json.NewEncoder(w).Encode(flywheel.ExecutionHandle{
				RemoteID: "rem-" + spec.TaskID,
				TaskID:   spec.TaskID,
				Status:   "dispatched",
			})
		default:
			http.NotFound(w, r)
		}
	}))
	defer execSrv.Close()

	dir := t.TempDir()
	queuePath := writeTempQueue(t, dir, "frontier-queue.json", []flywheel.FrontierQueueItem{
		{
			ID:           "pump-task-1",
			Repo:         "animus",
			Status:       "ready",
			Priority:     10,
			WriteDomains: []string{"go/internal/tui/bridge.go"},
		},
		{
			ID:           "pump-task-2",
			Repo:         "animus",
			Status:       "ready",
			Priority:     20,
			WriteDomains: []string{"go/internal/tui/session_bridge.go"},
		},
	})

	cp := newTestControlPlane(t, false)
	cp.SetStateClassOwner(flywheel.ClassControlPlane, "tui-cp")

	provider, err := flywheel.NewHTTPExecutorProvider(flywheel.HTTPExecutorConfig{
		EndpointURL: execSrv.URL,
		Timeout:     2 * time.Second,
	})
	if err != nil {
		t.Fatalf("NewHTTPExecutorProvider: %v", err)
	}
	autoPump, err := flywheel.NewAutoPump(cp, provider, flywheel.AutoPumpConfig{
		QueuePath: queuePath,
		Owner:     "tui-cp",
		MaxSlots:  4,
	})
	if err != nil {
		t.Fatalf("NewAutoPump: %v", err)
	}
	bridge := NewAutoPumpBridge(autoPump)

	ctrl, err := NewController(Config{
		ControlPlane:      cp,
		ControlPlaneOwner: "tui-cp",
		Executor:          provider,
		OnPump:            bridge.Tick,
		PumpBridge:        bridge,
	})
	if err != nil {
		t.Fatalf("NewController: %v", err)
	}

	st := ctrl.State()
	if st.Overview.Executor.MaxSlots != 4 || st.Overview.Executor.ActiveCount != 0 || st.Overview.Executor.CircuitState != flywheel.CircuitClosed {
		t.Fatalf("unexpected initial live executor metrics: %+v", st.Overview.Executor)
	}

	st, err = ctrl.ExecuteCommand("/pump")
	if err != nil {
		t.Fatalf("expected /pump to succeed, got err=%v status=%q", err, st.StatusLine)
	}
	if st.StatusIsError || !strings.Contains(st.StatusLine, "dispatched=2") {
		t.Fatalf("expected dispatched=2 banner, got err=%v status=%q", st.StatusIsError, st.StatusLine)
	}
	if st.Overview.Executor.ActiveCount != 2 || st.Overview.Executor.MaxSlots != 4 {
		t.Fatalf("expected live slot metrics 2/4 after /pump, got %+v", st.Overview.Executor)
	}
	if rep, ok := bridge.LastReport(); !ok || len(rep.Dispatched) != 2 {
		t.Fatalf("expected bridge LastReport with 2 dispatched items, got ok=%v rep=%+v", ok, rep)
	}
	for _, id := range []string{"pump-task-1", "pump-task-2"} {
		rec, ok := cp.GetTask(id)
		if !ok || rec.State != flywheel.StateDispatched {
			t.Fatalf("expected %s to be Dispatched, got ok=%v state=%s", id, ok, rec.State)
		}
	}
}

func TestSessionBridgePersistenceAndReloadParity(t *testing.T) {
	execSrv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		switch {
		case r.Method == http.MethodGet && r.URL.Path == "/status":
			_ = json.NewEncoder(w).Encode(flywheel.ExecutorPoolStatus{
				ActiveCount:  0,
				MaxSlots:     4,
				CircuitState: flywheel.CircuitClosed,
				Healthy:      true,
			})
		case r.Method == http.MethodPost && r.URL.Path == "/dispatch":
			var spec flywheel.ExecutionSpec
			_ = json.NewDecoder(r.Body).Decode(&spec)
			_ = json.NewEncoder(w).Encode(flywheel.ExecutionHandle{
				RemoteID: "rem-" + spec.TaskID,
				TaskID:   spec.TaskID,
				Status:   "accepted",
			})
		default:
			http.NotFound(w, r)
		}
	}))
	defer execSrv.Close()

	dir := t.TempDir()
	sessDir := filepath.Join(dir, "sessions")
	cp := newTestControlPlane(t, false)
	cp.SetStateClassOwner(flywheel.ClassControlPlane, "tui-cp")
	provider, err := flywheel.NewHTTPExecutorProvider(flywheel.HTTPExecutorConfig{EndpointURL: execSrv.URL})
	if err != nil {
		t.Fatalf("NewHTTPExecutorProvider: %v", err)
	}

	ctrl, err := NewController(Config{
		ControlPlane:      cp,
		SessionDir:        sessDir,
		ControlPlaneOwner: "tui-cp",
		Executor:          provider,
	})
	if err != nil {
		t.Fatalf("NewController: %v", err)
	}

	st, err := ctrl.ExecuteCommand("/session new alpha-ops")
	if err != nil || st.ActiveSessionID != "alpha-ops" || st.FocusedPane != PaneSessions {
		t.Fatalf("expected /session new alpha-ops to succeed, err=%v st=%+v", err, st)
	}

	st, err = ctrl.ExecuteCommand("inspect queue health")
	if err != nil || st.StatusIsError {
		t.Fatalf("expected free-text prompt to dispatch, err=%v status=%q", err, st.StatusLine)
	}
	if len(st.ActiveTurns) != 2 {
		t.Fatalf("expected 2 turns (user+assistant), got %d", len(st.ActiveTurns))
	}

	st, err = ctrl.ExecuteCommand("/run animus go/internal/tui/render.go check layout width")
	if err != nil || st.StatusIsError {
		t.Fatalf("expected /run to dispatch, err=%v status=%q", err, st.StatusLine)
	}
	if len(st.ActiveTurns) != 4 {
		t.Fatalf("expected 4 turns after /run, got %d", len(st.ActiveTurns))
	}

	frame := RenderFrame(st, 80, 24)
	lines := strings.Split(frame, "\n")
	if len(lines) != 24 {
		t.Fatalf("expected 24 lines in 80x24 session layout, got %d", len(lines))
	}
	for i, ln := range lines {
		if vis := VisibleLen(ln); vis > 80 {
			t.Fatalf("line %d exceeds 80 cols: vis=%d", i, vis)
		}
	}
	plain := SanitizeTerminalText(frame)
	if !strings.Contains(plain, "SESSION [alpha-ops]") || !strings.Contains(plain, "inspect queue health") {
		t.Fatalf("expected active session preview in 80x24 frame, got:\n%s", plain)
	}

	reloadedCtrl, err := NewController(Config{
		ControlPlane:      cp,
		SessionDir:        sessDir,
		ControlPlaneOwner: "tui-cp",
		Executor:          provider,
	})
	if err != nil {
		t.Fatalf("reload NewController: %v", err)
	}
	st2, err := reloadedCtrl.ExecuteCommand("/sessions")
	if err != nil || len(st2.Sessions) != 1 || st2.Sessions[0].ID != "alpha-ops" || st2.Sessions[0].Turns != 4 {
		t.Fatalf("unexpected reloaded sessions: err=%v sessions=%+v", err, st2.Sessions)
	}
	st2, err = reloadedCtrl.ExecuteCommand("/session use alpha-ops")
	if err != nil || st2.ActiveSessionID != "alpha-ops" || len(st2.ActiveTurns) != 4 {
		t.Fatalf("unexpected /session use after reload: err=%v active=%q turns=%d", err, st2.ActiveSessionID, len(st2.ActiveTurns))
	}
	if st2.ActiveTurns[0].Role != "user" || st2.ActiveTurns[0].Content != "inspect queue health" {
		t.Fatalf("reloaded turn 0 mismatch: %+v", st2.ActiveTurns[0])
	}
}

func TestFailClosedKGuardExecutor5xxTimeoutAndCorruptQueue(t *testing.T) {
	dir := t.TempDir()
	sessDir := filepath.Join(dir, "sessions")
	cp := newTestControlPlane(t, true)
	cp.SetStateClassOwner(flywheel.ClassControlPlane, "tui-cp")

	err500Srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		http.Error(w, "internal failure", http.StatusInternalServerError)
	}))
	defer err500Srv.Close()

	provider500, err := flywheel.NewHTTPExecutorProvider(flywheel.HTTPExecutorConfig{
		EndpointURL: err500Srv.URL,
		Timeout:     500 * time.Millisecond,
	})
	if err != nil {
		t.Fatalf("NewHTTPExecutorProvider(500): %v", err)
	}

	ctrl, err := NewController(Config{
		ControlPlane:      cp,
		SessionDir:        sessDir,
		ControlPlaneOwner: "tui-cp",
		Executor:          provider500,
		ExecutorTimeout:   150 * time.Millisecond,
	})
	if err != nil {
		t.Fatalf("NewController: %v", err)
	}
	if _, err := ctrl.ExecuteCommand("/session new fail-closed"); err != nil {
		t.Fatalf("/session new: %v", err)
	}

	st, err := ctrl.ExecuteCommand("/run animus go/go.mod mutate build file")
	if err == nil || !st.StatusIsError || !strings.Contains(st.StatusLine, kguard.DenyUnauthorizedBuildFileDiff) {
		t.Fatalf("expected KGuard build-file denial, err=%v status=%q", err, st.StatusLine)
	}

	st, err = ctrl.ExecuteCommand("/run animus go/internal/tui/bridge.go trigger 500")
	if err == nil || !st.StatusIsError || !strings.Contains(st.StatusLine, "Dispatch failed") {
		t.Fatalf("expected fail-closed 500 dispatch error, err=%v status=%q", err, st.StatusLine)
	}
	if st.Overview.Executor.CircuitState != flywheel.CircuitOpen {
		t.Fatalf("expected executor circuit open on 500 status, got %+v", st.Overview.Executor)
	}

	hangDone := make(chan struct{})
	hangSrv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		select {
		case <-time.After(3 * time.Second):
		case <-hangDone:
		}
	}))
	defer func() {
		close(hangDone)
		hangSrv.Close()
	}()

	hangProvider, err := flywheel.NewHTTPExecutorProvider(flywheel.HTTPExecutorConfig{
		EndpointURL: hangSrv.URL,
		Timeout:     5 * time.Second,
	})
	if err != nil {
		t.Fatalf("NewHTTPExecutorProvider(hang): %v", err)
	}

	start := time.Now()
	hangCtrl, err := NewController(Config{
		ControlPlane:      cp,
		ControlPlaneOwner: "tui-cp",
		Executor:          hangProvider,
		ExecutorTimeout:   80 * time.Millisecond,
	})
	if err != nil {
		t.Fatalf("NewController(hang): %v", err)
	}
	if elapsed := time.Since(start); elapsed > 600*time.Millisecond {
		t.Fatalf("Refresh with hanging executor took %v, exceeding bounded timeout isolation", elapsed)
	}
	if hangCtrl.State().Overview.Executor.CircuitState != flywheel.CircuitOpen || hangCtrl.State().ExecutorWarning == "" {
		t.Fatalf("expected fail-closed circuit open + warning on timeout, got %+v", hangCtrl.State())
	}

	corruptQueue := filepath.Join(dir, "corrupt.json")
	if err := os.WriteFile(corruptQueue, []byte("{bad json"), 0o600); err != nil {
		t.Fatalf("write corrupt queue: %v", err)
	}
	corruptPump, err := flywheel.NewAutoPump(cp, nil, flywheel.AutoPumpConfig{QueuePath: corruptQueue, DryRun: true})
	if err != nil {
		t.Fatalf("NewAutoPump(corrupt): %v", err)
	}
	corruptBridge := NewAutoPumpBridge(corruptPump)
	corruptCtrl, err := NewController(Config{ControlPlane: cp, OnPump: corruptBridge.Tick, PumpBridge: corruptBridge})
	if err != nil {
		t.Fatalf("NewController(corrupt): %v", err)
	}
	if st, err := corruptCtrl.ExecuteCommand("/pump"); err == nil || !st.StatusIsError {
		t.Fatalf("expected /pump to fail closed on corrupt queue JSON, err=%v status=%q", err, st.StatusLine)
	}

	realQueue := writeTempQueue(t, dir, "real.json", nil)
	symlinkQueue := filepath.Join(dir, "symlink-queue.json")
	if err := os.Symlink(realQueue, symlinkQueue); err != nil {
		t.Fatalf("symlink: %v", err)
	}
	symPump, err := flywheel.NewAutoPump(cp, nil, flywheel.AutoPumpConfig{QueuePath: symlinkQueue, DryRun: true})
	if err != nil {
		t.Fatalf("NewAutoPump(symlink): %v", err)
	}
	symBridge := NewAutoPumpBridge(symPump)
	symCtrl, err := NewController(Config{ControlPlane: cp, OnPump: symBridge.Tick, PumpBridge: symBridge})
	if err != nil {
		t.Fatalf("NewController(symlink): %v", err)
	}
	if _, err := symCtrl.ExecuteCommand("/pump"); !errors.Is(err, flywheel.ErrQueueSymlinkRejected) {
		t.Fatalf("expected ErrQueueSymlinkRejected on symlink queue, got %v", err)
	}
}

func TestAdversarialANSIInjectionNeutralizedInExecutorAndSession(t *testing.T) {
	execSrv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		switch {
		case r.Method == http.MethodGet && r.URL.Path == "/status":
			_ = json.NewEncoder(w).Encode(flywheel.ExecutorPoolStatus{
				ActiveCount:  1,
				MaxSlots:     4,
				CircuitState: flywheel.CircuitClosed,
				Healthy:      true,
			})
		case r.Method == http.MethodPost && r.URL.Path == "/dispatch":
			_ = json.NewEncoder(w).Encode(flywheel.ExecutionHandle{
				RemoteID: "rem-\x1b]52;c;cHduZWQ=\x07-\x1b[2J-ok",
				TaskID:   "t-ansi",
				Status:   "ok\x1b]0;hijack\x1b\\\u009b31m",
			})
		default:
			http.NotFound(w, r)
		}
	}))
	defer execSrv.Close()

	dir := t.TempDir()
	sessDir := filepath.Join(dir, "sessions")
	cp := newTestControlPlane(t, false)
	cp.SetStateClassOwner(flywheel.ClassControlPlane, "tui-cp")
	provider, err := flywheel.NewHTTPExecutorProvider(flywheel.HTTPExecutorConfig{EndpointURL: execSrv.URL})
	if err != nil {
		t.Fatalf("NewHTTPExecutorProvider: %v", err)
	}

	ctrl, err := NewController(Config{
		ControlPlane:      cp,
		SessionDir:        sessDir,
		ControlPlaneOwner: "tui-cp",
		Executor:          provider,
	})
	if err != nil {
		t.Fatalf("NewController: %v", err)
	}
	if _, err := ctrl.ExecuteCommand("/session new ansi-check"); err != nil {
		t.Fatalf("/session new: %v", err)
	}
	st, err := ctrl.ExecuteCommand("hello \x1b]52;c;evil\x07\x1b[2J world")
	if err != nil {
		t.Fatalf("prompt turn failed: %v", err)
	}

	store, err := session.NewStore(sessDir)
	if err != nil {
		t.Fatalf("session.NewStore: %v", err)
	}
	diskSess, err := store.Load("ansi-check")
	if err != nil {
		t.Fatalf("store.Load: %v", err)
	}
	for _, tr := range diskSess.Turns {
		for _, injected := range []string{"\x1b", "\x07", "\u009b", "52;c;", "hijack"} {
			if strings.Contains(tr.Content, injected) {
				t.Fatalf("persisted turn %d leaked injected sequence %q in %q", tr.Index, injected, tr.Content)
			}
		}
	}

	frame := RenderFrame(st, 100, 28)
	for _, injected := range []string{"\x1b]52;", "\x07", "\u009b", "hijack", "\x1b[2J"} {
		if strings.Contains(frame, injected) {
			t.Fatalf("rendered frame leaked injected sequence %q", injected)
		}
	}
}
