package tui

import (
	"bytes"
	"context"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/veritaswiki/animus/go/internal/flywheel"
	"github.com/veritaswiki/animus/go/internal/kguard"
)

func newTestControlPlane(t *testing.T, requireReceipt bool) *flywheel.ControlPlane {
	t.Helper()
	env := kguard.DefaultPolicyEnvelopeV2()
	env.RequireSignedReceipt = requireReceipt
	auth := kguard.NewReceiptAuthority(bytes.Repeat([]byte("k"), 32), nil)
	gate, err := kguard.NewAxiomReachabilityGate(env, auth, "")
	if err != nil {
		t.Fatalf("NewAxiomReachabilityGate: %v", err)
	}
	logPath := filepath.Join(t.TempDir(), "flywheel.jsonl")
	cp, err := flywheel.NewControlPlane(logPath, gate)
	if err != nil {
		t.Fatalf("NewControlPlane: %v", err)
	}
	t.Cleanup(func() { _ = cp.Close() })
	return cp
}

func advanceTaskToAwaitingApproval(t *testing.T, cp *flywheel.ControlPlane, taskID, repo string) {
	t.Helper()
	if _, err := cp.AdmitTask(taskID, repo, "tui-cp", []string{"go/internal/tui/" + taskID}); err != nil {
		t.Fatalf("AdmitTask: %v", err)
	}
	steps := []flywheel.Event{
		{TaskID: taskID, ToState: flywheel.StateDispatched, Owner: "tui-cp", StateClass: flywheel.ClassControlPlane},
		{TaskID: taskID, ToState: flywheel.StateRunning, Owner: "exec-1", StateClass: flywheel.ClassExecutor},
		{TaskID: taskID, ToState: flywheel.StateHarvested, Owner: "exec-1", StateClass: flywheel.ClassExecutor},
		{TaskID: taskID, ToState: flywheel.StateVerified, Owner: "ver-1", StateClass: flywheel.ClassVerifier},
		{TaskID: taskID, ToState: flywheel.StateAwaitingApproval, Owner: "ver-1", StateClass: flywheel.ClassVerifier, Reason: "red-light review required"},
	}
	for _, ev := range steps {
		if _, err := cp.Transition(ev); err != nil {
			t.Fatalf("Transition(%s): %v", ev.ToState, err)
		}
	}
}

func TestRenderFrameLayouts80x24And160x48(t *testing.T) {
	cp := newTestControlPlane(t, true)
	advanceTaskToAwaitingApproval(t, cp, "task-001", "animus")

	ctrl, err := NewController(Config{ControlPlane: cp})
	if err != nil {
		t.Fatalf("NewController: %v", err)
	}
	state := ctrl.State()

	for _, tc := range []struct {
		name string
		w    int
		h    int
	}{
		{"80x24", 80, 24},
		{"160x48", 160, 48},
	} {
		t.Run(tc.name, func(t *testing.T) {
			frame := RenderFrame(state, tc.w, tc.h)
			lines := strings.Split(frame, "\n")
			if len(lines) != tc.h {
				t.Fatalf("expected %d lines, got %d", tc.h, len(lines))
			}
			for i, ln := range lines {
				if vis := VisibleLen(ln); vis > tc.w {
					t.Fatalf("line %d visible width %d exceeds viewport %d: %q", i, vis, tc.w, ln)
				}
			}
			plain := SanitizeText(frame)
			for _, token := range []string{
				"ANIMUS HARNESS",
				"R1:",
				"EXEC",
				"LOCKS:",
				"ACTIVE TASKS",
				"LIVE EVENTLOG",
				"RED-LIGHT APPROVALS",
				"task-001",
			} {
				if !strings.Contains(plain, token) {
					t.Fatalf("expected %q in %s frame", token, tc.name)
				}
			}
		})
	}
}

