package uiapp

import (
	"fmt"
	"strings"

	"github.com/egoist/mygo/ui"

	"github.com/veritaswiki/animus/desktop/internal/i18n"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

type sessionChangedFile struct {
	Path      string
	Status    string
	DiffLabel string
}

// renderChangesPanel renders Panel 2: Live Workspace Git Changes, Layer-3 Step Detail,
// and Self-PR / Delivery 4-Layer Verification Gates using calm hairline-divided sections.
// Pure view function: zero goroutines or network I/O; zero ui.Hex() literals.
func (s *Studio) renderChangesPanel(c *ui.Context, loc i18n.Locale) {
	s.renderSessionChangesCard(c, loc)
	if s.selectedToolStep != nil {
		ui.Divider(c)
		s.renderSelectedToolStepCard(c, loc, s.selectedToolStep)
	}
	ui.Divider(c)
	s.renderDeliveryRunsCard(c, loc)
}

func (s *Studio) collectSessionChangedFiles() []sessionChangedFile {
	seen := map[string]bool{}
	var out []sessionChangedFile
	add := func(path, status, diff string) {
		path = strings.TrimSpace(path)
		if path == "" || seen[path] {
			return
		}
		seen[path] = true
		out = append(out, sessionChangedFile{Path: path, Status: status, DiffLabel: diff})
	}

	sess := s.activeSession()
	for _, it := range sess.Items {
		for _, grp := range it.ToolGroups {
			for _, st := range grp.Steps {
				if st.Target != nil && (st.Category == "edit" || st.DiffSummary != nil) {
					diff := ""
					if st.DiffSummary != nil {
						diff = *st.DiffSummary
					}
					add(*st.Target, "M", diff)
				}
			}
		}
		if it.Kind == TimelineCard && it.Card != nil {
			for _, blk := range it.Card.Blocks {
				if blk.Type == protocol.BlockTypeDiffApproval {
					for _, f := range blk.Files {
						add(f.Path, "M", fmt.Sprintf("+%d -%d", f.Additions, f.Deletions))
					}
				}
			}
		}
	}
	for _, prop := range s.proposals {
		if prop.TargetPath != "" && !strings.HasPrefix(prop.TargetPath, "acp.permission.") {
			add(prop.TargetPath, "M", string(prop.Lane))
		}
	}
	return out
}

func gitStatusTone(status string) Tone {
	switch strings.ToUpper(strings.TrimSpace(status)) {
	case "A", "??", "?":
		return ToneSuccess
	case "D":
		return ToneDanger
	case "R", "C":
		return ToneAccent
	default:
		return ToneWarning
	}
}

func (s *Studio) renderSessionChangesCard(c *ui.Context, loc i18n.Locale) {
	t := c.Theme()
	sess := s.activeSession()
	ws := s.workspaceChanges

	branch := sess.Branch
	if ws != nil && ws.Branch != "" {
		branch = ws.Branch
	} else if run := s.selectedSelfPrRun(); run != nil && run.WorktreeBranch != nil && *run.WorktreeBranch != "" {
		branch = *run.WorktreeBranch
	}
	if branch == "" {
		branch = "main"
	}

	renderInspectorSection(c, "changes-files-section", SpaceMD, func() {
		ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(SpaceSM).Children(func() {
			ui.Text(c, i18n.T(loc, "changes.heading")).Bold().FontSize(FontSubhead)
			ui.Button(c.Key("changes-refresh-btn"), i18n.T(loc, "common.refresh")).
				Disabled(s.workspaceChangesLoading).
				OnClick(func() {
					s.refreshWorkspaceChanges()
				})
		})

		if ws != nil {
			if ws.Cwd != "" {
				renderHairlineKV(c, "changes-cwd-kv", i18n.T(loc, "changes.workspace_cwd"), ws.Cwd, true)
			}
			if ws.IsGitRepo {
				renderHairlineKV(c, "changes-branch-kv", i18n.T(loc, "changes.worktree_branch"), branch, true)
			} else {
				ui.Text(c, i18n.T(loc, "changes.not_git_repo")).FontSize(FontCaption).TextColor(t.TextMuted)
				return
			}
			if len(ws.Files) == 0 {
				ui.Text(c, i18n.T(loc, "changes.working_tree_clean")).FontSize(FontCaption).TextColor(t.TextMuted)
				return
			}
			ui.Column(c.Key("changes-git-files")).FillWidth().Gap(SpaceXS).Children(func() {
				renderSectionHeader(c, i18n.T(loc, "changes.changed_files"))
				for i, f := range ws.Files {
					stLabel := strings.TrimSpace(f.Status)
					if stLabel == "" {
						stLabel = "M"
					}
					diffStat := ""
					if f.Additions > 0 || f.Deletions > 0 {
						diffStat = fmt.Sprintf("+%d -%d", f.Additions, f.Deletions)
					}
					ui.Row(c.Key(fmt.Sprintf("git-file-%d", i))).
						FillWidth().
						Padding(SpaceXS, SpaceSM).
						Radius(RadiusSM).
						Background(t.SurfaceHover).
						AlignItems(ui.Center).
						Justify(ui.SpaceBetween).
						Gap(SpaceSM).
						Children(func() {
							ui.Row(c).Grow(1).AlignItems(ui.Center).Gap(SpaceSM).Children(func() {
								ui.Text(c, stLabel).Font("monospace").Bold().FontSize(FontMicro).TextColor(toneColor(t, gitStatusTone(stLabel))).Shrink(0)
								ui.Text(c, f.Path).Font("monospace").FontSize(FontMicro).TextColor(t.Text).SingleLine()
							})
							if diffStat != "" {
								ui.Text(c, diffStat).Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted).SingleLine().Shrink(0)
							}
						})
				}
			})
			return
		}

		renderHairlineKV(c, "changes-branch-kv", i18n.T(loc, "changes.worktree_branch"), branch, true)
		files := s.collectSessionChangedFiles()
		if len(files) == 0 {
			ui.Text(c, i18n.T(loc, "changes.no_changes")).FontSize(FontCaption).TextColor(t.TextMuted)
			return
		}

		ui.Column(c.Key("changes-files-list")).FillWidth().Gap(SpaceXS).Children(func() {
			renderSectionHeader(c, i18n.T(loc, "changes.changed_files"))
			for i, f := range files {
				ui.Row(c.Key(fmt.Sprintf("chg-file-%d", i))).
					FillWidth().
					Padding(SpaceXS, SpaceSM).
					Radius(RadiusSM).
					Background(t.SurfaceHover).
					AlignItems(ui.Center).
					Justify(ui.SpaceBetween).
					Gap(SpaceSM).
					Children(func() {
						ui.Row(c).Grow(1).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
							renderIcon(c, iconEdit, 12, t.TextMuted)
							ui.Text(c, f.Path).Font("monospace").FontSize(FontMicro).TextColor(t.Text).SingleLine()
						})
						if f.DiffLabel != "" {
							ui.Text(c, f.DiffLabel).Font("monospace").FontSize(FontMicro).TextColor(t.Success).SingleLine().Shrink(0)
						}
					})
			}
		})
	})
}

