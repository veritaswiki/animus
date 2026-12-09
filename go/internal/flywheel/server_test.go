package flywheel

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/veritaswiki/animus/go/internal/kguard"
)

func newTestCockpitServer(t *testing.T, legacyDir, authToken string, hmacKey []byte) (*CockpitServer, *ControlPlane) {
	t.Helper()
	logPath := filepath.Join(t.TempDir(), "events.jsonl")
	cp, err := NewControlPlane(logPath, newTestGate(t, hmacKey))
	if err != nil {
		t.Fatalf("NewControlPlane: %v", err)
	}
	cp.SetStateClassOwner(ClassControlPlane, "cp-test")
	cp.SetStateClassOwner(ClassApprover, "app-test")
	srv, err := NewCockpitServer(cp, ServerConfig{
		ListenAddr:        "127.0.0.1:17422",
		LegacyDir:         legacyDir,
		AuthToken:         authToken,
		ControlPlaneOwner: "cp-test",
		ApproverOwner:     "app-test",
	})
	if err != nil {
		_ = cp.Close()
		t.Fatalf("NewCockpitServer: %v", err)
	}
	t.Cleanup(func() {
		_ = srv.Close()
		_ = cp.Close()
	})
	return srv, cp
}

func TestValidateListenAddrLoopbackPolicy(t *testing.T) {
	for _, valid := range []string{"127.0.0.1:17422", "localhost:17422", "[::1]:17422"} {
		if err := ValidateListenAddr(valid, false); err != nil {
			t.Fatalf("expected loopback %q allowed, got %v", valid, err)
		}
	}
	for _, invalid := range []string{"0.0.0.0:17422", "192.0.2.10:17422", "example.com:17422"} {
		if err := ValidateListenAddr(invalid, false); err == nil {
			t.Fatalf("expected non-loopback %q rejected", invalid)
		}
		if err := ValidateListenAddr(invalid, true); err != nil {
			t.Fatalf("expected non-loopback %q allowed with opt-in, got %v", invalid, err)
		}
	}
}

func TestCockpitHealthzOverviewAndZeroDemoFallback(t *testing.T) {
	hmacKey := bytes.Repeat([]byte("k"), 32)
	srv, _ := newTestCockpitServer(t, "", "", hmacKey)
	h := srv.Handler()

	req := httptest.NewRequest(http.MethodGet, "http://127.0.0.1:17422/healthz", nil)
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, req)
	if rec.Code != http.StatusOK {
		t.Fatalf("healthz expected 200, got %d: %s", rec.Code, rec.Body.String())
	}
	var health HealthResponse
	if err := json.Unmarshal(rec.Body.Bytes(), &health); err != nil {
		t.Fatalf("decode healthz: %v", err)
	}
	if health.Status != "ok" || health.Owner != "cp-test" || health.ActiveWriteLocks != 0 || health.SSESubscribers != 0 {
		t.Fatalf("unexpected healthz payload: %+v", health)
	}

	req = httptest.NewRequest(http.MethodGet, "http://127.0.0.1:17422/api/v1/flywheel/overview", nil)
	rec = httptest.NewRecorder()
	h.ServeHTTP(rec, req)
	if rec.Code != http.StatusOK {
		t.Fatalf("overview expected 200, got %d", rec.Code)
	}
	var ov OverviewResponse
	if err := json.Unmarshal(rec.Body.Bytes(), &ov); err != nil {
		t.Fatalf("decode overview: %v", err)
	}
	if ov.Metrics.LegacyConfigured || len(ov.Tasks) != 0 || len(ov.Approvals) != 0 || len(ov.WriteLocks) != 0 {
		t.Fatalf("expected zero synthetic demo data when unconfigured, got %+v", ov)
	}

	legacyDir := t.TempDir()
	_ = os.WriteFile(filepath.Join(legacyDir, legacyOrchestratorFile), []byte(`{"active_count":1,"max_slots":3,"circuit_state":"closed","window_budget":10,"window_used":2}`), 0o600)
	_ = os.WriteFile(filepath.Join(legacyDir, legacyComplianceFile), []byte(`{"status":"warn","alerts":[{"fingerprint":"a1","severity":"warning","title":"alert-one"}]}`), 0o600)
	srvPop, _ := newTestCockpitServer(t, legacyDir, "", hmacKey)
	rec = httptest.NewRecorder()
	srvPop.Handler().ServeHTTP(rec, httptest.NewRequest(http.MethodGet, "http://127.0.0.1:17422/api/v1/flywheel/overview", nil))
	var ovPop OverviewResponse
	if err := json.Unmarshal(rec.Body.Bytes(), &ovPop); err != nil {
		t.Fatalf("decode populated overview: %v", err)
	}
	if !ovPop.Metrics.LegacyConfigured || ovPop.Executor.ActiveCount != 1 || ovPop.Metrics.DeduplicatedAlerts != 1 {
		t.Fatalf("unexpected populated overview: %+v", ovPop)
	}
}

