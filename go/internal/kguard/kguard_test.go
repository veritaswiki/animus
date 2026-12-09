package kguard

import (
	"bytes"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/veritaswiki/animus/go/internal/crypto"
)

func testKey() []byte {
	return bytes.Repeat([]byte("k"), 32)
}

func makeValidHMACReceipt(t *testing.T, taskID, repo string, key []byte) GateReceipt {
	t.Helper()
	r := GateReceipt{
		Algorithm:     ReceiptAlgorithmHMACSHA256,
		TaskID:        taskID,
		Repo:          repo,
		BaseCommit:    "b83210f296ffde7eda5e796aadc171bb3e915586",
		PassedPresets: []string{"go_v2_gate", "privacy_scan"},
		FailedPresets: []string{},
		Nonce:         "nonce-001",
	}
	if err := SignGateReceiptHMAC(&r, key); err != nil {
		t.Fatalf("SignGateReceiptHMAC: %v", err)
	}
	return r
}

func TestPolicyEnvelopeV2DualSchemaAndFailClosed(t *testing.T) {
	camelJSON := []byte(`{
		"schemaVersion": 2,
		"envelopeId": "env-camel",
		"taskId": "task-1",
		"repoVisibility": {
			"animus": "public",
			"vault": "private"
		},
		"allowedPublicEgressRepos": ["animus"],
		"unknownNonSecurityField": {"note": "tolerated"}
	}`)
	envCamel, err := LoadPolicyEnvelopeV2(camelJSON)
	if err != nil {
		t.Fatalf("camelCase load failed: %v", err)
	}
	if envCamel.ResolveRepoVisibility("animus") != RepoVisibilityPublic {
		t.Fatalf("expected animus public, got %s", envCamel.ResolveRepoVisibility("animus"))
	}
	if envCamel.ResolveRepoVisibility("vault") != RepoVisibilityPrivate {
		t.Fatalf("expected vault private, got %s", envCamel.ResolveRepoVisibility("vault"))
	}
	if envCamel.ResolveRepoVisibility("unregistered-repo") != RepoVisibilityLocalOnly {
		t.Fatalf("expected unknown repo to fail closed to local_only")
	}

	snakeJSON := []byte(`{
		"schema_version": 2,
		"envelope_id": "env-snake",
		"repositories": {
			"animus": {"visibility": "public"},
			"internal_lab": {"visibility": "private"}
		},
		"require_signed_receipt": true,
		"extra_metadata": 42
	}`)
	envSnake, err := LoadPolicyEnvelopeV2(snakeJSON)
	if err != nil {
		t.Fatalf("snake_case load failed: %v", err)
	}
	if envSnake.ResolveRepoVisibility("animus") != RepoVisibilityPublic {
		t.Fatalf("expected animus public in snake schema")
	}
	if envSnake.ResolveRepoVisibility("internal_lab") != RepoVisibilityPrivate {
		t.Fatalf("expected internal_lab private in snake schema")
	}

	scheduleJSON := []byte(`{"schema_version": 2, "kill_date": "2027-01-01"}`)
	if _, err := LoadPolicyEnvelopeV2(scheduleJSON); err == nil || !strings.Contains(err.Error(), DenyForbiddenScheduleField) {
		t.Fatalf("expected %s for forbidden schedule field, got %v", DenyForbiddenScheduleField, err)
	}

	bypassJSON := []byte(`{"schema_version": 2, "envelope_id": "kguard:bypass"}`)
	if _, err := LoadPolicyEnvelopeV2(bypassJSON); err == nil || !strings.Contains(err.Error(), DenyInlineBypassToken) {
		t.Fatalf("expected %s for bypass marker in envelope, got %v", DenyInlineBypassToken, err)
	}
}

