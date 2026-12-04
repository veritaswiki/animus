package uiapp

import (
	"fmt"
	"math"
	"time"

	"github.com/egoist/mygo/ui"
	"github.com/egoist/mygo/ui/editor"

	"github.com/veritaswiki/animus/desktop/internal/i18n"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

// renderApprovalsPanel renders Panel 4: Pinned Pending Approvals (top focus),
// Active Memory & Expandable Snippets, Verified Causal Lessons, and Tool Permission Boundaries.
// Pure view function: zero goroutines or network I/O; zero ui.Hex() literals.
func (s *Studio) renderApprovalsPanel(c *ui.Context, loc i18n.Locale) {
	s.renderPinnedApprovalsSection(c, loc)
	s.renderActiveMemorySection(c, loc)
	s.renderPermissionBoundariesCard(c, loc)
}

func (s *Studio) renderPinnedApprovalsSection(c *ui.Context, loc i18n.Locale) {
	t := c.Theme()
	pending := s.pendingApprovalCount()
	avgRevert := s.aggregateRevertRate()
	revCol := t.Success
	if avgRevert > 0.15 {
		revCol = t.Danger
	} else if avgRevert > 0.08 {
		revCol = t.Warning
	}

	borderCol := t.Border
	if pending > 0 {
		borderCol = t.Warning.Alpha(AlphaBorder)
	}

	renderCard(c, "approvals-pinned-card", cardOpts{
		Padding:     SpaceLG,
		Gap:         SpaceMD,
		BorderColor: borderCol,
		HasBorder:   true,
	}, func() {
		ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Children(func() {
			ui.Row(c).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
				if pending > 0 {
					renderStatusDot(c, ToneWarning)
				}
				ui.Text(c, i18n.T(loc, "approvals.pending_heading")).Bold().FontSize(FontSubhead)
			})
			ui.Text(c, i18n.T(loc, "approvals.pending_count", pending)).
				Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted)
		})

		ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Children(func() {
			ui.Text(c, i18n.T(loc, "approvals.revert_rate_label")).FontSize(FontMicro).TextColor(t.TextMuted)
			ui.Textf(c, "%.1f%%", avgRevert*100).Bold().FontSize(FontCaption).TextColor(revCol)
		})

		if len(s.proposals) == 0 {
			renderEmptyState(c, "evo-empty", i18n.T(loc, "approvals.no_pending_title"), i18n.T(loc, "approvals.no_pending_body"))
			return
		}

		if len(s.proposals) > 1 {
			ui.Column(c.Key("evo-queue")).FillWidth().Gap(SpaceXXS).Children(func() {
				now := time.Now().UTC()
				for i := range s.proposals {
					prop := s.proposals[i]
					idx := i
					daysLeft := int(math.Ceil(prop.KillDate.Sub(now).Hours() / 24.0))
					killLabel := i18n.T(loc, "approvals.kill_date_days", daysLeft)
					if daysLeft <= 0 {
						killLabel = i18n.T(loc, "approvals.kill_date_expired")
					}
					renderMinimalRow(c, "evo-item-"+prop.ProposalID, i == s.selectedProposal, func() {
						s.selectedProposal = idx
					}, func() {
						ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
							ui.Row(c).Grow(1).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
								renderStatusDot(c, laneTone(prop.Lane))
								ui.Text(c, prop.Title).FontSize(FontCaption).SingleLine()
							})
							ui.Text(c, killLabel).Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted).Shrink(0)
						})
					})
				}
			})
		}

		if s.selectedProposal < 0 || s.selectedProposal >= len(s.proposals) {
			s.selectedProposal = 0
		}
		prop := s.proposals[s.selectedProposal]
		verdict := s.cardState.ApprovalVerdict(prop.ProposalID)
		pruneWarn := prop.RequiresPrune(time.Now().UTC(), 0.15)
		cached := s.cardState.proposalDiffEntry(prop.ProposalID, prop.TargetPath, prop.UnifiedDiff)
		diffSHA := cached.diffSHA256
		ds := cached.state

		ui.Column(c.Key("evo-detail-"+prop.ProposalID)).
			FillWidth().
			Padding(SpaceMD).
			Gap(SpaceSM).
			Radius(RadiusSM).
			Background(t.Surface).
			Border(1, t.Border).
			Children(func() {
				ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(SpaceXS).Children(func() {
					ui.Text(c, prop.Title).Bold().FontSize(FontBody).SingleLine()
					if pruneWarn {
						ui.Text(c, i18n.T(loc, "approvals.prune_due")).FontSize(FontMicro).TextColor(t.Danger).Shrink(0)
					}
				})
				ui.Text(c, prop.TargetPath).Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted).SingleLine()

				editor.DiffView(c.Key("evo-diff-"+prop.ProposalID), ds).FillWidth().Height(112).Radius(RadiusSM).Border(1, t.Border)

				if verdict != "" {
					vTone := ToneSuccess
					vText := i18n.T(loc, "cards.approved")
					if verdict == "rejected" {
						vTone = ToneDanger
						vText = i18n.T(loc, "cards.rejected")
					}
					renderBadge(c, "", i18n.T(loc, "changes.decision_prefix", vText), vTone)
				}

				disabled := verdict == "approved" || verdict == "rejected" || prop.Lane == protocol.ApprovalLaneClosed
				pid := prop.ProposalID
				ui.Row(c).FillWidth().Gap(SpaceSM).Children(func() {
					ui.Button(c.Key("evo-reject-"+pid), i18n.T(loc, "approvals.reject_change")).
						Grow(1).
						Disabled(disabled).
						OnClick(func() {
							s.submitApproval(pid, "reject:"+pid, "reject", diffSHA)
						})
					ui.PrimaryButton(c.Key("evo-approve-"+pid), i18n.T(loc, "approvals.approve_change")).
						Grow(1).
						Disabled(disabled).
						OnClick(func() {
							s.submitApproval(pid, "approve:"+pid, "approve", diffSHA)
						})
				})
			})
	})
}