func TestRenderFrameTinyViewportClipping(t *testing.T) {
	cp := newTestControlPlane(t, true)
	advanceTaskToAwaitingApproval(t, cp, "task-very-long-identifier-exceeding-width", "animus")

	ctrl, err := NewController(Config{ControlPlane: cp})
	if err != nil {
		t.Fatalf("NewController: %v", err)
	}
	state := ctrl.State()
	state.PendingConfirm = &PendingConfirm{
		Action: "approve",
		TaskID: "task-very-long-identifier-exceeding-width",
		Prompt: "Approve task-very-long-identifier-exceeding-width?",
	}

	viewports := [][2]int{
		{40, 12},
		{20, 6},
		{10, 4},
		{5, 2},
		{1, 1},
		{0, 0},
		{-4, -2},
	}
	for _, vp := range viewports {
		frame := RenderFrame(state, vp[0], vp[1])
		wantW := vp[0]
		if wantW < 1 {
			wantW = 1
		}
		wantH := vp[1]
		if wantH < 1 {
			wantH = 1
		}
		lines := strings.Split(frame, "\n")
		if len(lines) != wantH {
			t.Fatalf("viewport %dx%d: expected %d lines, got %d", vp[0], vp[1], wantH, len(lines))
		}
		for i, ln := range lines {
			if vis := VisibleLen(ln); vis > wantW {
				t.Fatalf("viewport %dx%d line %d visible width %d > %d", vp[0], vp[1], i, vis, wantW)
			}
		}
	}
}

func TestSanitizeTextAdversarialEscapeInjection(t *testing.T) {
	payloads := []string{
		"safe\x1b[31mRED\x1b[0m",
		"clear\x1b[2J\x1b[Hscreen",
		"osc\x1b]52;c;cHduZWQ=\x07after",
		"oscst\x1b]0;pwned-title\x1b\\ok",
		"dcs\x1bP1$r0m\x1b\\end",
		"apc\x1b_Gpayload\x1b\\done",
		"ris\x1bcreset",
		"c1csi\u009b2Jevil",
		"c1osc\u009d0;hijack\u009ctail",
		"ctrl\x00\x07\x08\r\n\t\x7fclean",
	}

	for _, raw := range payloads {
		clean := SanitizeText(raw)
		for _, r := range clean {
			if r == 0x1b || r < 0x20 || r == 0x7f || (r >= 0x80 && r <= 0x9f) {
				t.Fatalf("SanitizeText(%q) leaked control rune U+%04X in %q", raw, r, clean)
			}
		}
		for _, forbidden := range []string{"[31m", "[2J", "52;c;", "pwned-title", "hijack"} {
			if strings.Contains(clean, forbidden) {
				t.Fatalf("SanitizeText(%q) leaked escape payload %q in %q", raw, forbidden, clean)
			}
		}
	}

	maliciousOverview := flywheel.OverviewResponse{
		Rings: []flywheel.RingSummary{
			{Ring: 1, Name: "R1", Status: "healthy", Detail: "\x1b]52;c;evil\x07ok"},
		},
		Tasks: []flywheel.TaskRecord{
			{
				TaskID:       "t-\x1b[2J\x1b[H-1",
				Repo:         "animus\x1b]0;title\x07",
				State:        flywheel.StateRunning,
				WriteDomains: []string{"go/\x1b[31mred\x1b[0m"},
			},
		},
		RecentEvents: []flywheel.Event{
			{
				Seq:       1,
				TaskID:    "t-\x1b[2J-1",
				Type:      "tool\x1bcreset",
				FromState: flywheel.StateQueued,
				ToState:   flywheel.StateRunning,
			},
		},
		Approvals: []flywheel.ApprovalItem{
			{
				ID:         "task:1",
				TaskID:     "t-\u009b31m-1",
				Reason:     "alert\x1b]52;c;leak\x1b\\reason",
				Actionable: true,
			},
		},
	}

	frame := RenderFrame(NewState(maliciousOverview), 120, 30)
	for _, injected := range []string{"\x1b[2J", "\x1b]52;", "\x1b]0;", "\x1bc", "\u009b", "\x07"} {
		if strings.Contains(frame, injected) {
			t.Fatalf("rendered frame contains injected sequence %q", injected)
		}
	}
}

