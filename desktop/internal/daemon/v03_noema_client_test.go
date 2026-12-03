package daemon

import (
	"context"
	"encoding/json"
	"net"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"runtime"
	"sync"
	"testing"
	"time"

	"github.com/veritaswiki/animus/desktop/internal/channel"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

func loadV03NoemaGoldenFixtures(t *testing.T) map[string]json.RawMessage {
	t.Helper()
	p := filepath.Join("..", "..", "..", "contracts", "golden", "v03-noema-field-cipher.json")
	raw, err := os.ReadFile(p)
	if err != nil {
		t.Fatalf("read v03 golden fixture %s: %v", p, err)
	}
	var doc map[string]json.RawMessage
	if err := json.Unmarshal(raw, &doc); err != nil {
		t.Fatalf("decode v03 golden fixture: %v", err)
	}
	return doc
}

func TestV03NoemaDaemonClientEndpointsAndAuth(t *testing.T) {
	golden := loadV03NoemaGoldenFixtures(t)

	var (
		mu             sync.Mutex
		seenAuth       = map[string]string{}
		seenSpawnReq   LocusSpawnRequest
		seenPromoteReq LocusPromoteRequest
		seenRetireReq  LocusRetireRequest
		seenMitosisReq MitosisUpgradeRequest
	)

	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		mu.Lock()
		seenAuth[r.Method+" "+r.URL.Path] = r.Header.Get("Authorization")
		mu.Unlock()

		switch {
		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/noema/topology":
			_, _ = w.Write(golden["noemaTopologyResponse"])
		case r.Method == http.MethodPost && r.URL.Path == "/api/v1/noema/loci/spawn":
			mu.Lock()
			_ = json.NewDecoder(r.Body).Decode(&seenSpawnReq)
			mu.Unlock()
			_, _ = w.Write(golden["locusSpawnResponse"])
		case r.Method == http.MethodPost && r.URL.Path == "/api/v1/noema/loci/locus-shadow-01/promote":
			mu.Lock()
			_ = json.NewDecoder(r.Body).Decode(&seenPromoteReq)
			mu.Unlock()
			_, _ = w.Write(golden["locusPromoteResponse"])
		case r.Method == http.MethodPost && r.URL.Path == "/api/v1/noema/loci/locus-fork-01/retire":
			mu.Lock()
			_ = json.NewDecoder(r.Body).Decode(&seenRetireReq)
			mu.Unlock()
			_, _ = w.Write(golden["locusRetireResponse"])
		case r.Method == http.MethodPost && r.URL.Path == "/api/v1/noema/mitosis":
			var req MitosisUpgradeRequest
			_ = json.NewDecoder(r.Body).Decode(&req)
			mu.Lock()
			seenMitosisReq = req
			mu.Unlock()
			if req.SimulateCandidateFailure {
				_, _ = w.Write(golden["mitosisRollbackRun"])
			} else {
				_, _ = w.Write(golden["mitosisUpgradeRun"])
			}
		default:
			http.NotFound(w, r)
		}
	}))
	defer srv.Close()

	spec, err := channel.DeriveSpec(channel.Dev, filepath.Join(t.TempDir(), "home"))
	if err != nil {
		t.Fatalf("DeriveSpec: %v", err)
	}
	if err := os.MkdirAll(spec.RunDir, 0o700); err != nil {
		t.Fatalf("mkdir run dir: %v", err)
	}
	const bootToken = "TEST_TOKEN_NOEMA_DAEMON_EXAMPLE"
	if err := os.WriteFile(DaemonTokenPath(spec), []byte(bootToken+"\n"), 0o600); err != nil {
		t.Fatalf("write daemon.token: %v", err)
	}

	client := NewClient(spec)
	client.UseHTTP(srv.URL, ModeHTTP, "")

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()

	// 1. GetNoemaTopology
	topo, err := client.GetNoemaTopology(ctx)
	if err != nil {
		t.Fatalf("GetNoemaTopology: %v", err)
	}
	if topo.EntityName != protocol.NoemaEntitySpecies || topo.CurrentFencingEpoch != 9 || len(topo.Loci) != 3 {
		t.Fatalf("unexpected GetNoemaTopology: %+v", topo)
	}
	if got := seenAuth["GET /api/v1/noema/topology"]; got != "Bearer "+bootToken {
		t.Fatalf("topology Authorization = %q, want Bearer boot token", got)
	}

	// 2. SpawnNoemaLoci
	spawnResp, err := client.SpawnNoemaLoci(ctx, LocusSpawnRequest{
		Count:        10,
		Role:         protocol.LocusRoleFork,
		TargetHostID: protocol.Ptr("prime-01.example.com"),
	})
	if err != nil {
		t.Fatalf("SpawnNoemaLoci: %v", err)
	}
	if spawnResp.TotalActiveLoci != 3 || seenSpawnReq.Count != 10 || seenSpawnReq.Role != protocol.LocusRoleFork {
		t.Fatalf("unexpected SpawnNoemaLoci: resp=%+v req=%+v", spawnResp, seenSpawnReq)
	}

	// 3. PromoteNoemaLocus
	promoteReq := protocol.DefaultLocusPromoteRequest("Promote shadow to Prime")
	promoteResp, err := client.PromoteNoemaLocus(ctx, "locus-shadow-01", &promoteReq)
	if err != nil {
		t.Fatalf("PromoteNoemaLocus: %v", err)
	}
	if promoteResp.Lease.FencingEpoch != 9 || !seenPromoteReq.DrainPreviousPrime {
		t.Fatalf("unexpected PromoteNoemaLocus: resp=%+v req=%+v", promoteResp, seenPromoteReq)
	}

	// 4. RetireNoemaLocus
	retireResp, err := client.RetireNoemaLocus(ctx, "locus-fork-01", nil)
	if err != nil {
		t.Fatalf("RetireNoemaLocus: %v", err)
	}
	if retireResp.Retired.Role != protocol.LocusRoleRetired || !seenRetireReq.DrainActiveSessions {
		t.Fatalf("unexpected RetireNoemaLocus: resp=%+v req=%+v", retireResp, seenRetireReq)
	}

	// 5. TriggerMitosisUpgrade (normal + simulated failure rollback)
	run, err := client.TriggerMitosisUpgrade(ctx, protocol.DefaultMitosisUpgradeRequest("Upgrade primary", false))
	if err != nil {
		t.Fatalf("TriggerMitosisUpgrade(normal): %v", err)
	}
	if !run.IsZeroDowntime() || run.Stage != protocol.MitosisStagePrimaryReclaimed || seenMitosisReq.SimulateCandidateFailure {
		t.Fatalf("unexpected normal MitosisUpgradeRun: %+v", run)
	}

	rollbackRun, err := client.TriggerMitosisUpgrade(ctx, protocol.DefaultMitosisUpgradeRequest("Test rollback", true))
	if err != nil {
		t.Fatalf("TriggerMitosisUpgrade(rollback): %v", err)
	}
	if !rollbackRun.IsZeroDowntime() || !rollbackRun.RolledBack || rollbackRun.Stage != protocol.MitosisStageRolledBackToShadow {
		t.Fatalf("unexpected rollback MitosisUpgradeRun: %+v", rollbackRun)
	}

	// 6. Local daemon.token must NOT leak to ModeRelay.
	client.UseHTTP(srv.URL, ModeRelay, "")
	if _, err := client.GetNoemaTopology(ctx); err != nil {
		t.Fatalf("GetNoemaTopology over relay: %v", err)
	}
	mu.Lock()
	relayAuth := seenAuth["GET /api/v1/noema/topology"]
	mu.Unlock()
	if relayAuth != "" {
		t.Fatalf("local daemon.token leaked to ModeRelay: %q", relayAuth)
	}

	// 7. Fast-fail input validation.
	if _, err := client.SpawnNoemaLoci(ctx, LocusSpawnRequest{Count: 1, Role: LocusRole("invalid")}); err == nil {
		t.Fatal("expected error for invalid locus role")
	}
	if _, err := client.PromoteNoemaLocus(ctx, "  ", nil); err == nil {
		t.Fatal("expected error for empty locusID on PromoteNoemaLocus")
	}
	if _, err := client.RetireNoemaLocus(ctx, "", nil); err == nil {
		t.Fatal("expected error for empty locusID on RetireNoemaLocus")
	}
}

