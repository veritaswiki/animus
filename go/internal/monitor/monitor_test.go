package monitor

import (
	"context"
	"runtime"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"
)

func TestEngineThreeLayersAndZeroLeakReconcile(t *testing.T) {
	eng := NewEngine()

	badReq := DispatchRequest{
		TaskID:        "",
		What:          "",
		Why:           "test",
		ExecutableDoD: nil,
		WriteDomains:  []string{"go/internal", "go/internal/monitor"},
		Assignee:      "human",
	}
	if err := eng.PreDispatchCheck(badReq); err == nil || err.Code != 422 {
		t.Fatalf("expected HTTP 422 from PreDispatchCheck, got %v", err)
	}

	goodReq := DispatchRequest{
		TaskID:        "task-100",
		What:          "Implement monitor",
		Why:           "Zero-token compliance enforcement",
		ExecutableDoD: []string{"go test -race ./internal/monitor/..."},
		WriteDomains:  []string{"go/internal/monitor", "go/internal/swarm"},
		Assignee:      DefaultRemediator,
	}
	if err := eng.PreDispatchCheck(goodReq); err != nil {
		t.Fatalf("expected valid PreDispatchCheck, got %v", err)
	}

	if err := eng.EvaluateEvent(ComplianceEvent{
		Kind:        "write_domain_violation",
		Fingerprint: "wd-1",
		Assignee:    "human",
	}); err == nil {
		t.Fatalf("expected EvaluateEvent to reject human assignment")
	}

	if err := eng.EvaluateEvent(ComplianceEvent{
		Kind:        "config_drift",
		Fingerprint: "drift-rt",
		Severity:    "warn",
		Summary:     "runtime drift",
	}); err != nil {
		t.Fatalf("EvaluateEvent failed: %v", err)
	}
	if _, ok := eng.GetAlert("drift-rt"); !ok {
		t.Fatalf("expected alert drift-rt to be recorded")
	}
	if err := eng.EvaluateEvent(ComplianceEvent{
		Kind:        "health_recovered",
		Fingerprint: "drift-rt",
	}); err != nil {
		t.Fatalf("EvaluateEvent recovery failed: %v", err)
	}
	if a, ok := eng.GetAlert("drift-rt"); !ok || a.Open {
		t.Fatalf("expected alert drift-rt to be auto-closed, got %+v", a)
	}

	beforeGoroutines := runtime.NumGoroutine()
	ctx, cancel := context.WithCancel(context.Background())
	var probeCalls int64
	done := make(chan error, 1)

	go func() {
		done <- eng.Reconcile(ctx, 10*time.Millisecond, func(_ context.Context) (HealthSnapshot, error) {
			n := atomic.AddInt64(&probeCalls, 1)
			if n <= 2 {
				return HealthSnapshot{
					StaleProcesses:    []string{"pid-999"},
					ZombieWorktrees:   []string{"wt-stale"},
					HotPoolActive:     true,
					HotPoolReuseRate:  0,
					ConfigDrifted:     true,
					ConfigDriftDetail: "checksum mismatch",
				}, nil
			}
			return HealthSnapshot{
				HotPoolActive:    true,
				HotPoolReuseRate: 0.92,
				ConfigDrifted:    false,
			}, nil
		})
	}()

	deadline := time.Now().Add(2 * time.Second)
	for atomic.LoadInt64(&probeCalls) < 4 && time.Now().Before(deadline) {
		time.Sleep(5 * time.Millisecond)
	}
	cancel()

	select {
	case err := <-done:
		if err != context.Canceled {
			t.Fatalf("expected context.Canceled from Reconcile, got %v", err)
		}
	case <-time.After(2 * time.Second):
		t.Fatalf("Reconcile did not exit promptly on context cancel")
	}

	if open := eng.OpenAlerts(); len(open) != 0 {
		t.Fatalf("expected all reconcile alerts auto-closed after recovery, got %+v", open)
	}

	time.Sleep(20 * time.Millisecond)
	afterGoroutines := runtime.NumGoroutine()
	if afterGoroutines > beforeGoroutines+1 {
		t.Fatalf("possible goroutine leak: before=%d after=%d", beforeGoroutines, afterGoroutines)
	}
}

