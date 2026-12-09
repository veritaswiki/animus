package main

import (
	"bytes"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/veritaswiki/animus/go/internal/flywheel"
	"github.com/veritaswiki/animus/go/internal/kguard"
)

func writeTempJSON(t *testing.T, dir, name string, v any) string {
	t.Helper()
	raw, err := json.MarshalIndent(v, "", "  ")
	if err != nil {
		t.Fatalf("marshal %s: %v", name, err)
	}
	fullPath := filepath.Join(dir, name)
	if err := os.WriteFile(fullPath, raw, 0o600); err != nil {
		t.Fatalf("write %s: %v", name, err)
	}
	return fullPath
}

func testHMACKey() []byte {
	return bytes.Repeat([]byte("a"), 32)
}

func buildSignedReceipt(t *testing.T, taskID, repo string, hmacKey []byte) kguard.GateReceipt {
	t.Helper()
	receipt := kguard.GateReceipt{
		Algorithm:     kguard.ReceiptAlgorithmHMACSHA256,
		TaskID:        taskID,
		Repo:          repo,
		BaseCommit:    "0123456789abcdef0123456789abcdef01234567",
		PassedPresets: []string{"go_v2_gate", "privacy_scan"},
		FailedPresets: []string{},
		Nonce:         "nonce-0001",
	}
	if err := kguard.SignGateReceiptHMAC(&receipt, hmacKey); err != nil {
		t.Fatalf("SignGateReceiptHMAC: %v", err)
	}
	return receipt
}

func TestFlywheelAdmitStatusReplay(t *testing.T) {
	dir := t.TempDir()
	logPath := filepath.Join(dir, "flywheel.jsonl")

	var stdout, stderr bytes.Buffer
	code := run([]string{
		"flywheel", "admit",
		"--log", logPath,
		"--task", "task-101",
		"--repo", "animus",
		"--owner", "operator-1",
		"--domains", "go/cmd/animus-v2,go/internal/flywheel",
	}, &stdout, &stderr)
	if code != 0 {
		t.Fatalf("admit exited %d: stderr=%s", code, stderr.String())
	}
	var admitted flywheel.TaskRecord
	if err := json.Unmarshal(stdout.Bytes(), &admitted); err != nil {
		t.Fatalf("decode admit json: %v", err)
	}
	if admitted.TaskID != "task-101" || admitted.State != flywheel.StateAdmitted {
		t.Fatalf("unexpected admit record: %+v", admitted)
	}

	stdout.Reset()
	stderr.Reset()
	code = run([]string{"flywheel", "status", "--log", logPath}, &stdout, &stderr)
	if code != 0 {
		t.Fatalf("status exited %d: stderr=%s", code, stderr.String())
	}
	var records []flywheel.TaskRecord
	if err := json.Unmarshal(stdout.Bytes(), &records); err != nil {
		t.Fatalf("decode status json: %v", err)
	}
	if len(records) != 1 || records[0].TaskID != "task-101" {
		t.Fatalf("unexpected status records: %+v", records)
	}

	stdout.Reset()
	stderr.Reset()
	code = run([]string{"flywheel", "replay", "--log", logPath}, &stdout, &stderr)
	if code != 0 {
		t.Fatalf("replay exited %d: stderr=%s", code, stderr.String())
	}
	var replayed flywheel.FlywheelState
	if err := json.Unmarshal(stdout.Bytes(), &replayed); err != nil {
		t.Fatalf("decode replay json: %v", err)
	}
	if replayed.EventCount != 2 || replayed.Tasks["task-101"] == nil {
		t.Fatalf("unexpected replay state: %+v", replayed)
	}
}