func TestV03NoemaClientOverUDS0600(t *testing.T) {
	if runtime.GOOS == "windows" {
		t.Skip("unix domain sockets chmod 0600 test is unix-only")
	}
	golden := loadV03NoemaGoldenFixtures(t)

	// Keep UDS path short (< 104 bytes on unix).
	sockDir, err := os.MkdirTemp("/tmp", "noema-uds-*")
	if err != nil {
		t.Fatalf("mkdirtemp: %v", err)
	}
	defer os.RemoveAll(sockDir)

	sockPath := filepath.Join(sockDir, "daemon.sock")
	ln, err := net.Listen("unix", sockPath)
	if err != nil {
		t.Fatalf("listen unix: %v", err)
	}
	defer ln.Close()
	if err := os.Chmod(sockPath, 0o600); err != nil {
		t.Fatalf("chmod 0600: %v", err)
	}

	mux := http.NewServeMux()
	mux.HandleFunc("/api/v1/noema/topology", func(w http.ResponseWriter, r *http.Request) {
		_, _ = w.Write(golden["noemaTopologyResponse"])
	})
	httpSrv := &http.Server{Handler: mux}
	go func() { _ = httpSrv.Serve(ln) }()
	defer httpSrv.Close()

	spec, err := channel.DeriveSpec(channel.Dev, filepath.Join(t.TempDir(), "home"))
	if err != nil {
		t.Fatalf("DeriveSpec: %v", err)
	}
	client := NewClient(spec)
	if err := client.UseUDS(sockPath); err != nil {
		t.Fatalf("UseUDS: %v", err)
	}

	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	topo, err := client.GetNoemaTopology(ctx)
	if err != nil {
		t.Fatalf("GetNoemaTopology over UDS: %v", err)
	}
	if topo.FieldRootID != "field-noema-golden-01" || topo.TotalParallelLoci != 3 {
		t.Fatalf("unexpected UDS topology response: %+v", topo)
	}
}
