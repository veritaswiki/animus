package flywheel

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"

	"github.com/veritaswiki/animus/go/internal/kguard"
)

type mockExecutorServer struct {
	mu           sync.Mutex
	circuitState string
	activeCount  int
	maxSlots     int
	windowBudget int
	windowUsed   int
	failDispatch bool
	dispatched   []ExecutionSpec
	srv          *httptest.Server
}

func newMockExecutorServer(t *testing.T, maxSlots int) *mockExecutorServer {
	t.Helper()
	m := &mockExecutorServer{
		circuitState: CircuitClosed,
		maxSlots:     maxSlots,
	}
	m.srv = httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		m.mu.Lock()
		defer m.mu.Unlock()
		w.Header().Set("Content-Type", "application/json")
		switch {
		case r.Method == http.MethodGet && r.URL.Path == "/status":
			_ = json.NewEncoder(w).Encode(ExecutorPoolStatus{
				ActiveCount:  m.activeCount,
				MaxSlots:     m.maxSlots,
				CircuitState: m.circuitState,
				Healthy:      m.circuitState == CircuitClosed,
				WindowBudget: m.windowBudget,
				WindowUsed:   m.windowUsed,
			})
		case r.Method == http.MethodPost && r.URL.Path == "/dispatch":
			if m.failDispatch || m.circuitState == CircuitOpen {
				w.WriteHeader(http.StatusServiceUnavailable)
				_, _ = w.Write([]byte(`{"error":"circuit open"}`))
				return
			}
			var spec ExecutionSpec
			if err := json.NewDecoder(r.Body).Decode(&spec); err != nil {
				http.Error(w, err.Error(), http.StatusBadRequest)
				return
			}
			m.dispatched = append(m.dispatched, spec)
			m.activeCount++
			_ = json.NewEncoder(w).Encode(ExecutionHandle{
				RemoteID: "rem-" + spec.TaskID,
				TaskID:   spec.TaskID,
				Status:   "dispatched",
			})
		default:
			http.NotFound(w, r)
		}
	}))
	t.Cleanup(m.srv.Close)
	return m
}

func writeQueueFile(t *testing.T, dir, name string, payload any) string {
	t.Helper()
	raw, err := json.MarshalIndent(payload, "", "  ")
	if err != nil {
		t.Fatalf("marshal queue: %v", err)
	}
	p := filepath.Join(dir, name)
	if err := os.WriteFile(p, raw, 0o600); err != nil {
		t.Fatalf("write queue: %v", err)
	}
	return p
}

