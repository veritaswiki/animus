package uiapp

import (
	"fmt"
	"strings"

	"github.com/egoist/mygo/ui"

	"github.com/veritaswiki/animus/desktop/internal/i18n"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

// renderFieldPanel renders Panel 3: Multi-Active Collaboration & Field Topology
// (Parallel NOEMA Loci, Zero-Downtime Handover, and Multi-Host ACP Agents) with zero jargon walls.
// Pure view function: zero goroutines or network I/O; zero ui.Hex() literals.
func (s *Studio) renderFieldPanel(c *ui.Context, loc i18n.Locale) {
	if s.noemaTopology != nil {
		s.renderFieldOverviewCard(c, loc, s.noemaTopology)
		s.renderFieldUnitsCard(c, loc, s.noemaTopology)
		s.renderFieldHandoverCard(c, loc, s.noemaTopology)
	}
	s.renderFieldHostsCard(c, loc)
}

func (s *Studio) renderFieldOverviewCard(c *ui.Context, loc i18n.Locale, topo *protocol.NoemaTopologyResponse) {
	t := c.Theme()

	renderCard(c, "field-overview-card", cardOpts{Padding: SpaceLG, Gap: SpaceMD}, func() {
		ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(SpaceSM).Children(func() {
			ui.Row(c).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
				dot := ToneAccent
				stateKey := "common.demo"
				if s.noemaLive {
					dot = ToneSuccess
					stateKey = "common.live"
				}
				renderStatusDot(c, dot)
				ui.Text(c, i18n.T(loc, "field.heading")).Bold().FontSize(FontSubhead)
				ui.Text(c, i18n.T(loc, stateKey)).FontSize(FontMicro).TextColor(t.TextMuted)
			})
			ui.Button(c.Key("noema-sync-btn"), i18n.T(loc, "common.sync")).Disabled(s.noemaBusy).OnClick(func() {
				s.refreshNoemaTopology()
			})
		})

		ui.Row(c.Key("field-kpi-row")).FillWidth().Gap(SpaceSM).Children(func() {
			ui.Column(c).Grow(1).Padding(SpaceMD).Gap(SpaceXXS).Radius(RadiusSM).Background(t.Surface).Border(1, t.Border).Children(func() {
				ui.Text(c, i18n.T(loc, "field.epoch_label")).FontSize(FontMicro).TextColor(t.TextMuted)
				ui.Textf(c, "#%d", topo.CurrentFencingEpoch).Bold().FontSize(FontTitle).TextColor(t.Accent)
			})
			ui.Column(c).Grow(1).Padding(SpaceMD).Gap(SpaceXXS).Radius(RadiusSM).Background(t.Surface).Border(1, t.Border).Children(func() {
				ui.Text(c, i18n.T(loc, "field.parallel_count")).FontSize(FontMicro).TextColor(t.TextMuted)
				ui.Textf(c, "%d", s.noemaActiveLocusCount()).Bold().FontSize(FontTitle).TextColor(t.Success)
			})
			ui.Column(c).Grow(1).Padding(SpaceMD).Gap(SpaceXXS).Radius(RadiusSM).Background(t.Surface).Border(1, t.Border).Children(func() {
				ui.Text(c, i18n.T(loc, "field.lineage_depth")).FontSize(FontMicro).TextColor(t.TextMuted)
				ui.Textf(c, "L%d", topo.MaxLineageDepth).Bold().FontSize(FontTitle)
			})
		})

		// Parallel Fission quick controls
		ui.Column(c.Key("field-fission-controls")).FillWidth().Gap(SpaceXS).Children(func() {
			renderSectionHeader(c, i18n.T(loc, "field.fission_heading"))
			ui.Row(c).FillWidth().Gap(SpaceXS).Children(func() {
				ui.PrimaryButton(c.Key("noema-spawn-1-btn"), i18n.T(loc, "field.spawn_1")).
					Grow(1).
					Disabled(s.noemaBusy).
					OnClick(func() {
						s.spawnNoemaLoci(1, protocol.LocusRoleFork)
					})
				ui.Button(c.Key("noema-spawn-5-btn"), i18n.T(loc, "field.spawn_5")).
					Grow(1).
					Disabled(s.noemaBusy).
					OnClick(func() {
						s.spawnNoemaLoci(5, protocol.LocusRoleFork)
					})
			})
			ui.Row(c).FillWidth().Gap(SpaceXS).Children(func() {
				ui.Button(c.Key("noema-spawn-10-btn"), i18n.T(loc, "field.spawn_10")).
					Grow(1).
					Disabled(s.noemaBusy).
					OnClick(func() {
						s.spawnNoemaLoci(10, protocol.LocusRoleFork)
					})
				ui.Button(c.Key("noema-spawn-shadow-btn"), i18n.T(loc, "field.spawn_standby")).
					Grow(1).
					Disabled(s.noemaBusy).
					OnClick(func() {
						s.spawnNoemaLoci(1, protocol.LocusRoleShadow)
					})
			})
		})

		// Collapsible technical encryption details (never crowds the primary surface)
		encToggle := i18n.T(loc, "field.encryption_show")
		if s.showEncryptionDetails {
			encToggle = i18n.T(loc, "field.encryption_hide")
		}
		renderDisclosureRow(c, "field-enc-toggle", s.showEncryptionDetails, iconShield, nil, encToggle, "", func() {
			s.showEncryptionDetails = !s.showEncryptionDetails
		})
		if s.showEncryptionDetails {
			ui.Text(c, i18n.T(loc, "field.encryption_summary", topo.Protocol, compactFieldID(topo.FieldRootID))).
				Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted).Selectable()
		}
	})
}

