package flywheel

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"testing"
	"time"

	"github.com/veritaswiki/animus/go/internal/kguard"
)

func newTestGate(t *testing.T, hmacKey []byte) *kguard.AxiomReachabilityGate {
	t.Helper()
	env := kguard.DefaultPolicyEnvelopeV2()
	env.RepoVisibility["animus"] = kguard.RepoVisibilityPublic
	auth := kguard.NewReceiptAuthority(hmacKey, nil)
	gate, err := kguard.NewAxiomReachabilityGate(env, auth, "")
	if err != nil {
		t.Fatalf("NewAxiomReachabilityGate: %v", err)
	}
	return gate
}

func makeSignedReceipt(t *testing.T, taskID, repo string, hmacKey []byte) kguard.GateReceipt {
	t.Helper()
	r := kguard.GateReceipt{
		Algorithm:     kguard.ReceiptAlgorithmHMACSHA256,
		TaskID:        taskID,
		Repo:          repo,
		BaseCommit:    "b83210f296ffde7eda5e796aadc171bb3e915586",
		PassedPresets: []string{"go_v2_gate", "privacy_scan"},
		FailedPresets: []string{},
		Nonce:         "fw-nonce-1",
	}
	if err := kguard.SignGateReceiptHMAC(&r, hmacKey); err != nil {
		t.Fatalf("SignGateReceiptHMAC: %v", err)
	}
	return r
}

func TestLifecycleWriteLocksAndSingleWriterOwner(t *testing.T) {
	dir := t.TempDir()
	logPath := filepath.Join(dir, "events.jsonl")
	hmacKey := bytes.Repeat([]byte("m"), 32)
	cp, err := NewControlPlane(logPath, newTestGate(t, hmacKey))
	if err != nil {
		t.Fatalf("NewControlPlane: %v", err)
	}
	defer func() { _ = cp.Close() }()

	cp.SetStateClassOwner(ClassControlPlane, "cp-primary")
	cp.SetStateClassOwner(ClassExecutor, "exec-primary")
	cp.SetStateClassOwner(ClassVerifier, "ver-primary")
	cp.SetStateClassOwner(ClassApprover, "app-primary")

	if _, err := cp.AdmitTask("task-unauth", "animus", "rogue-cp", []string{"go/internal/a"}); !errors.Is(err, ErrUnauthorizedOwner) {
		t.Fatalf("expected ErrUnauthorizedOwner, got %v", err)
	}

	rec, err := cp.AdmitTask("task-1", "animus", "cp-primary", []string{"go/internal/kguard"})
	if err != nil {
		t.Fatalf("AdmitTask task-1: %v", err)
	}
	if rec.State != StateAdmitted {
		t.Fatalf("expected Admitted, got %s", rec.State)
	}

	if _, err := cp.AdmitTask("task-overlap", "animus", "cp-primary", []string{"go/internal/kguard/gates.go"}); err == nil || !strings.Contains(err.Error(), kguard.DenyWriteDomainOverlap) {
		t.Fatalf("expected %s on overlapping prefix, got %v", kguard.DenyWriteDomainOverlap, err)
	}

	if _, err := cp.AdmitTask("task-other-repo", "other-repo", "cp-primary", []string{"go/internal/kguard"}); err != nil {
		t.Fatalf("expected same prefix allowed on different repo, got %v", err)
	}

	if _, err := cp.Transition(Event{
		TaskID:     "task-1",
		Owner:      "exec-primary",
		StateClass: ClassExecutor,
		ToState:    StateMerged,
	}); !errors.Is(err, ErrInvalidTransition) {
		t.Fatalf("expected ErrInvalidTransition for Admitted->Merged, got %v", err)
	}

	steps := []Event{
		{TaskID: "task-1", Owner: "cp-primary", StateClass: ClassControlPlane, ToState: StateDispatched},
		{TaskID: "task-1", Owner: "exec-primary", StateClass: ClassExecutor, ToState: StateRunning},
		{TaskID: "task-1", Owner: "exec-primary", StateClass: ClassExecutor, ToState: StateHarvested},
		{TaskID: "task-1", Owner: "ver-primary", StateClass: ClassVerifier, ToState: StateVerified},
		{TaskID: "task-1", Owner: "ver-primary", StateClass: ClassVerifier, ToState: StateAwaitingApproval},
	}
	for _, ev := range steps {
		if _, err := cp.Transition(ev); err != nil {
			t.Fatalf("Transition %s failed: %v", ev.ToState, err)
		}
	}

	receipt := makeSignedReceipt(t, "task-1", "animus", hmacKey)
	merged, err := cp.ApproveTask("task-1", "app-primary", kguard.PolicyEvaluationRequest{
		Repo:          "animus",
		PublicEgress:  true,
		ModifiedPaths: []string{"go/internal/kguard/types.go"},
		Receipt:       &receipt,
		NowUTC:        time.Now().UTC().Format(time.RFC3339),
	})
	if err != nil {
		t.Fatalf("ApproveTask: %v", err)
	}
	if merged.State != StateMerged || merged.ApprovedBy != "app-primary" {
		t.Fatalf("expected Merged approved by app-primary, got %+v", merged)
	}

	if _, err := cp.AdmitTask("task-after-merge", "animus", "cp-primary", []string{"go/internal/kguard"}); err != nil {
		t.Fatalf("expected lock released after terminal state, got %v", err)
	}
}