func TestAutoPumpZeroHeadOfLineBlockingAndNoDoubleDispatch(t *testing.T) {
	dir := t.TempDir()
	logPath := filepath.Join(dir, "flywheel.jsonl")
	hmacKey := bytes.Repeat([]byte("k"), 32)
	cp, err := NewControlPlane(logPath, newTestGate(t, hmacKey))
	if err != nil {
		t.Fatalf("NewControlPlane: %v", err)
	}
	defer func() { _ = cp.Close() }()

	if _, err := cp.AdmitTask("existing-1", "animus", "autopump-cp", []string{"go/internal/flywheel"}); err != nil {
		t.Fatalf("AdmitTask existing-1: %v", err)
	}

	syntheticSecret := "gh" + "p_" + strings.Repeat("a", 36)
	queuePath := writeQueueFile(t, dir, "queue.json", map[string]any{
		"items": []FrontierQueueItem{
			{ID: "t-overlap", Repo: "animus", Status: "ready", Priority: 1, WriteDomains: []string{"go/internal/flywheel/autopump.go"}},
			{ID: "t-buildfile", Repo: "animus", Status: "ready", Priority: 2, WriteDomains: []string{"go/go.mod"}},
			{ID: "t-secret-inline", Repo: "animus", Status: "ready", Priority: 3, WriteDomains: []string{"go/internal/kguard"}, InlineText: syntheticSecret},
			{ID: "t-secret-file", Repo: "animus", Status: "ready", Priority: 4, WriteDomains: []string{".env.production"}},
			{ID: "t-not-ready", Repo: "animus", Status: "done", Priority: 5, WriteDomains: []string{"go/internal/policy"}},
			{ID: "t-healthy-other", Repo: "other-repo", Status: "ready", Priority: 6, WriteDomains: []string{"go/internal/flywheel"}},
			{ID: "t-healthy-same", Repo: "animus", Status: "ready", Priority: 7, WriteDomains: []string{"go/internal/monitor"}},
		},
	})

	mockSrv := newMockExecutorServer(t, 4)
	execProvider, err := NewHTTPExecutorProvider(HTTPExecutorConfig{
		EndpointURL: mockSrv.srv.URL,
		Client:      mockSrv.srv.Client(),
	})
	if err != nil {
		t.Fatalf("NewHTTPExecutorProvider: %v", err)
	}

	pump, err := NewAutoPump(cp, execProvider, AutoPumpConfig{
		QueuePath: queuePath,
		Owner:     "autopump-cp",
		MaxSlots:  4,
	})
	if err != nil {
		t.Fatalf("NewAutoPump: %v", err)
	}

	report, err := pump.PumpOnce(context.Background())
	if err != nil {
		t.Fatalf("PumpOnce: %v", err)
	}
	if report.CircuitOpen {
		t.Fatalf("expected circuit closed")
	}
	if len(report.Dispatched) != 2 {
		t.Fatalf("expected 2 dispatched items, got %+v", report.Dispatched)
	}
	if report.Dispatched[0].TaskID != "t-healthy-other" || report.Dispatched[1].TaskID != "t-healthy-same" {
		t.Fatalf("unexpected priority dispatch order: %+v", report.Dispatched)
	}
	if len(report.Skipped) != 1 || report.Skipped[0].Code != kguard.DenyWriteDomainOverlap {
		t.Fatalf("expected 1 overlap skip, got %+v", report.Skipped)
	}
	if len(report.Blocked) != 3 {
		t.Fatalf("expected 3 policy blocks, got %+v", report.Blocked)
	}
	if report.Blocked[0].Code != kguard.DenyUnauthorizedBuildFileDiff ||
		report.Blocked[1].Code != kguard.DenyPublicEgressLeak ||
		report.Blocked[2].Code != kguard.DenySensitiveSecretFile {
		t.Fatalf("unexpected block codes: %+v", report.Blocked)
	}

	second, err := pump.PumpOnce(context.Background())
	if err != nil {
		t.Fatalf("second PumpOnce: %v", err)
	}
	if len(second.Dispatched) != 0 {
		t.Fatalf("expected zero double-dispatch on repeated PumpOnce, got %+v", second.Dispatched)
	}
	if len(mockSrv.dispatched) != 2 {
		t.Fatalf("expected exactly 2 total executor dispatches, got %d", len(mockSrv.dispatched))
	}
}

