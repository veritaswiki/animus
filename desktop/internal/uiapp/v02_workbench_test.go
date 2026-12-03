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

func loadV02GoldenDoc(t *testing.T) map[string]json.RawMessage {
	t.Helper()
	p := filepath.Join("..", "..", "..", "contracts", "golden", "v02-mesh-memory-evolve.json")
	raw, err := os.ReadFile(p)
	if err != nil {
		t.Fatalf("read v02 golden fixture: %v", err)
	}
	var doc map[string]json.RawMessage
	if err := json.Unmarshal(raw, &doc); err != nil {
		t.Fatalf("unmarshal v02 golden fixture: %v", err)
	}
	return doc
}

func TestV02MeshTopologyHostExpandAgentSwitchAndTargetPill(t *testing.T) {
	studio := newTestStudio(t, channel.Dev)
	defer studio.Close()

	tt := ui.NewTester(studio.View, 1360, 860)

	// Initial state locks local-dev + antigravity and displays target pill and control bar.
	if !tt.HasText("AGENT MESH") {
		t.Fatalf("missing AGENT MESH section in rail: %v", tt.Texts())
	}
	if !tt.HasText("[local-dev · antigravity · sess-welcome]") {
		t.Fatalf("missing initial locked target pill in canvas: %v", tt.Texts())
	}
	for _, verb := range []string{"Prompt", "Steer", "Interrupt", "Fork"} {
		if !tt.HasText(verb) {
			t.Fatalf("missing Mesh control verb button %q", verb)
		}
	}

	// Click remote host worker-01 to expand its discovered ACP agents (antigravity, pi, opencode, custom).
	if err := tt.Click("▸ worker-01"); err != nil {
		t.Fatalf("click remote host worker-01: %v", err)
	}
	for _, prov := range []string{"pi", "opencode", "custom"} {
		if !tt.HasText(prov) {
			t.Fatalf("expected expanded remote agent provider %q after clicking worker-01", prov)
		}
	}

	// Click opencode agent to lock target in one click.
	if err := tt.Click("opencode"); err != nil {
		t.Fatalf("click opencode agent: %v", err)
	}
	snap := studio.Snapshot()
	if snap.SelectedMeshHostID != "worker-01" || snap.SelectedMeshProvider != protocol.AcpProviderOpenCode {
		t.Fatalf("unexpected locked mesh target: %+v", snap)
	}
	if !tt.HasText("[worker-01 · opencode · sess-welcome]") {
		t.Fatalf("target pill did not update after agent switch: %v", tt.Texts())
	}

	// Click Fork in offline preview mode -> creates forked session + renders GenUI summary card.
	if err := tt.Click("Fork"); err != nil {
		t.Fatalf("click Fork: %v", err)
	}
	if !strings.HasPrefix(studio.activeSession().ID, "sess-fork-") {
		t.Fatalf("expected forked session ID, got %q", studio.activeSession().ID)
	}
}

