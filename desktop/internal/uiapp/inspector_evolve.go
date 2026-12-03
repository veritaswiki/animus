package uiapp

import (
	"fmt"
	"math"
	"strings"
	"time"

	"github.com/egoist/mygo/ui"
	"github.com/egoist/mygo/ui/editor"

	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

// renderEvolutionTab renders the v0.2.0 Autonomous Self-PR Approval Center alongside
// Self-Evolution Telemetry and Guarded Diff proposals.
// Pure view function: zero goroutines or network I/O.
func (s *Studio) renderEvolutionTab(c *ui.Context) {
	s.renderSelfPrCenterCard(c)
	s.renderLegacyEvolutionSection(c)
}

func (s *Studio) renderSelfPrCenterCard(c *ui.Context) {
	t := c.Theme()

	renderCard(c, "selfpr-center-card", cardOpts{Padding: SpaceMD, Gap: SpaceSM}, func() {
		ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(SpaceXS).Children(func() {
			ui.Text(c, "Self-PR Approval Center").Bold().FontSize(FontSubhead)
			ui.Row(c).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
				renderBadge(c, "", fmt.Sprintf("%d runs", len(s.selfImproveRuns)), ToneAccent)
				if s.lastHotReload != nil {
					renderMonoBadge(c, "", fmt.Sprintf("gen #%d", s.lastHotReload.Generation), ToneSuccess)
				}
			})
		})

		ui.Row(c).FillWidth().Gap(SpaceXS).Children(func() {
			ui.PrimaryButton(c.Key("self-critique-dryrun-btn"), "Trigger Self-Critique (Dry-Run)").
				Grow(1).
				OnClick(func() {
					s.triggerSelfImprove(true)
				})
			ui.Button(c.Key("selfpr-hotreload-btn"), "Hot Reload").
				OnClick(func() {
					s.triggerHotReload()
				})
		})

		if hr := s.lastHotReload; hr != nil {
			ui.Textf(c, "Reload gen #%d · %d genes · %d rules · card=%t",
				hr.Generation, hr.ActiveGeneCount, hr.ActiveRuleCount, hr.AgentCardRebuilt).
				Font("monospace").FontSize(FontMicro).TextColor(t.Success).SingleLine()
		}

		if len(s.selfImproveRuns) == 0 {
			renderEmptyState(c, "selfpr-empty", "No Self-PR Runs", "Trigger Self-Critique (Dry-Run) to diagnose defects and run 4-layer gate verification.")
			return
		}

		// Compact selectable list when >1 run exists; always show active run detail cleanly.
		if len(s.selfImproveRuns) > 1 {
			ui.Column(c.Key("selfpr-list")).FillWidth().Gap(SpaceXXS).Children(func() {
				limit := min(len(s.selfImproveRuns), 3)
				for i := 0; i < limit; i++ {
					run := s.selfImproveRuns[i]
					idx := i
					renderSelectableCard(c, "selfpr-item-"+run.RunID, i == s.selectedSelfPrIdx, func() {
						s.selectedSelfPrIdx = idx
					}, func() {
						ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
							ui.Text(c, run.Defect.Title).Bold().FontSize(FontCaption).SingleLine()
							renderBadge(c, "", string(run.Stage), selfPrStageTone(run.Stage))
						})
					})
				}
			})
		}

		run := s.selectedSelfPrRun()
		if run == nil {
			return
		}
		runCopy := *run
		allPassed := runCopy.AllGatesPassed()
		verdict := s.selfPrVerdicts[runCopy.RunID]

		ui.Column(c.Key("selfpr-detail-"+runCopy.RunID)).
			FillWidth().
			Padding(SpaceMD).
			Gap(SpaceXS).
			Radius(RadiusSM).
			Background(t.Surface).
			Border(1, t.Border).
			Children(func() {
				ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Gap(SpaceXS).Wrap().Children(func() {
					ui.Text(c, runCopy.Defect.Title).Bold().FontSize(FontBody).SingleLine()
					ui.Row(c).Gap(SpaceXXS).AlignItems(ui.Center).Children(func() {
						renderBadge(c, "", strings.ToUpper(string(runCopy.Defect.Severity)), defectSeverityTone(runCopy.Defect.Severity))
						renderBadge(c, "", string(runCopy.Stage), selfPrStageTone(runCopy.Stage))
					})
				})

				// 4-Layer Automated Verification Gate Strip: Privacy / Arch / Tests / Shadow Replay
				ui.Row(c.Key("selfpr-gates-"+runCopy.RunID)).FillWidth().Gap(SpaceXXS).Wrap().Children(func() {
					for _, layer := range protocol.RequiredVerificationLayers {
						res, ok := runCopy.FindLayerResult(layer)
						lbl := layer.ShortLabel()
						tone := ToneMuted
						mark := "PENDING"
						if ok && res.Passed {
							tone = ToneSuccess
							mark = "PASS"
						} else if ok && !res.Passed {
							tone = ToneDanger
							mark = "FAIL"
						}
						renderMonoBadge(c, fmt.Sprintf("gate-%s-%s", runCopy.RunID, layer), fmt.Sprintf("%s:%s", lbl, mark), tone)
					}
					if allPassed {
						renderBadge(c, "", "4/4 GATES", ToneSuccess)
					} else {
						renderBadge(c, "", "GATES BLOCKED", ToneDanger)
					}
				})

				// diffSha256, Kill Date & Revert Rate comparison
				diffDigest := "none"
				if runCopy.DiffSHA256 != nil && *runCopy.DiffSHA256 != "" {
					diffDigest = shortDigest(*runCopy.DiffSHA256)
				}
				killDateStr := "n/a"
				if runCopy.KillDate != nil && len(*runCopy.KillDate) >= 10 {
					killDateStr = (*runCopy.KillDate)[:10]
				}
				ui.Textf(c, "diffSha256:%s · Kill Date: %s · Revert: %s",
					diffDigest, killDateStr, runCopy.FormatRevertComparison()).
					Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted).SingleLine()

				if verdict != "" {
					renderBadge(c, "", "GUARDED DECISION: "+strings.ToUpper(verdict), ToneAccent)
				}

				decided := verdict == "approved" || verdict == "rejected" ||
					runCopy.Stage == protocol.SelfPrStageHotReloaded || runCopy.Stage == protocol.SelfPrStageRejected
				canApprove := allPassed && !decided && !runCopy.DryRun

				ui.Row(c).FillWidth().Gap(SpaceSM).Children(func() {
					ui.Button(c.Key("selfpr-reject-"+runCopy.RunID), "Reject PR").
						Grow(1).
						Disabled(decided).
						OnClick(func() {
							s.decideSelfPrRun(runCopy, "reject")
						})
					ui.PrimaryButton(c.Key("selfpr-approve-"+runCopy.RunID), "Guarded Approve").
						Grow(1).
						Disabled(!canApprove).
						OnClick(func() {
							s.decideSelfPrRun(runCopy, "approve")
						})
				})
			})
	})
}

