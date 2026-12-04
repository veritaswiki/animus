package uiapp

import (
	"fmt"
	"strings"

	"github.com/egoist/mygo/ui"

	"github.com/veritaswiki/animus/desktop/internal/daemon"
)

// renderLeftRail renders the left navigation rail (Channel Isolation, Multi-Host Multi-ACP
// Agent Mesh topology, Transport switcher, Sessions, GenUiMode selector, and Quick Actions).
// Pure view function: zero goroutines or network I/O; side effects dispatch through action methods.
func (s *Studio) renderLeftRail(c *ui.Context) {
	t := c.Theme()
	_, badgeFg := channelBadgeColors(t, s.spec.Channel)

	ui.Scroll(c.Key("left-rail-scroll")).
		Fill().
		Background(t.Surface).
		BorderWidth(0, 1, 0, 0).
		BorderColor(t.Border).
		Padding(SpaceMD, SpaceLG).
		Gap(SpaceMD).
		Children(func() {
			// 1. Compact Channel Isolation Status Card
			renderCard(c, "channel-card", cardOpts{
				Padding:     SpaceMD,
				Gap:         SpaceXXS,
				BorderColor: badgeFg.Alpha(AlphaBorder),
				HasBorder:   true,
			}, func() {
				ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Children(func() {
					ui.Text(c, "Channel Isolation").Bold().FontSize(FontBody)
					renderChannelBadge(c, "rail-ch-badge", s.spec)
				})
				ui.Textf(c, "%s · %s · ~/%s", s.spec.MacOSBundleID, s.spec.HTTPBindAddr, s.spec.Channel.ProfileDirName()).
					Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted).SingleLine()
			})

			// 1b. Compact Project NOEMA Field Sovereignty Status Card
			renderSelectableCard(c, "noema-rail-card", s.showInspector && s.inspectorTab == InspectorTabNoema, func() {
				s.showInspector = true
				s.inspectorTab = InspectorTabNoema
			}, func() {
				ui.Column(c).FillWidth().Gap(SpaceXXS).Children(func() {
					ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
						ui.Text(c, "NOEMA Field").Bold().FontSize(FontBody).SingleLine()
						renderBadge(c, "rail-noema-e2ee", "NSRP E2EE", ToneSuccess)
					})
					epoch := uint64(0)
					primeID := "none"
					if s.noemaTopology != nil {
						epoch = s.noemaTopology.CurrentFencingEpoch
						if s.noemaTopology.PrimeLocusID != "" {
							primeID = s.noemaTopology.PrimeLocusID
						}
					}
					ui.Textf(c, "Epoch #%d · %d Loci · %s", epoch, s.noemaActiveLocusCount(), primeID).
						Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted).SingleLine()
				})
			})

			// 2. Multi-Host & Multi-ACP Agent Mesh Topology
			s.renderMeshRailSection(c)

			ui.Divider(c)

			// 3. Compact Transport Switcher (UDS / HTTP / Relay)
			s.renderTransportRailSection(c)

			ui.Divider(c)

			// 4. Session List + New Session
			ui.Column(c.Key("sessions-section")).FillWidth().Gap(SpaceXS).Children(func() {
				ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Children(func() {
					renderSectionHeader(c, "SESSIONS")
					ui.PrimaryButton(c.Key("new-session-btn"), "+ New").OnClick(func() {
						s.createNewSession()
					})
				})
				for i, sess := range s.sessions {
					idx := i
					sessKey := sess.Key
					if sessKey == "" {
						sessKey = sess.ID
					}
					renderSelectableCard(c, "sess-"+sessKey, i == s.activeSessIdx, func() {
						s.activeSessIdx = idx
					}, func() {
						ui.Column(c).FillWidth().Gap(SpaceXXS).Children(func() {
							ui.Text(c, sess.Title).Bold().FontSize(FontBody).SingleLine()
							ui.Textf(c, "%s · %d items", sess.GenUiMode.DisplayLabel(), len(sess.Items)).
								FontSize(FontMicro).TextColor(t.TextMuted)
						})
					})
				}
			})

			ui.Divider(c)

			// 5. GenUiMode 3-tier selector derived directly from activeSession().GenUiMode (SSOT)
			ui.Column(c.Key("genui-mode-section")).FillWidth().Gap(SpaceXS).Children(func() {
				renderSectionHeader(c, "GENUI ENFORCEMENT")
				modeIdx := genUiModeToIndex(s.activeSession().GenUiMode)
				seg := ui.Segmented(c.Key("genui-mode-seg"), &modeIdx, "Strict GenUI", "Compact", "Plain").
					FillWidth().
					Label("Generative UI mode")
				if seg.Changed() {
					s.setActiveGenUiMode(indexToGenUiMode(modeIdx))
				}
			})

			ui.Divider(c)

			// 6. Quick Actions
			ui.Column(c.Key("quick-actions")).FillWidth().Gap(SpaceXS).Children(func() {
				renderSectionHeader(c, "QUICK ACTIONS")
				ui.Row(c).FillWidth().Gap(SpaceXS).Children(func() {
					ui.Button(c.Key("qa-rollover"), "Rollover").Grow(1).OnClick(func() {
						s.triggerContextRollover()
					})
					ui.Button(c.Key("qa-hotreload"), "Hot Reload").Grow(1).OnClick(func() {
						s.triggerHotReload()
					})
				})
				ui.Row(c).FillWidth().Gap(SpaceXS).Children(func() {
					ui.Button(c.Key("qa-updates"), "Check Updates").Grow(1).OnClick(func() {
						s.checkUpdates()
					})
					ui.Button(c.Key("qa-rollback"), "Rollback").Grow(1).OnClick(func() {
						s.showInspector = true
						s.inspectorTab = InspectorTabContext
						s.refreshRollbackStatus()
					})
				})
			})
		})
}