func TestV02MeshLiveDispatchControlBarAndGenUiCardFlow(t *testing.T) {
	golden := loadV02GoldenDoc(t)

	var (
		mu             sync.Mutex
		dispatchedReqs []daemon.MeshDispatchRequest
		controlPaths   []string
	)

	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch {
		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/mesh/hosts":
			_, _ = w.Write(golden["meshHostsResponse"])
		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/mesh/hosts/host-01/agents":
			_, _ = w.Write(golden["meshAgentsResponse"])
		case r.Method == http.MethodPost && r.URL.Path == "/api/v1/mesh/dispatch":
			var req daemon.MeshDispatchRequest
			_ = json.NewDecoder(r.Body).Decode(&req)
			mu.Lock()
			dispatchedReqs = append(dispatchedReqs, req)
			mu.Unlock()
			_, _ = w.Write(golden["meshDispatchResponse"])
		case r.Method == http.MethodPost && strings.HasPrefix(r.URL.Path, "/api/v1/mesh/sessions/"):
			mu.Lock()
			controlPaths = append(controlPaths, r.URL.Path)
			mu.Unlock()
			_, _ = w.Write(golden["meshDispatchResponse"])
		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/memory/frame":
			_, _ = w.Write(golden["aiMemoryFrame"])
		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/memory/graph":
			_, _ = w.Write(golden["memoryGraphResponse"])
		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/evolve/self-improve":
			_, _ = w.Write(golden["selfImproveResponse"])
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

	// Sync live v0.2.0 metadata from daemon.
	studio.syncConnectedDaemonMetadata(context.Background())
	waitCondition(t, 2*time.Second, "live Mesh hosts synced", func() bool {
		return studio.Snapshot().MeshConnected && studio.Snapshot().SelectedMeshHostID == "host-01"
	})

	// Send prompt -> routes via POST /api/v1/mesh/dispatch and renders returned GenUiCard.
	studio.sendUserMessage("Audit cross-host protocol invariants")
	waitCondition(t, 2*time.Second, "Mesh dispatch card rendered into timeline", func() bool {
		found := false
		studio.RunOnUI(func() {
			for _, it := range studio.activeSession().Items {
				if it.Kind == TimelineCard && it.Card != nil && it.Card.Title != nil && *it.Card.Title == "Mesh Dispatch Complete" {
					found = true
				}
			}
		})
		return found
	})

	// Switch to Steer, send steering prompt -> routes via ControlMeshSession /steer.
	studio.setMeshComposerVerb(protocol.MeshActionSteer)
	studio.sendUserMessage("Focus strictly on schema budget bounds")
	studio.controlActiveMeshSession(protocol.MeshActionInterrupt)
	studio.controlActiveMeshSession(protocol.MeshActionFork)

	waitCondition(t, 2*time.Second, "steer, interrupt, and fork control verbs dispatched", func() bool {
		mu.Lock()
		defer mu.Unlock()
		return len(controlPaths) >= 3
	})

	mu.Lock()
	defer mu.Unlock()
	if len(dispatchedReqs) != 1 || dispatchedReqs[0].TargetHostID != "host-01" {
		t.Fatalf("unexpected DispatchMesh requests: %+v", dispatchedReqs)
	}
	joined := strings.Join(controlPaths, " | ")
	for _, wantSuffix := range []string{"/steer", "/interrupt", "/fork"} {
		if !strings.Contains(joined, wantSuffix) {
			t.Fatalf("expected control path ending with %q in %q", wantSuffix, joined)
		}
	}
}

func TestV02AiMemoryDashboardTabAndDryRunDecay(t *testing.T) {
	golden := loadV02GoldenDoc(t)
	var decayCalled bool
	var decayDryRun bool

	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch {
		case r.Method == http.MethodPost && r.URL.Path == "/api/v1/memory/decay":
			var req daemon.MemoryDecayRequest
			_ = json.NewDecoder(r.Body).Decode(&req)
			decayCalled = true
			decayDryRun = req.DryRun
			_, _ = w.Write(golden["memoryDecayReport"])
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

	tt := ui.NewTester(studio.View, 1360, 860)
	if err := tt.Click("AI Memory"); err != nil {
		t.Fatalf("click AI Memory tab: %v", err)
	}

	for _, want := range []string{
		"Hot Working Attention Frame",
		"KV-CACHE STABLE",
		"/ 3072 B",
		"Causal Memory Graph",
		"Verify Ed25519 signature before consuming single-use nonce",
		"4 prevented",
		"Run Decay (Dry-Run)",
	} {
		if !tt.HasText(want) {
			t.Fatalf("AI Memory tab missing %q (texts: %v)", want, tt.Texts())
		}
	}

	if err := tt.Click("Run Decay (Dry-Run)"); err != nil {
		t.Fatalf("click Run Decay (Dry-Run): %v", err)
	}
	waitCondition(t, 2*time.Second, "dry-run decay report received", func() bool {
		return studio.Snapshot().NoticeLevel == ToneSuccess && decayCalled
	})
	if !decayDryRun {
		t.Fatal("Run Decay (Dry-Run) must send dryRun=true")
	}
	tt.Advance(50 * time.Millisecond)
	if !tt.HasText("Last Decay Report") || !tt.HasText("DRY-RUN") {
		t.Fatalf("expected Last Decay Report rendered after decay call")
	}
}

func TestV02SelfPrCenterGatesHotReloadAndGuardedApprove(t *testing.T) {
	golden := loadV02GoldenDoc(t)

	var (
		mu              sync.Mutex
		selfImprovePost bool
		hotReloadPost   bool
		approvedPath    string
	)

	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch {
		case r.Method == http.MethodPost && r.URL.Path == "/api/v1/evolve/self-improve":
			mu.Lock()
			selfImprovePost = true
			mu.Unlock()
			_, _ = w.Write(golden["selfImproveResponse"])
		case r.Method == http.MethodPost && r.URL.Path == "/api/v1/hot-reload":
			mu.Lock()
			hotReloadPost = true
			mu.Unlock()
			_, _ = w.Write(golden["hotReloadReport"])
		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/approvals":
			_, _ = w.Write([]byte(`{"approvals":[]}`))
		case r.Method == http.MethodPost && strings.HasPrefix(r.URL.Path, "/api/v1/approvals/") && strings.HasSuffix(r.URL.Path, "/decide"):
			mu.Lock()
			approvedPath = r.URL.Path
			mu.Unlock()
			_, _ = w.Write([]byte(`{"status":"approved","challenge":{"approvalId":"apr-selfpr-001"}}`))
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

	tt := ui.NewTester(studio.View, 1360, 860)
	if err := tt.Click("Self-Evolution"); err != nil {
		t.Fatalf("click Self-Evolution tab: %v", err)
	}

	for _, want := range []string{
		"Self-PR Approval Center",
		"Privacy:PASS",
		"Arch:PASS",
		"Tests:PASS",
		"Shadow Replay:PASS",
		"4/4 GATES",
		"Trigger Self-Critique (Dry-Run)",
		"Hot Reload",
		"Guarded Approve",
	} {
		if !tt.HasText(want) {
			t.Fatalf("Self-Evolution tab missing %q (texts: %v)", want, tt.Texts())
		}
	}

	// 1. Trigger Hot Reload.
	if err := tt.Click("Hot Reload"); err != nil {
		t.Fatalf("click Hot Reload: %v", err)
	}
	waitCondition(t, 2*time.Second, "Hot Reload report received", func() bool {
		mu.Lock()
		defer mu.Unlock()
		return hotReloadPost
	})
	tt.Advance(50 * time.Millisecond)
	if !tt.HasText("gen #7") {
		t.Fatalf("expected hot-reload generation badge 'gen #7'")
	}

	// 2. Guarded Approve on passing 4/4 run.
	if err := tt.Click("Guarded Approve"); err != nil {
		t.Fatalf("click Guarded Approve: %v", err)
	}
	waitCondition(t, 2*time.Second, "Guarded Approve submitted to daemon", func() bool {
		mu.Lock()
		defer mu.Unlock()
		return approvedPath == "/api/v1/approvals/apr-selfpr-001/decide"
	})

	// 3. Trigger Self-Critique (Dry-Run).
	if err := tt.Click("Trigger Self-Critique (Dry-Run)"); err != nil {
		t.Fatalf("click Trigger Self-Critique (Dry-Run): %v", err)
	}
	waitCondition(t, 2*time.Second, "Self-Critique dry-run submitted", func() bool {
		mu.Lock()
		defer mu.Unlock()
		return selfImprovePost
	})

	// 4. Fail-closed verification: a run with confounded verdict MUST be blocked by decideSelfPrRun.
	badRun := studio.selfImproveRuns[0]
	badRun.RunID = "selfpr-blocked-confounded"
	badRun.AttributionVerdict = protocol.VerdictConfounded
	studio.decideSelfPrRun(badRun, "approve")
	if snap := studio.Snapshot(); snap.NoticeLevel != ToneDanger {
		t.Fatalf("expected fail-closed ToneDanger notice when approving confounded SelfPrRun, got %+v", snap)
	}
}
