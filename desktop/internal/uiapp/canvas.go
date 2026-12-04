package uiapp

import (
	"fmt"
	"strings"

	"github.com/egoist/mygo/ui"
	"github.com/egoist/mygo/ui/markdown"

	"github.com/veritaswiki/animus/desktop/internal/daemon"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

// renderTitleBar renders the native window top chrome bar with channel identity,
// live transport mode badge, theme toggle, updater trigger, and Inspector toggle.
func (s *Studio) renderTitleBar(c *ui.Context) {
	t := c.Theme()
	bar := c.TitleBar()
	mode := s.client.Mode()

	connLabel := "OFFLINE DEMO"
	connTone := ToneWarning
	switch {
	case s.reconnecting:
		connLabel = "RECONNECTING"
		connTone = ToneWarning
	case mode == daemon.ModeUDS:
		connLabel = "UDS 0600"
		connTone = ToneSuccess
	case mode == daemon.ModeHTTP:
		connLabel = fmt.Sprintf("HTTP :%d", s.spec.HTTPPort)
		connTone = ToneSuccess
	case mode == daemon.ModeRelay:
		connLabel = "A2A RELAY"
		connTone = ToneAccent
	}

	ui.Row(c.Key("titlebar")).
		FillWidth().
		Height(max(bar.Height, 44)).
		Padding(0, bar.Right+SpaceLG, 0, bar.Left+SpaceXL).
		Gap(SpaceMD).
		AlignItems(ui.Center).
		Background(t.Surface).
		BorderWidth(0, 0, 1, 0).
		BorderColor(t.Border).
		DragWindow().
		Children(func() {
			ui.Text(c, s.spec.DisplayName).Bold().FontSize(FontTitle)
			renderChannelBadge(c, "top-ch-badge", s.spec)
			renderBadge(c, "top-ver-badge", "v"+s.version, ToneMuted)
			renderBadge(c, "top-conn-badge", connLabel, connTone)
			ui.ButtonBase(c.Key("top-noema-pill")).
				Padding(SpaceXXS, SpaceMD).
				Radius(RadiusSM).
				Background(t.Success.Alpha(AlphaTint)).
				Border(1, t.Success.Alpha(AlphaBorder)).
				OnClick(func() {
					s.showInspector = true
					s.inspectorTab = InspectorTabNoema
				}).
				Children(func() {
					ui.Text(c, s.noemaStatusSummary()).
						Font("monospace").FontSize(FontMicro).TextColor(t.Success).SingleLine()
				})

			ui.Spacer(c)

			if s.notice != nil && s.notice.Level != ToneDanger && s.notice.Level != ToneWarning && s.notice.Message != "" {
				ui.Text(c, s.notice.Message).FontSize(FontCaption).TextColor(t.TextMuted).SingleLine().MaxWidth(280)
			}

			ui.Button(c.Key("theme-cycle-btn"), "Theme: "+s.themeMode.Label()).OnClick(func() {
				s.themeMode = s.themeMode.Next()
				if s.win.Load() != nil {
					SyncNativeThemeSource(s.themeMode)
				}
			})
			ui.Button(c.Key("check-updates-top"), "Updates").OnClick(func() {
				s.checkUpdates()
			})
			inspLabel := "Show Inspector"
			if s.showInspector {
				inspLabel = "Hide Inspector"
			}
			ui.Button(c.Key("toggle-inspector-btn"), inspLabel).OnClick(func() {
				s.showInspector = !s.showInspector
			})
		})
}

// renderCenterCanvas renders the main conversation timeline, status/offline banners,
// Tier 1 native cards, Tier 2 untrusted WebView cards, and bottom composer bar.
func (s *Studio) renderCenterCanvas(c *ui.Context) {
	t := c.Theme()
	sess := s.activeSession()

	ui.Column(c.Key("center-canvas")).Fill().Background(t.Background).Children(func() {
		// Locked Mesh Target Pill & Interactive Session Control Bar (Prompt / Steer / Interrupt / Fork)
		s.renderMeshTargetControlBar(c, sess)

		// Graded error / warning notice banner (never silently truncated into grey status text).
		if s.notice != nil && (s.notice.Level == ToneDanger || s.notice.Level == ToneWarning) {
			renderStatusBanner(c, "status-banner", s.notice, s.clearNotice)
		}

		// Graceful Offline / Reconnecting Connection Wizard Banner
		if s.client.Mode() == daemon.ModeOffline || s.reconnecting {
			s.renderOfflineBanner(c)
		}

		// Virtualized Conversation & Always-On GenUI List (FollowEnd: true)
		items := sess.Items
		ui.List(c.Key("chat-list"), &s.chatList, len(items), func(i int) {
			if i >= 0 && i < len(items) {
				s.renderTimelineItem(c, items[i])
			}
		}).Grow(1).FillWidth().Padding(SpaceLG, SpaceXL).Gap(SpaceLG)

		s.renderComposer(c)
	})
}

func (s *Studio) renderMeshTargetControlBar(c *ui.Context, sess *SessionRecord) {
	t := c.Theme()
	host := s.activeMeshHost()
	agent := s.activeMeshAgent()

	hostLabel := s.selectedMeshHostID
	if hostLabel == "" {
		hostLabel = "local"
	}
	transport := protocol.MeshTransportLocal
	if host != nil {
		hostLabel = host.HostID
		transport = host.Transport
	}
	provider := s.selectedMeshProvider
	if provider == "" {
		provider = protocol.AcpProviderAntigravity
	}
	agentStatus := protocol.MeshAgentReady
	canSteer := true
	canFork := true
	if agent != nil {
		provider = agent.Provider
		agentStatus = agent.Status
		canSteer = agent.Capabilities.InteractiveSteer
		canFork = agent.Capabilities.ForkSession
	}
	targetPill := fmt.Sprintf("[%s · %s · %s]", hostLabel, provider, sess.ID)

	ui.Row(c.Key("mesh-control-bar")).
		FillWidth().
		Padding(SpaceSM, SpaceXL).
		Gap(SpaceMD).
		AlignItems(ui.Center).
		Justify(ui.SpaceBetween).
		Background(t.Surface).
		BorderWidth(0, 0, 1, 0).
		BorderColor(t.Border).
		Wrap().
		Children(func() {
			ui.Row(c).AlignItems(ui.Center).Gap(SpaceSM).Wrap().Children(func() {
				renderMonoBadge(c, "mesh-target-pill", targetPill, ToneAccent)
				renderMonoBadge(c, "mesh-target-transport", string(transport), meshTransportTone(transport))
				renderBadge(c, "mesh-target-status", string(agentStatus), meshAgentStatusTone(agentStatus))
				if s.lastDispatchLatencyMs > 0 {
					ui.Textf(c, "%dms", s.lastDispatchLatencyMs).Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted)
				}
			})

			ui.Row(c.Key("mesh-ctrl-actions")).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
				if s.selectedMeshAction == protocol.MeshActionPrompt || s.selectedMeshAction == "" {
					ui.PrimaryButton(c.Key("mesh-ctrl-prompt"), "Prompt").OnClick(func() {
						s.controlActiveMeshSession(protocol.MeshActionPrompt)
					})
				} else {
					ui.Button(c.Key("mesh-ctrl-prompt"), "Prompt").OnClick(func() {
						s.controlActiveMeshSession(protocol.MeshActionPrompt)
					})
				}

				if s.selectedMeshAction == protocol.MeshActionSteer {
					ui.PrimaryButton(c.Key("mesh-ctrl-steer"), "Steer").Disabled(!canSteer).OnClick(func() {
						s.controlActiveMeshSession(protocol.MeshActionSteer)
					})
				} else {
					ui.Button(c.Key("mesh-ctrl-steer"), "Steer").Disabled(!canSteer).OnClick(func() {
						s.controlActiveMeshSession(protocol.MeshActionSteer)
					})
				}

				renderDangerButton(c, "mesh-ctrl-interrupt", "Interrupt", false, func() {
					s.controlActiveMeshSession(protocol.MeshActionInterrupt)
				})

				ui.Button(c.Key("mesh-ctrl-fork"), "Fork").Disabled(!canFork).OnClick(func() {
					s.controlActiveMeshSession(protocol.MeshActionFork)
				})
			})
		})
}