func TestFrameDifferZeroFlicker(t *testing.T) {
	var differ FrameDiffer
	f1 := "line1\nline2\nline3"
	d1 := differ.RenderDiff(f1)
	if !strings.Contains(d1, "\x1b[1;1Hline1\x1b[K") || !strings.Contains(d1, "\x1b[3;1Hline3\x1b[K") {
		t.Fatalf("unexpected initial diff: %q", d1)
	}
	if dSame := differ.RenderDiff(f1); dSame != "" {
		t.Fatalf("expected empty diff for identical frame, got %q", dSame)
	}
	f2 := "line1\nline2-updated\nline3"
	d2 := differ.RenderDiff(f2)
	if strings.Contains(d2, "line1") || strings.Contains(d2, "line3") {
		t.Fatalf("unchanged lines should not be re-emitted: %q", d2)
	}
	if !strings.Contains(d2, "\x1b[2;1Hline2-updated\x1b[K") {
		t.Fatalf("changed line missing from diff: %q", d2)
	}
}

func TestSlashCommandsAndKGuardDenialFeedback(t *testing.T) {
	cp := newTestControlPlane(t, true)
	ctrl, err := NewController(Config{ControlPlane: cp})
	if err != nil {
		t.Fatalf("NewController: %v", err)
	}

	st, err := ctrl.ExecuteCommand("/admit task-10 animus go/internal/tui")
	if err != nil {
		t.Fatalf("expected /admit to succeed, got err=%v", err)
	}
	if st.StatusIsError || len(st.Overview.Tasks) != 1 {
		t.Fatalf("unexpected state after /admit: err=%v tasks=%d", st.StatusIsError, len(st.Overview.Tasks))
	}

	st, err = ctrl.ExecuteCommand("/admit task-locked animus go/go.mod")
	if err == nil {
		t.Fatalf("expected KGuard fail-closed denial for locked build file go/go.mod")
	}
	if !st.StatusIsError || !strings.Contains(st.StatusLine, kguard.DenyUnauthorizedBuildFileDiff) {
		t.Fatalf("expected KGuard denial feedback with %s, got: %q", kguard.DenyUnauthorizedBuildFileDiff, st.StatusLine)
	}

	st, err = ctrl.ExecuteCommand("/admit task-overlap animus go/internal/tui/render.go")
	if err == nil {
		t.Fatalf("expected write domain overlap denial")
	}
	if !st.StatusIsError || !strings.Contains(st.StatusLine, kguard.DenyWriteDomainOverlap) {
		t.Fatalf("expected %s feedback, got: %q", kguard.DenyWriteDomainOverlap, st.StatusLine)
	}

	st, err = ctrl.ExecuteCommand("/status")
	if err != nil || st.StatusIsError || !strings.Contains(st.StatusLine, "tasks=1") {
		t.Fatalf("unexpected /status result: err=%v status=%q", err, st.StatusLine)
	}

	pumped := false
	ctrl.onPump = func(context.Context) error {
		pumped = true
		return nil
	}
	st, err = ctrl.ExecuteCommand("/pump")
	if err != nil || !pumped {
		t.Fatalf("expected /pump to invoke hook cleanly, err=%v pumped=%v", err, pumped)
	}

	st, err = ctrl.ExecuteCommand("/help")
	if err != nil || !st.ShowHelp {
		t.Fatalf("expected /help to toggle ShowHelp=true, err=%v", err)
	}

	st, err = ctrl.ExecuteCommand("/quit")
	if err != nil || !st.QuitRequested {
		t.Fatalf("expected /quit to set QuitRequested=true, err=%v", err)
	}

	if _, err := ctrl.ExecuteCommand("/admit missing-args"); err == nil {
		t.Fatalf("expected usage error for incomplete /admit")
	}
	if _, err := ctrl.ExecuteCommand("/bogus"); err == nil {
		t.Fatalf("expected error for unknown slash command")
	}
}