func (s *Studio) renderLegacyEvolutionSection(c *ui.Context) {
	t := c.Theme()

	avgRevert := s.aggregateRevertRate()
	revCol := t.Success
	if avgRevert > 0.15 {
		revCol = t.Danger
	} else if avgRevert > 0.08 {
		revCol = t.Warning
	}

	renderCard(c, "evo-meter-card", cardOpts{Padding: SpaceMD, Gap: SpaceSM}, func() {
		ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Children(func() {
			ui.Text(c, "Self-Evolution Telemetry").Bold().FontSize(FontSubhead)
			renderBadge(c, "", fmt.Sprintf("%d queued", len(s.proposals)), ToneAccent)
		})
		ui.Row(c).FillWidth().Justify(ui.SpaceBetween).Children(func() {
			ui.Text(c, "Revert Rate (Prune Gate <= 15%)").FontSize(FontCaption).TextColor(t.TextMuted)
			ui.Textf(c, "%.1f%%", avgRevert*100).Bold().FontSize(FontBody).TextColor(revCol)
		})
		ui.Progress(c.Key("revert-rate-bar"), min(max(avgRevert, 0), 1)).
			FillWidth().
			Height(SpaceSM).
			TextColor(revCol).
			Label("Evolution revert rate")
	})

	if len(s.proposals) == 0 {
		renderEmptyState(c, "evo-empty", "No Proposals Pending", "Guarded self-evolution proposals from animus-daemon will appear here for diff review.")
		return
	}

	ui.Column(c.Key("evo-queue")).FillWidth().Gap(SpaceXS).Children(func() {
		now := time.Now().UTC()
		for i := range s.proposals {
			prop := s.proposals[i]
			idx := i
			daysLeft := int(math.Ceil(prop.KillDate.Sub(now).Hours() / 24.0))
			killLabel := fmt.Sprintf("Kill Date: %dd", daysLeft)
			if daysLeft <= 0 {
				killLabel = "KILL DATE EXPIRED"
			}

			renderSelectableCard(c, "evo-item-"+prop.ProposalID, i == s.selectedProposal, func() {
				s.selectedProposal = idx
			}, func() {
				ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Gap(SpaceXS).Wrap().Children(func() {
					ui.Text(c, prop.Title).Bold().FontSize(FontBody).SingleLine()
					ui.Row(c).Gap(SpaceXXS).Children(func() {
						renderBadge(c, "", strings.ToUpper(string(prop.Component)), ToneNeutral)
						renderBadge(c, "", string(prop.Lane), laneTone(prop.Lane))
						renderBadge(c, "", string(prop.Verdict), verdictTone(prop.Verdict))
						renderBadge(c, "", killLabel, ToneMuted)
					})
				})
			})
		}
	})

	if s.selectedProposal < 0 || s.selectedProposal >= len(s.proposals) {
		s.selectedProposal = 0
	}
	prop := s.proposals[s.selectedProposal]
	verdict := s.cardState.ApprovalVerdict(prop.ProposalID)
	pruneWarn := prop.RequiresPrune(time.Now().UTC(), 0.15)
	cached := s.cardState.proposalDiffEntry(prop.ProposalID, prop.TargetPath, prop.UnifiedDiff)
	diffSHA := cached.diffSHA256
	ds := cached.state

	renderCard(c, "evo-detail-"+prop.ProposalID, cardOpts{Padding: SpaceMD, Gap: SpaceSM}, func() {
		ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Children(func() {
			ui.Text(c, prop.TargetPath).Font("monospace").FontSize(FontCaption).Bold()
			if pruneWarn {
				renderBadge(c, "", "PRUNE DUE", ToneDanger)
			}
		})
		ui.Textf(c, "Kill Date: %s · Revert Rate: %.1f%% · Goal: %s", prop.KillDate.Format("2006-01-02"), prop.RevertRate*100, prop.QuantifiedGoal).
			Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted).SingleLine()

		editor.DiffView(c.Key("evo-diff-"+prop.ProposalID), ds).FillWidth().Height(104).Radius(RadiusSM).Border(1, t.Border)

		if verdict != "" {
			renderBadge(c, "", "DECISION: "+strings.ToUpper(verdict), ToneAccent)
		}

		disabled := verdict == "approved" || verdict == "rejected" || prop.Lane == protocol.ApprovalLaneClosed
		pid := prop.ProposalID
		ui.Row(c).FillWidth().Gap(SpaceMD).Children(func() {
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