func TestAutoPumpCircuitOpenAndSymlinkRejection(t *testing.T) {
	dir := t.TempDir()
	logPath := filepath.Join(dir, "flywheel.jsonl")
	hmacKey := bytes.Repeat([]byte("c"), 32)
	cp, err := NewControlPlane(logPath, newTestGate(t, hmacKey))
	if err != nil {
		t.Fatalf("NewControlPlane: %v", err)
	}
	defer func() { _ = cp.Close() }()

	realQueue := writeQueueFile(t, dir, "real-queue.json", []FrontierQueueItem{
		{ID: "t-1", Repo: "animus", Status: "ready", Priority: 1, WriteDomains: []string{"go/internal/monitor"}},
		{ID: "t-2", Repo: "animus", Status: "ready", Priority: 2, WriteDomains: []string{"go/internal/policy"}},
	})
	symlinkQueue := filepath.Join(dir, "symlink-queue.json")
	if err := os.Symlink(realQueue, symlinkQueue); err != nil {
		t.Fatalf("Symlink: %v", err)
	}

	mockSrv := newMockExecutorServer(t, 4)
	execProvider, err := NewHTTPExecutorProvider(HTTPExecutorConfig{
		EndpointURL: mockSrv.srv.URL,
		Client:      mockSrv.srv.Client(),
	})
	if err != nil {
		t.Fatalf("NewHTTPExecutorProvider: %v", err)
	}

	symPump, err := NewAutoPump(cp, execProvider, AutoPumpConfig{QueuePath: symlinkQueue})
	if err != nil {
		t.Fatalf("NewAutoPump symlink: %v", err)
	}
	if _, err := symPump.PumpOnce(context.Background()); !errors.Is(err, ErrQueueSymlinkRejected) {
		t.Fatalf("expected ErrQueueSymlinkRejected, got %v", err)
	}

	mockSrv.mu.Lock()
	mockSrv.circuitState = CircuitOpen
	mockSrv.mu.Unlock()

	openPump, err := NewAutoPump(cp, execProvider, AutoPumpConfig{QueuePath: realQueue})
	if err != nil {
		t.Fatalf("NewAutoPump open: %v", err)
	}
	rep, err := openPump.PumpOnce(context.Background())
	if err != nil {
		t.Fatalf("PumpOnce open circuit: %v", err)
	}
	if !rep.CircuitOpen || len(rep.Dispatched) != 0 || len(mockSrv.dispatched) != 0 {
		t.Fatalf("expected fail-closed halt on open circuit, got %+v", rep)
	}

	mockSrv.mu.Lock()
	mockSrv.circuitState = CircuitClosed
	mockSrv.failDispatch = true
	mockSrv.mu.Unlock()

	midRep, err := openPump.PumpOnce(context.Background())
	if err != nil {
		t.Fatalf("PumpOnce mid-dispatch 503: %v", err)
	}
	if !midRep.CircuitOpen || len(midRep.Dispatched) != 0 || midRep.Evaluated != 1 {
		t.Fatalf("expected immediate halt after 503 circuit break, got %+v", midRep)
	}
	rec, ok := cp.GetTask("t-1")
	if !ok || rec.State != StateCircuitBroken {
		t.Fatalf("expected t-1 in StateCircuitBroken, got %+v (ok=%v)", rec, ok)
	}
}

func TestAutoPumpThroughput1000ItemsAndDryRun(t *testing.T) {
	dir := t.TempDir()
	logPath := filepath.Join(dir, "flywheel.jsonl")
	hmacKey := bytes.Repeat([]byte("p"), 32)
	cp, err := NewControlPlane(logPath, newTestGate(t, hmacKey))
	if err != nil {
		t.Fatalf("NewControlPlane: %v", err)
	}
	defer func() { _ = cp.Close() }()

	items := make([]FrontierQueueItem, 0, 1000)
	for i := 0; i < 1000; i++ {
		items = append(items, FrontierQueueItem{
			ID:           fmt.Sprintf("task-%04d", i),
			Repo:         "animus",
			Status:       "ready",
			Priority:     1000 - i,
			WriteDomains: []string{fmt.Sprintf("go/internal/pkg-%04d", i)},
		})
	}
	queuePath := writeQueueFile(t, dir, "bulk.json", items)

	dryPump, err := NewAutoPump(cp, nil, AutoPumpConfig{
		QueuePath: queuePath,
		MaxSlots:  3,
		DryRun:    true,
	})
	if err != nil {
		t.Fatalf("NewAutoPump dry: %v", err)
	}
	rep, err := dryPump.PumpOnce(context.Background())
	if err != nil {
		t.Fatalf("PumpOnce dry: %v", err)
	}
	if rep.Evaluated != 1000 || len(rep.Dispatched) != 3 || len(rep.Skipped) != 997 {
		t.Fatalf("unexpected bulk dry-run report: evaluated=%d dispatched=%d skipped=%d", rep.Evaluated, len(rep.Dispatched), len(rep.Skipped))
	}
	if rep.Dispatched[0].TaskID != "task-0999" || rep.Dispatched[1].TaskID != "task-0998" || rep.Dispatched[2].TaskID != "task-0997" {
		t.Fatalf("expected ascending priority order (1,2,3), got %+v", rep.Dispatched)
	}
	if len(cp.Status()) != 0 {
		t.Fatalf("dry-run must not mutate control plane state")
	}
}
