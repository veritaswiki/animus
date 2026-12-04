package uiapp

import (
	"fmt"
	"strings"

	"github.com/egoist/mygo/ui"
)

// renderInspector renders the collapsible 6-tab right inspector:
// Context & Meter | NOEMA Field | AI Memory | Self-Evolution & Self-PR | A2A Fleet | Terminal.
// Pure view function: zero goroutines or network I/O.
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
				Padding(SpaceMD, SpaceLG).
				AlignItems(ui.Center).
				Justify(ui.SpaceBetween).
				BorderWidth(0, 0, 1, 0).
				BorderColor(t.Border).
				Children(func() {
					ui.Text(c, "Inspector").Bold().FontSize(FontSubhead)
					renderChannelBadge(c, "insp-ch-badge", s.spec)
				})

			ui.Row(c.Key("inspector-tabs")).
				FillWidth().
				Padding(SpaceSM, SpaceMD).
				Gap(SpaceXS).
				AlignItems(ui.Center).
				BorderWidth(0, 0, 1, 0).
				BorderColor(t.Border).
				Wrap().
				Children(func() {
					tabs := []struct {
						idx   int
						label string
					}{
						{InspectorTabContext, "Context"},
						{InspectorTabNoema, "NOEMA"},
						{InspectorTabMemory, "AI Memory"},
						{InspectorTabEvolution, "Self-Evolution"},
						{InspectorTabFleet, "A2A Fleet"},
						{InspectorTabTerminal, "Terminal"},
					}
					for _, tab := range tabs {
						tabIdx := tab.idx
						active := s.inspectorTab == tabIdx
						bg := ui.Transparent
						border := ui.Transparent
						fg := t.TextMuted
						if active {
							bg = t.Accent.Alpha(AlphaTint)
							border = t.Accent.Alpha(AlphaBorder)
							fg = t.Accent
						}
						ui.ButtonBase(c.Key(fmt.Sprintf("insp-tab-%d", tabIdx))).
							Padding(SpaceXS, SpaceMD).
							Radius(RadiusSM).
							Background(bg).
							Border(1, border).
							OnClick(func() {
								s.inspectorTab = tabIdx
							}).
							Children(func() {
								el := ui.Text(c, tab.label).FontSize(FontCaption).TextColor(fg).SingleLine()
								if active {
									el.Bold()
								}
							})
					}
				})

			ui.Scroll(c.Key("inspector-scroll")).Grow(1).FillWidth().Padding(SpaceLG).Gap(SpaceLG).Children(func() {
				switch s.inspectorTab {
				case InspectorTabContext:
					s.renderContextMeterTab(c)
				case InspectorTabNoema:
					s.renderNoemaTab(c)
				case InspectorTabMemory:
					s.renderMemoryTab(c)
				case InspectorTabEvolution:
					s.renderEvolutionTab(c)
				case InspectorTabFleet:
					s.renderA2AFleetTab(c)
				case InspectorTabTerminal:
					s.renderTerminalTab(c)
				}
			})
		})
}

