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
			Name:        "Local Socket (0600)",
			Mode:        daemon.ModeUDS,
			Channel:     spec.Channel,
			Address:     spec.UDSSocketPath,
			Description: "Channel-isolated local Unix socket",
		},
		{
			ID:          "local-http",
			Name:        fmt.Sprintf("Local HTTP (:%d)", spec.HTTPPort),
			Mode:        daemon.ModeHTTP,
			Channel:     spec.Channel,
			Address:     "http://" + spec.HTTPBindAddr,
			Description: "Loopback HTTP + SSE fallback",
		},
		{
			ID:          "relay-app",
			Name:        "Cloud Relay",
			Mode:        daemon.ModeRelay,
			Channel:     spec.Channel,
			Address:     spec.DefaultRelayOrigin,
			Description: "Encrypted remote hub",
		},
	}
}

// seedShowcaseSession populates deterministic offline preview fixtures completely isolated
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
		"+        return StopDecision::Continue(\"Emit structured card via animus_render_ui\");",
		"+    }",
		"+    StopDecision::Allow",
		" }",
	}, "\n")

	showcaseCard := &protocol.CardSchema{
		SchemaVersion: "1.0",
		Title:         protocol.Ptr("Workspace Overview & Verification"),
		Subtitle:      protocol.Ptr(fmt.Sprintf("%s · %s", s.spec.DisplayName, s.spec.HTTPBindAddr)),
		Blocks: []protocol.CardBlock{
			{
				Type:     protocol.BlockTypeSummary,
				Headline: "Native GPU Workbench Ready",
				Body:     "Channel-isolated desktop session with progressive reasoning disclosure, structured tool timelines, and guarded change review.",
				Severity: &sevSuccess,
				Badges:   []string{string(s.spec.Channel), "isolated"},
			},
			{
				Type: protocol.BlockTypeKpiRow,
				Items: []protocol.KpiItem{
					{Label: "Local Port", Value: fmt.Sprintf(":%d", s.spec.HTTPPort), Delta: protocol.Ptr("isolated"), Tone: protocol.KpiTonePositive},
					{Label: "Cache Hit", Value: "86.4%", Delta: protocol.Ptr("+4.2%"), Tone: protocol.KpiTonePositive},
					{Label: "Revert Rate", Value: "4.0%", Delta: protocol.Ptr("<=15%"), Tone: protocol.KpiToneNeutral},
					{Label: "Latency p99", Value: "14ms", Delta: protocol.Ptr("native"), Tone: protocol.KpiTonePositive},
				},
			},
			{
				Type:            protocol.BlockTypeCompareTable,
				Caption:         protocol.Ptr("Dual-Channel Physical Isolation"),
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
				Title:           "Enforce Stop Hook Structured Output Guard",
				Summary:         "Requires structured card emission when a final turn concludes without a tool call.",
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
					{NodeID: "n2", Label: "vet-check", Kind: protocol.DagNodeKindCode, State: protocol.DagNodeStateSucceeded, ReworkRound: 0},
					{NodeID: "n3", Label: "review-agent", Kind: protocol.DagNodeKindAgent, State: protocol.DagNodeStateRunning, ReworkRound: 1},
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
					{ID: "reconnect-daemon", Label: "Reconnect Local Service", Style: protocol.ActionStylePrimary},
					{ID: "trigger-rollover", Label: "Context Handoff", Style: protocol.ActionStyleSecondary},
					{ID: "inspect-field", Label: "Inspect Field", Style: protocol.ActionStyleGhost},
				},
			},
		},
	}

	sparkHTML := `<div style="display:flex;flex-direction:column;gap:8px;">
  <div style="display:flex;justify-content:space-between;align-items:center;">
    <strong style="font-size:13px;">Turn Latency Sparkline</strong>
    <span style="font-size:11px;opacity:0.75;">p99 14.2 ms</span>
  </div>
  <svg viewBox="0 0 360 72" style="width:100%;height:72px;">
    <polyline fill="none" stroke="#0891b2" stroke-width="2.5" points="4,56 52,44 104,48 156,28 208,32 260,18 312,24 356,14"/>
    <circle cx="356" cy="14" r="4" fill="#38bdf8"/>
  </svg>
  <button onclick="fetch('/_animus/action',{method:'POST',body:JSON.stringify({actionId:'refresh_metrics',cmd:'refresh_metrics'})})"
    style="align-self:flex-start;padding:5px 10px;border-radius:6px;border:1px solid #0891b2;background:#0891b2;color:#fff;cursor:pointer;font-size:12px;">
    Refresh Metrics
  </button>
</div>`
	widgetEntry, _ := s.widgetHost.Spawn("w-latency-sparkline", protocol.Tier2Widget{
		Kind:        protocol.Tier2KindHtmlWidget,
		Title:       "Turn Latency Sparkline",
		HTML:        sparkHTML,
		MaxHeightPx: protocol.Ptr(uint32(170)),
		Summary:     "Offline SVG latency sparkline rendered in isolated preview sandbox.",
	}, s.handleWidgetAction)

	artKindCard := protocol.UiArtifactKindCardSchema
	artKindHtml := protocol.UiArtifactKindHtmlWidget
	welcome := &SessionRecord{
		Key:       "sess-welcome",
		ID:        "sess-welcome",
		Title:     "Workspace Bootstrap",
		HostLabel: "local-" + string(s.spec.Channel),
		Branch:    "main",
		UpdatedAt: now.Format("15:04"),
		Status:    "completed",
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
				TurnID:    "sess-welcome:turn-1",
				Author:    "Animus",
				Timestamp: now.Format("15:04"),
				Thinking: &ThinkingBlock{
					TurnID:      "sess-welcome:turn-1",
					Summary:     "Verified channel isolation and native workspace readiness",
					FullText:    "Checked local channel profile, confirmed zero-CGO native GPU compositor, and validated offline preview fixtures.",
					DurationMs:  1240,
					ElapsedMs:   1240,
					FullTextLen: 118,
					Active:      false,
				},
				ToolGroups: []*ToolActivityGroupState{
					{
						GroupID:        "grp-bootstrap-01",
						TurnID:         "sess-welcome:turn-1",
						Status:         "completed",
						SemanticLabel:  "Read 1 file, ran 1 check",
						CompletedCount: 2,
						TotalCount:     2,
						DurationMs:     740,
						Steps: []protocol.ToolActivityStep{
							{
								StepID:     "step-boot-01",
								Category:   "read",
								Title:      "Inspect channel isolation spec",
								Target:     protocol.Ptr("desktop/internal/channel/channel.go"),
								Status:     "completed",
								DurationMs: 90,
							},
							{
								StepID:      "step-boot-02",
								Category:    "test",
								Title:       "Verify contract parity suite",
								Target:      protocol.Ptr("desktop/internal/protocol"),
								Status:      "completed",
								ExitCode:    protocol.Ptr(0),
								DiffSummary: protocol.Ptr("+4 -1"),
								DurationMs:  650,
							},
						},
					},
				},
				Markdown: fmt.Sprintf("### %s\n\nWorkspace initialized for the **%s** channel. Use **⌘K** for quick commands, **⌘,** for Settings, or **⌘⇧\\** to toggle the Context Studio.", s.spec.DisplayName, s.spec.Channel),
				Done:     true,
			},
			{
				ID:        "card-showcase",
				Kind:      TimelineCard,
				Author:    "Animus",
				Timestamp: now.Format("15:04"),
				ArtifactRef: &protocol.UiArtifactRef{
					UiArtifactID: "ui-card-showcase",
					Summary:      "Native structured workspace overview card",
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
					Summary:      "Offline SVG latency sparkline",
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
			Title:            "Stop Hook Structured Output Gate",
			Rationale:        "Ensures rich-card turns never finish with plain prose alone while preventing continuation loops.",
			TargetPath:       "crates/animus-hook/src/stop.rs",
			UnifiedDiff:      sampleDiff,
			Lane:             protocol.ApprovalLaneGuarded,
			Verdict:          protocol.VerdictAttributed,
			Experimental:     true,
			QuantifiedGoal:   "0% missed structured turns over 50 sessions",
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
		Name:        fmt.Sprintf("Animus Service (%s)", s.spec.Channel),
		Description: "Local multi-agent orchestration service",
		Version:     s.version,
		SupportedInterfaces: []protocol.AgentInterface{
			{URL: "http://" + s.spec.HTTPBindAddr + "/a2a", ProtocolBinding: "JSONRPC", ProtocolVersion: protocol.A2AWireVersion},
			{URL: s.spec.DefaultRelayOrigin + "/a2a/" + string(s.spec.Channel), ProtocolBinding: "HTTP+JSON", ProtocolVersion: protocol.A2AWireVersion},
		},
		Capabilities: protocol.AgentCapabilities{
			Streaming:         protocol.Ptr(true),
			ExtendedAgentCard: protocol.Ptr(true),
			Extensions: []protocol.AgentExtension{
				{URI: protocol.ExtGenUIV1, Description: protocol.Ptr("Structured Cards & Sandboxed Previews")},
				{URI: protocol.ExtGuardedApproval, Description: protocol.Ptr("Guarded Diff Approval")},
				{URI: protocol.ExtOpsControlV1, Description: protocol.Ptr("Channel-Isolated Operations")},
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
			Markdown:  fmt.Sprintf("Offline preview reply for `%s`. Start `%s` for live execution.", text, spec.DaemonBinaryName),
			Done:      true,
		}
	}
	sev := protocol.SeverityInfo
	replyCard := &protocol.CardSchema{
		SchemaVersion: "1.0",
		Title:         protocol.Ptr("Offline Preview Response"),
		Blocks: []protocol.CardBlock{
			{
				Type:     protocol.BlockTypeSummary,
				Headline: "Message Captured (Local Service Offline)",
				Body:     fmt.Sprintf("Captured message: %q. Start `%s` to run live responses.", text, spec.DaemonBinaryName),
				Severity: &sev,
				Badges:   []string{string(spec.Channel)},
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
		HandoffSummary: "Compacted working context and refreshed the prompt cache prefix cleanly.",
	}
}

func buildOfflineA2ATask(target string, taskCount int) *protocol.Task {
	return &protocol.Task{
		ID: fmt.Sprintf("task-%s-%d", target, taskCount+1),
		Status: protocol.TaskStatus{
			State: protocol.TaskStateSubmitted,
		},
	}
}
