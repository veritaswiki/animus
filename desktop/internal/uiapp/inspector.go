package uiapp

import (
	"crypto/sha256"
	"encoding/hex"
	"fmt"
	"math"
	"strings"
	"time"

	"github.com/egoist/mygo/plugins/terminal"
	"github.com/egoist/mygo/ui"
	"github.com/egoist/mygo/ui/editor"

	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

func (s *Studio) renderInspector(c *ui.Context) {
	t := c.Theme()
	ui.Column(c.Key("inspector-root")).
		Fill().
		Background(t.Surface).
		BorderWidth(0, 0, 0, 1).
		BorderColor(t.Border).
		Children(func() {
			ui.Row(c).
				FillWidth().
				Padding(8, 10).
				AlignItems(ui.Center).
				Justify(ui.SpaceBetween).
				BorderWidth(0, 0, 1, 0).
				BorderColor(t.Border).
				Children(func() {
					ui.Text(c, "Inspector").Bold().FontSize(13)
					ui.Badge(c, s.spec.BadgeText).Background(t.Accent.Alpha(0.16)).TextColor(t.Accent)
				})

			ui.Box(c).FillWidth().Padding(6, 8).BorderWidth(0, 0, 1, 0).BorderColor(t.Border).Children(func() {
				ui.Tabs(c.Key("inspector-tabs"), &s.inspectorTab,
					"Context & Meter",
					"Self-Evolution",
					"A2A Fleet",
					"Terminal",
				).FillWidth()
			})

			ui.Scroll(c.Key("inspector-scroll")).Grow(1).FillWidth().Padding(12).Gap(12).Children(func() {
				switch s.inspectorTab {
				case 0:
					s.renderContextMeterTab(c)
				case 1:
					s.renderEvolutionTab(c)
				case 2:
					s.renderA2AFleetTab(c)
				case 3:
					s.renderTerminalTab(c)
				}
			})
		})
}

func (s *Studio) renderContextMeterTab(c *ui.Context) {
	t := c.Theme()
	m := s.meter
	util := m.UtilizationRatio()
	cache := m.CacheHitRatio()

	utilCol := t.Success
	if util >= 0.85 {
		utilCol = t.Danger
	} else if util >= 0.65 {
		utilCol = t.Warning
	}

	// FreeHand [animus-meter] live telemetry card
	ui.Column(c.Key("meter-card")).
		FillWidth().
		Padding(12).
		Gap(8).
		Radius(8).
		Background(t.Background).
		Border(1, t.Border).
		Children(func() {
			ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Children(func() {
				ui.Text(c, "FreeHand Context Meter").Bold().FontSize(13)
				if m.RolloverRecommended {
					ui.Badge(c, "ROLLOVER ADVISED").Background(t.Warning.Alpha(0.2)).TextColor(t.Warning)
				} else {
					ui.Badge(c, "HEALTHY").Background(t.Success.Alpha(0.18)).TextColor(t.Success)
				}
			})

			ui.Box(c).FillWidth().Padding(8).Radius(6).Background(t.Surface).Border(1, t.Border).Children(func() {
				ui.Text(c, m.FormatMeterLine()).Font("monospace").FontSize(11).Selectable()
			})

			ui.Column(c).FillWidth().Gap(4).Children(func() {
				ui.Row(c).FillWidth().Justify(ui.SpaceBetween).Children(func() {
					ui.Text(c, "Context Window").FontSize(11.5).TextColor(t.TextMuted)
					ui.Textf(c, "%.1f%% (%d / %d)", util*100, m.InputTokens, m.ContextWindowTokens).FontSize(11.5).Bold()
				})
				ui.Progress(c.Key("ctx-progress"), min(max(util, 0), 1)).
					FillWidth().
					Height(8).
					TextColor(utilCol).
					Label("Context utilization")
			})

			ui.Column(c).FillWidth().Gap(4).Children(func() {
				ui.Row(c).FillWidth().Justify(ui.SpaceBetween).Children(func() {
					ui.Text(c, "KV Prompt Cache Hit").FontSize(11.5).TextColor(t.TextMuted)
					ui.Textf(c, "%.1f%% (%d cached)", cache*100, m.CacheReadTokens).FontSize(11.5).Bold()
				})
				ui.Progress(c.Key("cache-progress"), min(max(cache, 0), 1)).
					FillWidth().
					Height(8).
					TextColor(t.Accent).
					Label("KV cache hit ratio")
			})

			ui.Row(c).FillWidth().Gap(8).Children(func() {
				ui.Column(c).Grow(1).Padding(8).Radius(6).Background(t.Surface).Border(1, t.Border).Children(func() {
					ui.Text(c, "Turn").FontSize(10.5).TextColor(t.TextMuted)
					ui.Textf(c, "#%d", m.Turn).Bold().FontSize(14)
				})
				ui.Column(c).Grow(1).Padding(8).Radius(6).Background(t.Surface).Border(1, t.Border).Children(func() {
					ui.Text(c, "Output Tokens").FontSize(10.5).TextColor(t.TextMuted)
					ui.Textf(c, "%d", m.OutputTokens).Bold().FontSize(14)
				})
			})

			ui.PrimaryButton(c.Key("inspector-rollover-btn"), "Trigger Context Rollover").
				FillWidth().
				OnClick(func() {
					s.triggerContextRollover()
				})
		})

	// N-1 Rollback & Updater Status card
	rb := s.rollback
	ui.Column(c.Key("rollback-card")).
		FillWidth().
		Padding(12).
		Gap(6).
		Radius(8).
		Background(t.Background).
		Border(1, t.Border).
		Children(func() {
			ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Children(func() {
				ui.Text(c, "Channel Updater & N-1 Rollback").Bold().FontSize(12.5)
				if rb.RollbackReady {
					ui.Badge(c, "N-1 READY").Background(t.Success.Alpha(0.18)).TextColor(t.Success)
				} else {
					ui.Badge(c, "INITIAL").Background(t.Surface).TextColor(t.TextMuted)
				}
			})
			ui.Textf(c, "Feed: %s (%s*)", rb.Policy.GitHubRepo, rb.Policy.TagPrefix).Font("monospace").FontSize(11).TextColor(t.TextMuted)
			ui.Textf(c, "Bundle: %s", rb.Policy.BundleID).Font("monospace").FontSize(11).TextColor(t.TextMuted)
			if rb.LastGood != nil {
				prev := rb.LastGood.PreviousVersion
				if prev == "" {
					prev = "none"
				}
				ui.Textf(c, "last_good: v%s (prev: %s)", rb.LastGood.Version, prev).Font("monospace").FontSize(11)
			} else {
				ui.Text(c, "last_good.json: pending first write").Font("monospace").FontSize(11).TextColor(t.TextMuted)
			}
			ui.Textf(c, "Rollback cmd: %s", rb.RollbackCommand).Font("monospace").FontSize(10.5).TextColor(t.TextMuted).Selectable()
			ui.Row(c).Gap(6).Children(func() {
				ui.Button(c.Key("inspector-check-updates"), "Check Updates").OnClick(func() {
					s.checkUpdates()
				})
				ui.Button(c.Key("inspector-refresh-rollback"), "Refresh Status").OnClick(func() {
					s.refreshRollbackStatus()
				})
			})
		})
}

func (s *Studio) renderEvolutionTab(c *ui.Context) {
	t := c.Theme()

	// Aggregate revert rate meter
	avgRevert := s.aggregateRevertRate()
	revCol := t.Success
	if avgRevert > 0.15 {
		revCol = t.Danger
	} else if avgRevert > 0.08 {
		revCol = t.Warning
	}

	ui.Column(c.Key("evo-meter-card")).
		FillWidth().
		Padding(12).
		Gap(8).
		Radius(8).
		Background(t.Background).
		Border(1, t.Border).
		Children(func() {
			ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Children(func() {
				ui.Text(c, "Self-Evolution Telemetry").Bold().FontSize(13)
				ui.Badge(c, fmt.Sprintf("%d queued", len(s.proposals))).Background(t.Accent.Alpha(0.16)).TextColor(t.Accent)
			})
			ui.Row(c).FillWidth().Justify(ui.SpaceBetween).Children(func() {
				ui.Text(c, "Revert Rate (Prune Gate <= 15%)").FontSize(11.5).TextColor(t.TextMuted)
				ui.Textf(c, "%.1f%%", avgRevert*100).Bold().FontSize(12).TextColor(revCol)
			})
			ui.Progress(c.Key("revert-rate-bar"), min(max(avgRevert, 0), 1)).
				FillWidth().
				Height(8).
				TextColor(revCol).
				Label("Evolution revert rate")
		})

	if len(s.proposals) == 0 {
		ui.Text(c, "No Guarded self-evolution proposals pending.").FontSize(12).TextColor(t.TextMuted)
		return
	}

	// Proposal queue selector
	ui.Column(c.Key("evo-queue")).FillWidth().Gap(6).Children(func() {
		now := time.Now().UTC()
		for i := range s.proposals {
			prop := s.proposals[i]
			idx := i
			selected := i == s.selectedProposal
			borderCol := t.Border
			bgCol := t.Background
			if selected {
				borderCol = t.Accent
				bgCol = t.Accent.Alpha(0.08)
			}
			daysLeft := int(math.Ceil(prop.KillDate.Sub(now).Hours() / 24.0))
			killLabel := fmt.Sprintf("Kill Date: %dd", daysLeft)
			if daysLeft <= 0 {
				killLabel = "KILL DATE EXPIRED"
			}

			ui.ButtonBase(c.Key("evo-item-"+prop.ProposalID)).
				FillWidth().
				Padding(9, 10).
				Radius(8).
				Background(bgCol).
				Border(1, borderCol).
				OnClick(func() {
					s.selectedProposal = idx
				}).
				Children(func() {
					ui.Column(c).FillWidth().Gap(4).Children(func() {
						ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Gap(6).Children(func() {
							ui.Text(c, prop.Title).Bold().FontSize(12).SingleLine()
							ui.Badge(c, strings.ToUpper(string(prop.Component))).Background(t.Surface).TextColor(t.Text)
						})
						ui.Row(c).FillWidth().Gap(5).Wrap().Children(func() {
							lBg, lFg := laneColors(t, prop.Lane)
							vBg, vFg := verdictColors(t, prop.Verdict)
							ui.Badge(c, string(prop.Lane)).Background(lBg).TextColor(lFg)
							ui.Badge(c, string(prop.Verdict)).Background(vBg).TextColor(vFg)
							ui.Badge(c, killLabel).Background(t.Surface).TextColor(t.TextMuted)
						})
					})
				})
		}
	})

	// Selected proposal details + DiffView + Approve/Reject
	if s.selectedProposal < 0 || s.selectedProposal >= len(s.proposals) {
		s.selectedProposal = 0
	}
	prop := s.proposals[s.selectedProposal]
	verdict := s.cardState.ApprovalVerdict(prop.ProposalID)
	pruneWarn := prop.RequiresPrune(time.Now().UTC(), 0.15)
	diffSum := sha256.Sum256([]byte(prop.UnifiedDiff))
	diffSHA := "sha256:" + hex.EncodeToString(diffSum[:12])
	ds := s.cardState.diffState("evo-"+prop.ProposalID, prop.TargetPath, prop.UnifiedDiff)

	ui.Column(c.Key("evo-detail-"+prop.ProposalID)).
		FillWidth().
		Padding(12).
		Gap(8).
		Radius(8).
		Background(t.Background).
		Border(1, t.Border).
		Children(func() {
			ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Children(func() {
				ui.Text(c, prop.TargetPath).Font("monospace").FontSize(11.5).Bold()
				if pruneWarn {
					ui.Badge(c, "PRUNE DUE").Background(t.Danger.Alpha(0.18)).TextColor(t.Danger)
				}
			})
			ui.Text(c, prop.Rationale).FontSize(12).TextColor(t.Text)
			ui.Textf(c, "Goal: %s", prop.QuantifiedGoal).FontSize(11.5).TextColor(t.TextMuted)
			ui.Textf(c, "Kill Date: %s · Revert Rate: %.1f%%", prop.KillDate.Format("2006-01-02"), prop.RevertRate*100).
				Font("monospace").FontSize(11).TextColor(t.TextMuted)

			editor.DiffView(c.Key("evo-diff-"+prop.ProposalID), ds).FillWidth().Height(170).Radius(6).Border(1, t.Border)

			if verdict != "" {
				ui.Badge(c, "DECISION: "+strings.ToUpper(verdict)).Background(t.Accent.Alpha(0.16)).TextColor(t.Accent)
			}

			disabled := verdict == "approved" || verdict == "rejected" || prop.Lane == protocol.ApprovalLaneClosed
			pid := prop.ProposalID
			ui.Row(c).FillWidth().Gap(8).Children(func() {
				ui.Button(c.Key("evo-reject-"+pid), "Reject").
					Grow(1).
					Disabled(disabled).
					OnClick(func() {
						s.submitApproval(pid, "reject:"+pid, "reject", diffSHA)
					})
				ui.PrimaryButton(c.Key("evo-approve-"+pid), "Approve Evolution").
					Grow(1).
					Disabled(disabled).
					OnClick(func() {
						s.submitApproval(pid, "approve:"+pid, "approve", diffSHA)
					})
			})
		})
}

func (s *Studio) renderA2AFleetTab(c *ui.Context) {
	t := c.Theme()

	// Relay connection block (app.animus.wiki)
	ui.Column(c.Key("a2a-relay-card")).
		FillWidth().
		Padding(12).
		Gap(8).
		Radius(8).
		Background(t.Background).
		Border(1, t.Border).
		Children(func() {
			ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Children(func() {
				ui.Text(c, "app.animus.wiki A2A Relay").Bold().FontSize(13)
				ui.Badge(c, "A2A v1.0.1").Background(t.Accent.Alpha(0.16)).TextColor(t.Accent)
			})
			ui.TextInput(c.Key("relay-url-input"), &s.relayURL).
				FillWidth().
				Placeholder("https://app.animus.wiki")
			ui.TextInput(c.Key("relay-token-input"), &s.relayToken).
				FillWidth().
				Password().
				Placeholder("Optional Bearer / CF Access Token")
			ui.Row(c).FillWidth().Gap(6).Children(func() {
				ui.PrimaryButton(c.Key("relay-connect-btn"), "Connect Relay").
					Grow(1).
					OnClick(func() {
						s.connectRelay()
					})
				ui.Button(c.Key("relay-fetch-card-btn"), "Fetch AgentCard").
					Grow(1).
					OnClick(func() {
						s.fetchActiveAgentCard()
					})
			})
		})

	// Connected Harness AgentCard Inspector
	ui.Column(c.Key("a2a-card-inspector")).
		FillWidth().
		Padding(12).
		Gap(6).
		Radius(8).
		Background(t.Background).
		Border(1, t.Border).
		Children(func() {
			ui.Text(c, "Harness Agent Card").Bold().FontSize(12.5)
			if s.activeAgentCard == nil {
				ui.Text(c, "No AgentCard loaded yet.").FontSize(12).TextColor(t.TextMuted)
			} else {
				card := s.activeAgentCard
				ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Children(func() {
					ui.Text(c, card.Name).Bold().FontSize(12.5)
					ui.Badge(c, "v"+card.Version).Background(t.Surface).TextColor(t.TextMuted)
				})
				ui.Text(c, card.Description).FontSize(11.5).TextColor(t.TextMuted)
				for i, iface := range card.SupportedInterfaces {
					ui.Textf(c.Key(fmt.Sprintf("iface-%d", i)), "%s · v%s · %s", iface.ProtocolBinding, iface.ProtocolVersion, iface.URL).
						Font("monospace").FontSize(10.5).TextColor(t.Accent)
				}
				if len(card.Capabilities.Extensions) > 0 {
					ui.Row(c).FillWidth().Gap(4).Wrap().Children(func() {
						for i, ext := range card.Capabilities.Extensions {
							short := ext.URI
							if idx := strings.LastIndex(short, "/extensions/"); idx >= 0 {
								short = short[idx+len("/extensions/"):]
							}
							ui.Badge(c.Key(fmt.Sprintf("ext-%d", i)), short).
								Background(t.Success.Alpha(0.14)).
								TextColor(t.Success)
						}
					})
				}
			}
		})

	// Cross-Harness A2A Task Dispatch Form
	ui.Column(c.Key("a2a-dispatch-card")).
		FillWidth().
		Padding(12).
		Gap(8).
		Radius(8).
		Background(t.Background).
		Border(1, t.Border).
		Children(func() {
			ui.Text(c, "Cross-Harness A2A Dispatch").Bold().FontSize(12.5)
			ui.Select(c.Key("a2a-target-select"), &s.a2aTarget, s.fleetPeerIDs).FillWidth()
			ui.TextInput(c.Key("a2a-prompt-input"), &s.a2aPrompt).
				FillWidth().
				Placeholder("Dispatch A2A task (e.g. run smoke gate on dev-ctyun)...")
			ui.PrimaryButton(c.Key("a2a-send-btn"), "Send A2A Task").
				FillWidth().
				OnClick(func() {
					s.dispatchA2ATask()
				})
			if len(s.a2aTasks) > 0 {
				ui.Divider(c)
				for i := len(s.a2aTasks) - 1; i >= 0 && i >= len(s.a2aTasks)-4; i-- {
					tk := s.a2aTasks[i]
					ui.Row(c.Key("a2a-tk-"+tk.ID)).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Gap(6).Children(func() {
						ui.Text(c, tk.ID).Font("monospace").FontSize(11)
						ui.Badge(c, string(tk.Status.State)).Background(t.Accent.Alpha(0.16)).TextColor(t.Accent)
					})
				}
			}
		})
}

func (s *Studio) renderTerminalTab(c *ui.Context) {
	t := c.Theme()

	ui.Column(c.Key("terminal-card")).
		FillWidth().
		Padding(12).
		Gap(8).
		Radius(8).
		Background(t.Background).
		Border(1, t.Border).
		Children(func() {
			ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Children(func() {
				ui.Text(c, "Ghostty VT Terminal").Bold().FontSize(13)
				if s.term != nil {
					ui.Badge(c, "LIVE PTY").Background(t.Success.Alpha(0.18)).TextColor(t.Success)
				} else {
					ui.Badge(c, "STANDBY").Background(t.Surface).TextColor(t.TextMuted)
				}
			})

			ui.Row(c).FillWidth().Gap(6).Children(func() {
				if s.term == nil {
					ui.PrimaryButton(c.Key("term-start-btn"), "Start Terminal").
						Grow(1).
						OnClick(func() {
							s.toggleTerminal()
						})
				} else {
					ui.Button(c.Key("term-stop-btn"), "Close Terminal").
						Grow(1).
						OnClick(func() {
							s.toggleTerminal()
						})
					ui.Button(c.Key("term-clear-btn"), "Clear").
						OnClick(func() {
							if s.term != nil {
								s.term.ClearScreen()
							}
						})
				}
			})

			if s.termStatus != "" {
				ui.Text(c, s.termStatus).Font("monospace").FontSize(11).TextColor(t.TextMuted)
			}

			if s.term != nil {
				terminal.View(c.Key("ghostty-vt"), s.term).
					FillWidth().
					Height(340).
					Radius(6).
					Border(1, t.Border)
			} else {
				ui.Column(c).FillWidth().Padding(14).Gap(4).Radius(6).Background(t.Surface).Border(1, t.Border).Children(func() {
					ui.Text(c, "Zero-CGO libghostty-vt terminal panel").Bold().FontSize(12)
					ui.Text(c, "Click Start Terminal to spawn a channel-isolated local PTY or attach to animus-daemon logs.").
						FontSize(11.5).TextColor(t.TextMuted)
				})
			}
		})
}