func (s *Studio) renderSelectedToolStepCard(c *ui.Context, loc i18n.Locale, sel *SelectedToolStep) {
	t := c.Theme()
	st := sel.Step
	renderInspectorSection(c, "changes-selected-step", SpaceXS, func() {
		ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Children(func() {
			ui.Row(c).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
				renderStatusDot(c, toolStepTone(st.Status))
				ui.Text(c, i18n.T(loc, "changes.selected_step")).Bold().FontSize(FontCaption)
			})
			ui.ButtonBase(c.Key("changes-step-clear")).
				Padding(SpaceXXS, SpaceXS).
				Radius(RadiusSM).
				OnClick(func() {
					s.selectedToolStep = nil
				}).
				Children(func() {
					renderIcon(c, iconClose, 12, t.TextMuted)
				})
		})
		ui.Text(c, st.Title).Bold().FontSize(FontBody)
		if st.Target != nil && *st.Target != "" {
			renderHairlineKV(c, "sel-st-tgt", i18n.T(loc, "changes.step_target"), *st.Target, true)
		}
		if st.DiffSummary != nil && *st.DiffSummary != "" {
			renderHairlineKV(c, "sel-st-diff", i18n.T(loc, "changes.step_diff"), *st.DiffSummary, true)
		}
		if st.ExitCode != nil {
			renderHairlineKV(c, "sel-st-exit", i18n.T(loc, "changes.step_exit_code"), fmt.Sprintf("%d", *st.ExitCode), true)
		}
		renderHairlineKV(c, "sel-st-dur", i18n.T(loc, "changes.step_duration"), formatDurationMs(st.DurationMs), true)
	})
}