func TestAdversarialUnknownRepoFailOpen(t *testing.T) {
	key := testKey()
	env := DefaultPolicyEnvelopeV2()
	env.RepoVisibility["animus"] = RepoVisibilityPublic
	env.AllowedPublicEgressRepos = []string{"animus"}
	auth := NewReceiptAuthority(key, nil)
	gate, err := NewAxiomReachabilityGate(env, auth, "")
	if err != nil {
		t.Fatalf("NewAxiomReachabilityGate: %v", err)
	}
	receipt := makeValidHMACReceipt(t, "t-1", "mystery-repo", key)
	verdict := gate.Evaluate(PolicyEvaluationRequest{
		Repo:         "mystery-repo",
		PublicEgress: true,
		Receipt:      &receipt,
	})
	if verdict.IsAllow() || verdict.Code != DenyPublicEgressUnrecognizedRepo {
		t.Fatalf("expected %s, got %+v", DenyPublicEgressUnrecognizedRepo, verdict)
	}
}

func TestAdversarialPublicEgressLeakAndPrivateOverlay(t *testing.T) {
	key := testKey()
	dir := t.TempDir()
	overlayPath := filepath.Join(dir, "overlay.json")
	overlayBody := `{"forbiddenTokens":["secret-project-codename"],"forbiddenPatterns":["INTERNAL_ONLY_[0-9]+"]}`
	if err := os.WriteFile(overlayPath, []byte(overlayBody), 0o600); err != nil {
		t.Fatalf("write insecure overlay: %v", err)
	}
	if err := os.Chmod(overlayPath, 0o644); err != nil {
		t.Fatalf("chmod insecure overlay: %v", err)
	}

	env := DefaultPolicyEnvelopeV2()
	env.RepoVisibility["animus"] = RepoVisibilityPublic
	auth := NewReceiptAuthority(key, nil)
	if _, err := NewAxiomReachabilityGate(env, auth, overlayPath); err == nil || !strings.Contains(err.Error(), DenySensitiveSecretFile) {
		t.Fatalf("expected 0644 overlay rejection with %s, got %v", DenySensitiveSecretFile, err)
	}

	if err := os.Chmod(overlayPath, 0o600); err != nil {
		t.Fatalf("chmod overlay: %v", err)
	}
	gate, err := NewAxiomReachabilityGate(env, auth, overlayPath)
	if err != nil {
		t.Fatalf("NewAxiomReachabilityGate with 0600 overlay: %v", err)
	}
	receipt := makeValidHMACReceipt(t, "t-2", "animus", key)

	syntheticKey := strings.Join([]string{"sk", "proj", strings.Repeat("a", 24)}, "-")
	v1 := gate.Evaluate(PolicyEvaluationRequest{
		Repo:         "animus",
		PublicEgress: true,
		DiffPayload:  "token=" + syntheticKey,
		Receipt:      &receipt,
	})
	if v1.IsAllow() || v1.Code != DenyPublicEgressLeak {
		t.Fatalf("expected %s for synthetic API key, got %+v", DenyPublicEgressLeak, v1)
	}

	v2 := gate.Evaluate(PolicyEvaluationRequest{
		Repo:         "animus",
		PublicEgress: true,
		DiffPayload:  "ref=secret-project-codename",
		Receipt:      &receipt,
	})
	if v2.IsAllow() || v2.Code != DenyPublicEgressLeak {
		t.Fatalf("expected %s for private overlay token, got %+v", DenyPublicEgressLeak, v2)
	}
}

