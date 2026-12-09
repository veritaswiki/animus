package main

import (
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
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