func TestCrashReplayEquivalenceAndFileMode(t *testing.T) {
	dir := t.TempDir()
	logPath := filepath.Join(dir, "crash.jsonl")
	hmacKey := bytes.Repeat([]byte("r"), 32)
	cp, err := NewControlPlane(logPath, newTestGate(t, hmacKey))
	if err != nil {
		t.Fatalf("NewControlPlane: %v", err)
	}
	if _, err := cp.AdmitTask("task-c1", "animus", "cp-1", []string{"go/internal/flywheel"}); err != nil {
		t.Fatalf("AdmitTask: %v", err)
	}
	if _, err := cp.Transition(Event{
		TaskID:     "task-c1",
		Owner:      "cp-1",
		StateClass: ClassControlPlane,
		ToState:    StateDispatched,
	}); err != nil {
		t.Fatalf("Transition: %v", err)
	}
	beforeStatus := cp.Status()
	if err := cp.Close(); err != nil {
		t.Fatalf("Close: %v", err)
	}

	info, err := os.Stat(logPath)
	if err != nil {
		t.Fatalf("Stat logPath: %v", err)
	}
	if info.Mode().Perm() != 0o600 {
		t.Fatalf("expected 0600 file mode, got %o", info.Mode().Perm())
	}

	f, err := os.OpenFile(logPath, os.O_APPEND|os.O_WRONLY, 0o600)
	if err != nil {
		t.Fatalf("OpenFile append torn line: %v", err)
	}
	if _, err := f.WriteString(`{"seq":99,"taskId":"torn-crash`); err != nil {
		_ = f.Close()
		t.Fatalf("WriteString torn line: %v", err)
	}
	_ = f.Close()

	recovered, err := NewControlPlane(logPath, newTestGate(t, hmacKey))
	if err != nil {
		t.Fatalf("NewControlPlane recovery: %v", err)
	}
	defer func() { _ = recovered.Close() }()

	afterStatus := recovered.Status()
	if !reflect.DeepEqual(beforeStatus, afterStatus) {
		t.Fatalf("crash-replay state mismatch:\nbefore=%+v\nafter=%+v", beforeStatus, afterStatus)
	}
	if _, err := recovered.AdmitTask("task-c2", "animus", "cp-1", []string{"go/internal/flywheel/eventlog.go"}); err == nil || !strings.Contains(err.Error(), kguard.DenyWriteDomainOverlap) {
		t.Fatalf("expected reconstructed write lock to block overlap after crash recovery, got %v", err)
	}
}

