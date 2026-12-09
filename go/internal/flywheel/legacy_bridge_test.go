package flywheel

import (
	"bytes"
	"errors"
	"os"
	"path/filepath"
	"testing"
)

func TestReadLegacySnapshotEmptyAndMissing(t *testing.T) {
	snap, err := ReadLegacySnapshot("")
	if err != nil {
		t.Fatalf("empty dir unexpected error: %v", err)
	}
	if snap.Configured || len(snap.AvailableFiles) != 0 || len(snap.Alerts) != 0 {
		t.Fatalf("expected unconfigured empty snapshot, got %+v", snap)
	}
	if snap.Executor.ActiveCount != 0 || snap.Executor.QueuedCount != 0 || snap.Metrics.TotalLandings != 0 {
		t.Fatalf("expected zero synthetic metrics, got %+v", snap)
	}
	for _, r := range snap.Rings {
		if r.Status != "unconfigured" {
			t.Fatalf("expected unconfigured ring %d, got %+v", r.Ring, r)
		}
	}

	missingDir := filepath.Join(t.TempDir(), "does-not-exist")
	missingSnap, err := ReadLegacySnapshot(missingDir)
	if err != nil {
		t.Fatalf("missing dir unexpected error: %v", err)
	}
	if missingSnap.Configured || len(missingSnap.Alerts) != 0 {
		t.Fatalf("expected graceful degradation for missing dir, got %+v", missingSnap)
	}
}

func TestReadLegacySnapshotPopulated(t *testing.T) {
	dir := t.TempDir()

	orch := `{"active_count":2,"queued_count":3,"max_slots":4,"circuit_state":"closed","window_budget":20,"window_used":7}`
	queue := `{"items":[{"id":"q1"},{"id":"q2"},{"id":"q3"},{"id":"q4"}]}`
	blackboard := `{"task":"t1","verified":true}` + "\n" +
		`{"task":"t2","outcome":"verified"}` + "\n" +
		`{"task":"t3","outcome":"failed"}` + "\n" +
		`{"task":"t4","passed":true}` + "\n"
	compliance := `{"status":"warn","alerts":[` +
		`{"fingerprint":"fp-a","severity":"warning","title":"drift detected"},` +
		`{"fingerprint":"fp-a","severity":"warning","title":"drift detected"},` +
		`{"fingerprint":"fp-b","severity":"warning","title":"stale lock"}` +
		`]}`

	if err := os.WriteFile(filepath.Join(dir, legacyOrchestratorFile), []byte(orch), 0o600); err != nil {
		t.Fatalf("write orchestrator: %v", err)
	}
	if err := os.WriteFile(filepath.Join(dir, legacyQueueFile), []byte(queue), 0o600); err != nil {
		t.Fatalf("write queue: %v", err)
	}
	if err := os.WriteFile(filepath.Join(dir, legacyBlackboardFile), []byte(blackboard), 0o600); err != nil {
		t.Fatalf("write blackboard: %v", err)
	}
	if err := os.WriteFile(filepath.Join(dir, legacyComplianceFile), []byte(compliance), 0o600); err != nil {
		t.Fatalf("write compliance: %v", err)
	}

	snap, err := ReadLegacySnapshot(dir)
	if err != nil {
		t.Fatalf("ReadLegacySnapshot: %v", err)
	}
	if !snap.Configured || len(snap.AvailableFiles) != 4 {
		t.Fatalf("expected 4 available files, got configured=%v files=%v", snap.Configured, snap.AvailableFiles)
	}
	if snap.Executor.ActiveCount != 2 || snap.Executor.QueuedCount != 4 || snap.Executor.MaxSlots != 4 {
		t.Fatalf("unexpected executor summary: %+v", snap.Executor)
	}
	if snap.Executor.WindowBudget != 20 || snap.Executor.WindowUsed != 7 || snap.Executor.CircuitState != "closed" {
		t.Fatalf("unexpected budget/circuit: %+v", snap.Executor)
	}
	if snap.Metrics.DeduplicatedAlerts != 2 || len(snap.Alerts) != 2 {
		t.Fatalf("expected 2 deduplicated alerts, got %d (%+v)", snap.Metrics.DeduplicatedAlerts, snap.Alerts)
	}
	if snap.Alerts[0].Count != 2 {
		t.Fatalf("expected first alert count=2, got %+v", snap.Alerts[0])
	}
	if snap.Metrics.VerifiedCount != 3 || snap.Metrics.TotalLandings != 4 || snap.Metrics.VerifiedLandingRate != 75.0 {
		t.Fatalf("unexpected landing metrics: %+v", snap.Metrics)
	}
	if snap.Rings[0].Status != "healthy" || snap.Rings[1].Status != "healthy" || snap.Rings[2].Status != "degraded" || snap.Rings[3].Status != "degraded" {
		t.Fatalf("unexpected ring statuses: %+v", snap.Rings)
	}
}