func (s *Studio) renderDeliveryRunsCard(c *ui.Context, loc i18n.Locale) {
	t := c.Theme()

	renderInspectorSection(c, "selfpr-center-section", SpaceMD, func() {
		ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(SpaceXS).Children(func() {
			ui.Text(c, i18n.T(loc, "changes.delivery_heading")).Bold().FontSize(FontSubhead)
			ui.Text(c, i18n.T(loc, "changes.runs_count", len(s.selfImproveRuns))).
				Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted)
		})

		ui.Row(c).FillWidth().Gap(SpaceXS).Children(func() {
			ui.PrimaryButton(c.Key("self-critique-dryrun-btn"), i18n.T(loc, "changes.self_critique_btn")).
				Grow(1).
				OnClick(func() {
					s.triggerSelfImprove(true)
				})
			ui.Button(c.Key("selfpr-hotreload-btn"), i18n.T(loc, "changes.hot_reload_btn")).
				OnClick(func() {
					s.triggerHotReload()
				})
		})

		if hr := s.lastHotReload; hr != nil {
			ui.Text(c, i18n.T(loc, "changes.reload_status", hr.Generation, hr.ActiveGeneCount, hr.ActiveRuleCount)).
				Font("monospace").FontSize(FontMicro).TextColor(t.Success).SingleLine()
		}

		if len(s.selfImproveRuns) == 0 {
			renderEmptyState(c, "selfpr-empty", i18n.T(loc, "changes.no_runs_title"), i18n.T(loc, "changes.no_runs_body"))
			return
		}

		if len(s.selfImproveRuns) > 1 {
			ui.Column(c.Key("selfpr-list")).FillWidth().Gap(SpaceXXS).Children(func() {
				limit := min(len(s.selfImproveRuns), 3)
				for i := 0; i < limit; i++ {
					run := s.selfImproveRuns[i]
					idx := i
					renderMinimalRow(c, "selfpr-item-"+run.RunID, i == s.selectedSelfPrIdx, func() {
						s.selectedSelfPrIdx = idx
					}, func() {
						ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
							ui.Row(c).Grow(1).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
								renderStatusDot(c, selfPrStageTone(run.Stage))
								ui.Text(c, run.Defect.Title).FontSize(FontCaption).SingleLine()
							})
							ui.Text(c, string(run.Defect.Severity)).Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted).Shrink(0)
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
			Gap(SpaceSM).
			Radius(RadiusSM).
			Background(t.SurfaceHover).
			Children(func() {
				ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
					ui.Text(c, runCopy.Defect.Title).Bold().FontSize(FontBody).SingleLine()
					gateTone := ToneDanger
					gateSummary := i18n.T(loc, "changes.gates_blocked")
					if allPassed {
						gateTone = ToneSuccess
						gateSummary = i18n.T(loc, "changes.gates_passed")
					}
					ui.Row(c).AlignItems(ui.Center).Gap(SpaceXS).Shrink(0).Children(func() {
						renderStatusDot(c, gateTone)
						ui.Text(c, gateSummary).FontSize(FontMicro).TextColor(toneColor(t, gateTone))
					})
				})

				if runCopy.PRNumber != nil {
					br := ""
					if runCopy.WorktreeBranch != nil {
						br = *runCopy.WorktreeBranch
					}
					ui.Text(c, i18n.T(loc, "changes.pr_ref", *runCopy.PRNumber, br)).
						Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted).SingleLine()
				}

				ui.Column(c.Key("selfpr-gates-" + runCopy.RunID)).FillWidth().Gap(SpaceXXS).Children(func() {
					for _, layer := range protocol.RequiredVerificationLayers {
						res, ok := runCopy.FindLayerResult(layer)
						tone := ToneMuted
						mark := i18n.T(loc, "changes.gate_pending")
						if ok && res.Passed {
							tone = ToneSuccess
							mark = i18n.T(loc, "changes.gate_pass")
						} else if ok && !res.Passed {
							tone = ToneDanger
							mark = i18n.T(loc, "changes.gate_fail")
						}
						ui.Row(c.Key(fmt.Sprintf("gate-%s-%s", runCopy.RunID, layer))).
							FillWidth().
							Justify(ui.SpaceBetween).
							AlignItems(ui.Center).
							Children(func() {
								ui.Row(c).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
									renderStatusDot(c, tone)
									ui.Text(c, localizedVerificationLayer(loc, layer)).FontSize(FontCaption).TextColor(t.Text)
								})
								ui.Text(c, mark).Font("monospace").FontSize(FontMicro).TextColor(toneColor(t, tone))
							})
					}
				})

				killDateStr := i18n.T(loc, "common.none")
				if runCopy.KillDate != nil && len(*runCopy.KillDate) >= 10 {
					killDateStr = (*runCopy.KillDate)[:10]
				}
				ui.Text(c, i18n.T(loc, "changes.revert_delta", runCopy.FormatRevertComparison(), killDateStr)).
					Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted).SingleLine()

				if verdict != "" {
					vText := i18n.T(loc, "cards.approved")
					vTone := ToneSuccess
					if verdict == "rejected" {
						vText = i18n.T(loc, "cards.rejected")
						vTone = ToneDanger
					}
					renderBadge(c, "", i18n.T(loc, "changes.decision_prefix", vText), vTone)
				}

				decided := verdict == "approved" || verdict == "rejected" ||
					runCopy.Stage == protocol.SelfPrStageHotReloaded || runCopy.Stage == protocol.SelfPrStageRejected
				canApprove := allPassed && !decided && !runCopy.DryRun

				ui.Row(c).FillWidth().Gap(SpaceSM).Children(func() {
					ui.Button(c.Key("selfpr-reject-"+runCopy.RunID), i18n.T(loc, "changes.reject_delivery")).
						Grow(1).
						Disabled(decided).
						OnClick(func() {
							s.decideSelfPrRun(runCopy, "reject")
						})
					ui.PrimaryButton(c.Key("selfpr-approve-"+runCopy.RunID), i18n.T(loc, "changes.approve_delivery")).
						Grow(1).
						Disabled(!canApprove).
						OnClick(func() {
							s.decideSelfPrRun(runCopy, "approve")
						})
				})
			})
	})
}

func localizedVerificationLayer(loc i18n.Locale, layer protocol.VerificationLayerKind) string {
	switch layer {
	case protocol.LayerPrivacyScan:
		return i18n.T(loc, "changes.gate_privacy")
	case protocol.LayerArchCheck:
		return i18n.T(loc, "changes.gate_arch")
	case protocol.LayerUnitAndContractTests:
		return i18n.T(loc, "changes.gate_tests")
	case protocol.LayerShadowReplay:
		return i18n.T(loc, "changes.gate_replay")
	default:
		return layer.ShortLabel()
	}
}
