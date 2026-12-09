package flywheel

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"
)

func TestValidateExecutorEndpointURL(t *testing.T) {
	cases := []struct {
		name             string
		rawURL           string
		allowNonLoopback bool
		wantErr          error
	}{
		{name: "empty", rawURL: "", allowNonLoopback: false, wantErr: ErrEmptyEndpointURL},
		{name: "ftp scheme", rawURL: "ftp://127.0.0.1:9000", allowNonLoopback: false, wantErr: ErrEmptyEndpointURL},
		{name: "embedded creds", rawURL: "http://user:pass@127.0.0.1:9000", allowNonLoopback: false, wantErr: ErrEmptyEndpointURL},
		{name: "loopback ipv4", rawURL: "http://127.0.0.1:9000/", allowNonLoopback: false},
		{name: "loopback localhost", rawURL: "http://localhost:9000/api", allowNonLoopback: false},
		{name: "loopback ipv6", rawURL: "http://[::1]:9000", allowNonLoopback: false},
		{name: "non-loopback denied by default", rawURL: "https://executor.example.com", allowNonLoopback: false, wantErr: ErrNonLoopbackEndpoint},
		{name: "non-loopback http denied even with opt-in", rawURL: "http://executor.example.com", allowNonLoopback: true, wantErr: ErrNonLoopbackEndpoint},
		{name: "non-loopback https allowed with opt-in", rawURL: "https://executor.example.com/v1/", allowNonLoopback: true},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			u, err := ValidateExecutorEndpointURL(tc.rawURL, tc.allowNonLoopback)
			if tc.wantErr != nil {
				if !errors.Is(err, tc.wantErr) {
					t.Fatalf("expected error %v, got %v", tc.wantErr, err)
				}
				return
			}
			if err != nil {
				t.Fatalf("unexpected error: %v", err)
			}
			if strings.HasSuffix(u.Path, "/") {
				t.Fatalf("expected trailing slash trimmed, got %q", u.Path)
			}
		})
	}
}

func TestHTTPExecutorProviderLifecycleAndAuth(t *testing.T) {
	const expectedToken = "SYNTHETIC_EXECUTOR_TOKEN"
	var gotAuth string
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		gotAuth = r.Header.Get("Authorization")
		w.Header().Set("Content-Type", "application/json")
		switch {
		case r.Method == http.MethodGet && r.URL.Path == "/status":
			_ = json.NewEncoder(w).Encode(map[string]any{
				"active_count":  1,
				"queued_count":  3,
				"max_slots":     4,
				"circuit_state": "closed",
				"window_budget": 10,
				"window_used":   2,
			})
		case r.Method == http.MethodPost && r.URL.Path == "/dispatch":
			var spec ExecutionSpec
			if err := json.NewDecoder(r.Body).Decode(&spec); err != nil {
				http.Error(w, err.Error(), http.StatusBadRequest)
				return
			}
			_ = json.NewEncoder(w).Encode(ExecutionHandle{
				RemoteID: "exec-" + spec.TaskID,
				TaskID:   spec.TaskID,
				Status:   "running",
			})
		case r.Method == http.MethodGet && r.URL.Path == "/tasks/exec-t1":
			_ = json.NewEncoder(w).Encode(ExecutionStatus{
				RemoteID: "exec-t1",
				State:    "completed",
				ExitCode: 0,
				Done:     true,
				Summary:  "ok",
			})
		case r.Method == http.MethodPost && r.URL.Path == "/tasks/exec-t1/steer":
			w.WriteHeader(http.StatusOK)
			_, _ = w.Write([]byte(`{"ok":true}`))
		case r.Method == http.MethodPost && r.URL.Path == "/tasks/exec-t1/cancel":
			w.WriteHeader(http.StatusOK)
			_, _ = w.Write([]byte(`{"ok":true}`))
		default:
			http.NotFound(w, r)
		}
	}))
	defer srv.Close()

	provider, err := NewHTTPExecutorProvider(HTTPExecutorConfig{
		EndpointURL: srv.URL,
		BearerToken: expectedToken,
		Timeout:     2 * time.Second,
		Client:      srv.Client(),
	})
	if err != nil {
		t.Fatalf("NewHTTPExecutorProvider: %v", err)
	}

	ctx := context.Background()
	st, err := provider.Status(ctx)
	if err != nil {
		t.Fatalf("Status: %v", err)
	}
	if st.ActiveCount != 1 || st.QueuedCount != 3 || st.MaxSlots != 4 || st.CircuitState != CircuitClosed || !st.Healthy || st.AvailableSlots() != 3 {
		t.Fatalf("unexpected status: %+v", st)
	}
	if gotAuth != "Bearer "+expectedToken {
		t.Fatalf("expected bearer header, got %q", gotAuth)
	}

	handle, err := provider.Submit(ctx, ExecutionSpec{TaskID: "t1", Repo: "animus", WriteDomains: []string{"go/internal/flywheel"}})
	if err != nil || handle.RemoteID != "exec-t1" {
		t.Fatalf("Submit: handle=%+v err=%v", handle, err)
	}
	poll, err := provider.Poll(ctx, handle.RemoteID)
	if err != nil || !poll.Done || poll.ExitCode != 0 {
		t.Fatalf("Poll: status=%+v err=%v", poll, err)
	}
	if err := provider.Steer(ctx, handle.RemoteID, "stay focused"); err != nil {
		t.Fatalf("Steer: %v", err)
	}
	if err := provider.Cancel(ctx, handle.RemoteID); err != nil {
		t.Fatalf("Cancel: %v", err)
	}
}