func TestCockpitAdmitAuthOriginOverlapAndApprove(t *testing.T) {
	const testToken = "TEST_TOKEN_COCKPIT_01"
	hmacKey := bytes.Repeat([]byte("s"), 32)
	srv, cp := newTestCockpitServer(t, "", testToken, hmacKey)
	h := srv.Handler()

	postJSON := func(path string, body any, headers map[string]string) *httptest.ResponseRecorder {
		raw, _ := json.Marshal(body)
		req := httptest.NewRequest(http.MethodPost, "http://127.0.0.1:17422"+path, bytes.NewReader(raw))
		req.Header.Set("Content-Type", "application/json")
		for k, v := range headers {
			req.Header.Set(k, v)
		}
		rec := httptest.NewRecorder()
		h.ServeHTTP(rec, req)
		return rec
	}

	rec := postJSON("/api/v1/flywheel/admit", AdmitRequest{
		TaskID:       "t-unauth",
		Repo:         "animus",
		WriteDomains: []string{"go/internal/flywheel"},
	}, nil)
	if rec.Code != http.StatusUnauthorized {
		t.Fatalf("expected 401 without token, got %d: %s", rec.Code, rec.Body.String())
	}

	rec = postJSON("/api/v1/flywheel/admit", AdmitRequest{
		TaskID:       "t-csrf",
		Repo:         "animus",
		WriteDomains: []string{"go/internal/flywheel"},
	}, map[string]string{
		"Authorization": "Bearer " + testToken,
		"Origin":        "https://evil.example.com",
	})
	if rec.Code != http.StatusForbidden || !strings.Contains(rec.Body.String(), "DENY_ORIGIN_MISMATCH") {
		t.Fatalf("expected 403 DENY_ORIGIN_MISMATCH, got %d: %s", rec.Code, rec.Body.String())
	}

	badHostReq := httptest.NewRequest(http.MethodGet, "http://evil.example.com/healthz", nil)
	badHostRec := httptest.NewRecorder()
	h.ServeHTTP(badHostRec, badHostReq)
	if badHostRec.Code != http.StatusForbidden {
		t.Fatalf("expected 403 on bad Host header, got %d", badHostRec.Code)
	}

	authHdr := map[string]string{
		"Authorization": "Bearer " + testToken,
		"Origin":        "http://127.0.0.1:17422",
	}

	rec = postJSON("/api/v1/flywheel/admit", AdmitRequest{
		TaskID:       "t-build-lock",
		Repo:         "animus",
		WriteDomains: []string{"go/go.mod"},
	}, authHdr)
	if rec.Code != http.StatusForbidden || !strings.Contains(rec.Body.String(), kguard.DenyUnauthorizedBuildFileDiff) {
		t.Fatalf("expected 403 %s, got %d: %s", kguard.DenyUnauthorizedBuildFileDiff, rec.Code, rec.Body.String())
	}

	rec = postJSON("/api/v1/flywheel/admit", AdmitRequest{
		TaskID:       "t-100",
		Repo:         "animus",
		WriteDomains: []string{"go/internal/flywheel"},
	}, authHdr)
	if rec.Code != http.StatusCreated {
		t.Fatalf("expected 201 on valid admit, got %d: %s", rec.Code, rec.Body.String())
	}

	rec = postJSON("/api/v1/flywheel/admit", AdmitRequest{
		TaskID:       "t-101",
		Repo:         "animus",
		WriteDomains: []string{"go/internal/flywheel/server.go"},
	}, authHdr)
	if rec.Code != http.StatusConflict || !strings.Contains(rec.Body.String(), kguard.DenyWriteDomainOverlap) {
		t.Fatalf("expected 409 %s, got %d: %s", kguard.DenyWriteDomainOverlap, rec.Code, rec.Body.String())
	}

	steps := []Event{
		{TaskID: "t-100", Owner: "cp-test", StateClass: ClassControlPlane, ToState: StateDispatched},
		{TaskID: "t-100", Owner: "exec-1", StateClass: ClassExecutor, ToState: StateRunning},
		{TaskID: "t-100", Owner: "exec-1", StateClass: ClassExecutor, ToState: StateHarvested},
		{TaskID: "t-100", Owner: "ver-1", StateClass: ClassVerifier, ToState: StateVerified},
		{TaskID: "t-100", Owner: "ver-1", StateClass: ClassVerifier, ToState: StateAwaitingApproval},
	}
	for _, ev := range steps {
		if _, err := cp.Transition(ev); err != nil {
			t.Fatalf("transition %s: %v", ev.ToState, err)
		}
	}

	rec = postJSON("/api/v1/flywheel/approve", ApproveRequest{
		TaskID: "t-100",
		Action: "approve",
	}, authHdr)
	if rec.Code != http.StatusForbidden || !strings.Contains(rec.Body.String(), kguard.DenyMissingReceipt) {
		t.Fatalf("expected 403 %s without receipt, got %d: %s", kguard.DenyMissingReceipt, rec.Code, rec.Body.String())
	}

	receipt := makeSignedReceipt(t, "t-100", "animus", hmacKey)
	rec = postJSON("/api/v1/flywheel/approve", ApproveRequest{
		TaskID:        "t-100",
		Action:        "approve",
		Repo:          "animus",
		ModifiedPaths: []string{"go/internal/flywheel/server.go"},
		Receipt:       &receipt,
	}, authHdr)
	if rec.Code != http.StatusOK {
		t.Fatalf("expected 200 on signed approve, got %d: %s", rec.Code, rec.Body.String())
	}
	var merged TaskRecord
	if err := json.Unmarshal(rec.Body.Bytes(), &merged); err != nil {
		t.Fatalf("decode merged record: %v", err)
	}
	if merged.State != StateMerged {
		t.Fatalf("expected Merged state, got %s", merged.State)
	}
}

