package policy

import (
	"errors"
	"path/filepath"
	"sync"
	"testing"
)

func TestKRouteDeterministicAndHeavyRouting(t *testing.T) {
	router, err := NewRouter(map[string]ModelFloor{
		"gemini-web": {
			Connector: "gemini-web",
			MinTier:   TierNeon,
			MinEffort: EffortHigh,
		},
	})
	if err != nil {
		t.Fatalf("NewRouter failed: %v", err)
	}

	entrypoints := []RouteEntrypoint{NewSession, ReuseSession, SpawnSubagent, ReadonlyReview}
	for _, ep := range entrypoints {
		dec, evt, err := router.Route(RouteRequest{
			TaskKind:   Deterministic,
			Entrypoint: ep,
		})
		if err != nil {
			t.Fatalf("deterministic route (%s) failed: %v", ep, err)
		}
		if evt != nil {
			t.Fatalf("unexpected compliance event for deterministic route: %+v", evt)
		}
		if dec.Surface != CodeNode || dec.LLMCalls != 0 {
			t.Fatalf("expected CodeNode with 0 LLMCalls, got %+v", dec)
		}
	}

	heavyKinds := []TaskKind{HeavyReasoning, CrossFileImpl, DeepAudit, RedLaneFinalReview}
	for _, kind := range heavyKinds {
		dec, evt, err := router.Route(RouteRequest{
			TaskKind:        kind,
			Entrypoint:      NewSession,
			Connector:       "gemini-web",
			RequestedTier:   TierCarbon,
			RequestedEffort: EffortXHigh,
		})
		if err != nil {
			t.Fatalf("heavy route (%s) failed: %v", kind, err)
		}
		if evt != nil {
			t.Fatalf("unexpected compliance event: %+v", evt)
		}
		if dec.Surface != RemoteConnector || dec.LLMCalls != 1 || dec.Tier != TierCarbon || dec.Effort != EffortXHigh {
			t.Fatalf("unexpected heavy route decision: %+v", dec)
		}
	}
}

func TestKRouteDowngradeBlockedAcrossAllFourEntrypoints(t *testing.T) {
	router, err := NewRouter(map[string]ModelFloor{
		"primary": {
			Connector: "primary",
			MinTier:   TierNeon,
			MinEffort: EffortHigh,
		},
	})
	if err != nil {
		t.Fatalf("NewRouter failed: %v", err)
	}

	entrypoints := []RouteEntrypoint{NewSession, ReuseSession, SpawnSubagent, ReadonlyReview}
	for _, ep := range entrypoints {
		_, evt, err := router.Route(RouteRequest{
			TaskKind:        DeepAudit,
			Entrypoint:      ep,
			Connector:       "primary",
			RequestedTier:   TierFlash,
			RequestedEffort: EffortHigh,
		})
		if !errors.Is(err, ErrModelFloorViolation) {
			t.Fatalf("entrypoint %s: expected ErrModelFloorViolation for tier downgrade, got %v", ep, err)
		}
		if evt == nil || evt.Entrypoint != ep || evt.Code != "MODEL_TIER_DOWNGRADE_BLOCKED" {
			t.Fatalf("entrypoint %s: unexpected compliance event: %+v", ep, evt)
		}

		_, evt, err = router.Route(RouteRequest{
			TaskKind:        CrossFileImpl,
			Entrypoint:      ep,
			Connector:       "primary",
			RequestedTier:   TierNeon,
			RequestedEffort: EffortMedium,
		})
		if !errors.Is(err, ErrModelFloorViolation) {
			t.Fatalf("entrypoint %s: expected ErrModelFloorViolation for effort downgrade, got %v", ep, err)
		}
		if evt == nil || evt.Entrypoint != ep || evt.Code != "REASONING_EFFORT_DOWNGRADE_BLOCKED" {
			t.Fatalf("entrypoint %s: unexpected compliance event: %+v", ep, evt)
		}

		_, evt, err = router.Route(RouteRequest{
			TaskKind:        RedLaneFinalReview,
			Entrypoint:      ep,
			Connector:       "primary",
			RequestedTier:   TierFlashLite,
			RequestedEffort: EffortLow,
		})
		if !errors.Is(err, ErrModelFloorViolation) {
			t.Fatalf("entrypoint %s: expected ErrModelFloorViolation for dual downgrade, got %v", ep, err)
		}
		if evt == nil || evt.Entrypoint != ep || evt.Code != "MODEL_AND_EFFORT_DOWNGRADE_BLOCKED" {
			t.Fatalf("entrypoint %s: unexpected compliance event: %+v", ep, evt)
		}
	}
}