func TestHTTPExecutorCircuitMappingOversizedBodyAndTimeout(t *testing.T) {
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch r.URL.Path {
		case "/status":
			w.Header().Set("Content-Type", "application/json")
			_, _ = w.Write([]byte(`{"circuitState":"mystery_unknown_state","activeCount":0,"maxSlots":2}`))
		case "/dispatch":
			w.WriteHeader(http.StatusServiceUnavailable)
			_, _ = w.Write([]byte(`{"error":"circuit open"}`))
		case "/tasks/huge":
			w.Header().Set("Content-Type", "application/json")
			_, _ = w.Write([]byte(strings.Repeat("x", 2048)))
		case "/tasks/slow":
			time.Sleep(250 * time.Millisecond)
			w.WriteHeader(http.StatusOK)
		default:
			http.NotFound(w, r)
		}
	}))
	defer srv.Close()

	provider, err := NewHTTPExecutorProvider(HTTPExecutorConfig{
		EndpointURL:      srv.URL,
		Timeout:          80 * time.Millisecond,
		MaxResponseBytes: 512,
		Client:           &http.Client{Timeout: 80 * time.Millisecond},
	})
	if err != nil {
		t.Fatalf("NewHTTPExecutorProvider: %v", err)
	}

	ctx := context.Background()
	st, err := provider.Status(ctx)
	if err != nil {
		t.Fatalf("Status: %v", err)
	}
	if !st.IsCircuitOpen() || st.Healthy {
		t.Fatalf("unknown circuit state must fail closed to open: %+v", st)
	}

	if _, err := provider.Dispatch(ctx, ExecutionSpec{TaskID: "t-503", Repo: "animus"}); !errors.Is(err, ErrExecutorCircuitOpen) {
		t.Fatalf("expected ErrExecutorCircuitOpen on 503, got %v", err)
	}

	if _, err := provider.Poll(ctx, "huge"); !errors.Is(err, ErrExecutorResponseTooLarge) {
		t.Fatalf("expected ErrExecutorResponseTooLarge, got %v", err)
	}

	if _, err := provider.Poll(ctx, "slow"); err == nil {
		t.Fatalf("expected timeout error on slow endpoint")
	}
}