func TestAlertDeduplicationHumanInvariantAndAutoClose(t *testing.T) {
	eng := NewEngine()
	const fp = "reconcile:hot-pool-reuse-zero"

	for i := 0; i < 10; i++ {
		a := eng.ReportAlert(fp, "critical", "hot-pool reuse dropped to zero")
		if a.Assignee == "human" || a.Assignee != DefaultRemediator {
			t.Fatalf("alert assignee violated invariant: %s", a.Assignee)
		}
	}

	open := eng.OpenAlerts()
	if len(open) != 1 {
		t.Fatalf("expected 1 deduplicated open alert, got %d", len(open))
	}
	if open[0].Count != 10 {
		t.Fatalf("expected deduplicated Count == 10, got %d", open[0].Count)
	}
	if open[0].Assignee != DefaultRemediator {
		t.Fatalf("expected assignee %s, got %s", DefaultRemediator, open[0].Assignee)
	}

	if err := eng.AssignAlert(fp, "human"); err == nil {
		t.Fatalf("expected AssignAlert to reject human assignee")
	}
	if a, _ := eng.GetAlert(fp); a.Assignee != DefaultRemediator {
		t.Fatalf("assignee mutated after rejected human assignment: %s", a.Assignee)
	}

	if !eng.ResolveAlert(fp) {
		t.Fatalf("expected ResolveAlert to close open alert")
	}
	if len(eng.OpenAlerts()) != 0 {
		t.Fatalf("expected 0 open alerts after recovery")
	}
}

func TestPRConvergerIdempotentByTaskID(t *testing.T) {
	conv := NewPRConverger()

	var wg sync.WaitGroup
	for i := 0; i < 5; i++ {
		wg.Add(1)
		go func(idx int) {
			defer wg.Done()
			_, _, err := conv.Harvest("Task_Alpha/01", "Converge swarm kernel", "sha-rev")
			if err != nil {
				t.Errorf("Harvest failed: %v", err)
			}
		}(i)
	}
	wg.Wait()

	rec, ok := conv.GetByTask("Task_Alpha/01")
	if !ok {
		t.Fatalf("expected PR record for Task_Alpha/01")
	}
	if rec.Branch != "animus/task-task-alpha-01" {
		t.Fatalf("unexpected branch name: %s", rec.Branch)
	}
	if rec.Revision != 5 {
		t.Fatalf("expected 5 converged revisions on single PR, got %d", rec.Revision)
	}

	rec2, created, err := conv.Harvest("Task_Beta/02", "Second task", "sha-2")
	if err != nil || !created {
		t.Fatalf("expected new PR for distinct task, created=%v err=%v", created, err)
	}
	if rec2.PRNumber == rec.PRNumber || rec2.Branch == rec.Branch {
		t.Fatalf("distinct tasks must not collide on PR number or branch")
	}
	if len(conv.OpenPRs()) != 2 {
		t.Fatalf("expected 2 open PRs total, got %d", len(conv.OpenPRs()))
	}
}