func TestFlywheelShadowDiff(t *testing.T) {
	dir := t.TempDir()
	hmacKey := testHMACKey()
	env := kguard.DefaultPolicyEnvelopeV2()
	auth := kguard.NewReceiptAuthority(hmacKey, nil)
	gate, err := kguard.NewAxiomReachabilityGate(env, auth, "")
	if err != nil {
		t.Fatalf("NewAxiomReachabilityGate: %v", err)
	}

	receipt := buildSignedReceipt(t, "task-201", "animus", hmacKey)
	nowUTC := time.Now().UTC().Format(time.RFC3339)

	allowVerdict := gate.Evaluate(kguard.PolicyEvaluationRequest{
		Repo:          "animus",
		PublicEgress:  false,
		ModifiedPaths: []string{"go/cmd/animus-v2/main.go"},
		Receipt:       &receipt,
		NowUTC:        nowUTC,
	})
	if !allowVerdict.IsAllow() {
		t.Fatalf("expected allow verdict, got %+v", allowVerdict)
	}

	badReceipt := receipt
	badReceipt.SignatureHex = "0000"
	badReceipt.FailedPresets = []string{"privacy_scan"}
	denyVerdict := gate.Evaluate(kguard.PolicyEvaluationRequest{
		Repo:         "animus",
		PublicEgress: true,
		Receipt:      &badReceipt,
		NowUTC:       nowUTC,
	})
	if denyVerdict.IsAllow() {
		t.Fatalf("expected deny verdict, got %+v", denyVerdict)
	}

	cleanPath := writeTempJSON(t, dir, "clean.json", []flywheel.ParityCase{
		{CaseID: "match-allow", LegacyAllow: true, V2Verdict: allowVerdict, HardeningExpected: false},
		{CaseID: "match-deny", LegacyAllow: false, V2Verdict: denyVerdict, HardeningExpected: false},
		{CaseID: "expected-hardening", LegacyAllow: true, V2Verdict: denyVerdict, HardeningExpected: true},
	})

	var stdout, stderr bytes.Buffer
	code := run([]string{"flywheel", "shadow-diff", "--input", cleanPath}, &stdout, &stderr)
	if code != 0 {
		t.Fatalf("clean shadow-diff exited %d: stdout=%s stderr=%s", code, stdout.String(), stderr.String())
	}
	var cleanSummary flywheel.ParitySummary
	if err := json.Unmarshal(stdout.Bytes(), &cleanSummary); err != nil {
		t.Fatalf("decode clean summary: %v", err)
	}
	if cleanSummary.Streak != 3 || cleanSummary.UnexpectedFalsePass != 0 || cleanSummary.UnexpectedFalseFail != 0 {
		t.Fatalf("unexpected clean summary: %+v", cleanSummary)
	}

	divergePath := writeTempJSON(t, dir, "diverge.json", []flywheel.ParityCase{
		{CaseID: "unexpected-false-pass", LegacyAllow: false, V2Verdict: allowVerdict, HardeningExpected: false},
	})

	stdout.Reset()
	stderr.Reset()
	code = run([]string{"flywheel", "shadow-diff", "--input", divergePath}, &stdout, &stderr)
	if code == 0 {
		t.Fatalf("divergent shadow-diff unexpectedly exited 0: stdout=%s", stdout.String())
	}
}

func TestFlywheelApproveWithSignedHMACReceipt(t *testing.T) {
	dir := t.TempDir()
	logPath := filepath.Join(dir, "flywheel.jsonl")
	hmacKey := testHMACKey()
	const keyEnv = "ANIMUS_V2_TEST_HMAC_KEY"
	t.Setenv(keyEnv, string(hmacKey))

	env := kguard.DefaultPolicyEnvelopeV2()
	envPath := writeTempJSON(t, dir, "envelope.json", env)

	gate, err := kguard.NewAxiomReachabilityGate(env, kguard.NewReceiptAuthority(hmacKey, nil), "")
	if err != nil {
		t.Fatalf("NewAxiomReachabilityGate: %v", err)
	}
	cp, err := flywheel.NewControlPlane(logPath, gate)
	if err != nil {
		t.Fatalf("NewControlPlane: %v", err)
	}
	if _, err := cp.AdmitTask("task-301", "animus", "operator-1", []string{"go/cmd/animus-v2"}); err != nil {
		t.Fatalf("AdmitTask: %v", err)
	}
	transitions := []flywheel.Event{
		{TaskID: "task-301", ToState: flywheel.StateDispatched, Owner: "cp-1", StateClass: flywheel.ClassControlPlane},
		{TaskID: "task-301", ToState: flywheel.StateRunning, Owner: "exec-1", StateClass: flywheel.ClassExecutor},
		{TaskID: "task-301", ToState: flywheel.StateHarvested, Owner: "exec-1", StateClass: flywheel.ClassExecutor},
		{TaskID: "task-301", ToState: flywheel.StateVerified, Owner: "ver-1", StateClass: flywheel.ClassVerifier},
		{TaskID: "task-301", ToState: flywheel.StateAwaitingApproval, Owner: "ver-1", StateClass: flywheel.ClassVerifier},
	}
	for _, ev := range transitions {
		if _, err := cp.Transition(ev); err != nil {
			t.Fatalf("Transition(%+v): %v", ev, err)
		}
	}
	if err := cp.Close(); err != nil {
		t.Fatalf("Close: %v", err)
	}

	receipt := buildSignedReceipt(t, "task-301", "animus", hmacKey)
	receiptPath := writeTempJSON(t, dir, "receipt.json", receipt)

	var stdout, stderr bytes.Buffer
	code := run([]string{
		"flywheel", "approve",
		"--log", logPath,
		"--task", "task-301",
		"--approver", "approver-1",
		"--envelope", envPath,
		"--receipt", receiptPath,
		"--repo", "animus",
		"--hmac-key-env", keyEnv,
	}, &stdout, &stderr)
	if code != 0 {
		t.Fatalf("approve exited %d: stdout=%s stderr=%s", code, stdout.String(), stderr.String())
	}
	var approved flywheel.TaskRecord
	if err := json.Unmarshal(stdout.Bytes(), &approved); err != nil {
		t.Fatalf("decode approve json: %v", err)
	}
	if approved.State != flywheel.StateMerged || approved.ApprovedBy != "approver-1" {
		t.Fatalf("unexpected approved record: %+v", approved)
	}
}