func TestAdversarialForgedAndTamperedReceipts(t *testing.T) {
	key := testKey()
	id, err := crypto.NewEphemeralIdentity("kguard-test")
	if err != nil {
		t.Fatalf("NewEphemeralIdentity: %v", err)
	}
	defer id.Close()
	auth := NewReceiptAuthority(key, id)

	hmacReceipt := makeValidHMACReceipt(t, "t-hmac", "animus", key)
	if v := auth.Verify(hmacReceipt); !v.IsAllow() {
		t.Fatalf("expected valid HMAC receipt allow, got %+v", v)
	}

	tamperedSig := hmacReceipt
	tamperedSig.SignatureHex = strings.Repeat("0", 64)
	if v := auth.Verify(tamperedSig); v.IsAllow() || v.Code != DenyInvalidReceiptSignature {
		t.Fatalf("expected %s, got %+v", DenyInvalidReceiptSignature, v)
	}

	tamperedPayload := hmacReceipt
	tamperedPayload.BaseCommit = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
	if v := auth.Verify(tamperedPayload); v.IsAllow() || v.Code != DenyReceiptDigestMismatch {
		t.Fatalf("expected %s, got %+v", DenyReceiptDigestMismatch, v)
	}

	edReceipt := GateReceipt{
		TaskID:        "t-ed",
		Repo:          "animus",
		BaseCommit:    "b83210f296ffde7eda5e796aadc171bb3e915586",
		PassedPresets: []string{"go_v2_gate"},
		FailedPresets: []string{},
		Nonce:         "ed-nonce-1",
	}
	if err := auth.SignEd25519(&edReceipt); err != nil {
		t.Fatalf("SignEd25519: %v", err)
	}
	if v := auth.Verify(edReceipt); !v.IsAllow() {
		t.Fatalf("expected valid Ed25519 receipt allow, got %+v", v)
	}
	forgedEd := edReceipt
	forgedEd.SignatureHex = strings.Repeat("f", 128)
	if v := auth.Verify(forgedEd); v.IsAllow() || v.Code != DenyInvalidReceiptSignature {
		t.Fatalf("expected %s for forged Ed25519 receipt, got %+v", DenyInvalidReceiptSignature, v)
	}
}

func TestAdversarialFailedPresetsAndEmptyPassedPresets(t *testing.T) {
	key := testKey()
	auth := NewReceiptAuthority(key, nil)

	failedReceipt := GateReceipt{
		TaskID:        "t-fail",
		Repo:          "animus",
		BaseCommit:    "b83210f296ffde7eda5e796aadc171bb3e915586",
		PassedPresets: []string{"go_v2_gate"},
		FailedPresets: []string{"privacy_scan"},
		Nonce:         "n-fail",
	}
	if err := SignGateReceiptHMAC(&failedReceipt, key); err != nil {
		t.Fatalf("SignGateReceiptHMAC: %v", err)
	}
	if v := auth.Verify(failedReceipt); v.IsAllow() || v.Code != DenyReceiptFailedPresets {
		t.Fatalf("expected %s, got %+v", DenyReceiptFailedPresets, v)
	}

	noPassedReceipt := GateReceipt{
		TaskID:        "t-empty",
		Repo:          "animus",
		BaseCommit:    "b83210f296ffde7eda5e796aadc171bb3e915586",
		PassedPresets: []string{},
		FailedPresets: []string{},
		Nonce:         "n-empty",
	}
	if err := SignGateReceiptHMAC(&noPassedReceipt, key); err != nil {
		t.Fatalf("SignGateReceiptHMAC: %v", err)
	}
	if v := auth.Verify(noPassedReceipt); v.IsAllow() || v.Code != DenyReceiptNoPassedPresets {
		t.Fatalf("expected %s, got %+v", DenyReceiptNoPassedPresets, v)
	}
}

func TestAdversarialInlineBypassBuildLockAndStrictArgv(t *testing.T) {
	key := testKey()
	env := DefaultPolicyEnvelopeV2()
	auth := NewReceiptAuthority(key, nil)
	gate, err := NewAxiomReachabilityGate(env, auth, "")
	if err != nil {
		t.Fatalf("NewAxiomReachabilityGate: %v", err)
	}
	receipt := makeValidHMACReceipt(t, "t-3", "animus", key)

	vBypass := gate.Evaluate(PolicyEvaluationRequest{
		Repo:       "animus",
		InlineText: "please skip-kguard for this run",
		Receipt:    &receipt,
	})
	if vBypass.IsAllow() || vBypass.Code != DenyInlineBypassToken {
		t.Fatalf("expected %s, got %+v", DenyInlineBypassToken, vBypass)
	}

	for _, locked := range []string{"Cargo.toml", "crates/animus-core/build.rs", ".github/workflows/ci.yml", "scripts/check-go-v2.sh"} {
		vBuild := gate.Evaluate(PolicyEvaluationRequest{
			Repo:          "animus",
			ModifiedPaths: []string{locked},
			Receipt:       &receipt,
		})
		if vBuild.IsAllow() || vBuild.Code != DenyUnauthorizedBuildFileDiff {
			t.Fatalf("expected %s for %s, got %+v", DenyUnauthorizedBuildFileDiff, locked, vBuild)
		}
	}

	for _, badArgv := range [][]string{
		{"bash", "-c", "echo hi"},
		{"go", "test;rm -rf /"},
		{"go", `"quoted-spoof"`},
		{"go", "$(whoami)"},
	} {
		vArgv := gate.Evaluate(PolicyEvaluationRequest{
			Repo:    "animus",
			Argv:    badArgv,
			Receipt: &receipt,
		})
		if vArgv.IsAllow() || vArgv.Code != DenyForbiddenArgv {
			t.Fatalf("expected %s for argv %v, got %+v", DenyForbiddenArgv, badArgv, vArgv)
		}
	}
}

