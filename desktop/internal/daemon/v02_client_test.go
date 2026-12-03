package daemon

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"sync"
	"testing"
	"time"

	"github.com/veritaswiki/animus/desktop/internal/channel"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

func loadV02GoldenFixtures(t *testing.T) map[string]json.RawMessage {
	t.Helper()
	p := filepath.Join("..", "..", "..", "contracts", "golden", "v02-mesh-memory-evolve.json")
	raw, err := os.ReadFile(p)
	if err != nil {
		t.Fatalf("read v02 golden fixture %s: %v", p, err)
	}
	var doc map[string]json.RawMessage
	if err := json.Unmarshal(raw, &doc); err != nil {
		t.Fatalf("decode v02 golden fixture: %v", err)
	}
	return doc
}

func TestV02DaemonClientEndpointsAndGoldenParity(t *testing.T) {
	golden := loadV02GoldenFixtures(t)

	var (
		mu             sync.Mutex
		seenAuth       = map[string]string{}
		seenFrameQuery string
		seenCtrlAction string
		seenDecayBody  MemoryDecayRequest
		seenEvolveBody SelfImproveRequest
		seenReloadBody HotReloadRequest
	)

	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		mu.Lock()
		seenAuth[r.Method+" "+r.URL.Path] = r.Header.Get("Authorization")
		mu.Unlock()

		switch {
		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/mesh/hosts":
			_, _ = w.Write(golden["meshHostsResponse"])
		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/mesh/hosts/host-01/agents":
			_, _ = w.Write(golden["meshAgentsResponse"])
		case r.Method == http.MethodPost && r.URL.Path == "/api/v1/mesh/dispatch":
			var req MeshDispatchRequest
			if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
				http.Error(w, err.Error(), http.StatusBadRequest)
				return
			}
			if req.TargetHostID != "host-01" || req.TargetProvider != protocol.AcpProviderAntigravity {
				http.Error(w, "unexpected dispatch target", http.StatusBadRequest)
				return
			}
			_, _ = w.Write(golden["meshDispatchResponse"])
		case r.Method == http.MethodPost && r.URL.Path == "/api/v1/mesh/sessions/host-01/sess-mesh-001/steer":
			mu.Lock()
			seenCtrlAction = r.URL.Path
			mu.Unlock()
			_, _ = w.Write(golden["meshDispatchResponse"])
		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/memory/frame":
			mu.Lock()
			seenFrameQuery = r.URL.RawQuery
			mu.Unlock()
			_, _ = w.Write(golden["aiMemoryFrame"])
		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/memory/graph":
			_, _ = w.Write(golden["memoryGraphResponse"])
		case r.Method == http.MethodPost && r.URL.Path == "/api/v1/memory/decay":
			mu.Lock()
			_ = json.NewDecoder(r.Body).Decode(&seenDecayBody)
			mu.Unlock()
			_, _ = w.Write(golden["memoryDecayReport"])
		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/evolve/self-improve":
			_, _ = w.Write(golden["selfImproveResponse"])
		case r.Method == http.MethodPost && r.URL.Path == "/api/v1/evolve/self-improve":
			mu.Lock()
			_ = json.NewDecoder(r.Body).Decode(&seenEvolveBody)
			mu.Unlock()
			_, _ = w.Write(golden["selfImproveResponse"])
		case r.Method == http.MethodPost && r.URL.Path == "/api/v1/hot-reload":
			mu.Lock()
			_ = json.NewDecoder(r.Body).Decode(&seenReloadBody)
			mu.Unlock()
			_, _ = w.Write(golden["hotReloadReport"])
		default:
			http.NotFound(w, r)
		}
	}))
	defer srv.Close()

	spec, err := channel.DeriveSpec(channel.Dev, filepath.Join(t.TempDir(), "home"))
	if err != nil {
		t.Fatalf("DeriveSpec: %v", err)
	}
	client := NewClient(spec)
	client.UseHTTP(srv.URL, ModeHTTP, "")

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()

	// 1. Without daemon.token file, requests succeed with empty Authorization header (backwards compatible).
	hostsResp, err := client.ListMeshHosts(ctx)
	if err != nil {
		t.Fatalf("ListMeshHosts: %v", err)
	}
	if hostsResp.LocalHostID != "host-01" || len(hostsResp.Hosts) != 1 || hostsResp.TotalAgents != 2 {
		t.Fatalf("unexpected ListMeshHosts: %+v", hostsResp)
	}
	if got := seenAuth["GET /api/v1/mesh/hosts"]; got != "" {
		t.Fatalf("expected no Authorization header when daemon.token absent, got %q", got)
	}

	// 2. Write per-boot <profile>/run/daemon.token and verify automatic Bearer attachment.
	if err := os.MkdirAll(spec.RunDir, 0o700); err != nil {
		t.Fatalf("mkdir run dir: %v", err)
	}
	const bootToken = "TEST_TOKEN_PER_BOOT_EXAMPLE_01"
	if err := os.WriteFile(DaemonTokenPath(spec), []byte(bootToken+"\n"), 0o600); err != nil {
		t.Fatalf("write daemon.token: %v", err)
	}

	agentsResp, err := client.ListHostAgents(ctx, "host-01")
	if err != nil {
		t.Fatalf("ListHostAgents: %v", err)
	}
	if agentsResp.HostID != "host-01" || len(agentsResp.Agents) != 2 {
		t.Fatalf("unexpected ListHostAgents: %+v", agentsResp)
	}
	if got := seenAuth["GET /api/v1/mesh/hosts/host-01/agents"]; got != "Bearer "+bootToken {
		t.Fatalf("expected per-boot Bearer token, got %q", got)
	}

	// 3. DispatchMesh & ControlMeshSession.
	dispatchResp, err := client.DispatchMesh(ctx, MeshDispatchRequest{
		TargetHostID:   "host-01",
		TargetProvider: protocol.AcpProviderAntigravity,
		TargetAgentID:  protocol.Ptr("host-01:antigravity"),
		SessionID:      protocol.Ptr("sess-mesh-001"),
		Action:         protocol.MeshActionPrompt,
		Prompt:         protocol.Ptr("Audit cross-host protocol invariants"),
	})
	if err != nil {
		t.Fatalf("DispatchMesh: %v", err)
	}
	if dispatchResp.DispatchID != "disp-golden-001" || len(dispatchResp.GenUiCards) != 1 {
		t.Fatalf("unexpected DispatchMesh response: %+v", dispatchResp)
	}

	ctrlResp, err := client.ControlMeshSession(ctx, "host-01", "sess-mesh-001", protocol.MeshActionSteer, &MeshSessionControlRequest{
		TargetProvider: protocol.Ptr(protocol.AcpProviderAntigravity),
		Prompt:         protocol.Ptr("Focus strictly on schema budget bounds"),
	})
	if err != nil {
		t.Fatalf("ControlMeshSession: %v", err)
	}
	if ctrlResp.SessionID != "sess-mesh-001" || seenCtrlAction != "/api/v1/mesh/sessions/host-01/sess-mesh-001/steer" {
		t.Fatalf("unexpected ControlMeshSession: resp=%+v path=%q", ctrlResp, seenCtrlAction)
	}

	// 4. AI Memory endpoints.
	frame, err := client.GetMemoryFrame(ctx, 3072, "mesh-audit")
	if err != nil {
		t.Fatalf("GetMemoryFrame: %v", err)
	}
	if !frame.ValidateBudget() || frame.ComputeStablePrefixHash() != frame.PrefixHash {
		t.Fatalf("invalid AiMemoryFrame decoded: %+v", frame)
	}
	if seenFrameQuery != "maxBytes=3072&taskHint=mesh-audit" {
		t.Fatalf("unexpected frame query %q", seenFrameQuery)
	}

	graph, err := client.GetMemoryGraph(ctx)
	if err != nil {
		t.Fatalf("GetMemoryGraph: %v", err)
	}
	if graph.TotalEdges != 1 || len(graph.Edges) != 1 || len(graph.Skills) != 1 {
		t.Fatalf("unexpected MemoryGraphResponse: %+v", graph)
	}

	decayReport, err := client.TriggerMemoryDecay(ctx, protocol.DefaultMemoryDecayRequest(true))
	if err != nil {
		t.Fatalf("TriggerMemoryDecay: %v", err)
	}
	if !decayReport.DryRun || decayReport.EvaluatedEdges != 24 || !seenDecayBody.DryRun {
		t.Fatalf("unexpected MemoryDecayReport: report=%+v req=%+v", decayReport, seenDecayBody)
	}

	// 5. Self-Improve & Hot-Reload endpoints.
	runsResp, err := client.ListSelfImproveRuns(ctx)
	if err != nil {
		t.Fatalf("ListSelfImproveRuns: %v", err)
	}
	if len(runsResp.Runs) != 1 || !runsResp.Runs[0].AllGatesPassed() {
		t.Fatalf("unexpected ListSelfImproveRuns: %+v", runsResp)
	}

	triggerResp, err := client.TriggerSelfImprove(ctx, protocol.DefaultSelfImproveRequest())
	if err != nil {
		t.Fatalf("TriggerSelfImprove: %v", err)
	}
	if len(triggerResp.Runs) != 1 || !seenEvolveBody.DryRun || seenEvolveBody.AutoOpenPR {
		t.Fatalf("unexpected TriggerSelfImprove: resp=%+v req=%+v", triggerResp, seenEvolveBody)
	}

	reloadReport, err := client.TriggerHotReload(ctx, protocol.DefaultHotReloadRequest("Apply approved c8 Stop hook update"))
	if err != nil {
		t.Fatalf("TriggerHotReload: %v", err)
	}
	if reloadReport.Generation != 7 || !reloadReport.AgentCardRebuilt || !seenReloadBody.ReloadHarness {
		t.Fatalf("unexpected HotReloadReport: report=%+v req=%+v", reloadReport, seenReloadBody)
	}

	// 6. Verify validation errors fail fast without making bad requests.
	if _, err := client.ListHostAgents(ctx, "  "); err == nil {
		t.Fatal("expected error for empty hostID")
	}
	if _, err := client.DispatchMesh(ctx, MeshDispatchRequest{}); err == nil {
		t.Fatal("expected error for empty targetHostId")
	}
	if _, err := client.ControlMeshSession(ctx, "host-01", "sess-1", protocol.MeshControlAction("invalid"), nil); err == nil {
		t.Fatal("expected error for invalid control action")
	}
}