func TestRedLightTwoStepConfirmationApproveAndReject(t *testing.T) {
	cp := newTestControlPlane(t, true)
	advanceTaskToAwaitingApproval(t, cp, "task-red-1", "animus")
	advanceTaskToAwaitingApproval(t, cp, "task-red-2", "animus")

	ctrl, err := NewController(Config{ControlPlane: cp})
	if err != nil {
		t.Fatalf("NewController: %v", err)
	}

	st, err := ctrl.ExecuteCommand("/approve task-red-1")
	if err != nil {
		t.Fatalf("/approve step 1 failed: %v", err)
	}
	if st.PendingConfirm == nil || st.PendingConfirm.Action != "approve" || st.PendingConfirm.TaskID != "task-red-1" {
		t.Fatalf("expected pending red-light confirmation, got %+v", st.PendingConfirm)
	}

	st = ctrl.HandleKey(KeyEvent{Kind: KeyRune, Rune: 'n'})
	if st.PendingConfirm != nil {
		t.Fatalf("expected 'n' to cancel pending confirmation")
	}

	st, err = ctrl.ExecuteCommand("/approve task-red-1")
	if err != nil || st.PendingConfirm == nil {
		t.Fatalf("expected pending confirmation on retry, err=%v", err)
	}
	st, err = ctrl.ExecuteCommand("/confirm")
	if err == nil {
		t.Fatalf("expected fail-closed KGuard denial when approving without signed receipt")
	}
	if !st.StatusIsError || !strings.Contains(st.StatusLine, kguard.DenyMissingReceipt) {
		t.Fatalf("expected %s in status line, got %q", kguard.DenyMissingReceipt, st.StatusLine)
	}

	st, err = ctrl.ExecuteCommand("/reject task-red-2 policy violation detected")
	if err != nil || st.PendingConfirm == nil || st.PendingConfirm.Action != "reject" {
		t.Fatalf("expected pending reject confirmation, err=%v pc=%+v", err, st.PendingConfirm)
	}
	st = ctrl.HandleKey(KeyEvent{Kind: KeyRune, Rune: 'y'})
	if st.StatusIsError {
		t.Fatalf("expected reject confirmation to succeed, got error status: %q", st.StatusLine)
	}
	rec, ok := cp.GetTask("task-red-2")
	if !ok || rec.State != flywheel.StateRejected {
		t.Fatalf("expected task-red-2 to be Rejected, got ok=%v state=%s", ok, rec.State)
	}
}