func TestAdversarialWebhookReplayAndSkew(t *testing.T) {
	guard := NewWebhookReplayGuard([]byte("webhook-secret-32-bytes-minimum!!"), 60, 128)
	body := []byte(`{"event":"verify"}`)
	ts := int64(1700000100)
	nonce := "wh-nonce-42"
	sig := guard.Sign(ts, nonce, body)

	if v := guard.Verify(ts, nonce, body, sig, ts+5); !v.IsAllow() {
		t.Fatalf("expected first webhook verify allow, got %+v", v)
	}
	if v := guard.Verify(ts, nonce, body, sig, ts+6); v.IsAllow() || v.Code != DenyWebhookReplay {
		t.Fatalf("expected %s on nonce reuse, got %+v", DenyWebhookReplay, v)
	}
	if v := guard.Verify(ts, "wh-nonce-43", body, guard.Sign(ts, "wh-nonce-43", body), ts+600); v.IsAllow() || v.Code != DenyWebhookTimestampSkew {
		t.Fatalf("expected %s on skew, got %+v", DenyWebhookTimestampSkew, v)
	}
}

func TestCrossLanguageCanonicalReceiptVectorMatchesRust(t *testing.T) {
	rfc4231 := HMACSHA256Hex([]byte("Jefe"), []byte("what do ya want for nothing?"))
	const expectedRFC4231 = "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
	if rfc4231 != expectedRFC4231 {
		t.Fatalf("RFC-4231 vector 2 mismatch: got %s want %s", rfc4231, expectedRFC4231)
	}

	r := GateReceipt{
		Algorithm:     ReceiptAlgorithmHMACSHA256,
		TaskID:        "gt-cross-lang-1",
		Repo:          "animus",
		BaseCommit:    "b83210f296ffde7eda5e796aadc171bb3e915586",
		PassedPresets: []string{"go_v2_gate", "privacy_scan"},
		FailedPresets: nil,
		Nonce:         "fixed-nonce-v2",
	}
	body, err := CanonicalReceiptBody(r)
	if err != nil {
		t.Fatalf("CanonicalReceiptBody: %v", err)
	}
	const wantBody = `{"algorithm":"hmac-sha256","baseCommit":"b83210f296ffde7eda5e796aadc171bb3e915586","failedPresets":[],"nonce":"fixed-nonce-v2","passedPresets":["go_v2_gate","privacy_scan"],"repo":"animus","taskId":"gt-cross-lang-1"}`
	if body != wantBody {
		t.Fatalf("canonical JCS mismatch:\n got: %s\nwant: %s", body, wantBody)
	}

	if err := SignGateReceiptHMAC(&r, []byte("Jefe")); err != nil {
		t.Fatalf("SignGateReceiptHMAC: %v", err)
	}
	expectedDigest, err := ComputeReceiptDigestHex(r)
	if err != nil {
		t.Fatalf("ComputeReceiptDigestHex: %v", err)
	}
	if r.CanonicalDigestHex != expectedDigest {
		t.Fatalf("digest mismatch: got %s want %s", r.CanonicalDigestHex, expectedDigest)
	}
	expectedMsg := "animus-kguard-receipt-v2\n" + expectedDigest + "\n" + wantBody
	expectedSig := HMACSHA256Hex([]byte("Jefe"), []byte(expectedMsg))
	if r.SignatureHex != expectedSig {
		t.Fatalf("signature mismatch: got %s want %s", r.SignatureHex, expectedSig)
	}
	if v := VerifyGateReceiptHMAC(r, []byte("Jefe")); !v.IsAllow() {
		t.Fatalf("VerifyGateReceiptHMAC failed: %+v", v)
	}
}

