package uiapp

import (
	"fmt"
	"strings"

	"github.com/egoist/mygo/ui"

	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

// renderNoemaTab renders the Project NOEMA Polycentric Field, NOEMA-CIPHER v1 (NSRP E2EE),
// parallel locus fission, fluid Prime promotion, and Living Mitosis zero-downtime hot-upgrade workbench.
// Pure view function: zero goroutines, zero network I/O, zero ui.Hex() literals.
func (s *Studio) renderNoemaTab(c *ui.Context) {
	if s.noemaTopology == nil {
		renderEmptyState(c, "noema-empty", "NOEMA Field Uninitialized", "Start animus-daemon or click Sync to inspect polycentric loci.")
		return
	}
	topo := s.noemaTopology

	s.renderNoemaOverviewCard(c, topo)
	s.renderNoemaSpawnControlCard(c)
	s.renderNoemaLociListCard(c, topo)
	s.renderNoemaMitosisCard(c, topo)
}

func (s *Studio) renderNoemaOverviewCard(c *ui.Context, topo *protocol.NoemaTopologyResponse) {
	t := c.Theme()

	renderCard(c, "noema-overview-card", cardOpts{Padding: SpaceLG, Gap: SpaceMD}, func() {
		ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(SpaceSM).Children(func() {
			ui.Text(c, "NOEMA Polycentric Field").Bold().FontSize(FontSubhead)
			ui.Row(c).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
				if s.noemaLive {
					renderBadge(c, "noema-live-badge", "LIVE FIELD", ToneSuccess)
				} else {
					renderBadge(c, "noema-live-badge", "DEMO FIELD", ToneAccent)
				}
				ui.Button(c.Key("noema-sync-btn"), "Sync").Disabled(s.noemaBusy).OnClick(func() {
					s.refreshNoemaTopology()
				})
			})
		})

		ui.Row(c.Key("noema-cipher-row")).FillWidth().Gap(SpaceXS).Wrap().Children(func() {
			renderMonoBadge(c, "noema-cipher-badge", "NOEMA-CIPHER v1 (ChaCha20-Poly1305 + X25519 Ratchet)", ToneSuccess)
			renderBadge(c, "noema-nsrp-badge", "NSRP E2EE", ToneAccent)
		})

		ui.Column(c.Key("noema-root-box")).
			FillWidth().
			Padding(SpaceMD).
			Gap(SpaceXXS).
			Radius(RadiusSM).
			Background(t.Surface).
			Border(1, t.Border).
			Children(func() {
				ui.Textf(c, "fieldRootId: %s", compactFieldID(topo.FieldRootID)).
					Font("monospace").FontSize(FontCaption).TextColor(t.Text).Selectable().SingleLine()
				leaseText := "none"
				if topo.ActiveLease != nil && topo.ActiveLease.LeaseID != "" {
					leaseText = topo.ActiveLease.LeaseID
				}
				ui.Textf(c, "Prime: %s · Lease: %s · %s", topo.PrimeLocusID, leaseText, topo.Protocol).
					Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted).SingleLine()
			})

		ui.Row(c.Key("noema-kpi-row")).FillWidth().Gap(SpaceSM).Children(func() {
			ui.Column(c).Grow(1).Padding(SpaceMD).Gap(SpaceXXS).Radius(RadiusSM).Background(t.Surface).Border(1, t.Border).Children(func() {
				ui.Text(c, "Fencing Epoch").FontSize(FontMicro).TextColor(t.TextMuted)
				ui.Textf(c, "#%d", topo.CurrentFencingEpoch).Bold().FontSize(FontTitle).TextColor(t.Accent)
			})
			ui.Column(c).Grow(1).Padding(SpaceMD).Gap(SpaceXXS).Radius(RadiusSM).Background(t.Surface).Border(1, t.Border).Children(func() {
				ui.Text(c, "Parallel Loci").FontSize(FontMicro).TextColor(t.TextMuted)
				ui.Textf(c, "%d", s.noemaActiveLocusCount()).Bold().FontSize(FontTitle).TextColor(t.Success)
			})
			ui.Column(c).Grow(1).Padding(SpaceMD).Gap(SpaceXXS).Radius(RadiusSM).Background(t.Surface).Border(1, t.Border).Children(func() {
				ui.Text(c, "Max Lineage Depth").FontSize(FontMicro).TextColor(t.TextMuted)
				ui.Textf(c, "L%d", topo.MaxLineageDepth).Bold().FontSize(FontTitle)
			})
		})
	})
}