func (s *Studio) renderOfflineBanner(c *ui.Context) {
	t := c.Theme()
	heading := "Offline Mode · Built-in GenUI Showcase Active"
	if s.reconnecting {
		heading = "Reconnecting to Local Daemon..."
	}
	ui.Row(c.Key("offline-wizard")).
		FillWidth().
		Padding(SpaceMD, SpaceXL).
		Gap(SpaceMD).
		AlignItems(ui.Center).
		Justify(ui.SpaceBetween).
		Background(t.Warning.Alpha(AlphaTint)).
		BorderWidth(0, 0, 1, 0).
		BorderColor(t.Warning.Alpha(AlphaBorder)).
		Children(func() {
			ui.Column(c).Grow(1).Gap(SpaceXXS).Children(func() {
				ui.Text(c, heading).Bold().FontSize(FontBody)
				ui.Text(c, s.connBanner).FontSize(FontCaption).TextColor(t.TextMuted).SingleLine()
			})
			ui.Row(c).Gap(SpaceSM).Children(func() {
				ui.Button(c.Key("wiz-retry-uds"), "Retry Local UDS").OnClick(func() {
					s.StartBackgroundConnect()
				})
				ui.PrimaryButton(c.Key("wiz-open-relay"), "A2A Relay").OnClick(func() {
					s.showInspector = true
					s.inspectorTab = InspectorTabFleet
				})
			})
		})
}