func TestGanttLedgerBottleneckRankingAndProposal(t *testing.T) {
	ledger := NewGanttLedger()
	fixture := []TimelineSpan{
		{TaskID: "t1", Stage: StageQueue, DurationMs: 500, Landed: true},
		{TaskID: "t1", Stage: StageThink, DurationMs: 1200, Landed: true},
		{TaskID: "t1", Stage: StageVerify, DurationMs: 4200, Landed: true},
		{TaskID: "t1", Stage: StageHarvest, DurationMs: 300, Landed: true},
		{TaskID: "t2", Stage: StageQueue, DurationMs: 400, Landed: false},
		{TaskID: "t2", Stage: StageVerify, DurationMs: 3800, Landed: false},
		{TaskID: "t2", Stage: StageIdle, DurationMs: 600, Landed: false},
	}
	for _, sp := range fixture {
		if err := ledger.Record(sp); err != nil {
			t.Fatalf("Record failed: %v", err)
		}
	}

	killDate := time.Date(2027, 1, 15, 0, 0, 0, 0, time.UTC)
	proposal := ledger.Analyze(killDate)
	if proposal.TargetStage != StageVerify {
		t.Fatalf("expected #1 bottleneck StageVerify, got %s", proposal.TargetStage)
	}
	if proposal.TargetTotalMs != 8000 || proposal.TotalDurationMs != 11000 {
		t.Fatalf("unexpected totals: target=%d total=%d", proposal.TargetTotalMs, proposal.TotalDurationMs)
	}
	if proposal.EffectiveLandingRate != 0.5 {
		t.Fatalf("expected landing rate 0.5, got %f", proposal.EffectiveLandingRate)
	}
	if !strings.Contains(proposal.AcceptanceCriteria, "PASS") || !strings.Contains(proposal.AcceptanceCriteria, "FAIL") {
		t.Fatalf("expected binary PASS/FAIL acceptance criteria, got %q", proposal.AcceptanceCriteria)
	}
	if !proposal.KillDate.Equal(killDate) {
		t.Fatalf("KillDate mismatch: %v", proposal.KillDate)
	}

	afterLedger := NewGanttLedger()
	_ = afterLedger.Record(TimelineSpan{TaskID: "t3", Stage: StageThink, DurationMs: 3000, Landed: true})
	_ = afterLedger.Record(TimelineSpan{TaskID: "t3", Stage: StageVerify, DurationMs: 500, Landed: true})
	afterProposal := afterLedger.Analyze(killDate)
	if verdict := EvaluateBottleneckOutcome(proposal, afterProposal, killDate.Add(-24*time.Hour)); verdict != "PASS" {
		t.Fatalf("expected PASS after bottleneck reduction, got %s", verdict)
	}
	if verdict := EvaluateBottleneckOutcome(proposal, afterProposal, killDate.Add(24*time.Hour)); verdict != "FAIL" {
		t.Fatalf("expected FAIL past KillDate, got %s", verdict)
	}
}

func TestConstraintLedgerCapabilityUpgradeRetirement(t *testing.T) {
	ledger := NewConstraintLedger()
	now := time.Date(2026, 12, 10, 0, 0, 0, 0, time.UTC)

	if err := ledger.Register(Constraint{
		ID:          "W-INVALID",
		Kind:        ConstraintTemporaryWorkaround,
		Description: "missing trigger and kill date",
	}); err == nil {
		t.Fatalf("expected error registering TemporaryWorkaround without RetireTrigger and KillDate")
	}

	items := []Constraint{
		{
			ID:          "LAW-01",
			Kind:        ConstraintPhysicalLaw,
			Description: "Context window is finite",
		},
		{
			ID:          "SEC-01",
			Kind:        ConstraintSecurityBoundary,
			Description: "Never leak secrets to public repos",
		},
		{
			ID:            "WA-TRIGGER",
			Kind:          ConstraintTemporaryWorkaround,
			Description:   "Chunked single-file patch fallback",
			RetireTrigger: "native-swarm-v2",
			KillDate:      now.Add(30 * 24 * time.Hour),
		},
		{
			ID:            "WA-EXPIRED",
			Kind:          ConstraintTemporaryWorkaround,
			Description:   "Legacy polling delay",
			RetireTrigger: "event-bus-v3",
			KillDate:      now.Add(-24 * time.Hour),
		},
		{
			ID:            "WA-KEEP",
			Kind:          ConstraintTemporaryWorkaround,
			Description:   "Active future workaround",
			RetireTrigger: "future-cap-v9",
			KillDate:      now.Add(60 * 24 * time.Hour),
		},
	}
	for _, c := range items {
		if err := ledger.Register(c); err != nil {
			t.Fatalf("Register(%s) failed: %v", c.ID, err)
		}
	}

	retired := ledger.OnCapabilityUpgrade("native-swarm-v2", now)
	if len(retired) != 2 {
		t.Fatalf("expected 2 retired workarounds, got %d (%+v)", len(retired), retired)
	}
	if retired[0].ID != "WA-EXPIRED" || retired[1].ID != "WA-TRIGGER" {
		t.Fatalf("unexpected retired IDs: %+v", retired)
	}

	active := ledger.ActiveConstraints()
	if len(active) != 3 {
		t.Fatalf("expected 3 remaining active constraints, got %d (%+v)", len(active), active)
	}
	activeIDs := map[string]bool{}
	for _, c := range active {
		activeIDs[c.ID] = true
	}
	for _, mustKeep := range []string{"LAW-01", "SEC-01", "WA-KEEP"} {
		if !activeIDs[mustKeep] {
			t.Fatalf("expected constraint %s to be preserved", mustKeep)
		}
	}
}