func TestCockpitSSEDeliveryAndCleanDisconnect(t *testing.T) {
	hmacKey := bytes.Repeat([]byte("e"), 32)
	srv, _ := newTestCockpitServer(t, "", "", hmacKey)
	ts := httptest.NewServer(srv.Handler())
	defer ts.Close()

	ctx, cancel := context.WithCancel(context.Background())
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, ts.URL+"/api/v1/flywheel/events", nil)
	if err != nil {
		t.Fatalf("new sse request: %v", err)
	}
	resp, err := ts.Client().Do(req)
	if err != nil {
		t.Fatalf("connect sse: %v", err)
	}
	if !strings.HasPrefix(resp.Header.Get("Content-Type"), "text/event-stream") {
		t.Fatalf("expected text/event-stream, got %q", resp.Header.Get("Content-Type"))
	}

	reader := bufio.NewReader(resp.Body)
	readEvent := func() string {
		var lines []string
		for {
			line, err := reader.ReadString('\n')
			if err != nil {
				t.Fatalf("read sse line: %v", err)
			}
			trimmed := strings.TrimSpace(line)
			if trimmed == "" {
				return strings.Join(lines, "\n")
			}
			lines = append(lines, trimmed)
		}
	}

	initial := readEvent()
	if !strings.Contains(initial, "event: overview") {
		t.Fatalf("expected initial overview event, got %q", initial)
	}

	admitBody, _ := json.Marshal(AdmitRequest{
		TaskID:       "t-sse-1",
		Repo:         "animus",
		WriteDomains: []string{"go/internal/flywheel"},
	})
	admitResp, err := ts.Client().Post(ts.URL+"/api/v1/flywheel/admit", "application/json", bytes.NewReader(admitBody))
	if err != nil {
		t.Fatalf("post admit: %v", err)
	}
	_ = admitResp.Body.Close()
	if admitResp.StatusCode != http.StatusCreated {
		t.Fatalf("expected 201 admit, got %d", admitResp.StatusCode)
	}

	update := readEvent()
	if !strings.Contains(update, "t-sse-1") {
		t.Fatalf("expected SSE update containing t-sse-1, got %q", update)
	}

	cancel()
	_ = resp.Body.Close()

	deadline := time.Now().Add(2 * time.Second)
	for time.Now().Before(deadline) {
		if srv.hub.count() == 0 {
			return
		}
		time.Sleep(15 * time.Millisecond)
	}
	t.Fatalf("expected SSE subscriber count to drop to 0 after disconnect, got %d", srv.hub.count())
}

