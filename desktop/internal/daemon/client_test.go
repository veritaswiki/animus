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
		_ = json.NewEncoder(w).Encode(HealthResponse{
			Status:        "ok",
			Channel:       channel.Dev,
			DaemonVersion: "0.1.0-dev",
			AcpPoolReady:  true,
		})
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
	if health == nil || health.Channel != channel.Dev || !health.AcpPoolReady {
		t.Fatalf("unexpected health response: %+v", health)
	}

	// Verify insecure 0644 UDS is rejected.
	if err := os.Chmod(spec.UDSSocketPath, 0o644); err != nil {
		t.Fatalf("chmod 0644: %v", err)
	}
	if err := client.UseUDS(spec.UDSSocketPath); err == nil {
		t.Fatal("expected insecure 0644 UDS socket to be rejected")
	}
}

func TestHTTPClientSSEApprovalsAndA2A(t *testing.T) {
	var approvalReceived ApprovalRequest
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

		case r.Method == http.MethodPost && r.URL.Path == "/api/v1/approvals":
			_ = json.NewDecoder(r.Body).Decode(&approvalReceived)
			_ = json.NewEncoder(w).Encode(ApprovalResponse{
				ProposalID: approvalReceived.ProposalID,
				Status:     "approved",
			})

		case r.Method == http.MethodGet && r.URL.Path == protocol.AgentCardWellKnownPath:
			_ = json.NewEncoder(w).Encode(protocol.AgentCard{
				Name:        "Animus Harness (dev)",
				Description: "Local dev harness",
				Version:     "0.1.0",
				SupportedInterfaces: []protocol.AgentInterface{
					{URL: "http://127.0.0.1:17421/a2a", ProtocolBinding: "JSONRPC", ProtocolVersion: "1.0"},
				},
			})

		case r.Method == http.MethodPost && strings.HasPrefix(r.URL.Path, "/a2a"):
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

	// 1. Test SSE streaming decode.
	var events []protocol.DaemonStreamEvent
	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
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

	// 2. Test Approval submission.
	resp, err := client.SubmitApproval(ctx, ApprovalRequest{
		ProposalID: "prop-001",
		ActionID:   "approve:prop-001",
		Decision:   "approve",
		DiffSHA256: "sha256:abc",
	})
	if err != nil {
		t.Fatalf("SubmitApproval error: %v", err)
	}
	if resp.Status != "approved" || approvalReceived.ProposalID != "prop-001" {
		t.Fatalf("unexpected approval roundtrip: resp=%+v received=%+v", resp, approvalReceived)
	}

	// 3. Test A2A AgentCard + SendMessage JSON-RPC 2.0.
	card, err := client.FetchAgentCard(ctx, srv.URL)
	if err != nil {
		t.Fatalf("FetchAgentCard error: %v", err)
	}
	if card.Name != "Animus Harness (dev)" || len(card.SupportedInterfaces) != 1 {
		t.Fatalf("unexpected agent card: %+v", card)
	}

	task, err := client.SendA2AMessage(ctx, srv.URL, "dev-remote", "Run self-check", []string{protocol.ExtGenUIV1})
	if err != nil {
		t.Fatalf("SendA2AMessage error: %v", err)
	}
	if a2aVersionHeader != "1.0" || a2aMethod != protocol.MethodSendMessage {
		t.Fatalf("A2A v1.0.1 wire check failed: header=%q method=%q", a2aVersionHeader, a2aMethod)
	}
	if task.ID != "task-99" || task.Status.State != protocol.TaskStateWorking {
		t.Fatalf("unexpected A2A task: %+v", task)
	}
}