func (s *Studio) renderNoemaSpawnControlCard(c *ui.Context) {
	renderCard(c, "noema-spawn-card", cardOpts{Padding: SpaceMD, Gap: SpaceSM}, func() {
		ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(SpaceXS).Children(func() {
			ui.Text(c, "Parallel Field Fission").Bold().FontSize(FontSubhead)
			renderBadge(c, "noema-spawn-tag", "Attenuated Lineage", ToneMuted)
		})

		ui.Row(c.Key("noema-spawn-row-1")).FillWidth().Gap(SpaceSM).Children(func() {
			ui.PrimaryButton(c.Key("noema-spawn-1-btn"), "Spawn +1 Fork").
				Grow(1).
				Disabled(s.noemaBusy).
				OnClick(func() {
					s.spawnNoemaLoci(1, protocol.LocusRoleFork)
				})
			ui.Button(c.Key("noema-spawn-5-btn"), "Spawn +5 Parallel").
				Grow(1).
				Disabled(s.noemaBusy).
				OnClick(func() {
					s.spawnNoemaLoci(5, protocol.LocusRoleFork)
				})
		})

		ui.Row(c.Key("noema-spawn-row-2")).FillWidth().Gap(SpaceSM).Children(func() {
			ui.Button(c.Key("noema-spawn-10-btn"), "Spawn +10 Parallel").
				Grow(1).
				Disabled(s.noemaBusy).
				OnClick(func() {
					s.spawnNoemaLoci(10, protocol.LocusRoleFork)
				})
			ui.Button(c.Key("noema-spawn-shadow-btn"), "Spawn Shadow").
				Grow(1).
				Disabled(s.noemaBusy).
				OnClick(func() {
					s.spawnNoemaLoci(1, protocol.LocusRoleShadow)
				})
		})
	})
}

func (s *Studio) renderNoemaLociListCard(c *ui.Context, topo *protocol.NoemaTopologyResponse) {
	t := c.Theme()
	ordered := s.orderedNoemaLoci()

	renderCard(c, "noema-loci-card", cardOpts{Padding: SpaceMD, Gap: SpaceSM}, func() {
		ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(SpaceXS).Children(func() {
			ui.Text(c, "Active Loci").Bold().FontSize(FontSubhead)
			renderBadge(c, "noema-loci-count", fmt.Sprintf("%d active / %d total", s.noemaActiveLocusCount(), len(ordered)), ToneAccent)
		})

		if len(ordered) == 0 {
			renderEmptyState(c, "noema-loci-empty", "No Loci Registered", "Use Parallel Field Fission above to spawn forks or shadows.")
			return
		}

		const maxRenderedLoci = 16
		visible := ordered
		hiddenCount := 0
		if len(visible) > maxRenderedLoci {
			hiddenCount = len(visible) - maxRenderedLoci
			visible = visible[:maxRenderedLoci]
		}

		for i := range visible {
			loc := visible[i]
			locusID := loc.LocusID
			borderCol := t.Border
			if loc.Role == protocol.LocusRolePrime {
				borderCol = t.Accent.Alpha(AlphaBorder)
			} else if loc.Role == protocol.LocusRoleActingPrime {
				borderCol = t.Success.Alpha(AlphaBorder)
			}

			ui.Column(c.Key("noema-locus-"+locusID)).
				FillWidth().
				Padding(SpaceMD).
				Gap(SpaceXS).
				Radius(RadiusSM).
				Background(t.Surface).
				Border(1, borderCol).
				Children(func() {
					ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(SpaceXS).Wrap().Children(func() {
						ui.Text(c, locusID).Font("monospace").Bold().FontSize(FontCaption).SingleLine()
						ui.Row(c).AlignItems(ui.Center).Gap(SpaceXXS).Children(func() {
							renderNoemaRoleBadge(c, "noema-role-"+locusID, loc.Role)
							if loc.Healthy {
								renderBadge(c, "", "OK", ToneSuccess)
							} else {
								renderBadge(c, "", "DEGRADED", ToneDanger)
							}
						})
					})

					endpoint := loc.HostID
					if loc.BindAddr != nil && strings.TrimSpace(*loc.BindAddr) != "" {
						endpoint = fmt.Sprintf("%s · %s", loc.HostID, *loc.BindAddr)
					}
					ui.Textf(c, "%s · depth=%d · ratchet=#%d · sess=%d",
						endpoint, loc.LineageDepth, loc.RatchetStep, loc.ActiveSessions).
						Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted).SingleLine()

					ui.Textf(c, "prefix:%s · epoch=#%d", shortDigest(loc.CognitivePrefixHash), loc.FencingEpoch).
						Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted).SingleLine()

					if loc.Role != protocol.LocusRolePrime && loc.Role != protocol.LocusRoleRetired {
						ui.Row(c.Key("noema-locus-actions-"+locusID)).FillWidth().Gap(SpaceSM).Children(func() {
							ui.PrimaryButton(c.Key("noema-promote-"+locusID), "Promote → Prime").
								Grow(1).
								Disabled(s.noemaBusy).
								OnClick(func() {
									s.promoteNoemaLocus(locusID)
								})
							renderDangerButton(c, "noema-retire-"+locusID, "Retire", s.noemaBusy, func() {
								s.retireNoemaLocus(locusID)
							})
						})
					}
				})
		}

		if hiddenCount > 0 {
			ui.Textf(c, "+ %d additional parallel loci active in field", hiddenCount).
				Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted)
		}
	})
}

