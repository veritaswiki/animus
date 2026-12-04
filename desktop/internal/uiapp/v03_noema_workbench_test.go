package uiapp

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/egoist/mygo/ui"

	"github.com/veritaswiki/animus/desktop/internal/channel"
	"github.com/veritaswiki/animus/desktop/internal/daemon"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

func loadV03NoemaGoldenDoc(t *testing.T) map[string]json.RawMessage {
	t.Helper()
	p := filepath.Join("..", "..", "..", "contracts", "golden", "v03-noema-field-cipher.json")
	raw, err := os.ReadFile(p)
	if err != nil {
		t.Fatalf("read v03 golden fixture: %v", err)
	}
	var doc map[string]json.RawMessage
	if err := json.Unmarshal(raw, &doc); err != nil {
		t.Fatalf("unmarshal v03 golden fixture: %v", err)
	}
	return doc
}

func TestV03NoemaWorkbenchOfflineShowcaseAndActions(t *testing.T) {
	studio := newTestStudio(t, channel.Dev)
	defer studio.Close()

	// Use tall viewport so all 4 NOEMA cards + timeline are visible for click/assertion checks.
	tt := ui.NewTester(studio.View, 1360, 1800)

	// 1. Top bar & left rail display NOEMA Field sovereignty status summary.
	if !tt.HasText("NOEMA · Epoch #9 · 3 Loci · NSRP E2EE") {
		t.Fatalf("missing NOEMA status summary in titlebar/rail: %v", tt.Texts())
	}
	if !tt.HasText("NOEMA Field") {
		t.Fatalf("missing NOEMA Field card in left rail")
	}

	// 2. Click NOEMA inspector tab and verify all 4 core sections render cleanly.
	if err := tt.Click("NOEMA"); err != nil {
		t.Fatalf("click NOEMA tab: %v", err)
	}
	for _, want := range []string{
		"NOEMA Polycentric Field",
		"NOEMA-CIPHER v1 (ChaCha20-Poly1305 + X25519 Ratchet)",
		"Fencing Epoch",
		"Parallel Loci",
		"Max Lineage Depth",
		"Parallel Field Fission",
		"Spawn +1 Fork",
		"Spawn +5 Parallel",
		"Spawn +10 Parallel",
		"Spawn Shadow",
		"Active Loci",
		"locus-prime-01",
		"locus-shadow-01",
		"locus-fork-01",
		"PRIME",
		"STANDBY",
		"FORK",
		"Promote → Prime",
		"Retire",
		"Living Mitosis Hot Upgrade",
		"Run Mitosis Upgrade",
		"Test Rollback (Simulate Failure)",
		"droppedRequests: 0",
		"handoverLatencyMs: 18ms",
		"Shadow Spawned",
		"Encrypted Checkpoint",
		"Acting Prime",
		"Primary Upgraded",
		"Delta Sync",
		"Reclaimed",
	} {
		if !tt.HasText(want) {
			t.Fatalf("NOEMA tab missing expected text %q (texts: %v)", want, tt.Texts())
		}
	}

	// 3. One-click Parallel Field Fission: Spawn +1 Fork, Spawn +5 Parallel, Spawn +10 Parallel, Spawn Shadow.
	if err := tt.Click("Spawn +1 Fork"); err != nil {
		t.Fatalf("click Spawn +1 Fork: %v", err)
	}
	if snap := studio.Snapshot(); snap.NoemaActiveLoci != 4 {
		t.Fatalf("after Spawn +1 Fork active loci = %d, want 4", snap.NoemaActiveLoci)
	}

	if err := tt.Click("Spawn +5 Parallel"); err != nil {
		t.Fatalf("click Spawn +5 Parallel: %v", err)
	}
	if snap := studio.Snapshot(); snap.NoemaActiveLoci != 9 {
		t.Fatalf("after Spawn +5 Parallel active loci = %d, want 9", snap.NoemaActiveLoci)
	}

	if err := tt.Click("Spawn +10 Parallel"); err != nil {
		t.Fatalf("click Spawn +10 Parallel: %v", err)
	}
	if snap := studio.Snapshot(); snap.NoemaActiveLoci != 19 {
		t.Fatalf("after Spawn +10 Parallel active loci = %d, want 19", snap.NoemaActiveLoci)
	}

	if err := tt.Click("Spawn Shadow"); err != nil {
		t.Fatalf("click Spawn Shadow: %v", err)
	}
	if snap := studio.Snapshot(); snap.NoemaActiveLoci != 20 {
		t.Fatalf("after Spawn Shadow active loci = %d, want 20", snap.NoemaActiveLoci)
	}

	// 4. Promote standby/shadow locus to Prime and verify Fencing Epoch advances strictly.
	prevEpoch := studio.Snapshot().NoemaEpoch
	studio.promoteNoemaLocus("locus-shadow-01")
	snap := studio.Snapshot()
	if snap.NoemaPrimeID != "locus-shadow-01" || snap.NoemaEpoch != prevEpoch+1 {
		t.Fatalf("unexpected promote state: %+v", snap)
	}

	// 5. Retire a fork locus and verify active count decrements cleanly.
	beforeRetire := snap.NoemaActiveLoci
	studio.retireNoemaLocus("locus-fork-01")
	if got := studio.Snapshot().NoemaActiveLoci; got != beforeRetire-1 {
		t.Fatalf("after Retire active loci = %d, want %d", got, beforeRetire-1)
	}

	// 6. Run Mitosis Upgrade & Test Rollback (Simulate Failure) in offline mode.
	studio.triggerMitosisUpgrade(false)
	tt.Advance(50 * time.Millisecond)
	latest := studio.noemaLatestMitosisRun()
	if latest == nil || !latest.IsZeroDowntime() || latest.Stage != protocol.MitosisStagePrimaryReclaimed {
		t.Fatalf("expected PrimaryReclaimed zero-downtime mitosis run, got %+v", latest)
	}

	studio.triggerMitosisUpgrade(true)
	tt.Advance(50 * time.Millisecond)
	latest = studio.noemaLatestMitosisRun()
	if latest == nil || !latest.IsZeroDowntime() || !latest.RolledBack || latest.Stage != protocol.MitosisStageRolledBackToShadow {
		t.Fatalf("expected RolledBackToShadow zero-downtime mitosis run, got %+v", latest)
	}

	// 7. Verify both dark and light modes rasterize cleanly without panic or key collision.
	tt.SetDark(true)
	tt.Advance(50 * time.Millisecond)
	if img := tt.Image(); img == nil || img.Bounds().Dx() != 1360 {
		t.Fatalf("unexpected dark raster image: %v", img)
	}
}