func (s *Studio) renderContextMeterTab(c *ui.Context) {
	t := c.Theme()
	m := *s.activeMeter()
	util := m.UtilizationRatio()
	cache := m.CacheHitRatio()

	utilCol := t.Success
	if util >= 0.85 {
		utilCol = t.Danger
	} else if util >= 0.65 {
		utilCol = t.Warning
	}

	// FreeHand [animus-meter] per-session live telemetry card
	renderCard(c, "meter-card", cardOpts{Padding: SpaceLG, Gap: SpaceMD}, func() {
		ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Children(func() {
			ui.Text(c, "FreeHand Context Meter").Bold().FontSize(FontSubhead)
			if m.RolloverRecommended {
				renderBadge(c, "", "ROLLOVER ADVISED", ToneWarning)
			} else {
				renderBadge(c, "", "HEALTHY", ToneSuccess)
			}
		})

		ui.Box(c).FillWidth().Padding(SpaceMD).Radius(RadiusSM).Background(t.Surface).Border(1, t.Border).Children(func() {
			ui.Text(c, m.FormatMeterLine()).Font("monospace").FontSize(FontCaption).Selectable()
		})

		ui.Column(c).FillWidth().Gap(SpaceXS).Children(func() {
			ui.Row(c).FillWidth().Justify(ui.SpaceBetween).Children(func() {
				ui.Text(c, "Context Window").FontSize(FontCaption).TextColor(t.TextMuted)
				ui.Textf(c, "%.1f%% (%d / %d)", util*100, m.InputTokens, m.ContextWindowTokens).FontSize(FontCaption).Bold()
			})
			ui.Progress(c.Key("ctx-progress"), min(max(util, 0), 1)).
				FillWidth().
				Height(SpaceMD).
				TextColor(utilCol).
				Label("Context utilization")
		})

		ui.Column(c).FillWidth().Gap(SpaceXS).Children(func() {
			ui.Row(c).FillWidth().Justify(ui.SpaceBetween).Children(func() {
				ui.Text(c, "KV Prompt Cache Hit").FontSize(FontCaption).TextColor(t.TextMuted)
				ui.Textf(c, "%.1f%% (%d cached)", cache*100, m.CacheReadTokens).FontSize(FontCaption).Bold()
			})
			ui.Progress(c.Key("cache-progress"), min(max(cache, 0), 1)).
				FillWidth().
				Height(SpaceMD).
				TextColor(t.Accent).
				Label("KV cache hit ratio")
		})

		ui.Row(c).FillWidth().Gap(SpaceMD).Children(func() {
			ui.Column(c).Grow(1).Padding(SpaceMD).Radius(RadiusSM).Background(t.Surface).Border(1, t.Border).Children(func() {
				ui.Text(c, "Turn").FontSize(FontMicro).TextColor(t.TextMuted)
				ui.Textf(c, "#%d", m.Turn).Bold().FontSize(FontTitle)
			})
			ui.Column(c).Grow(1).Padding(SpaceMD).Radius(RadiusSM).Background(t.Surface).Border(1, t.Border).Children(func() {
				ui.Text(c, "Output Tokens").FontSize(FontMicro).TextColor(t.TextMuted)
				ui.Textf(c, "%d", m.OutputTokens).Bold().FontSize(FontTitle)
			})
		})

		ui.PrimaryButton(c.Key("inspector-rollover-btn"), "Trigger Context Rollover").
			FillWidth().
			OnClick(func() {
				s.triggerContextRollover()
			})
	})

	// Live Daemon Ops Status Card (when connected)
	if ops := s.opsStatus; ops != nil {
		renderCard(c, "ops-status-card", cardOpts{Padding: SpaceLG, Gap: SpaceSM}, func() {
			ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Children(func() {
				ui.Text(c, "Daemon Ops Status").Bold().FontSize(FontSubhead)
				if ops.RelayConnected {
					renderBadge(c, "", "RELAY ONLINE", ToneSuccess)
				} else {
					renderBadge(c, "", "LOCAL ONLY", ToneMuted)
				}
			})
			ui.Textf(c, "ACP Pool: %d ready · Sessions: %d · Backups: %d",
				ops.AcpPoolReady, ops.ActiveSessions, len(ops.RollbackBackups)).
				Font("monospace").FontSize(FontCaption).TextColor(t.TextMuted)
			ui.Textf(c, "Version: %s · Uptime: %ds", ops.DaemonVersion, ops.UptimeSecs).
				Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted)
		})
	}

	// N-1 Rollback & Updater Status card (Route A DEC-01)
	rb := s.rollback
	renderCard(c, "rollback-card", cardOpts{Padding: SpaceLG, Gap: SpaceSM}, func() {
		ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Children(func() {
			ui.Text(c, "Channel Updater & N-1 Rollback").Bold().FontSize(FontSubhead)
			if rb.RollbackReady {
				renderBadge(c, "", "N-1 READY", ToneSuccess)
			} else {
				renderBadge(c, "", "INITIAL", ToneMuted)
			}
		})
		ui.Textf(c, "Feed: %s (%s*)", rb.Policy.GitHubRepo, rb.Policy.TagPrefix).Font("monospace").FontSize(FontCaption).TextColor(t.TextMuted)
		ui.Textf(c, "Bundle: %s", rb.Policy.BundleID).Font("monospace").FontSize(FontCaption).TextColor(t.TextMuted)
		if rb.LastGood != nil {
			prev := rb.LastGood.PreviousVersion
			if prev == "" {
				prev = "none"
			}
			ui.Textf(c, "last_good: v%s (prev: %s)", rb.LastGood.Version, prev).Font("monospace").FontSize(FontCaption)
		} else {
			ui.Text(c, "last_good.json: pending first write").Font("monospace").FontSize(FontCaption).TextColor(t.TextMuted)
		}
		ui.Textf(c, "Rollback cmd: %s", rb.RollbackCommand).Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted).Selectable()
		ui.Row(c).Gap(SpaceSM).Children(func() {
			ui.Button(c.Key("inspector-check-updates"), "Check Updates").OnClick(func() {
				s.checkUpdates()
			})
			ui.Button(c.Key("inspector-refresh-rollback"), "Refresh Status").OnClick(func() {
				s.refreshRollbackStatus()
			})
		})
	})
}