func (s *Studio) renderNoemaMitosisCard(c *ui.Context, topo *protocol.NoemaTopologyResponse) {
	t := c.Theme()
	latest := s.noemaLatestMitosisRun()

	renderCard(c, "noema-mitosis-card", cardOpts{Padding: SpaceLG, Gap: SpaceMD}, func() {
		ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(SpaceXS).Wrap().Children(func() {
			ui.Text(c, "Living Mitosis Hot Upgrade").Bold().FontSize(FontSubhead)
			if latest != nil {
				renderBadge(c, "noema-mitosis-stage", latest.Stage.DisplayLabel(), mitosisStageTone(latest.Stage))
			} else {
				renderBadge(c, "noema-mitosis-stage", "STANDBY", ToneMuted)
			}
		})

		ui.Row(c.Key("noema-mitosis-actions")).FillWidth().Gap(SpaceSM).Wrap().Children(func() {
			ui.PrimaryButton(c.Key("noema-mitosis-run-btn"), "Run Mitosis Upgrade").
				Shrink(0).
				Disabled(s.noemaBusy).
				OnClick(func() {
					s.triggerMitosisUpgrade(false)
				})
			ui.Button(c.Key("noema-mitosis-rollback-btn"), "Test Rollback (Simulate Failure)").
				Grow(1).
				Disabled(s.noemaBusy).
				OnClick(func() {
					s.triggerMitosisUpgrade(true)
				})
		})

		if latest == nil {
			renderEmptyState(c, "noema-mitosis-empty", "No Mitosis Runs Recorded", "Trigger Run Mitosis Upgrade to verify zero-downtime shadow handover.")
			return
		}

		dropTone := ToneSuccess
		if latest.DroppedRequests > 0 {
			dropTone = ToneDanger
		}
		ui.Row(c.Key("noema-mitosis-badges")).FillWidth().Gap(SpaceXS).Wrap().Children(func() {
			renderMonoBadge(c, "noema-dropped-badge", fmt.Sprintf("droppedRequests: %d", latest.DroppedRequests), dropTone)
			renderMonoBadge(c, "noema-latency-badge", fmt.Sprintf("handoverLatencyMs: %dms", latest.HandoverLatencyMs), ToneAccent)
			renderMonoBadge(c, "noema-epoch-delta", fmt.Sprintf("Epoch %d → %d", latest.StartEpoch, latest.CurrentEpoch), ToneNeutral)
			if latest.IsZeroDowntime() {
				renderBadge(c, "noema-zdt-badge", "ZERO-DOWNTIME", ToneSuccess)
			}
			if latest.RolledBack {
				renderBadge(c, "noema-rb-badge", "ROLLED BACK", ToneWarning)
			}
		})

		// 6-Phase Living Mitosis Progress Pipeline
		s.renderMitosisPipeline(c, latest)

		ui.Text(c, latest.Summary).FontSize(FontCaption).TextColor(t.Text)
		ui.Textf(c, "Run: %s · Sovereign: %s", latest.RunID, latest.ActiveSovereignLocusID).
			Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted).SingleLine()

		if len(latest.Steps) > 0 {
			ui.Divider(c)
			ui.Column(c.Key("noema-mitosis-steps-"+latest.RunID)).FillWidth().Gap(SpaceXS).Children(func() {
				for i, step := range latest.Steps {
					ui.Column(c.Key(fmt.Sprintf("mitosis-step-%s-%d", latest.RunID, i))).
						FillWidth().
						Padding(SpaceSM, SpaceMD).
						Gap(SpaceXXS).
						Radius(RadiusSM).
						Background(t.Surface).
						Border(1, t.Border).
						Children(func() {
							ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(SpaceXS).Children(func() {
								renderBadge(c, "", step.Stage.DisplayLabel(), mitosisStageTone(step.Stage))
								ui.Textf(c, "epoch=#%d · %dms", step.FencingEpoch, step.DurationMs).
									Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted)
							})
							ui.Text(c, step.Detail).FontSize(FontMicro).TextColor(t.TextMuted)
						})
				}
			})
		}
	})
}