func TestKGuardThreeLanesAndFailClosed(t *testing.T) {
	ws := filepath.Join(t.TempDir(), "workspace")
	guard := NewGuard([]string{"api.github.com", "proxy.golang.org"})

	green := guard.Evaluate(ActionRequest{
		Operation:     "read",
		Path:          "internal/policy/guard.go",
		WorkspaceRoot: ws,
	})
	if green.Lane != LaneGreen || !green.Allowed || green.RequiresApproval {
		t.Fatalf("expected green auto-allow, got %+v", green)
	}

	yellowEdit := guard.Evaluate(ActionRequest{
		Operation:          "edit",
		Path:               "internal/policy/guard.go",
		WorkspaceRoot:      ws,
		IsIsolatedWorktree: true,
	})
	if yellowEdit.Lane != LaneYellow || !yellowEdit.Allowed || yellowEdit.RequiresApproval {
		t.Fatalf("expected yellow auto-allow in isolated worktree, got %+v", yellowEdit)
	}

	yellowRewrite := guard.Evaluate(ActionRequest{
		Operation:          "cache_cleanup",
		WorkspaceRoot:      ws,
		Command:            "rm -rf .cache/build && mkdir -p .cache/build",
		IsIsolatedWorktree: true,
	})
	if yellowRewrite.Lane != LaneYellow || !yellowRewrite.Allowed || yellowRewrite.RewrittenCommand != "animus-fs-reset --dir .cache/build" {
		t.Fatalf("expected yellow auto-allow with rewritten command, got %+v", yellowRewrite)
	}

	redCases := []struct {
		name string
		req  ActionRequest
	}{
		{
			name: "path traversal",
			req: ActionRequest{
				Operation:          "read",
				Path:               "../../etc/hosts",
				WorkspaceRoot:      ws,
				IsIsolatedWorktree: true,
			},
		},
		{
			name: "out-of-workspace delete",
			req: ActionRequest{
				Operation:          "delete",
				Path:               "/tmp/outside-file.txt",
				WorkspaceRoot:      ws,
				IsIsolatedWorktree: true,
			},
		},
		{
			name: "secret env file",
			req: ActionRequest{
				Operation:     "read",
				Path:          ".env",
				WorkspaceRoot: ws,
			},
		},
		{
			name: "secret ssh key",
			req: ActionRequest{
				Operation:     "read",
				Path:          ".ssh/id_rsa",
				WorkspaceRoot: ws,
			},
		},
		{
			name: "secret credentials json",
			req: ActionRequest{
				Operation:     "read",
				Path:          "config/credentials.json",
				WorkspaceRoot: ws,
			},
		},
		{
			name: "secret pem file",
			req: ActionRequest{
				Operation:     "read",
				Path:          "certs/server.pem",
				WorkspaceRoot: ws,
			},
		},
		{
			name: "secret key file",
			req: ActionRequest{
				Operation:     "read",
				Path:          "certs/server.key",
				WorkspaceRoot: ws,
			},
		},
		{
			name: "etc shadow",
			req: ActionRequest{
				Operation:     "read",
				Path:          "/etc/shadow",
				WorkspaceRoot: ws,
			},
		},
		{
			name: "untrusted egress",
			req: ActionRequest{
				Operation:     "egress",
				TargetHost:    "evil.example.invalid",
				WorkspaceRoot: ws,
			},
		},
		{
			name: "git push command",
			req: ActionRequest{
				Operation:          "exec",
				Command:            "git push origin main",
				WorkspaceRoot:      ws,
				IsIsolatedWorktree: true,
			},
		},
		{
			name: "systemctl stop",
			req: ActionRequest{
				Operation:          "exec",
				Command:            "systemctl stop animus-daemon.service",
				WorkspaceRoot:      ws,
				IsIsolatedWorktree: true,
			},
		},
		{
			name: "systemctl restart",
			req: ActionRequest{
				Operation:          "exec",
				Command:            "systemctl --user restart animus-daemon.service",
				WorkspaceRoot:      ws,
				IsIsolatedWorktree: true,
			},
		},
		{
			name: "edit outside isolated worktree",
			req: ActionRequest{
				Operation:          "edit",
				Path:               "internal/policy/guard.go",
				WorkspaceRoot:      ws,
				IsIsolatedWorktree: false,
			},
		},
	}

	for _, tc := range redCases {
		t.Run(tc.name, func(t *testing.T) {
			dec := guard.Evaluate(tc.req)
			if dec.Lane != LaneRed || dec.Action != ActionBlock || dec.Allowed || !dec.RequiresApproval {
				t.Fatalf("case %s: expected Red block with approval, got %+v", tc.name, dec)
			}
		})
	}
}