func (s *Studio) renderTimelineItem(c *ui.Context, item *TimelineItem) {
	t := c.Theme()

	switch item.Kind {
	case TimelineMarkdown:
		bg := t.Surface
		if item.Author == "You" {
			bg = t.Accent.Alpha(AlphaTint)
		}
		ui.Column(c.Key("tl-"+item.ID)).
			FillWidth().
			Padding(SpaceLG, SpaceXL).
			Gap(SpaceSM).
			Radius(RadiusLG).
			Background(bg).
			Border(1, t.Border).
			Children(func() {
				ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Children(func() {
					ui.Text(c, item.Author).Bold().FontSize(FontBody)
					ui.Text(c, item.Timestamp).FontSize(FontMicro).TextColor(t.TextMuted)
				})
				s.currentMarkdownItemID = item.ID
				var mdEl ui.Element
				if item.Done {
					mdEl = markdown.View(c.Key("md-"+item.ID), item.Markdown, &s.mdOpts)
				} else {
					mdEl = markdown.Stream(c.Key("md-"+item.ID), item.Markdown, &s.mdOpts)
				}
				s.currentMarkdownItemID = ""
				if item.Done && markdown.Revealed(mdEl) && item.ArtifactRef != nil {
					ui.Textf(c, "Artifact: %s", item.ArtifactRef.UiArtifactID).Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted)
				}
			})

	case TimelineCard:
		RenderCardSchema(c, "tl-"+item.ID, item.Card, s.cardState, s.submitApproval, s.handleCardAction)

	case TimelineWidget:
		s.renderTier2WidgetCard(c, item)
	}
}