func (s *Studio) renderMitosisPipeline(c *ui.Context, run *protocol.MitosisUpgradeRun) {
	t := c.Theme()
	terminalLabel := "Reclaimed"
	terminalTone := ToneSuccess
	if run.Stage == protocol.MitosisStageRolledBackToShadow {
		terminalLabel = "RolledBackToShadow"
		terminalTone = ToneWarning
	} else if run.Stage == protocol.MitosisStageAborted {
		terminalLabel = "Aborted"
		terminalTone = ToneDanger
	}

	phases := []struct {
		label string
		rank  int
	}{
		{"Shadow Spawned", 1},
		{"Encrypted Checkpoint", 2},
		{"Acting Prime", 3},
		{"Primary Upgraded", 4},
		{"Delta Sync", 5},
		{terminalLabel, 6},
	}

	reachedRank := mitosisStageRank(run.Stage)
	progress := float64(reachedRank) / 6.0
	if progress < 0 {
		progress = 0
	}
	if progress > 1 {
		progress = 1
	}

	barColor := t.Success
	if run.Stage == protocol.MitosisStageRolledBackToShadow {
		barColor = t.Warning
	} else if run.Stage == protocol.MitosisStageAborted {
		barColor = t.Danger
	}

	ui.Column(c.Key("noema-mitosis-pipeline")).FillWidth().Gap(SpaceXS).Children(func() {
		ui.Row(c.Key("noema-mitosis-chips")).FillWidth().Gap(SpaceXXS).Wrap().Children(func() {
			for idx, ph := range phases {
				tone := ToneMuted
				if run.Stage == protocol.MitosisStageRolledBackToShadow && ph.rank == 5 {
					// Delta sync skipped during primary rollback failover.
					tone = ToneMuted
				} else if ph.rank == 6 && reachedRank >= 6 {
					tone = terminalTone
				} else if reachedRank >= ph.rank {
					tone = ToneSuccess
				}
				renderMonoBadge(c, fmt.Sprintf("mitosis-ph-%d", idx), ph.label, tone)
			}
		})
		ui.Progress(c.Key("noema-mitosis-progress"), progress).
			FillWidth().
			Height(SpaceSM).
			TextColor(barColor).
			Label("Living Mitosis stage progress")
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