func (s *Studio) renderFieldUnitsCard(c *ui.Context, loc i18n.Locale, topo *protocol.NoemaTopologyResponse) {
	t := c.Theme()
	ordered := s.orderedNoemaLoci()

	renderCard(c, "field-units-card", cardOpts{Padding: SpaceLG, Gap: SpaceSM}, func() {
		ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(SpaceXS).Children(func() {
			ui.Text(c, i18n.T(loc, "field.units_heading")).Bold().FontSize(FontSubhead)
			ui.Text(c, i18n.T(loc, "field.units_count", s.noemaActiveLocusCount(), len(ordered))).
				Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted)
		})

		if len(ordered) == 0 {
			renderEmptyState(c, "noema-loci-empty", i18n.T(loc, "field.units_empty_title"), i18n.T(loc, "field.units_empty_body"))
			return
		}

		const maxVisible = 12
		visible := ordered
		hiddenCount := 0
		if len(visible) > maxVisible {
			hiddenCount = len(visible) - maxVisible
			visible = visible[:maxVisible]
		}

		for i := range visible {
			u := visible[i]
			locusID := u.LocusID
			dotTone := locusRoleTone(u.Role)
			if !u.Healthy {
				dotTone = ToneDanger
			}
			borderCol := t.Border
			if u.Role == protocol.LocusRolePrime {
				borderCol = t.Accent.Alpha(AlphaBorder)
			}

			ui.Column(c.Key("noema-locus-"+locusID)).
				FillWidth().
				Padding(SpaceMD).
				Gap(SpaceXS).
				Radius(RadiusSM).
				Background(t.Surface).
				Border(1, borderCol).
				Children(func() {
					ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(SpaceXS).Children(func() {
						ui.Row(c).Grow(1).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
							renderStatusDot(c, dotTone)
							ui.Text(c, locusID).Font("monospace").Bold().FontSize(FontCaption).SingleLine()
						})
						ui.Text(c, localizedLocusRole(loc, u.Role)).FontSize(FontMicro).TextColor(toneColor(t, dotTone)).Shrink(0)
					})

					ui.Text(c, i18n.T(loc, "field.unit_meta", u.HostID, u.LineageDepth, u.ActiveSessions)).
						Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted).SingleLine()

					if u.Role != protocol.LocusRolePrime && u.Role != protocol.LocusRoleRetired {
						ui.Row(c.Key("noema-locus-actions-" + locusID)).FillWidth().Gap(SpaceXS).Children(func() {
							ui.PrimaryButton(c.Key("noema-promote-"+locusID), i18n.T(loc, "field.promote_prime")).
								Grow(1).
								Disabled(s.noemaBusy).
								OnClick(func() {
									s.promoteNoemaLocus(locusID)
								})
							renderDangerButton(c, "noema-retire-"+locusID, i18n.T(loc, "field.retire_unit"), s.noemaBusy, func() {
								s.retireNoemaLocus(locusID)
							})
						})
					}
				})
		}

		if hiddenCount > 0 {
			ui.Text(c, i18n.T(loc, "field.more_units", hiddenCount)).
				Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted)
		}
	})
}