func (s *Studio) renderA2AFleetTab(c *ui.Context) {
	t := c.Theme()

	renderCard(c, "a2a-relay-card", cardOpts{Padding: SpaceLG, Gap: SpaceMD}, func() {
		ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Children(func() {
			ui.Text(c, "app.animus.wiki A2A Relay").Bold().FontSize(FontSubhead)
			renderBadge(c, "", "A2A v1.0.1", ToneAccent)
		})
		ui.TextInput(c.Key("relay-url-input"), &s.relayURL).
			FillWidth().
			Placeholder("https://app.animus.wiki")
		ui.TextInput(c.Key("relay-token-input"), &s.relayToken).
			FillWidth().
			Password().
			Placeholder("Optional Bearer / CF Access Token")
		ui.Row(c).FillWidth().Gap(SpaceSM).Children(func() {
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

	renderCard(c, "a2a-card-inspector", cardOpts{Padding: SpaceLG, Gap: SpaceSM}, func() {
		ui.Text(c, "Harness Agent Card").Bold().FontSize(FontSubhead)
		if s.activeAgentCard == nil {
			renderEmptyState(c, "a2a-card-empty", "No AgentCard Loaded", "Connect to a local daemon or A2A Relay and click Fetch AgentCard.")
		} else {
			card := s.activeAgentCard
			ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Children(func() {
				ui.Text(c, card.Name).Bold().FontSize(FontBody)
				renderBadge(c, "", "v"+card.Version, ToneMuted)
			})
			ui.Text(c, card.Description).FontSize(FontCaption).TextColor(t.TextMuted)
			for i, iface := range card.SupportedInterfaces {
				ui.Textf(c.Key(fmt.Sprintf("iface-%d", i)), "%s · v%s · %s", iface.ProtocolBinding, iface.ProtocolVersion, iface.URL).
					Font("monospace").FontSize(FontMicro).TextColor(t.Accent)
			}
			if len(card.Capabilities.Extensions) > 0 {
				ui.Row(c).FillWidth().Gap(SpaceXS).Wrap().Children(func() {
					for i, ext := range card.Capabilities.Extensions {
						short := ext.URI
						if idx := strings.LastIndex(short, "/extensions/"); idx >= 0 {
							short = short[idx+len("/extensions/"):]
						}
						renderBadge(c, fmt.Sprintf("ext-%d", i), short, ToneSuccess)
					}
				})
			}
		}
	})

	renderCard(c, "a2a-dispatch-card", cardOpts{Padding: SpaceLG, Gap: SpaceMD}, func() {
		ui.Text(c, "Cross-Harness A2A Dispatch").Bold().FontSize(FontSubhead)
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
				ui.Row(c.Key("a2a-tk-"+tk.ID)).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Gap(SpaceSM).Children(func() {
					ui.Text(c, tk.ID).Font("monospace").FontSize(FontCaption)
					renderBadge(c, "", string(tk.Status.State), ToneAccent)
				})
			}
		}
	})
}

func (s *Studio) renderTerminalTab(c *ui.Context) {
	t := c.Theme()

	renderCard(c, "terminal-card", cardOpts{Padding: SpaceLG, Gap: SpaceMD}, func() {
		ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Children(func() {
			ui.Text(c, "Ghostty VT Terminal").Bold().FontSize(FontSubhead)
			switch {
			case !s.term.supported():
				renderBadge(c, "", "SLIM BUILD", ToneWarning)
			case s.term.active():
				renderBadge(c, "", "LIVE PTY", ToneSuccess)
			default:
				renderBadge(c, "", "STANDBY", ToneMuted)
			}
		})

		if s.term.supported() {
			ui.Row(c).FillWidth().Gap(SpaceSM).Children(func() {
				if !s.term.active() {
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
							s.term.clear()
						})
				}
			})
		}

		if s.termStatus != "" {
			ui.Text(c, s.termStatus).Font("monospace").FontSize(FontCaption).TextColor(t.TextMuted)
		}

		s.term.render(c)
	})
}