func TestReadLegacySnapshotRejectsSymlinksAndOversizedFiles(t *testing.T) {
	base := t.TempDir()
	secretFile := filepath.Join(base, "outside.json")
	if err := os.WriteFile(secretFile, []byte(`{"active_count":99}`), 0o600); err != nil {
		t.Fatalf("write outside file: %v", err)
	}

	snapDir := filepath.Join(base, "snap")
	if err := os.MkdirAll(snapDir, 0o700); err != nil {
		t.Fatalf("mkdir snap: %v", err)
	}
	linkPath := filepath.Join(snapDir, legacyOrchestratorFile)
	if err := os.Symlink(secretFile, linkPath); err != nil {
		t.Fatalf("symlink file: %v", err)
	}

	snap, err := ReadLegacySnapshot(snapDir)
	if !errors.Is(err, ErrLegacySymlinkRejected) {
		t.Fatalf("expected ErrLegacySymlinkRejected for symlinked file, got %v", err)
	}
	if snap.Executor.ActiveCount != 0 {
		t.Fatalf("symlinked file content must not be read, got active=%d", snap.Executor.ActiveCount)
	}

	dirLink := filepath.Join(base, "snap-link")
	if err := os.Symlink(snapDir, dirLink); err != nil {
		t.Fatalf("symlink dir: %v", err)
	}
	if _, err := ReadLegacySnapshot(dirLink); !errors.Is(err, ErrLegacySymlinkRejected) {
		t.Fatalf("expected ErrLegacySymlinkRejected for symlinked dir, got %v", err)
	}

	oversizeDir := t.TempDir()
	oversizePath := filepath.Join(oversizeDir, legacyQueueFile)
	bigPayload := bytes.Repeat([]byte("a"), int(maxLegacyFileBytes)+64)
	if err := os.WriteFile(oversizePath, bigPayload, 0o600); err != nil {
		t.Fatalf("write oversized file: %v", err)
	}
	bigSnap, err := ReadLegacySnapshot(oversizeDir)
	if err != nil {
		t.Fatalf("oversized file should degrade with warning, got err=%v", err)
	}
	if len(bigSnap.Warnings) == 0 || len(bigSnap.AvailableFiles) != 0 {
		t.Fatalf("expected oversized file warning and skip, got %+v", bigSnap)
	}
}

func TestReadLegacySnapshotNestedLiveSchema(t *testing.T) {
	dir := t.TempDir()
	orch := `{"circuit":{"state":"CLOSED"},"tasks":{"t1":{"status":"RUNNING"},"t2":{"status":"QUEUED"},"t3":{"status":"DONE"}}}`
	cfg := `{"max_concurrency":2,"max_new_windows_60m":6}`
	queue := `{"items":[{"id":"q1","status":"done"},{"id":"q2","status":"ready"},{"id":"q3","status":"failed"}]}`
	compliance := `{"status":"warn","violations":[{"fingerprint":"fp-rule","rule_id":"G2_SHORT_TASK_RATIO_HIGH","severity":"P1_ALERT","summary":"short task ratio exceeded"}]}`

	for name, body := range map[string]string{
		legacyOrchestratorFile:       orch,
		legacyOrchestratorConfigFile: cfg,
		legacyQueueFile:              queue,
		legacyComplianceFile:         compliance,
	} {
		if err := os.WriteFile(filepath.Join(dir, name), []byte(body), 0o600); err != nil {
			t.Fatalf("write %s: %v", name, err)
		}
	}

	snap, err := ReadLegacySnapshot(dir)
	if err != nil {
		t.Fatalf("ReadLegacySnapshot: %v", err)
	}
	if snap.Executor.ActiveCount != 1 || snap.Executor.QueuedCount != 1 || snap.Executor.MaxSlots != 2 || snap.Executor.WindowBudget != 6 || snap.Executor.CircuitState != "closed" {
		t.Fatalf("unexpected live executor metrics: %+v", snap.Executor)
	}
	if snap.Metrics.QueueDepth != 1 {
		t.Fatalf("expected ready queue depth=1, got %d", snap.Metrics.QueueDepth)
	}
	if len(snap.Alerts) != 1 || snap.Alerts[0].Title != "G2_SHORT_TASK_RATIO_HIGH" || snap.Alerts[0].Detail != "short task ratio exceeded" {
		t.Fatalf("unexpected compliance alert projection: %+v", snap.Alerts)
	}
}