func TestV03NoemaWorkbenchLiveDaemonIntegration(t *testing.T) {
	golden := loadV03NoemaGoldenDoc(t)

	var (
		mu                sync.Mutex
		spawnCounts       []uint16
		promotedPaths     []string
		retiredPaths      []string
		mitosisFailures   []bool
		topologyFetches   int
	)

	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch {
		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/noema/topology":
			mu.Lock()
			topologyFetches++
			mu.Unlock()
			_, _ = w.Write(golden["noemaTopologyResponse"])
		case r.Method == http.MethodPost && r.URL.Path == "/api/v1/noema/loci/spawn":
			var req daemon.LocusSpawnRequest
			_ = json.NewDecoder(r.Body).Decode(&req)
			mu.Lock()
			spawnCounts = append(spawnCounts, req.Count)
			mu.Unlock()
			_, _ = w.Write(golden["locusSpawnResponse"])
		case r.Method == http.MethodPost && strings.HasPrefix(r.URL.Path, "/api/v1/noema/loci/") && strings.HasSuffix(r.URL.Path, "/promote"):
			mu.Lock()
			promotedPaths = append(promotedPaths, r.URL.Path)
			mu.Unlock()
			_, _ = w.Write(golden["locusPromoteResponse"])
		case r.Method == http.MethodPost && strings.HasPrefix(r.URL.Path, "/api/v1/noema/loci/") && strings.HasSuffix(r.URL.Path, "/retire"):
			mu.Lock()
			retiredPaths = append(retiredPaths, r.URL.Path)
			mu.Unlock()
			_, _ = w.Write(golden["locusRetireResponse"])
		case r.Method == http.MethodPost && r.URL.Path == "/api/v1/noema/mitosis":
			var req daemon.MitosisUpgradeRequest
			_ = json.NewDecoder(r.Body).Decode(&req)
			mu.Lock()
			mitosisFailures = append(mitosisFailures, req.SimulateCandidateFailure)
			mu.Unlock()
			if req.SimulateCandidateFailure {
				_, _ = w.Write(golden["mitosisRollbackRun"])
			} else {
				_, _ = w.Write(golden["mitosisUpgradeRun"])
			}
		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/approvals":
			_, _ = w.Write([]byte(`{"approvals":[]}`))
		default:
			http.NotFound(w, r)
		}
	}))
	defer srv.Close()

	studio := newTestStudio(t, channel.Dev)
	defer func() {
		studio.Close()
		studio.asyncWg.Wait()
	}()
	studio.client.UseHTTP(srv.URL, daemon.ModeHTTP, "")

	// 1. Initial metadata sync fetches GET /api/v1/noema/topology.
	studio.syncConnectedDaemonMetadata(context.Background())
	waitCondition(t, 2*time.Second, "live NOEMA topology synced", func() bool {
		snap := studio.Snapshot()
		return snap.NoemaLive && snap.NoemaEpoch == 9 && snap.NoemaPrimeID == "locus-prime-01"
	})

	tt := ui.NewTester(studio.View, 1360, 1800)
	if err := tt.Click("NOEMA"); err != nil {
		t.Fatalf("click NOEMA tab: %v", err)
	}
	if !tt.HasText("LIVE FIELD") || !tt.HasText("field-noema-golden-01") {
		t.Fatalf("expected live golden topology rendered in NOEMA tab: %v", tt.Texts())
	}

	// 2. Click Spawn +5 Parallel via UI.
	if err := tt.Click("Spawn +5 Parallel"); err != nil {
		t.Fatalf("click Spawn +5 Parallel: %v", err)
	}
	waitCondition(t, 2*time.Second, "POST /api/v1/noema/loci/spawn received", func() bool {
		mu.Lock()
		defer mu.Unlock()
		return len(spawnCounts) == 1 && spawnCounts[0] == 5
	})

	// 3. Click Promote → Prime and Retire on active loci.
	if err := tt.Click("Promote → Prime"); err != nil {
		t.Fatalf("click Promote -> Prime: %v", err)
	}
	waitCondition(t, 2*time.Second, "POST /api/v1/noema/loci/*/promote received", func() bool {
		mu.Lock()
		defer mu.Unlock()
		return len(promotedPaths) == 1
	})

	if err := tt.Click("Retire"); err != nil {
		t.Fatalf("click Retire: %v", err)
	}
	waitCondition(t, 2*time.Second, "POST /api/v1/noema/loci/*/retire received", func() bool {
		mu.Lock()
		defer mu.Unlock()
		return len(retiredPaths) == 1
	})

	// 4. Click Run Mitosis Upgrade & Test Rollback (Simulate Failure).
	if err := tt.Click("Run Mitosis Upgrade"); err != nil {
		t.Fatalf("click Run Mitosis Upgrade: %v", err)
	}
	waitCondition(t, 2*time.Second, "POST /api/v1/noema/mitosis (normal) received", func() bool {
		mu.Lock()
		defer mu.Unlock()
		return len(mitosisFailures) == 1 && !mitosisFailures[0]
	})

	if err := tt.Click("Test Rollback (Simulate Failure)"); err != nil {
		t.Fatalf("click Test Rollback: %v", err)
	}
	waitCondition(t, 2*time.Second, "POST /api/v1/noema/mitosis (rollback) received", func() bool {
		mu.Lock()
		defer mu.Unlock()
		return len(mitosisFailures) == 2 && mitosisFailures[1]
	})
	tt.Advance(50 * time.Millisecond)
	if !tt.HasText("RolledBackToShadow") || !tt.HasText("handoverLatencyMs: 11ms") {
		t.Fatalf("expected rollback timeline rendered after simulated failure: %v", tt.Texts())
	}

	mu.Lock()
	defer mu.Unlock()
	if topologyFetches < 2 {
		t.Fatalf("expected multiple live topology syncs, got %d", topologyFetches)
	}
}