func TestCockpitAssetsCSPAndHygiene(t *testing.T) {
	hmacKey := bytes.Repeat([]byte("c"), 32)
	srv, _ := newTestCockpitServer(t, "", "", hmacKey)
	h := srv.Handler()

	totalBytes := 0
	for _, tc := range []struct {
		path string
		ct   string
	}{
		{"/", "text/html"},
		{"/assets/cockpit.css", "text/css"},
		{"/assets/cockpit.js", "application/javascript"},
	} {
		rec := httptest.NewRecorder()
		h.ServeHTTP(rec, httptest.NewRequest(http.MethodGet, "http://127.0.0.1:17422"+tc.path, nil))
		if rec.Code != http.StatusOK {
			t.Fatalf("%s expected 200, got %d", tc.path, rec.Code)
		}
		if gotCSP := rec.Header().Get("Content-Security-Policy"); gotCSP != cockpitCSP {
			t.Fatalf("%s unexpected CSP: %q", tc.path, gotCSP)
		}
		if !strings.HasPrefix(rec.Header().Get("Content-Type"), tc.ct) {
			t.Fatalf("%s unexpected content-type: %q", tc.path, rec.Header().Get("Content-Type"))
		}
		body := rec.Body.String()
		totalBytes += len(body)
		if strings.Contains(body, "!important") {
			t.Fatalf("%s contains forbidden !important", tc.path)
		}
		if strings.Contains(body, "style=") {
			t.Fatalf("%s contains forbidden inline style=", tc.path)
		}
		if strings.Contains(body, "innerHTML") {
			t.Fatalf("%s contains forbidden innerHTML", tc.path)
		}
		if strings.Contains(body, "https://") || strings.Contains(body, "http://") {
			t.Fatalf("%s contains forbidden external URL", tc.path)
		}
	}
	if totalBytes >= 40*1024 {
		t.Fatalf("cockpit asset payload %d bytes exceeds 40 KB budget", totalBytes)
	}

	for _, headPath := range []string{"/", "/healthz", "/assets/cockpit.css"} {
		rec := httptest.NewRecorder()
		h.ServeHTTP(rec, httptest.NewRequest(http.MethodHead, "http://127.0.0.1:17422"+headPath, nil))
		if rec.Code != http.StatusOK || rec.Body.Len() != 0 {
			t.Fatalf("HEAD %s expected 200 empty body, got %d (%d bytes)", headPath, rec.Code, rec.Body.Len())
		}
	}
	favRec := httptest.NewRecorder()
	h.ServeHTTP(favRec, httptest.NewRequest(http.MethodGet, "http://127.0.0.1:17422/favicon.ico", nil))
	if favRec.Code != http.StatusNoContent {
		t.Fatalf("/favicon.ico expected 204, got %d", favRec.Code)
	}
}