func (s *Studio) renderFieldHandoverCard(c *ui.Context, loc i18n.Locale, topo *protocol.NoemaTopologyResponse) {
	t := c.Theme()
	latest := s.noemaLatestMitosisRun()

	renderCard(c, "field-mitosis-card", cardOpts{Padding: SpaceLG, Gap: SpaceMD}, func() {
		ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(SpaceXS).Children(func() {
			ui.Text(c, i18n.T(loc, "field.upgrade_heading")).Bold().FontSize(FontSubhead)
			if latest != nil {
				statusText := i18n.T(loc, "field.upgrade_zero_drop")
				statusTone := ToneSuccess
				if latest.RolledBack {
					statusText = i18n.T(loc, "field.upgrade_rolled_back")
					statusTone = ToneWarning
				}
				ui.Row(c).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
					renderStatusDot(c, statusTone)
					ui.Text(c, statusText).FontSize(FontMicro).TextColor(toneColor(t, statusTone))
				})
			}
		})

		ui.Row(c.Key("noema-mitosis-actions")).FillWidth().Gap(SpaceXS).Wrap().Children(func() {
			ui.PrimaryButton(c.Key("noema-mitosis-run-btn"), i18n.T(loc, "field.upgrade_run")).
				Grow(1).
				Disabled(s.noemaBusy).
				OnClick(func() {
					s.triggerMitosisUpgrade(false)
				})
			ui.Button(c.Key("noema-mitosis-rollback-btn"), i18n.T(loc, "field.upgrade_test_rollback")).
				Grow(1).
				Disabled(s.noemaBusy).
				OnClick(func() {
					s.triggerMitosisUpgrade(true)
				})
		})

		if latest == nil {
			renderEmptyState(c, "noema-mitosis-empty", i18n.T(loc, "field.upgrade_empty_title"), i18n.T(loc, "field.upgrade_empty_body"))
			return
		}

		ui.Text(c, i18n.T(loc, "field.upgrade_metrics", latest.DroppedRequests, latest.HandoverLatencyMs, latest.StartEpoch, latest.CurrentEpoch)).
			Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted).SingleLine()

		s.renderMitosisPipeline(c, loc, latest)

		ui.Text(c, latest.Summary).FontSize(FontCaption).TextColor(t.Text)
	})
}

func (s *Studio) renderMitosisPipeline(c *ui.Context, loc i18n.Locale, run *protocol.MitosisUpgradeRun) {
	t := c.Theme()
	terminalKey := "field.stage_reclaimed"
	barColor := t.Success
	if run.Stage == protocol.MitosisStageRolledBackToShadow {
		terminalKey = "field.stage_rollback"
		barColor = t.Warning
	} else if run.Stage == protocol.MitosisStageAborted {
		terminalKey = "field.stage_aborted"
		barColor = t.Danger
	}

	phases := []struct {
		label string
		rank  int
	}{
		{i18n.T(loc, "field.stage_spawn"), 1},
		{i18n.T(loc, "field.stage_checkpoint"), 2},
		{i18n.T(loc, "field.stage_acting"), 3},
		{i18n.T(loc, "field.stage_upgrading"), 4},
		{i18n.T(loc, "field.stage_sync"), 5},
		{i18n.T(loc, terminalKey), 6},
	}

	reached := mitosisStageRank(run.Stage)
	progress := min(max(float64(reached)/6.0, 0), 1)

	ui.Column(c.Key("noema-mitosis-pipeline")).FillWidth().Gap(SpaceXS).Children(func() {
		ui.Progress(c.Key("noema-mitosis-progress"), progress).
			FillWidth().
			Height(SpaceSM).
			TextColor(barColor).
			Label(i18n.T(loc, "field.upgrade_heading"))
		ui.Row(c.Key("noema-mitosis-steps-strip")).FillWidth().Gap(SpaceSM).Wrap().Children(func() {
			for idx, ph := range phases {
				tone := ToneMuted
				if run.Stage == protocol.MitosisStageRolledBackToShadow && ph.rank == 5 {
					tone = ToneMuted
				} else if reached >= ph.rank {
					tone = mitosisStageTone(run.Stage)
					if ph.rank < 6 {
						tone = ToneSuccess
					}
				}
				ui.Row(c.Key(fmt.Sprintf("mitosis-ph-%d", idx))).AlignItems(ui.Center).Gap(SpaceXXS).Children(func() {
					renderStatusDot(c, tone)
					ui.Text(c, ph.label).FontSize(FontMicro).TextColor(toneColor(t, tone))
				})
			}
		})
	})
}