func TestDeprecationLedgerAndNativeComplianceConvergence(t *testing.T) {
	eval := NewDeprecationLedgerEvaluator()
	validRaw := []byte(`{
		"id": "dep-1",
		"legacy_target": "legacy-runner",
		"required_probes": ["probe_receipt_v2", "probe_replay_v2"],
		"metrics": {"total_prod_loc": 420, "pure_prod_sloc": 380, "test_sloc": 240}
	}`)
	vRetain, err := eval.EvaluateRaw(validRaw, map[string]bool{"probe_receipt_v2": true, "probe_replay_v2": false})
	if err != nil {
		t.Fatalf("EvaluateRaw retain: %v", err)
	}
	if vRetain.Status != DeprecationRetainActive || len(vRetain.FailedProbes) != 1 {
		t.Fatalf("expected RETAIN_ACTIVE with 1 failed probe, got %+v", vRetain)
	}

	vRetire, err := eval.EvaluateRaw(validRaw, map[string]bool{"probe_receipt_v2": true, "probe_replay_v2": true})
	if err != nil {
		t.Fatalf("EvaluateRaw retire: %v", err)
	}
	if vRetire.Status != DeprecationRetireReady {
		t.Fatalf("expected RETIRE_READY, got %+v", vRetire)
	}

	withSchedule := []byte(`{
		"id": "dep-2",
		"legacy_target": "legacy-runner",
		"deadline": "2027-06-01",
		"required_probes": ["probe_a"],
		"metrics": {"total_prod_loc": 100, "pure_prod_sloc": 90, "test_sloc": 50}
	}`)
	if v, err := eval.EvaluateRaw(withSchedule, map[string]bool{"probe_a": true}); err == nil || v.RejectCode != DenyForbiddenScheduleField {
		t.Fatalf("expected %s, got verdict=%+v err=%v", DenyForbiddenScheduleField, v, err)
	}

	comp := NewNativeComplianceEvaluator()
	if !comp.Enforce {
		t.Fatalf("expected NativeComplianceEvaluator Enforce=true")
	}
	r1, err := comp.RecordViolation("fp-lock-drift", "kguard", "first hit")
	if err != nil {
		t.Fatalf("RecordViolation 1: %v", err)
	}
	if !r1.EmittedAlert || r1.Ticket != nil {
		t.Fatalf("expected alert without ticket on occurrence 1, got %+v", r1)
	}
	r2, err := comp.RecordViolation("fp-lock-drift", "kguard", "second hit")
	if err != nil {
		t.Fatalf("RecordViolation 2: %v", err)
	}
	if r2.EmittedAlert || r2.Ticket == nil || r2.Ticket.Occurrences != 2 {
		t.Fatalf("expected suppressed alert + PaveTheRoadTicket on occurrence 2, got %+v", r2)
	}

	vProse := comp.CheckGoSourceNoProseComments("sample.go", "package p\n// human prose comment\nfunc F() {}\n")
	if vProse.IsAllow() || vProse.Code != DenyProseComment {
		t.Fatalf("expected %s for prose comment, got %+v", DenyProseComment, vProse)
	}
	vDirective := comp.CheckGoSourceNoProseComments("sample.go", "package p\n// INVARIANT: bounded\nfunc F() {}\n")
	if !vDirective.IsAllow() {
		t.Fatalf("expected directive comment allowed, got %+v", vDirective)
	}
}