func TestCommandHygieneRewritePositiveAndNegative(t *testing.T) {
	ws := filepath.Join(t.TempDir(), "ws")

	res, err := RewriteCommand("rm -rf dist/tmp && mkdir -p dist/tmp", ws)
	if err != nil {
		t.Fatalf("expected safe rewrite, got error: %v", err)
	}
	if !res.Changed || res.Rewritten != "animus-fs-reset --dir dist/tmp" {
		t.Fatalf("unexpected rewrite result: %+v", res)
	}

	unsafeCommands := []string{
		"rm -rf / && mkdir -p /",
		"rm -rf ~ && mkdir -p ~",
		"rm -rf ~/cache && mkdir -p ~/cache",
		"rm -rf ../escape && mkdir -p ../escape",
		"rm -rf /tmp/outside && mkdir -p /tmp/outside",
		"rm -rf . && mkdir -p .",
		"rm -rf a;b && mkdir -p a;b",
		"rm -rf /",
	}
	for _, cmd := range unsafeCommands {
		if _, err := RewriteCommand(cmd, ws); !errors.Is(err, ErrUnsafeRewriteTarget) {
			t.Fatalf("command %q: expected ErrUnsafeRewriteTarget, got %v", cmd, err)
		}
	}
}

func TestEvidenceFirstGate(t *testing.T) {
	guard := NewGuard(nil)

	if err := guard.VerifyEvidence(EvidenceCheckRequest{
		OutputKind:        "architectural",
		SourcesRead:       []string{"go/internal/policy/guard.go"},
		VerificationTrace: []string{"go test -race ./internal/policy/..."},
	}); err != nil {
		t.Fatalf("expected valid evidence to pass, got %v", err)
	}

	if err := guard.VerifyEvidence(EvidenceCheckRequest{
		OutputKind:        "diagnostic",
		SourcesRead:       nil,
		VerificationTrace: []string{"go test ./..."},
	}); !errors.Is(err, ErrMissingEvidence) {
		t.Fatalf("expected ErrMissingEvidence when SourcesRead empty, got %v", err)
	}

	if err := guard.VerifyEvidence(EvidenceCheckRequest{
		OutputKind:        "diagnostic",
		SourcesRead:       []string{"go/internal/policy/guard.go"},
		VerificationTrace: []string{"   "},
	}); !errors.Is(err, ErrMissingEvidence) {
		t.Fatalf("expected ErrMissingEvidence when VerificationTrace blank, got %v", err)
	}
}

func TestFrictionSensorTwoXThresholdAndProseBlock(t *testing.T) {
	sensor := NewFrictionSensor()
	fp := "lint:prose-comment-in-prod-go"

	count, ticket, err := sensor.RecordFailure(fp, "l1-gate", "prose comment leaked")
	if err != nil {
		t.Fatalf("first RecordFailure failed: %v", err)
	}
	if count != 1 || ticket != nil {
		t.Fatalf("expected count=1 and nil ticket, got count=%d ticket=%+v", count, ticket)
	}
	if err := sensor.AllowProseRuleWorkaround(fp); err != nil {
		t.Fatalf("expected prose workaround allowed before 2x threshold, got %v", err)
	}

	count, ticket, err = sensor.RecordFailure(fp, "l1-gate", "prose comment leaked again")
	if err != nil {
		t.Fatalf("second RecordFailure failed: %v", err)
	}
	if count != 2 || ticket == nil {
		t.Fatalf("expected count=2 and non-nil ticket, got count=%d ticket=%+v", count, ticket)
	}
	if ticket.EnforcementTarget != "L1_GATE" || ticket.Fingerprint != fp || ticket.Occurrences != 2 {
		t.Fatalf("unexpected ticket payload: %+v", ticket)
	}

	if err := sensor.AllowProseRuleWorkaround(fp); !errors.Is(err, ErrProseWorkaroundBlocked) {
		t.Fatalf("expected ErrProseWorkaroundBlocked at >=2 occurrences, got %v", err)
	}

	var wg sync.WaitGroup
	for i := 0; i < 8; i++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			_, _, _ = sensor.RecordFailure(fp, "l1-gate", "concurrent recurrence")
			_ = sensor.AllowProseRuleWorkaround(fp)
		}()
	}
	wg.Wait()

	if sensor.Count(fp) != 10 {
		t.Fatalf("expected count=10, got %d", sensor.Count(fp))
	}
	if len(sensor.Tickets()) != 1 {
		t.Fatalf("expected 1 deduplicated ticket, got %d", len(sensor.Tickets()))
	}
}