func TestKguardCheckAllowAndDeny(t *testing.T) {
	dir := t.TempDir()
	hmacKey := testHMACKey()
	const keyEnv = "ANIMUS_V2_KGUARD_HMAC_KEY"
	t.Setenv(keyEnv, string(hmacKey))

	env := kguard.DefaultPolicyEnvelopeV2()
	envPath := writeTempJSON(t, dir, "envelope.json", env)

	receipt := buildSignedReceipt(t, "task-401", "animus", hmacKey)
	nowUTC := time.Now().UTC().Format(time.RFC3339)

	allowReqPath := writeTempJSON(t, dir, "allow-req.json", kguard.PolicyEvaluationRequest{
		Repo:          "animus",
		PublicEgress:  false,
		ModifiedPaths: []string{"go/cmd/animus-v2/main.go"},
		InlineText:    "clean diff payload",
		Receipt:       &receipt,
		NowUTC:        nowUTC,
	})

	var stdout, stderr bytes.Buffer
	code := run([]string{
		"kguard", "check",
		"--envelope", envPath,
		"--request", allowReqPath,
		"--hmac-key-env", keyEnv,
	}, &stdout, &stderr)
	if code != 0 {
		t.Fatalf("kguard check allow exited %d: stdout=%s stderr=%s", code, stdout.String(), stderr.String())
	}

	tampered := receipt
	tampered.SignatureHex = "0000"
	tampered.FailedPresets = []string{"privacy_scan"}
	denyReqPath := writeTempJSON(t, dir, "deny-req.json", kguard.PolicyEvaluationRequest{
		Repo:         "animus",
		PublicEgress: true,
		Receipt:      &tampered,
		NowUTC:       nowUTC,
	})

	stdout.Reset()
	stderr.Reset()
	code = run([]string{
		"kguard", "check",
		"--envelope", envPath,
		"--request", denyReqPath,
		"--hmac-key-env", keyEnv,
	}, &stdout, &stderr)
	if code != 2 {
		t.Fatalf("kguard check deny expected exit 2, got %d: stdout=%s stderr=%s", code, stdout.String(), stderr.String())
	}
}

func TestServeRejectsMissingLogAndNonLoopback(t *testing.T) {
	var stdout, stderr bytes.Buffer
	if code := run([]string{"serve"}, &stdout, &stderr); code == 0 {
		t.Fatalf("expected non-zero exit when --log missing")
	}
	stdout.Reset()
	stderr.Reset()
	logPath := filepath.Join(t.TempDir(), "events.jsonl")
	if code := run([]string{"serve", "--log", logPath, "--listen", "0.0.0.0:17422"}, &stdout, &stderr); code == 0 {
		t.Fatalf("expected non-zero exit for non-loopback listen addr")
	}
}

