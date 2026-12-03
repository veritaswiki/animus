package daemon

import (
	"context"
	"encoding/json"
	"fmt"
	"net"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
	"time"

	"github.com/veritaswiki/animus/desktop/internal/channel"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

func TestAutoDiscoverLocal0600UDS(t *testing.T) {
	if runtime.GOOS == "windows" {
		t.Skip("Unix domain sockets not applicable on Windows")
	}

	// Keep socket path short (macOS/Linux sun_path <= 104 bytes; avoid long $TMPDIR).
	tmpDir, err := os.MkdirTemp("/tmp", "animus-uds-*")
	if err != nil {
		t.Fatalf("mkdtemp: %v", err)
	}
	defer os.RemoveAll(tmpDir)

	spec, err := channel.FromProfileDir(channel.Dev, tmpDir)
	if err != nil {
		t.Fatalf("FromProfileDir: %v", err)
	}
	if err := os.MkdirAll(spec.RunDir, 0o700); err != nil {
		t.Fatalf("mkdir run dir: %v", err)
	}

	ln, err := net.Listen("unix", spec.UDSSocketPath)
	if err != nil {
		t.Fatalf("listen unix: %v", err)
	}
	defer ln.Close()
	if err := os.Chmod(spec.UDSSocketPath, 0o600); err != nil {
		t.Fatalf("chmod 0600: %v", err)
	}

	mux := http.NewServeMux()
	mux.HandleFunc("/api/v1/health", func(w http.ResponseWriter, r *http.Request) {
		// Exact camelCase wire payload emitted by crates/animus-daemon.
		_, _ = w.Write([]byte(`{
			"status": "ok",
			"channel": "dev",
			"version": "0.1.0-dev",
			"harnessId": "dev-ctyun",
			"bindAddr": "127.0.0.1:17421",
			"udsSocketPath": "/tmp/animus-daemon.sock",
			"acpPoolReady": 2,
			"activeSessions": 1,
			"activeTasks": 3,
			"pendingApprovals": 1,
			"relayConnected": true,
			"relayEpoch": 42,
			"uptimeSecs": 120
		}`))
	})
	srv := &http.Server{Handler: mux}
	go func() { _ = srv.Serve(ln) }()
	defer srv.Close()

	client := NewClient(spec)
	mode, health, err := client.AutoDiscover(context.Background())
	if err != nil {
		t.Fatalf("AutoDiscover UDS error: %v", err)
	}
	if mode != ModeUDS {
		t.Fatalf("expected ModeUDS, got %q", mode)
	}
	if health == nil || health.Channel != channel.Dev || health.Version != "0.1.0-dev" ||
		health.HarnessID != "dev-ctyun" || health.AcpPoolReady != 2 || health.ActiveSessions != 1 ||
		health.ActiveTasks != 3 || health.PendingApprovals != 1 || !health.RelayConnected ||
		health.RelayEpoch != 42 || health.UptimeSecs != 120 {
		t.Fatalf("unexpected camelCase health response: %+v", health)
	}

	// Verify insecure 0644 UDS is rejected.
	if err := os.Chmod(spec.UDSSocketPath, 0o644); err != nil {
		t.Fatalf("chmod 0644: %v", err)
	}
	if err := client.UseUDS(spec.UDSSocketPath); err == nil {
		t.Fatal("expected insecure 0644 UDS socket to be rejected")
	}
}

func TestHTTPClientSSEOpsRolloverApprovalsAndA2A(t *testing.T) {
	var approvalPath string
	var approvalBody map[string]any
	var widgetActionPath string
	var widgetActionBody map[string]any
	var a2aPaths []string
	var a2aVersionHeader string
	var a2aMethod string

	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch {
		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/events":
			w.Header().Set("Content-Type", "text/event-stream")
			flusher, _ := w.(http.Flusher)
			fmt.Fprintln(w, ": heartbeat")
			fmt.Fprintln(w, `data: {"event":"session_started","session_id":"s-1","channel":"dev","genui_mode":"strict_genui"}`)
			fmt.Fprintln(w)
			fmt.Fprintln(w, `data: {"event":"text_delta","session_id":"s-1","turn":1,"delta":"Hello native GPU"}`)
			fmt.Fprintln(w)
			fmt.Fprintln(w, `data: {"event":"context_meter_updated","meter":{"session_id":"s-1","turn":1,"input_tokens":50000,"output_tokens":1200,"cache_read_tokens":42000,"context_window_tokens":1000000,"rollover_recommended":false}}`)
			fmt.Fprintln(w)
			if flusher != nil {
				flusher.Flush()
			}

		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/ops/status":
			_, _ = w.Write([]byte(`{
				"channel": "dev",
				"daemonVersion": "0.1.1",
				"harnessId": "dev-ctyun",
				"bindAddr": "127.0.0.1:17421",
				"udsSocketPath": "/tmp/dev.sock",
				"systemdService": "animus-daemon-dev.service",
				"launchdPlist": "wiki.veritas.animus.dev.daemon.plist",
				"daemonBinaryName": "animus-daemon-dev",
				"acpPoolReady": 1,
				"activeSessions": 2,
				"activeTasks": 1,
				"pendingApprovals": 1,
				"relayConnected": true,
				"relayEpoch": 9,
				"rollbackBackups": ["config-v0.1.1"],
				"uptimeSecs": 900
			}`))

		case r.Method == http.MethodPost && r.URL.Path == "/api/v1/sessions/s-1/rollover":
			_, _ = w.Write([]byte(`{
				"oldSessionId": "s-1",
				"newSessionId": "s-2",
				"handoffSummary": "Compacted working context"
			}`))

		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/approvals":
			_, _ = w.Write([]byte(`{
				"approvals": [{
					"challenge": {
						"approvalId": "apr-001",
						"taskId": "prop-001",
						"lane": "guarded",
						"channel": "dev",
						"action": "apply_patch",
						"summary": "Enforce stop hook",
						"diffSha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
						"expiresAt": "2026-12-04T00:00:00Z",
						"nonce": "nonce-42"
					},
					"status": "pending"
				}]
			}`))

		case r.Method == http.MethodPost && strings.HasPrefix(r.URL.Path, "/api/v1/approvals/") && strings.HasSuffix(r.URL.Path, "/decide"):
			approvalPath = r.URL.Path
			_ = json.NewDecoder(r.Body).Decode(&approvalBody)
			_, _ = w.Write([]byte(`{
				"challenge": {
					"approvalId": "apr-001",
					"taskId": "prop-001",
					"lane": "guarded",
					"channel": "dev",
					"action": "apply_patch",
					"summary": "Enforce stop hook",
					"diffSha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
					"expiresAt": "2026-12-04T00:00:00Z",
					"nonce": "nonce-42"
				},
				"status": "approved",
				"decided_by": "desktop-operator"
			}`))

		case r.Method == http.MethodPost && strings.HasPrefix(r.URL.Path, "/api/v1/artifacts/") && strings.HasSuffix(r.URL.Path, "/action"):
			widgetActionPath = r.URL.Path
			_ = json.NewDecoder(r.Body).Decode(&widgetActionBody)
			_, _ = w.Write([]byte(`{"accepted":true,"artifactId":"ui-art-1"}`))

		case r.Method == http.MethodGet && r.URL.Path == protocol.AgentCardWellKnownPath:
			_ = json.NewEncoder(w).Encode(protocol.AgentCard{
				Name:        "Animus Harness (dev)",
				Description: "Local dev harness",
				Version:     "0.1.1",
				SupportedInterfaces: []protocol.AgentInterface{
					{URL: "http://127.0.0.1:17421/a2a", ProtocolBinding: "JSONRPC", ProtocolVersion: "1.0"},
				},
			})

		case r.Method == http.MethodPost && strings.HasPrefix(r.URL.Path, "/a2a"):
			a2aPaths = append(a2aPaths, r.URL.Path)
			a2aVersionHeader = r.Header.Get(protocol.A2AHeaderVersion)
			var req protocol.JSONRPCRequest
			_ = json.NewDecoder(r.Body).Decode(&req)
			a2aMethod = req.Method
			_ = json.NewEncoder(w).Encode(map[string]any{
				"jsonrpc": "2.0",
				"id":      req.ID,
				"result": map[string]any{
					"task": map[string]any{
						"id": "task-99",
						"status": map[string]any{
							"state": "TASK_STATE_WORKING",
						},
					},
				},
			})

		default:
			http.NotFound(w, r)
		}
	}))
	defer srv.Close()

	spec, _ := channel.DeriveSpec(channel.Dev, filepath.Join(t.TempDir(), "home"))
	client := NewClient(spec)
	client.UseHTTP(srv.URL, ModeHTTP, "TEST_TOKEN_EXAMPLE")

	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()

	// 1. Test SSE streaming decode.
	var events []protocol.DaemonStreamEvent
	if err := client.SubscribeEvents(ctx, func(ev protocol.DaemonStreamEvent) {
		events = append(events, ev)
	}); err != nil {
		t.Fatalf("SubscribeEvents error: %v", err)
	}
	if len(events) != 3 {
		t.Fatalf("got %d SSE events, want 3", len(events))
	}
	if events[0].Event != protocol.EventSessionStarted || events[1].Delta != "Hello native GPU" || events[2].Meter == nil {
		t.Fatalf("unexpected decoded SSE events: %+v", events)
	}

	// 2. Test OpsStatus camelCase alignment.
	ops, err := client.OpsStatus(ctx)
	if err != nil {
		t.Fatalf("OpsStatus error: %v", err)
	}
	if ops.DaemonVersion != "0.1.1" || ops.AcpPoolReady != 1 || len(ops.RollbackBackups) != 1 || ops.UptimeSecs != 900 || ops.SystemdService != "animus-daemon-dev.service" {
		t.Fatalf("unexpected OpsStatus: %+v", ops)
	}

	// 3. Test Rollover camelCase alignment.
	roll, err := client.TriggerRollover(ctx, "s-1")
	if err != nil {
		t.Fatalf("TriggerRollover error: %v", err)
	}
	if roll.OldSessionID != "s-1" || roll.NewSessionID != "s-2" || roll.HandoffSummary != "Compacted working context" {
		t.Fatalf("unexpected RolloverResponse: %+v", roll)
	}

	// 4. Test ListApprovals + SubmitApproval via POST /api/v1/approvals/{id}/decide with real approvalId + nonce.
	approvals, err := client.ListApprovals(ctx)
	if err != nil || len(approvals) != 1 || approvals[0].Challenge == nil || approvals[0].Challenge.ApprovalID != "apr-001" {
		t.Fatalf("ListApprovals failed: approvals=%+v err=%v", approvals, err)
	}
	fullHexSHA := "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
	resp, err := client.SubmitApproval(ctx, ApprovalRequest{
		ApprovalID: approvals[0].Challenge.ApprovalID,
		Decision:   "approve",
		DiffSHA256: fullHexSHA,
		Nonce:      approvals[0].Challenge.Nonce,
		Approver:   "desktop-operator",
	})
	if err != nil {
		t.Fatalf("SubmitApproval error: %v", err)
	}
	if approvalPath != "/api/v1/approvals/apr-001/decide" {
		t.Fatalf("approval path = %q, want /api/v1/approvals/apr-001/decide", approvalPath)
	}
	if approvalBody["diffSha256"] != fullHexSHA || approvalBody["decision"] != "approve" || approvalBody["nonce"] != "nonce-42" {
		t.Fatalf("unexpected camelCase approval payload: %+v", approvalBody)
	}
	if resp.Status != "approved" || resp.Challenge == nil || resp.Challenge.ApprovalID != "apr-001" || resp.DecidedBy == nil || *resp.DecidedBy != "desktop-operator" {
		t.Fatalf("unexpected ApprovalResponse: %+v", resp)
	}

	// 4b. Test SubmitWidgetAction sends canonical actionId (never artifact_id).
	wResp, err := client.SubmitWidgetAction(ctx, "ui-art-1", "", json.RawMessage(`{"cmd":"refresh_metrics"}`))
	if err != nil {
		t.Fatalf("SubmitWidgetAction error: %v", err)
	}
	if widgetActionPath != "/api/v1/artifacts/ui-art-1/action" || !wResp.Accepted || wResp.ArtifactID != "ui-art-1" {
		t.Fatalf("unexpected widget action response: path=%q resp=%+v", widgetActionPath, wResp)
	}
	if widgetActionBody["actionId"] != "refresh_metrics" {
		t.Fatalf("widget action must send actionId, got %+v", widgetActionBody)
	}
	if _, hasLegacy := widgetActionBody["artifact_id"]; hasLegacy {
		t.Fatalf("widget action must NOT send legacy artifact_id field: %+v", widgetActionBody)
	}

	// 5. Test A2A AgentCard + SendMessage routing:
	//    - ModeHTTP (local daemon) MUST POST to /a2a (NOT /a2a/{target})
	//    - ModeRelay MUST POST to /a2a/{target}
	card, err := client.FetchAgentCard(ctx, srv.URL)
	if err != nil {
		t.Fatalf("FetchAgentCard error: %v", err)
	}
	if card.Name != "Animus Harness (dev)" || len(card.SupportedInterfaces) != 1 {
		t.Fatalf("unexpected agent card: %+v", card)
	}

	task, err := client.SendA2AMessage(ctx, srv.URL, "dev-remote", "Run self-check", []string{protocol.ExtGenUIV1})
	if err != nil {
		t.Fatalf("SendA2AMessage (local HTTP) error: %v", err)
	}
	if a2aVersionHeader != "1.0" || a2aMethod != protocol.MethodSendMessage {
		t.Fatalf("A2A v1.0.1 wire check failed: header=%q method=%q", a2aVersionHeader, a2aMethod)
	}
	if task.ID != "task-99" || task.Status.State != protocol.TaskStateWorking {
		t.Fatalf("unexpected A2A task: %+v", task)
	}

	client.UseHTTP(srv.URL, ModeRelay, "TEST_TOKEN_EXAMPLE")
	if _, err := client.SendA2AMessage(ctx, srv.URL, "dev-remote", "Relay check", []string{protocol.ExtGenUIV1}); err != nil {
		t.Fatalf("SendA2AMessage (relay) error: %v", err)
	}

	if len(a2aPaths) != 2 || a2aPaths[0] != "/a2a" || a2aPaths[1] != "/a2a/dev-remote" {
		t.Fatalf("A2A routing paths = %v, want [/a2a /a2a/dev-remote]", a2aPaths)
	}
}
