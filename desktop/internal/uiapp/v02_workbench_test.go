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

func TestV02MeshTopologyHostExpandAgentSwitchAndComposerDock(t *testing.T) {
	studio := newTestStudio(t, channel.Dev)
	defer studio.Close()

	// Use tall viewport so Field hosts & agents and Composer dock are all visible.
	tt := ui.NewTester(studio.View, 1360, 1600)

	// Minimal Composer dock contains integrated Target selector, Thinking toggle, and Send (zero 4-button wall).
	if !tt.HasText("local-dev · Antigravity") {
		t.Fatalf("missing initial locked target in composer dock: %v", tt.Texts())
	}
	if !tt.HasText("Thinking: Summary") || !tt.HasText("Send") {
		t.Fatalf("missing minimal composer controls: %v", tt.Texts())
	}
	for _, txt := range tt.Texts() {
		if txt == "Prompt" || txt == "Steer" || txt == "Interrupt" {
			t.Fatalf("legacy composer button-wall verb %q should not clutter idle composer dock", txt)
		}
	}

	// Switch to Field panel to expand remote host worker-01 and pick opencode.
	if err := tt.Click("Field"); err != nil {
		t.Fatalf("click Field tab: %v", err)
	}
	if !tt.HasText("Hosts & Agents") {
		t.Fatalf("missing Hosts & Agents section in Field panel: %v", tt.Texts())
	}
	if err := tt.Click("worker-01"); err != nil {
		t.Fatalf("click remote host worker-01: %v", err)
	}
	for _, prov := range []string{"pi", "opencode", "custom"} {
		if !tt.HasText(prov) {
			t.Fatalf("expected expanded remote agent provider %q after clicking worker-01", prov)
		}
	}
	if err := tt.Click("opencode"); err != nil {
		t.Fatalf("click opencode agent: %v", err)
	}
	snap := studio.Snapshot()
	if snap.SelectedMeshHostID != "worker-01" || snap.SelectedMeshProvider != protocol.AcpProviderOpenCode {
		t.Fatalf("unexpected locked mesh target: %+v", snap)
	}
	if !tt.HasText("worker-01 · OpenCode") {
		t.Fatalf("composer target did not update after agent switch: %v", tt.Texts())
	}

	// Click Fork on left rail session row -> creates forked session + renders GenUI summary card.
	if err := tt.Click("Fork Workspace Bootstrap"); err != nil {
		t.Fatalf("click Fork session in rail: %v", err)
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

	// Build a 2-host topology (local-dev + remote host-01) so explicit remote targeting routes through /api/v1/mesh/dispatch.
	var hostsDoc protocol.MeshHostsResponse
	if err := json.Unmarshal(golden["meshHostsResponse"], &hostsDoc); err != nil {
		t.Fatalf("unmarshal meshHostsResponse: %v", err)
	}
	hostsDoc.LocalHostID = "local-dev"
	hostsDoc.Hosts = append([]protocol.MeshHostSummary{
		{
			HostID:  "local-dev",
			Online:  true,
			Channel: channel.Dev,
			Agents: []protocol.MeshAgentDescriptor{
				{
					AgentID:   "local-dev:antigravity",
					HostID:    "local-dev",
					Provider:  protocol.AcpProviderAntigravity,
					Available: true,
					Status:    protocol.MeshAgentReady,
				},
			},
		},
	}, hostsDoc.Hosts...)
	hostsPayload, _ := json.Marshal(hostsDoc)

	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch {
		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/mesh/hosts":
			_, _ = w.Write(hostsPayload)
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

	studio.syncConnectedDaemonMetadata(context.Background())
	waitCondition(t, 2*time.Second, "live Mesh hosts synced", func() bool {
		return studio.Snapshot().MeshConnected && studio.Snapshot().SelectedMeshHostID == "local-dev"
	})

	// Explicitly target remote Mesh host host-01 -> routes via /api/v1/mesh/dispatch.
	studio.RunOnUI(func() {
		studio.selectMeshHost("host-01")
	})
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

	studio.setMeshComposerVerb(protocol.MeshActionSteer)
	studio.sendUserMessage("Focus strictly on schema budget bounds")
	waitCondition(t, 2*time.Second, "steer control verb dispatched", func() bool {
		mu.Lock()
		defer mu.Unlock()
		return len(controlPaths) >= 1
	})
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

func TestV02MemoryInApprovalsPanelAndDryRunDecay(t *testing.T) {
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

	tt := ui.NewTester(studio.View, 1360, 1500)
	if err := tt.Click("Approvals"); err != nil {
		t.Fatalf("click Approvals tab: %v", err)
	}

	for _, want := range []string{
		"Pending Approvals",
		"Active Memory",
		"Prefix Stable",
		"/ 3072 B",
		"Verified Lessons",
		"Verify Ed25519 signature before consuming single-use nonce",
		"Run Memory Cleanup (Dry-Run)",
		"Permission Boundaries",
	} {
		if !tt.HasText(want) {
			t.Fatalf("Approvals panel missing %q (texts: %v)", want, tt.Texts())
		}
	}

	// Expand active memory snippets on demand.
	if err := tt.Click("Inspect Memory Snippets"); err != nil {
		t.Fatalf("click Inspect Memory Snippets: %v", err)
	}
	if !tt.HasText("gene://c1/identity") {
		t.Fatalf("expected memory snippet source ref after expanding")
	}

	if err := tt.Click("Run Memory Cleanup (Dry-Run)"); err != nil {
		t.Fatalf("click Run Memory Cleanup: %v", err)
	}
	waitCondition(t, 2*time.Second, "dry-run decay report received", func() bool {
		return studio.Snapshot().NoticeLevel == ToneSuccess && decayCalled
	})
	if !decayDryRun {
		t.Fatal("Run Memory Cleanup (Dry-Run) must send dryRun=true")
	}
	tt.Advance(50 * time.Millisecond)
	if !tt.HasText("Last Cleanup Report") || !tt.HasText("Dry-Run") {
		t.Fatalf("expected Last Cleanup Report rendered after decay call")
	}
}

func TestV02SelfPrCenterInChangesPanelHotReloadAndGuardedApprove(t *testing.T) {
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

	tt := ui.NewTester(studio.View, 1360, 1200)
	if err := tt.Click("Changes"); err != nil {
		t.Fatalf("click Changes tab: %v", err)
	}

	for _, want := range []string{
		"Delivery & Verification",
		"Privacy",
		"Architecture",
		"Tests",
		"Replay",
		"4/4 Gates Passed",
		"Run Self-Check (Dry-Run)",
		"Hot Reload",
		"Guarded Approve",
	} {
		if !tt.HasText(want) {
			t.Fatalf("Changes panel missing %q (texts: %v)", want, tt.Texts())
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
	if !tt.HasText("Reload #7") {
		t.Fatalf("expected hot-reload status 'Reload #7': %v", tt.Texts())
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

	// 3. Trigger Self-Check (Dry-Run).
	if err := tt.Click("Run Self-Check (Dry-Run)"); err != nil {
		t.Fatalf("click Run Self-Check (Dry-Run): %v", err)
	}
	waitCondition(t, 2*time.Second, "Self-Check dry-run submitted", func() bool {
		mu.Lock()
		defer mu.Unlock()
		return selfImprovePost
	})

	// 4. Fail-closed verification: a run with confounded verdict MUST be blocked.
	badRun := studio.selfImproveRuns[0]
	badRun.RunID = "selfpr-blocked-confounded"
	badRun.AttributionVerdict = protocol.VerdictConfounded
	studio.decideSelfPrRun(badRun, "approve")
	if snap := studio.Snapshot(); snap.NoticeLevel != ToneDanger {
		t.Fatalf("expected fail-closed ToneDanger notice when approving confounded SelfPrRun, got %+v", snap)
	}
}