func TestHarnessCLIEndToEndStatusPumpWatchApproveReject(t *testing.T) {
	dir := t.TempDir()
	logPath := filepath.Join(dir, "flywheel.jsonl")
	queuePath := filepath.Join(dir, "queue.json")
	hmacKey := testHMACKey()
	const keyEnv = "ANIMUS_V2_HARNESS_HMAC_KEY"
	t.Setenv(keyEnv, string(hmacKey))

	env := kguard.DefaultPolicyEnvelopeV2()
	envPath := writeTempJSON(t, dir, "envelope.json", env)

	execSrv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		switch {
		case r.Method == http.MethodGet && r.URL.Path == "/status":
			_ = json.NewEncoder(w).Encode(flywheel.ExecutorPoolStatus{
				ActiveCount:  0,
				QueuedCount:  2,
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
				Status:   "dispatched",
			})
		default:
			http.NotFound(w, r)
		}
	}))
	defer execSrv.Close()

	var stdout, stderr bytes.Buffer
	code := run([]string{
		"enqueue",
		"--queue", queuePath,
		"--task", "cli-task-1",
		"--repo", "animus",
		"--priority", "10",
		"--domains", "go/internal/monitor",
	}, &stdout, &stderr)
	if code != 0 || !strings.Contains(stdout.String(), "ENQUEUED") {
		t.Fatalf("enqueue 1 failed (%d): stdout=%s stderr=%s", code, stdout.String(), stderr.String())
	}

	stdout.Reset()
	stderr.Reset()
	code = run([]string{
		"enqueue",
		"--queue", queuePath,
		"--task", "cli-task-2",
		"--repo", "animus",
		"--priority", "20",
		"--domains", "go/internal/policy",
	}, &stdout, &stderr)
	if code != 0 {
		t.Fatalf("enqueue 2 failed (%d): stderr=%s", code, stderr.String())
	}

	stdout.Reset()
	stderr.Reset()
	code = run([]string{
		"pump",
		"--once",
		"--queue", queuePath,
		"--log", logPath,
		"--executor-url", "https://executor.example.com",
	}, &stdout, &stderr)
	if code == 0 {
		t.Fatalf("expected non-loopback executor-url to be rejected by default")
	}

	stdout.Reset()
	stderr.Reset()
	code = run([]string{
		"pump",
		"--once",
		"--queue", queuePath,
		"--log", logPath,
		"--envelope", envPath,
		"--executor-url", execSrv.URL,
		"--json",
	}, &stdout, &stderr)
	if code != 0 {
		t.Fatalf("pump --once failed (%d): stdout=%s stderr=%s", code, stdout.String(), stderr.String())
	}
	var pumpRep flywheel.PumpReport
	if err := json.Unmarshal(stdout.Bytes(), &pumpRep); err != nil {
		t.Fatalf("decode pump report: %v", err)
	}
	if len(pumpRep.Dispatched) != 2 || pumpRep.CircuitOpen {
		t.Fatalf("unexpected pump report: %+v", pumpRep)
	}

	stdout.Reset()
	stderr.Reset()
	code = run([]string{
		"status",
		"--log", logPath,
		"--executor-url", execSrv.URL,
	}, &stdout, &stderr)
	if code != 0 || !strings.Contains(stdout.String(), "RINGS") || !strings.Contains(stdout.String(), "cli-task-1") {
		t.Fatalf("status table failed (%d): stdout=%s stderr=%s", code, stdout.String(), stderr.String())
	}

	stdout.Reset()
	stderr.Reset()
	code = run([]string{
		"status",
		"--log", logPath,
		"--executor-url", execSrv.URL,
		"--json",
	}, &stdout, &stderr)
	if code != 0 {
		t.Fatalf("status --json failed (%d): stderr=%s", code, stderr.String())
	}
	var ov flywheel.OverviewResponse
	if err := json.Unmarshal(stdout.Bytes(), &ov); err != nil {
		t.Fatalf("decode overview: %v", err)
	}
	if len(ov.Tasks) != 2 || ov.Executor.CircuitState != flywheel.CircuitClosed {
		t.Fatalf("unexpected overview: %+v", ov)
	}

	stdout.Reset()
	stderr.Reset()
	code = run([]string{"watch", "--log", logPath, "--once", "--tail", "10"}, &stdout, &stderr)
	if code != 0 || !strings.Contains(stdout.String(), "cli-task-1") {
		t.Fatalf("watch --once failed (%d): stdout=%s stderr=%s", code, stdout.String(), stderr.String())
	}

	gate, err := kguard.NewAxiomReachabilityGate(env, kguard.NewReceiptAuthority(hmacKey, nil), "")
	if err != nil {
		t.Fatalf("NewAxiomReachabilityGate: %v", err)
	}
	cp, err := flywheel.NewControlPlane(logPath, gate)
	if err != nil {
		t.Fatalf("NewControlPlane: %v", err)
	}
	for _, ev := range []flywheel.Event{
		{TaskID: "cli-task-1", ToState: flywheel.StateRunning, Owner: "exec-1", StateClass: flywheel.ClassExecutor},
		{TaskID: "cli-task-1", ToState: flywheel.StateHarvested, Owner: "exec-1", StateClass: flywheel.ClassExecutor},
		{TaskID: "cli-task-1", ToState: flywheel.StateVerified, Owner: "ver-1", StateClass: flywheel.ClassVerifier},
		{TaskID: "cli-task-1", ToState: flywheel.StateAwaitingApproval, Owner: "ver-1", StateClass: flywheel.ClassVerifier},
	} {
		if _, err := cp.Transition(ev); err != nil {
			t.Fatalf("Transition(%s): %v", ev.ToState, err)
		}
	}
	_ = cp.Close()

	receipt := buildSignedReceipt(t, "cli-task-1", "animus", hmacKey)
	receiptPath := writeTempJSON(t, dir, "cli-receipt.json", receipt)

	stdout.Reset()
	stderr.Reset()
	code = run([]string{
		"approve",
		"--log", logPath,
		"--task", "cli-task-1",
		"--approver", "cli-approver",
		"--envelope", envPath,
		"--receipt", receiptPath,
		"--repo", "animus",
		"--hmac-key-env", keyEnv,
		"--json",
	}, &stdout, &stderr)
	if code != 0 {
		t.Fatalf("approve failed (%d): stdout=%s stderr=%s", code, stdout.String(), stderr.String())
	}
	var approved flywheel.TaskRecord
	if err := json.Unmarshal(stdout.Bytes(), &approved); err != nil {
		t.Fatalf("decode approved: %v", err)
	}
	if approved.State != flywheel.StateMerged || approved.ApprovedBy != "cli-approver" {
		t.Fatalf("unexpected approved record: %+v", approved)
	}

	stdout.Reset()
	stderr.Reset()
	code = run([]string{
		"reject",
		"--log", logPath,
		"--task", "cli-task-2",
		"--approver", "cli-approver",
		"--reason", "manual halt",
		"--json",
	}, &stdout, &stderr)
	if code != 0 {
		t.Fatalf("reject failed (%d): stdout=%s stderr=%s", code, stdout.String(), stderr.String())
	}
	var rejected flywheel.TaskRecord
	if err := json.Unmarshal(stdout.Bytes(), &rejected); err != nil {
		t.Fatalf("decode rejected: %v", err)
	}
	if rejected.State != flywheel.StateRejected {
		t.Fatalf("unexpected rejected record: %+v", rejected)
	}
}