func (s *Studio) renderMeshRailSection(c *ui.Context) {
	t := c.Theme()
	onlineHosts, totalAgents := s.meshTotals()

	ui.Column(c.Key("mesh-topology")).FillWidth().Gap(SpaceXS).Children(func() {
		ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Children(func() {
			ui.Row(c).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
				renderSectionHeader(c, "AGENT MESH")
				renderBadge(c, "mesh-count-badge", fmt.Sprintf("%dH/%dA", onlineHosts, totalAgents), ToneAccent)
			})
			ui.Button(c.Key("mesh-refresh-btn"), "Sync").OnClick(func() {
				s.refreshMeshTopology()
			})
		})

		if len(s.meshHosts) == 0 {
			renderEmptyState(c, "mesh-empty", "No Mesh Hosts", "Start animus-daemon or click Sync to discover local & remote hosts.")
			return
		}

		for i := range s.meshHosts {
			host := s.meshHosts[i]
			hostID := host.HostID
			isSelectedHost := hostID == s.selectedMeshHostID
			isExpanded := hostID == s.expandedMeshHostID
			chevron := "▸"
			if isExpanded {
				chevron = "▾"
			}
			statusLabel := "OFF"
			statusTone := ToneMuted
			if host.Online {
				statusLabel = "ON"
				statusTone = ToneSuccess
			}

			renderSelectableCard(c, "mesh-host-"+hostID, isSelectedHost, func() {
				s.selectAndExpandMeshHost(hostID)
			}, func() {
				ui.Column(c).FillWidth().Gap(SpaceXXS).Children(func() {
					ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
						ui.Textf(c, "%s %s", chevron, host.HostID).Bold().FontSize(FontBody).SingleLine()
						renderBadge(c, "", statusLabel, statusTone)
					})
					ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
						ui.Row(c).Gap(SpaceXXS).AlignItems(ui.Center).Children(func() {
							renderMonoBadge(c, "", string(host.Transport), meshTransportTone(host.Transport))
							renderBadge(c, "", strings.ToUpper(string(host.Channel)), ToneMuted)
						})
						ui.Textf(c, "%dA · %dS", len(host.Agents), host.ActiveSessionCount).
							Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted).SingleLine()
					})
				})
			})

			if isExpanded && len(host.Agents) > 0 {
				ui.Column(c.Key("mesh-agents-"+hostID)).
					FillWidth().
					Padding(0, 0, 0, SpaceMD).
					Gap(SpaceXXS).
					Children(func() {
						for j := range host.Agents {
							ag := host.Agents[j]
							agentCopy := ag
							agSelected := isSelectedHost && ag.AgentID == s.selectedMeshAgentID
							bg := t.Background
							border := t.Border
							if agSelected {
								bg = t.Accent.Alpha(AlphaTint)
								border = t.Accent
							}
							ui.ButtonBase(c.Key("mesh-agent-"+ag.AgentID)).
								FillWidth().
								Padding(SpaceXS, SpaceMD).
								Radius(RadiusSM).
								Background(bg).
								Border(1, border).
								OnClick(func() {
									s.selectMeshAgent(hostID, agentCopy)
								}).
								Children(func() {
									ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
										ui.Text(c, string(ag.Provider)).Font("monospace").Bold().FontSize(FontCaption).SingleLine()
										ui.Row(c).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
											ui.Textf(c, "%ds", ag.ActiveSessions).Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted)
											renderBadge(c, "", string(ag.Status), meshAgentStatusTone(ag.Status))
										})
									})
								})
						}
					})
			}
		}
	})
}

func (s *Studio) renderTransportRailSection(c *ui.Context) {
	ui.Column(c.Key("fleet-switcher")).FillWidth().Gap(SpaceXS).Children(func() {
		ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Children(func() {
			renderSectionHeader(c, "TRANSPORT")
			ui.Button(c.Key("reconnect-btn"), "Probe").OnClick(func() {
				s.StartBackgroundConnect()
			})
		})
		targetIdx := 0
		for i, tgt := range s.fleetTargets {
			if tgt.ID == s.selectedTarget {
				targetIdx = i
				break
			}
		}
		seg := ui.Segmented(c.Key("transport-seg"), &targetIdx, "UDS", "HTTP", "Relay").
			FillWidth().
			Label("Daemon transport mode")
		if seg.Changed() && targetIdx >= 0 && targetIdx < len(s.fleetTargets) {
			s.selectFleetTarget(s.fleetTargets[targetIdx])
		}
		if s.client.Mode() != daemon.ModeOffline {
			ui.Text(c, s.client.Endpoint()).Font("monospace").FontSize(FontMicro).TextColor(c.Theme().TextMuted).SingleLine()
		}
	})
}