func (s *Studio) renderTier2WidgetCard(c *ui.Context, item *TimelineItem) {
	t := c.Theme()
	entry := item.WidgetEntry
	if entry == nil {
		return
	}

	renderCard(c, "tl-w-"+item.ID, cardOpts{
		Surface:     true,
		Padding:     SpaceLG,
		Gap:         SpaceMD,
		Radius:      RadiusLG,
		BorderColor: t.Accent.Alpha(AlphaBorder),
		HasBorder:   true,
	}, func() {
		ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(SpaceMD).Wrap().Children(func() {
			ui.Row(c).AlignItems(ui.Center).Gap(SpaceSM).Children(func() {
				ui.Text(c, entry.Title).Bold().FontSize(FontSubhead)
				renderBadge(c, "", "TIER 2 UNTRUSTED WEBVIEW", ToneWarning)
				renderMonoBadge(c, "", "widget://"+entry.ID+"/", ToneMuted)
			})
			entryRef := entry
			ui.Row(c).Gap(SpaceSM).Children(func() {
				ui.Button(c.Key("cap-"+entry.ID), "Capture Self-Check").OnClick(func() {
					res, err := s.widgetHost.CaptureSelfCheck(entryRef)
					if err != nil {
						s.setNotice(ToneDanger, "CapturePage failed: "+err.Error())
					} else {
						s.setNotice(ToneSuccess, fmt.Sprintf("Captured %s (%d bytes, sha256:%s)", res.WidgetID, res.Bytes, shortDigest(res.SHA256)))
					}
				})
				if entry.View != nil {
					ui.Button(c.Key("reload-"+entry.ID), "Reload").OnClick(func() {
						entryRef.View.Page().Reload()
					})
				}
			})
		})

		if entry.View != nil {
			ui.WebView(c.Key("wv-"+entry.ID), entry.View).
				FillWidth().
				Height(entry.CurrentHeight()).
				Radius(RadiusMD).
				Border(1, t.Border)
		} else {
			renderCard(c, "wv-fallback-"+entry.ID, cardOpts{Padding: SpaceLG, Gap: SpaceXS, Radius: RadiusMD}, func() {
				ui.Text(c, entry.Summary).FontSize(FontBody)
				ui.Text(c, "Sandbox: PageOptions{Untrusted: true} · ScrollToContainer: true · CSP default-src 'none'").
					Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted)
			})
		}

		if entry.LastCapture != nil {
			ui.Textf(c, "Visual self-check: %d bytes · sha256:%s · %s",
				entry.LastCapture.Bytes, shortDigest(entry.LastCapture.SHA256), entry.LastCapture.CapturedAt.Format("15:04:05")).
				Font("monospace").FontSize(FontMicro).TextColor(t.Success)
		}
	})
}

func (s *Studio) renderComposer(c *ui.Context) {
	t := c.Theme()
	sess := s.activeSession()

	ui.Column(c.Key("composer-bar")).
		FillWidth().
		Padding(SpaceLG, SpaceXL, SpaceLG, SpaceXL).
		Gap(SpaceMD).
		Background(t.Surface).
		BorderWidth(1, 0, 0, 0).
		BorderColor(t.Border).
		Children(func() {
			ui.Row(c).FillWidth().Gap(SpaceMD).AlignItems(ui.End).Children(func() {
				ui.TextArea(c.Key("composer-input"), &s.draft).
					Grow(1).
					Lines(1, 6).
					Placeholder("Message Animus... (Enter to send, Shift+Enter for newline)").
					OnTextKey(func(k ui.TextKey) bool {
						if k.Key == ui.KeyEnter && k.Mods == 0 && strings.TrimSpace(k.Text()) != "" {
							text := strings.TrimSpace(k.Text())
							k.SetText("")
							s.draft = ""
							s.sendUserMessage(text)
							return true
						}
						return false
					})

				if s.streaming {
					renderDangerButton(c, "stop-btn", "Stop", false, func() {
						s.streaming = false
						s.finishStreamingItem(s.activeSession())
						s.setNotice(ToneWarning, "Stream interrupted")
					})
				}
				ui.PrimaryButton(c.Key("send-btn"), "Send").
					Disabled(strings.TrimSpace(s.draft) == "").
					OnClick(func() {
						text := strings.TrimSpace(s.draft)
						if text == "" {
							return
						}
						s.draft = ""
						s.sendUserMessage(text)
					})
			})
			ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Children(func() {
				verb := s.selectedMeshAction
				if verb == "" {
					verb = protocol.MeshActionPrompt
				}
				ui.Textf(c, "Target: %s/%s (%s) · Mode: %s · %s",
					s.selectedMeshHostID, s.selectedMeshProvider, verb, sess.GenUiMode.DisplayLabel(), sess.Meter.FormatMeterLine()).
					Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted).SingleLine()
			})
		})
}