func TestVimAndArrowNavigationAndKeyParsing(t *testing.T) {
	ov := flywheel.OverviewResponse{
		Tasks: []flywheel.TaskRecord{
			{TaskID: "t1", Repo: "animus", State: flywheel.StateAdmitted},
			{TaskID: "t2", Repo: "animus", State: flywheel.StateRunning},
		},
		RecentEvents: []flywheel.Event{
			{Seq: 1, TaskID: "t1", ToState: flywheel.StateQueued},
			{Seq: 2, TaskID: "t1", ToState: flywheel.StateAdmitted},
		},
	}
	st := NewState(ov)
	st, _ = HandleKey(st, KeyEvent{Kind: KeyRune, Rune: 'j'})
	if st.SelectedTask != 1 {
		t.Fatalf("expected SelectedTask=1 after 'j', got %d", st.SelectedTask)
	}
	st, _ = HandleKey(st, KeyEvent{Kind: KeyUp})
	if st.SelectedTask != 0 {
		t.Fatalf("expected SelectedTask=0 after KeyUp, got %d", st.SelectedTask)
	}
	st, _ = HandleKey(st, KeyEvent{Kind: KeyTab})
	if st.FocusedPane != PaneEvents {
		t.Fatalf("expected PaneEvents after Tab, got %d", st.FocusedPane)
	}
	st, _ = HandleKey(st, KeyEvent{Kind: KeyDown})
	if st.SelectedEvent != 1 {
		t.Fatalf("expected SelectedEvent=1 after KeyDown, got %d", st.SelectedEvent)
	}
	_, act := HandleKey(st, KeyEvent{Kind: KeyRune, Rune: 'r'})
	if act.Kind != ActionRefresh {
		t.Fatalf("expected ActionRefresh for 'r', got %d", act.Kind)
	}
	st, act = HandleKey(st, KeyEvent{Kind: KeyRune, Rune: 'q'})
	if act.Kind != ActionQuit || !st.QuitRequested {
		t.Fatalf("expected ActionQuit for 'q'")
	}

	parsed, consumed := ParseKeyBytes([]byte("\x1b[A\x1b[B\tj\r\x03"))
	if consumed != 10 || len(parsed) != 6 {
		t.Fatalf("unexpected ParseKeyBytes result: consumed=%d len=%d", consumed, len(parsed))
	}
	if parsed[0].Kind != KeyUp || parsed[1].Kind != KeyDown || parsed[2].Kind != KeyTab || parsed[5].Kind != KeyCtrlC {
		t.Fatalf("unexpected parsed sequence: %+v", parsed)
	}
}

func TestRenderPerformanceBudget(t *testing.T) {
	cp := newTestControlPlane(t, true)
	advanceTaskToAwaitingApproval(t, cp, "task-perf-1", "animus")
	ctrl, err := NewController(Config{ControlPlane: cp})
	if err != nil {
		t.Fatalf("NewController: %v", err)
	}
	st := ctrl.State()

	start := time.Now()
	const iterations = 20
	for i := 0; i < iterations; i++ {
		_ = RenderFrame(st, 160, 48)
	}
	avg := time.Since(start) / iterations
	if avg > 5*time.Millisecond {
		t.Fatalf("average 160x48 RenderFrame took %v, exceeding 5ms EP-1 budget", avg)
	}
}

func TestRunSnapshotNonTTYAndAltScreenRestore(t *testing.T) {
	cp := newTestControlPlane(t, true)
	advanceTaskToAwaitingApproval(t, cp, "task-snap-1", "animus")

	var out bytes.Buffer
	if err := Run(context.Background(), Config{
		ControlPlane: cp,
		Snapshot:     true,
		Width:        80,
		Height:       24,
		Out:          &out,
	}); err != nil {
		t.Fatalf("Run(--snapshot): %v", err)
	}
	rendered := strings.TrimSuffix(out.String(), "\n")
	if lines := strings.Split(rendered, "\n"); len(lines) != 24 {
		t.Fatalf("expected 24 snapshot lines, got %d", len(lines))
	}
	if strings.Contains(out.String(), altScreenEnter) {
		t.Fatalf("snapshot mode must not enter alternate screen")
	}

	var interactiveOut bytes.Buffer
	ctx, cancel := context.WithCancel(context.Background())
	go func() {
		time.Sleep(25 * time.Millisecond)
		cancel()
	}()
	if err := Run(ctx, Config{
		ControlPlane:    cp,
		Width:           80,
		Height:          24,
		RefreshInterval: 50 * time.Millisecond,
		In:              strings.NewReader(""),
		Out:             &interactiveOut,
	}); err != nil {
		t.Fatalf("interactive Run: %v", err)
	}
	got := interactiveOut.String()
	if !strings.Contains(got, altScreenEnter) || !strings.Contains(got, altScreenExit) {
		t.Fatalf("interactive Run must enter and restore alternate screen cleanly")
	}
}