func (s *Studio) renderFieldHostsCard(c *ui.Context, loc i18n.Locale) {
	t := c.Theme()

	renderCard(c, "field-hosts-card", cardOpts{Padding: SpaceLG, Gap: SpaceSM}, func() {
		ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Children(func() {
			ui.Text(c, i18n.T(loc, "field.hosts_heading")).Bold().FontSize(FontSubhead)
			ui.Button(c.Key("mesh-refresh-btn"), i18n.T(loc, "common.sync")).OnClick(func() {
				s.refreshMeshTopology()
			})
		})

		if len(s.meshHosts) == 0 {
			renderEmptyState(c, "mesh-empty", i18n.T(loc, "field.hosts_empty_title"), i18n.T(loc, "field.hosts_empty_body"))
			return
		}

		for i := range s.meshHosts {
			host := s.meshHosts[i]
			hostID := host.HostID
			isSelected := hostID == s.selectedMeshHostID
			isExpanded := hostID == s.expandedMeshHostID
			dotTone := ToneMuted
			if host.Online {
				dotTone = ToneSuccess
			}
			chev := iconChevronRight
			if isExpanded {
				chev = iconChevronDown
			}

			ui.Column(c.Key("field-host-wrap-" + hostID)).FillWidth().Gap(SpaceXXS).Children(func() {
				renderMinimalRow(c, "mesh-host-"+hostID, isSelected, func() {
					s.selectAndExpandMeshHost(hostID)
				}, func() {
					ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
						ui.Row(c).Grow(1).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
							renderIcon(c, chev, 11, t.TextMuted)
							renderStatusDot(c, dotTone)
							ui.Text(c, hostID).Bold().FontSize(FontCaption).SingleLine()
						})
						ui.Text(c, i18n.T(loc, "field.host_meta", len(host.Agents), host.ActiveSessionCount)).
							Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted).Shrink(0)
					})
				})

				if isExpanded && len(host.Agents) > 0 {
					ui.Column(c.Key("mesh-agents-"+hostID)).
						FillWidth().
						Padding(0, 0, 0, SpaceLG).
						Gap(SpaceXXS).
						Children(func() {
							for j := range host.Agents {
								ag := host.Agents[j]
								agentCopy := ag
								agSelected := isSelected && ag.AgentID == s.selectedMeshAgentID
								renderMinimalRow(c, "mesh-agent-"+ag.AgentID, agSelected, func() {
									s.selectMeshAgent(hostID, agentCopy)
								}, func() {
									ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
										ui.Row(c).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
											renderStatusDot(c, meshAgentStatusTone(ag.Status))
											ui.Text(c, ag.Provider.DisplayLabel()).FontSize(FontCaption).TextColor(t.Text).SingleLine()
										})
										ui.Text(c, string(ag.Provider)).Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted)
									})
								})
							}
						})
				}
			})
		}
	})
}

func mitosisStageRank(stage protocol.MitosisStage) int {
	switch stage {
	case protocol.MitosisStagePreparing:
		return 0
	case protocol.MitosisStageShadowSpawning:
		return 1
	case protocol.MitosisStageCheckpointStreaming, protocol.MitosisStageShadowVerifying:
		return 2
	case protocol.MitosisStageShadowActingPrime:
		return 3
	case protocol.MitosisStagePrimaryUpgrading:
		return 4
	case protocol.MitosisStageDeltaSyncBack:
		return 5
	case protocol.MitosisStagePrimaryReclaimed, protocol.MitosisStageRolledBackToShadow, protocol.MitosisStageAborted:
		return 6
	default:
		return 0
	}
}

func compactFieldID(id string) string {
	id = strings.TrimSpace(id)
	if len(id) <= 28 {
		return id
	}
	return id[:16] + "..." + id[len(id)-8:]
}