func TestPerBootTokenSSESupportAndNoRelayLeak(t *testing.T) {
	var (
		mu           sync.Mutex
		sseAuth      string
		relayAuth    string
		healthAuth   string
	)
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		mu.Lock()
		switch r.URL.Path {
		case "/api/v1/events":
			sseAuth = r.Header.Get("Authorization")
		case "/api/v1/health":
			healthAuth = r.Header.Get("Authorization")
		case "/api/v1/mesh/hosts":
			relayAuth = r.Header.Get("Authorization")
		}
		mu.Unlock()

		switch r.URL.Path {
		case "/api/v1/events":
			w.Header().Set("Content-Type", "text/event-stream")
			fmt.Fprintln(w, `data: {"event":"session_started","session_id":"s-tok","channel":"dev","genui_mode":"strict_genui"}`)
			fmt.Fprintln(w)
		case "/api/v1/health":
			_, _ = w.Write([]byte(`{"status":"ok","channel":"dev","version":"0.1.1"}`))
		case "/api/v1/mesh/hosts":
			_, _ = w.Write([]byte(`{"localHostId":"relay","hosts":[],"totalAgents":0,"onlineHosts":0}`))
		default:
			http.NotFound(w, r)
		}
	}))
	defer srv.Close()

	spec, _ := channel.DeriveSpec(channel.Dev, filepath.Join(t.TempDir(), "home"))
	if err := os.MkdirAll(spec.RunDir, 0o700); err != nil {
		t.Fatalf("mkdir runDir: %v", err)
	}
	const localToken = "TEST_TOKEN_LOCAL_ONLY_EXAMPLE"
	if err := os.WriteFile(DaemonTokenPath(spec), []byte(localToken), 0o600); err != nil {
		t.Fatalf("write daemon.token: %v", err)
	}

	client := NewClient(spec)
	client.UseHTTP(srv.URL, ModeHTTP, "")

	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()

	if _, err := client.Health(ctx); err != nil {
		t.Fatalf("Health: %v", err)
	}
	if err := client.SubscribeEvents(ctx, func(protocol.DaemonStreamEvent) {}); err != nil {
		t.Fatalf("SubscribeEvents: %v", err)
	}

	// Switch to ModeRelay with empty relay token -> local daemon.token MUST NOT leak!
	client.UseHTTP(srv.URL, ModeRelay, "")
	if _, err := client.ListMeshHosts(ctx); err != nil {
		t.Fatalf("ListMeshHosts on relay: %v", err)
	}

	mu.Lock()
	defer mu.Unlock()
	if healthAuth != "Bearer "+localToken {
		t.Fatalf("health Authorization = %q, want Bearer local token", healthAuth)
	}
	if sseAuth != "Bearer "+localToken {
		t.Fatalf("SSE Authorization = %q, want Bearer local token", sseAuth)
	}
	if relayAuth != "" {
		t.Fatalf("local daemon.token leaked to ModeRelay request: %q", relayAuth)
	}
}