func (s *Studio) renderActiveMemorySection(c *ui.Context, loc i18n.Locale) {
	t := c.Theme()

	renderCard(c, "mem-frame-card", cardOpts{Padding: SpaceLG, Gap: SpaceMD}, func() {
		ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(SpaceSM).Children(func() {
			ui.Text(c, i18n.T(loc, "approvals.memory_heading")).Bold().FontSize(FontSubhead)
			ui.Button(c.Key("mem-refresh-btn"), i18n.T(loc, "common.refresh")).OnClick(func() {
				s.refreshMemoryState()
			})
		})

		if s.memoryFrame != nil {
			frame := *s.memoryFrame
			maxBytes := frame.MaxBytes
			if maxBytes <= 0 {
				maxBytes = protocol.DefaultAiMemoryFrameMaxBytes
			}
			ratio := float64(frame.UsedBytes) / float64(maxBytes)
			budgetOK := frame.ValidateBudget()
			prefixOK := budgetOK && frame.PrefixHash != "" && frame.PrefixHash == frame.ComputeStablePrefixHash()

			barCol := t.Success
			statusKey := "approvals.cache_stable"
			statusTone := ToneSuccess
			if !budgetOK {
				barCol = t.Danger
				statusKey = "approvals.budget_exceeded"
				statusTone = ToneDanger
			} else if !prefixOK {
				barCol = t.Warning
				statusKey = "approvals.cache_drift"
				statusTone = ToneWarning
			}

			ui.Column(c).FillWidth().Gap(SpaceXS).Children(func() {
				ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Children(func() {
					ui.Text(c, i18n.T(loc, "approvals.working_budget")).FontSize(FontCaption).TextColor(t.TextMuted)
					ui.Textf(c, "%d / %d B", frame.UsedBytes, maxBytes).Font("monospace").FontSize(FontCaption).Bold()
				})
				ui.Progress(c.Key("mem-budget-bar"), min(max(ratio, 0), 1)).
					FillWidth().
					Height(SpaceSM).
					TextColor(barCol).
					Label(i18n.T(loc, "approvals.working_budget"))
				ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Children(func() {
					ui.Row(c).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
						renderStatusDot(c, statusTone)
						ui.Text(c, i18n.T(loc, statusKey)).FontSize(FontMicro).TextColor(toneColor(t, statusTone))
					})
					ui.Text(c, i18n.T(loc, "approvals.slots_summary", len(frame.Slots), frame.EvictedCount)).
						Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted)
				})
			})

			// On-demand expandable active memory snippets & sources
			if len(frame.Slots) > 0 {
				slotToggle := i18n.T(loc, "approvals.slots_toggle_show")
				if s.showMemorySlots {
					slotToggle = i18n.T(loc, "approvals.slots_toggle_hide")
				}
				renderDisclosureRow(c, "mem-slots-toggle", s.showMemorySlots, nil, nil, slotToggle, fmt.Sprintf("%d", len(frame.Slots)), func() {
					s.showMemorySlots = !s.showMemorySlots
				})
				if s.showMemorySlots {
					ui.Column(c.Key("mem-slots-list")).FillWidth().Gap(SpaceXS).Children(func() {
						for i, slot := range frame.Slots {
							ui.Column(c.Key(fmt.Sprintf("mem-slot-%d-%s", i, slot.SlotID))).
								FillWidth().
								Padding(SpaceSM, SpaceMD).
								Gap(SpaceXXS).
								Radius(RadiusSM).
								Background(t.Surface).
								Border(1, t.Border).
								Children(func() {
									src := string(slot.Kind)
									if slot.SourceRef != nil && *slot.SourceRef != "" {
										src = *slot.SourceRef
									}
									ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Children(func() {
										ui.Text(c, src).Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted).SingleLine()
										ui.Textf(c, "%d B", slot.ByteLen).Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted)
									})
									ui.Text(c, slot.Content).FontSize(FontCaption).TextColor(t.Text)
								})
						}
					})
				}
			}
		}

		ui.Button(c.Key("mem-decay-dryrun-btn"), i18n.T(loc, "approvals.run_decay_btn")).
			FillWidth().
			OnClick(func() {
				s.triggerMemoryDecay(true)
			})

		if rep := s.lastDecayReport; rep != nil {
			ui.Column(c.Key("mem-decay-report")).
				FillWidth().
				Padding(SpaceSM, SpaceMD).
				Gap(SpaceXXS).
				Radius(RadiusSM).
				Background(t.Surface).
				Border(1, t.Border).
				Children(func() {
					modeText := i18n.T(loc, "approvals.decay_applied")
					if rep.DryRun {
						modeText = i18n.T(loc, "approvals.decay_dry_run")
					}
					ui.Row(c).FillWidth().Justify(ui.SpaceBetween).Children(func() {
						ui.Text(c, i18n.T(loc, "approvals.decay_report_title")).Bold().FontSize(FontCaption)
						ui.Text(c, modeText).Font("monospace").FontSize(FontMicro).TextColor(t.Accent)
					})
					ui.Text(c, i18n.T(loc, "approvals.decay_stats", rep.EvaluatedEdges, rep.DecayedEdges, rep.PrunedEdges, rep.PreservedInvariants)).
						Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted)
					ui.Text(c, i18n.T(loc, "approvals.decay_utility", rep.AvgUtilityBefore, rep.AvgUtilityAfter)).
						Font("monospace").FontSize(FontMicro).TextColor(t.Success)
				})
		}

		// Verified causal lessons (clean compact rows)
		ui.Divider(c)
		renderSectionHeader(c, i18n.T(loc, "approvals.rules_heading"))
		topEdges := s.sortedCausalEdges(3)
		if len(topEdges) == 0 {
			renderEmptyState(c, "mem-graph-empty", i18n.T(loc, "approvals.rules_empty_title"), i18n.T(loc, "approvals.rules_empty_body"))
		} else {
			for i, edge := range topEdges {
				ui.Column(c.Key(fmt.Sprintf("causal-edge-%d-%s", i, edge.EdgeID))).
					FillWidth().
					Padding(SpaceSM, SpaceMD).
					Gap(SpaceXXS).
					Radius(RadiusSM).
					Background(t.Surface).
					Border(1, t.Border).
					Children(func() {
						ui.Text(c, edge.Invariant).Bold().FontSize(FontCaption).TextColor(t.Text)
						ui.Text(c, i18n.T(loc, "approvals.prevented_count", edge.PreventedFailures, edge.UtilityScore)).
							Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted)
					})
			}
		}
	})
}

func (s *Studio) renderPermissionBoundariesCard(c *ui.Context, loc i18n.Locale) {
	renderCard(c, "approvals-boundaries-card", cardOpts{Padding: SpaceLG, Gap: SpaceXS}, func() {
		renderSectionHeader(c, i18n.T(loc, "approvals.boundaries_heading"))
		renderHairlineKV(c, "bnd-ch", i18n.T(loc, "approvals.boundary_channel"), "~/"+s.spec.Channel.ProfileDirName(), true)
		renderHairlineKV(c, "bnd-sb", i18n.T(loc, "approvals.boundary_sandbox"), i18n.T(loc, "approvals.boundary_sandbox_val"), false)
		renderHairlineKV(c, "bnd-ap", i18n.T(loc, "approvals.boundary_approval"), i18n.T(loc, "approvals.boundary_approval_val"), false)
		renderHairlineKV(c, "bnd-pr", i18n.T(loc, "approvals.boundary_provider"), s.selectedMeshProvider.DisplayLabel(), false)
	})
}