func TestAdmissionBackpressureAndRemoteTaskExecutor(t *testing.T) {
	if _, err := NewRemoteTaskExecutor("", "", nil); !errors.Is(err, ErrEmptyEndpointURL) {
		t.Fatalf("expected ErrEmptyEndpointURL for empty URL, got %v", err)
	}

	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		var req struct {
			ID     uint64          `json:"id"`
			Method string          `json:"method"`
			Params json.RawMessage `json:"params"`
		}
		if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
			http.Error(w, err.Error(), http.StatusBadRequest)
			return
		}
		w.Header().Set("Content-Type", "application/json")
		switch req.Method {
		case "executor.submit":
			_ = json.NewEncoder(w).Encode(map[string]any{
				"jsonrpc": "2.0",
				"id":      req.ID,
				"result":  ExecutionHandle{RemoteID: "rem-1", TaskID: "t-exec", Status: "running"},
			})
		case "executor.poll":
			_ = json.NewEncoder(w).Encode(map[string]any{
				"jsonrpc": "2.0",
				"id":      req.ID,
				"result":  ExecutionStatus{RemoteID: "rem-1", State: "completed", ExitCode: 0, Done: true},
			})
		case "executor.steer", "executor.cancel":
			_ = json.NewEncoder(w).Encode(map[string]any{
				"jsonrpc": "2.0",
				"id":      req.ID,
				"result":  map[string]bool{"ok": true},
			})
		default:
			http.Error(w, "unknown method", http.StatusNotFound)
		}
	}))
	defer srv.Close()

	remote, err := NewRemoteTaskExecutor(srv.URL, "TEST_TOKEN_SYNTHETIC", srv.Client())
	if err != nil {
		t.Fatalf("NewRemoteTaskExecutor: %v", err)
	}
	ctrl, err := NewAdmissionController(remote, 1)
	if err != nil {
		t.Fatalf("NewAdmissionController: %v", err)
	}

	ctx := context.Background()
	h, err := ctrl.Submit(ctx, ExecutionSpec{TaskID: "t-exec", Repo: "animus"})
	if err != nil || h.RemoteID != "rem-1" {
		t.Fatalf("Submit: handle=%+v err=%v", h, err)
	}
	if _, err := ctrl.Submit(ctx, ExecutionSpec{TaskID: "t-exec-2", Repo: "animus"}); !errors.Is(err, ErrBackpressureLimitExceeded) {
		t.Fatalf("expected ErrBackpressureLimitExceeded, got %v", err)
	}
	if err := ctrl.Steer(ctx, h.RemoteID, "stay scoped"); err != nil {
		t.Fatalf("Steer: %v", err)
	}
	st, err := ctrl.Poll(ctx, h.RemoteID)
	if err != nil || !st.Done || ctrl.InFlightCount() != 0 {
		t.Fatalf("Poll: status=%+v inFlight=%d err=%v", st, ctrl.InFlightCount(), err)
	}
	if err := ctrl.Cancel(ctx, h.RemoteID); err != nil {
		t.Fatalf("Cancel: %v", err)
	}
}

func TestShadowParityHarnessAndStreakReset(t *testing.T) {
	h := NewShadowParityHarness()

	d1 := h.Compare(ParityCase{CaseID: "c1", LegacyAllow: true, V2Verdict: kguard.AllowVerdict()})
	if d1.Class != ParityExactMatch || d1.StreakAfter != 1 {
		t.Fatalf("expected EXACT_MATCH streak 1, got %+v", d1)
	}
	d2 := h.Compare(ParityCase{
		CaseID:            "c2",
		LegacyAllow:       true,
		V2Verdict:         kguard.DenyVerdict(kguard.DenyUnauthorizedBuildFileDiff, "hardened"),
		HardeningExpected: true,
	})
	if d2.Class != ParityExpectedHardeningBlock || d2.StreakAfter != 2 {
		t.Fatalf("expected EXPECTED_HARDENING_BLOCK streak 2, got %+v", d2)
	}
	d3 := h.Compare(ParityCase{
		CaseID:      "c3",
		LegacyAllow: false,
		V2Verdict:   kguard.AllowVerdict(),
	})
	if d3.Class != ParityUnexpectedFalsePass || d3.StreakAfter != 0 || h.Streak() != 0 {
		t.Fatalf("expected UNEXPECTED_FALSE_PASS streak reset to 0, got %+v", d3)
	}
	_ = h.Compare(ParityCase{CaseID: "c4", LegacyAllow: false, V2Verdict: kguard.DenyVerdict(kguard.DenyMissingReceipt, "missing")})
	if h.Streak() != 1 {
		t.Fatalf("expected streak 1 after match, got %d", h.Streak())
	}
	d5 := h.Compare(ParityCase{
		CaseID:            "c5",
		LegacyAllow:       true,
		V2Verdict:         kguard.DenyVerdict(kguard.DenyMalformedInput, "unexpected"),
		HardeningExpected: false,
	})
	if d5.Class != ParityUnexpectedFalseFail || d5.StreakAfter != 0 || h.Streak() != 0 {
		t.Fatalf("expected UNEXPECTED_FALSE_FAIL streak reset to 0, got %+v", d5)
	}

	summary := h.Summary()
	if summary.Total != 5 || summary.ExactMatch != 2 || summary.ExpectedHardeningBlock != 1 || summary.UnexpectedFalsePass != 1 || summary.UnexpectedFalseFail != 1 {
		t.Fatalf("unexpected parity summary: %+v", summary)
	}
}