func TestTUISnapshotExitsZero(t *testing.T) {
	dir := t.TempDir()
	logPath := filepath.Join(dir, "flywheel.jsonl")

	var stdout, stderr bytes.Buffer
	if code := run([]string{"tui"}, &stdout, &stderr); code == 0 {
		t.Fatalf("expected non-zero exit when --log missing for tui")
	}

	stdout.Reset()
	stderr.Reset()
	code := run([]string{
		"tui",
		"--log", logPath,
		"--snapshot",
		"--width", "80",
		"--height", "24",
	}, &stdout, &stderr)
	if code != 0 {
		t.Fatalf("tui --snapshot exited %d: stderr=%s", code, stderr.String())
	}
	if stdout.Len() == 0 {
		t.Fatalf("expected non-empty snapshot frame output")
	}
}

func TestTUILiveExecutorFlagsAndSnapshot(t *testing.T) {
	execSrv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		if r.Method == http.MethodGet && r.URL.Path == "/status" {
			_ = json.NewEncoder(w).Encode(flywheel.ExecutorPoolStatus{
				ActiveCount:  2,
				QueuedCount:  3,
				MaxSlots:     6,
				CircuitState: flywheel.CircuitClosed,
				Healthy:      true,
			})
			return
		}
		http.NotFound(w, r)
	}))
	defer execSrv.Close()

	dir := t.TempDir()
	logPath := filepath.Join(dir, "flywheel.jsonl")
	queuePath := writeTempJSON(t, dir, "queue.json", map[string]any{"items": []any{}})
	sessDir := filepath.Join(dir, "sessions")

	var stdout, stderr bytes.Buffer
	code := run([]string{
		"tui",
		"--log", logPath,
		"--executor-url", "https://executor.example.com",
		"--snapshot",
	}, &stdout, &stderr)
	if code == 0 {
		t.Fatalf("expected non-loopback --executor-url to be rejected without --allow-non-loopback")
	}

	stdout.Reset()
	stderr.Reset()
	code = run([]string{
		"tui",
		"--log", logPath,
		"--executor-url", execSrv.URL,
		"--queue", queuePath,
		"--session-dir", sessDir,
		"--max-slots", "6",
		"--dry-run",
		"--snapshot",
		"--width", "100",
		"--height", "26",
	}, &stdout, &stderr)
	if code != 0 {
		t.Fatalf("tui live snapshot exited %d: stderr=%s", code, stderr.String())
	}
	out := stdout.String()
	if !strings.Contains(out, "2/6") || !strings.Contains(out, "q:3") {
		t.Fatalf("expected live executor metrics 2/6 q:3 in snapshot, got:\n%s", out)
	}
}
