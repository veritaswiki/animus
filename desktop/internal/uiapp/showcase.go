package uiapp

import (
	"fmt"
	"strings"
	"time"

	"github.com/veritaswiki/animus/desktop/internal/channel"
	"github.com/veritaswiki/animus/desktop/internal/daemon"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

// defaultFleetTargets returns the standard channel-isolated local + relay target descriptors.
func defaultFleetTargets(spec channel.Spec) []daemon.Target {
	return []daemon.Target{
		{
			ID:          "local-uds",
			Name:        "Local Daemon (0600 UDS)",
			Mode:        daemon.ModeUDS,
			Channel:     spec.Channel,
			Address:     spec.UDSSocketPath,
			Description: "Zero-network channel-isolated Unix socket",
		},
		{
			ID:          "local-http",
			Name:        fmt.Sprintf("Local HTTP+SSE (:%d)", spec.HTTPPort),
			Mode:        daemon.ModeHTTP,
			Channel:     spec.Channel,
			Address:     "http://" + spec.HTTPBindAddr,
			Description: "Loopback HTTP/2 + SSE fallback",
		},
		{
			ID:          "relay-app",
			Name:        "app.animus.wiki A2A Relay",
			Mode:        daemon.ModeRelay,
			Channel:     spec.Channel,
			Address:     spec.DefaultRelayOrigin,
			Description: "Cloudflare Durable Objects A2A v1.0.1 hub",
		},
	}
}

// seedShowcaseSession populates deterministic offline demo fixtures completely isolated
// from the production connection/event state machine.
func (s *Studio) seedShowcaseSession() {
	now := time.Now().UTC()
	sevSuccess := protocol.SeveritySuccess
	sampleDiff := strings.Join([]string{
		"--- a/crates/animus-hook/src/stop.rs",
		"+++ b/crates/animus-hook/src/stop.rs",
		"@@ -14,5 +14,8 @@ pub fn evaluate_stop(ctx: &StopInput) -> StopDecision {",
		"     if ctx.continuation_active {",
		"         return StopDecision::Allow;",
		"     }",
		"-    StopDecision::Allow",
		"+    if ctx.genui_mode != GenUiMode::Plain && !ctx.ui_emitted {",
		"+        return StopDecision::Continue(\"Emit Tier 1 CardSchema via animus_render_ui\");",
		"+    }",
		"+    StopDecision::Allow",
		" }",
	}, "\n")

	showcaseCard := &protocol.CardSchema{
		SchemaVersion: "1.0",
		Title:         protocol.Ptr("Animus Studio · Always-On Generative UI"),
		Subtitle:      protocol.Ptr(fmt.Sprintf("Channel %s (%s) · Native GPU Tier 1 Showcase", s.spec.Channel, s.spec.MacOSBundleID)),
		Blocks: []protocol.CardBlock{
			{
				Type:     protocol.BlockTypeSummary,
				Headline: "Dual-Channel Native GPU Shell Ready",
				Body:     "Zero-CGO MyGo v0.9.1 UI bound exclusively to this channel's isolated profile, UDS socket, and release tag prefix.",
				Severity: &sevSuccess,
				Badges:   []string{string(s.spec.Channel), s.spec.MacOSBundleID, "strict_genui"},
			},
			{
				Type: protocol.BlockTypeKpiRow,
				Items: []protocol.KpiItem{
					{Label: "Channel Port", Value: fmt.Sprintf(":%d", s.spec.HTTPPort), Delta: protocol.Ptr("isolated"), Tone: protocol.KpiTonePositive},
					{Label: "KV Cache Hit", Value: "86.4%", Delta: protocol.Ptr("+4.2%"), Tone: protocol.KpiTonePositive},
					{Label: "Revert Rate", Value: "4.0%", Delta: protocol.Ptr("<=15% gate"), Tone: protocol.KpiToneNeutral},
					{Label: "Tier 1 Budget", Value: "142 tok", Delta: protocol.Ptr("native GPU"), Tone: protocol.KpiTonePositive},
				},
			},
			{
				Type:            protocol.BlockTypeCompareTable,
				Caption:         protocol.Ptr("Hard Dual-Channel Isolation Matrix"),
				Columns:         []string{"Dimension", "Dev Channel", "Stable Channel"},
				HighlightColumn: protocol.Ptr(1),
				Rows: [][]string{
					{"Profile Dir", "~/.animus-dev", "~/.animus"},
					{"Loopback Port", "127.0.0.1:17421", "127.0.0.1:17420"},
					{"Bundle ID", "wiki.veritas.animus.dev", "wiki.veritas.animus"},
					{"Release Prefix", "dev-v*", "v*"},
				},
			},
			{
				Type:            protocol.BlockTypeDiffApproval,
				ProposalID:      "evo-stop-001",
				Title:           "Enforce Stop Hook GenUI Continuation Guard",
				Summary:         "Requires Tier 1 CardSchema emission in strict_genui mode when terminationReason == NO_TOOL_CALL.",
				Lane:            protocol.ApprovalLaneGuarded,
				ApproveActionID: "approve:evo-stop-001",
				RejectActionID:  "reject:evo-stop-001",
				Files: []protocol.DiffFileSummary{
					{
						Path:      "crates/animus-hook/src/stop.rs",
						Additions: 4,
						Deletions: 1,
						Preview:   protocol.Ptr(sampleDiff),
					},
				},
			},
			{
				Type:               protocol.BlockTypeDagStatus,
				DagID:              "dag-release-01",
				ActiveReworkRounds: 0,
				Nodes: []protocol.DagNodeView{
					{NodeID: "n1", Label: "privacy-gate", Kind: protocol.DagNodeKindCode, State: protocol.DagNodeStateSucceeded, ReworkRound: 0},
					{NodeID: "n2", Label: "mygo-vet-check", Kind: protocol.DagNodeKindCode, State: protocol.DagNodeStateSucceeded, ReworkRound: 0},
					{NodeID: "n3", Label: "acp-review", Kind: protocol.DagNodeKindAgent, State: protocol.DagNodeStateRunning, ReworkRound: 1},
				},
			},
			{
				Type:     protocol.BlockTypeCodeBlock,
				Language: protocol.Ptr("go"),
				Filename: protocol.Ptr("internal/channel/isolation.go"),
				Code:     fmt.Sprintf("// Active channel spec\nconst BundleID = %q\nconst HTTPBind = %q\n", s.spec.MacOSBundleID, s.spec.HTTPBindAddr),
				MaxLines: protocol.Ptr(6),
			},
			{
				Type: protocol.BlockTypeActionBar,
				Actions: []protocol.ActionButton{
					{ID: "reconnect-daemon", Label: "Probe Local UDS", Style: protocol.ActionStylePrimary},
					{ID: "trigger-rollover", Label: "Context Rollover", Style: protocol.ActionStyleSecondary},
					{ID: "inspect-fleet", Label: "Open A2A Fleet", Style: protocol.ActionStyleGhost},
				},
			},
		},
	}

	sparkHTML := `<div style="display:flex;flex-direction:column;gap:8px;">
  <div style="display:flex;justify-content:space-between;align-items:center;">
    <strong style="font-size:13px;">ACP Turn Latency Sparkline (Offline SVG)</strong>
    <span style="font-size:11px;opacity:0.75;">p99 14.2 ms · Untrusted Sandbox</span>
  </div>
  <svg viewBox="0 0 360 72" style="width:100%;height:72px;">
    <polyline fill="none" stroke="#0891b2" stroke-width="2.5" points="4,56 52,44 104,48 156,28 208,32 260,18 312,24 356,14"/>
    <circle cx="356" cy="14" r="4" fill="#38bdf8"/>
  </svg>
  <button onclick="fetch('/_animus/action',{method:'POST',body:JSON.stringify({actionId:'refresh_metrics',cmd:'refresh_metrics'})})"
    style="align-self:flex-start;padding:5px 10px;border-radius:6px;border:1px solid #0891b2;background:#0891b2;color:#fff;cursor:pointer;font-size:12px;">
    Emit Action to Host
  </button>
</div>`
	widgetEntry, _ := s.widgetHost.Spawn("w-latency-sparkline", protocol.Tier2Widget{
		Kind:        protocol.Tier2KindHtmlWidget,
		Title:       "Tier 2 Sandbox · Turn Latency Sparkline",
		HTML:        sparkHTML,
		MaxHeightPx: protocol.Ptr(uint32(170)),
		Summary:     "Offline SVG latency sparkline rendered in PageOptions{Untrusted: true}",
	}, s.handleWidgetAction)

	artKindCard := protocol.UiArtifactKindCardSchema
	artKindHtml := protocol.UiArtifactKindHtmlWidget
	welcome := &SessionRecord{
		Key:       "sess-welcome",
		ID:        "sess-welcome",
		Title:     "Workspace Bootstrap & GenUI",
		GenUiMode: protocol.GenUiModeStrict,
		Meter: protocol.ContextMeter{
			SessionID:           "sess-welcome",
			Turn:                4,
			InputTokens:         148_200,
			OutputTokens:        6_420,
			CacheReadTokens:     128_040,
			ContextWindowTokens: 1_000_000,
			RolloverRecommended: false,
		},
		Items: []*TimelineItem{
			{
				ID:        "msg-intro",
				Kind:      TimelineMarkdown,
				Author:    "Animus",
				Timestamp: now.Format("15:04"),
				Markdown:  fmt.Sprintf("### Welcome to **%s** (`%s`)\n\nConnected to native GPU compositor (`package ui`, `CGO_ENABLED=0`). Every turn emits declarative **Tier 1 `CardSchema`** cards natively and isolates bespoke **Tier 2 widgets** inside `ui.WebView(Untrusted)` over `widget://<id>/`.", s.spec.DisplayName, s.spec.Channel),
				Done:      true,
			},
			{
				ID:        "card-showcase",
				Kind:      TimelineCard,
				Author:    "Animus",
				Timestamp: now.Format("15:04"),
				ArtifactRef: &protocol.UiArtifactRef{
					UiArtifactID: "ui-card-showcase",
					Summary:      "All 7 Tier 1 native CardBlock primitives",
					Kind:         &artKindCard,
				},
				Card: showcaseCard,
				Done: true,
			},
			{
				ID:        "widget-showcase",
				Kind:      TimelineWidget,
				Author:    "Animus",
				Timestamp: now.Format("15:04"),
				ArtifactRef: &protocol.UiArtifactRef{
					UiArtifactID: "w-latency-sparkline",
					Summary:      "Offline SVG latency sparkline (HTML never stored in trajectory)",
					Kind:         &artKindHtml,
				},
				WidgetEntry: widgetEntry,
				Done:        true,
			},
		},
	}
	s.sessions = []*SessionRecord{welcome}

	s.proposals = []protocol.EvolutionProposal{
		{
			ProposalID:       "evo-stop-001",
			Component:        protocol.GeneC8,
			Title:            "Stop Hook GenUI Gate",
			Rationale:        "Ensures strict_genui turns never finish with plain prose alone while respecting continuationActive to prevent loops.",
			TargetPath:       "crates/animus-hook/src/stop.rs",
			UnifiedDiff:      sampleDiff,
			Lane:             protocol.ApprovalLaneGuarded,
			Verdict:          protocol.VerdictAttributed,
			Experimental:     true,
			QuantifiedGoal:   "0% missed Tier 1 card turns over 50 sessions",
			KillDate:         now.Add(14 * 24 * time.Hour),
			RevertRate:       0.04,
			ParentCASHash:    "sha256:9f2a10c4",
			CandidateCASHash: protocol.Ptr("sha256:c81e44b9"),
			CreatedAt:        now,
		},
	}
	s.cardState.SetApprovalMeta("evo-stop-001", ApprovalMeta{
		ApprovalID: "evo-stop-001",
		FullDiff:   sampleDiff,
	})

	s.activeAgentCard = &protocol.AgentCard{
		Name:        fmt.Sprintf("Animus Harness (%s)", s.spec.Channel),
		Description: "Self-evolving Antigravity ACP + Always-On Generative UI Harness",
		Version:     s.version,
		SupportedInterfaces: []protocol.AgentInterface{
			{URL: "http://" + s.spec.HTTPBindAddr + "/a2a", ProtocolBinding: "JSONRPC", ProtocolVersion: protocol.A2AWireVersion},
			{URL: s.spec.DefaultRelayOrigin + "/a2a/" + string(s.spec.Channel), ProtocolBinding: "HTTP+JSON", ProtocolVersion: protocol.A2AWireVersion},
		},
		Capabilities: protocol.AgentCapabilities{
			Streaming:         protocol.Ptr(true),
			ExtendedAgentCard: protocol.Ptr(true),
			Extensions: []protocol.AgentExtension{
				{URI: protocol.ExtGenUIV1, Description: protocol.Ptr("Tier 1/2 Always-On GenUI")},
				{URI: protocol.ExtGuardedApproval, Description: protocol.Ptr("HITL Diff Approval")},
				{URI: protocol.ExtOpsControlV1, Description: protocol.Ptr("Channel-Isolated Ops Control")},
			},
		},
		DefaultInputModes:  []string{"text/plain", "application/json"},
		DefaultOutputModes: []string{"text/plain", protocol.MediaTypeCard},
	}

	s.seedV02ShowcaseFixtures(now)
	s.seedV03NoemaShowcaseFixtures(now)
}

func buildOfflineEchoItem(spec channel.Spec, mode protocol.GenUiMode, text, nowLabel string) *TimelineItem {
	if mode == protocol.GenUiModePlain {
		return &TimelineItem{
			ID:        fmt.Sprintf("reply-%d", time.Now().UnixNano()),
			Kind:      TimelineMarkdown,
			Author:    "Animus",
			Timestamp: nowLabel,
			Markdown:  fmt.Sprintf("Offline plain response for `%s`. Start `%s` to enable live ACP execution.", text, spec.DaemonBinaryName),
			Done:      true,
		}
	}
	sev := protocol.SeverityInfo
	replyCard := &protocol.CardSchema{
		SchemaVersion: "1.0",
		Title:         protocol.Ptr("Offline Echo Card"),
		Blocks: []protocol.CardBlock{
			{
				Type:     protocol.BlockTypeSummary,
				Headline: "Prompt Queued (Local Daemon Offline)",
				Body:     fmt.Sprintf("Captured prompt in `%s` mode: %q. Start `%s` to stream live Antigravity ACP responses.", mode, text, spec.DaemonBinaryName),
				Severity: &sev,
				Badges:   []string{string(spec.Channel), string(mode)},
			},
		},
	}
	return &TimelineItem{
		ID:        fmt.Sprintf("reply-card-%d", time.Now().UnixNano()),
		Kind:      TimelineCard,
		Author:    "Animus",
		Timestamp: nowLabel,
		Card:      replyCard,
		Done:      true,
	}
}

func buildOfflineRolloverEvent(oldID string, sessionCount int) protocol.DaemonStreamEvent {
	return protocol.DaemonStreamEvent{
		Event:          protocol.EventSessionRollover,
		OldSessionID:   oldID,
		NewSessionID:   fmt.Sprintf("sess-r%d", sessionCount+1),
		HandoffSummary: "Compacted working_context.md and reset KV prompt prefix cleanly.",
	}
}

func buildOfflineA2ATask(target string, taskCount int) *protocol.Task {
	return &protocol.Task{
		ID: fmt.Sprintf("a2a-%s-%d", target, taskCount+1),
		Status: protocol.TaskStatus{
			State: protocol.TaskStateSubmitted,
		},
	}
}
