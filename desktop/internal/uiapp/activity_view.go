package uiapp

import (
	"fmt"
	"strings"
	"time"

	"github.com/egoist/mygo/ui"

	"github.com/veritaswiki/animus/desktop/internal/i18n"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

// ThinkingBlock holds live and completed reasoning state for one assistant turn.
type ThinkingBlock struct {
	TurnID       string
	PhaseLabel   string
	FullText     string
	Summary      string
	ElapsedMs    uint64
	DurationMs   uint64
	FullTextLen  int
	Active       bool
	UserOverride *bool
}

// IsVisible reports whether this thinking block should be rendered under mode.
func (tb *ThinkingBlock) IsVisible(mode protocol.ThinkingDisplayMode) bool {
	if tb == nil {
		return false
	}
	return mode != protocol.ThinkingDisplayAlwaysHide
}

// IsExpanded reports whether the detailed reasoning trace is currently expanded.
func (tb *ThinkingBlock) IsExpanded(mode protocol.ThinkingDisplayMode) bool {
	if tb == nil || mode == protocol.ThinkingDisplayAlwaysHide {
		return false
	}
	if tb.UserOverride != nil {
		return *tb.UserOverride
	}
	return mode == protocol.ThinkingDisplayAlwaysExpand
}

// ToolActivityGroupState holds one grouped semantic tool execution block for a turn.
type ToolActivityGroupState struct {
	GroupID        string
	TurnID         string
	Status         string // "running" | "completed" | "failed" | "awaiting_approval"
	SemanticLabel  string
	CompletedCount uint32
	TotalCount     uint32
	DurationMs     uint64
	Steps          []protocol.ToolActivityStep
	UserOverride   *bool
}

// NeedsAttention reports whether the group has any failed or approval-gated step.
func (g *ToolActivityGroupState) NeedsAttention() bool {
	if g == nil {
		return false
	}
	if g.Status == "failed" || g.Status == "awaiting_approval" {
		return true
	}
	for _, st := range g.Steps {
		if st.Status == "failed" || st.Status == "awaiting_approval" {
			return true
		}
	}
	return false
}

// IsExpanded reports whether individual tool steps are expanded.
// Failed or awaiting-approval groups expand automatically unless explicitly collapsed.
func (g *ToolActivityGroupState) IsExpanded() bool {
	if g == nil {
		return false
	}
	if g.UserOverride != nil {
		return *g.UserOverride
	}
	return g.NeedsAttention()
}

// SelectedToolStep captures a step clicked by the user for Layer-3 detail inspection.
type SelectedToolStep struct {
	GroupID string
	Step    protocol.ToolActivityStep
}

// renderThinkingDisclosure renders Layer 1/3 progressive reasoning disclosure.
// Pure view function: zero goroutines or network I/O; zero ui.Hex() literals.
func (s *Studio) renderThinkingDisclosure(c *ui.Context, loc i18n.Locale, itemID string, tb *ThinkingBlock) {
	t := c.Theme()
	if tb.Active {
		c.After(250 * time.Millisecond)
	}
	expanded := tb.IsExpanded(s.prefs.ThinkingDisplay)
	dur := tb.DurationMs
	if tb.Active || dur == 0 {
		dur = tb.ElapsedMs
	}
	durText := formatDurationMs(dur)

	var label string
	var dotTone *Tone
	if tb.Active {
		accent := ToneAccent
		dotTone = &accent
		if tb.PhaseLabel != "" {
			label = i18n.T(loc, "canvas.thinking_live_phase", tb.PhaseLabel, durText)
		} else {
			label = i18n.T(loc, "canvas.thinking_live", durText)
		}
	} else {
		if tb.Summary != "" {
			label = i18n.T(loc, "canvas.thinking_done_summary", durText, tb.Summary)
		} else {
			label = i18n.T(loc, "canvas.thinking_done", durText)
		}
	}

	ui.Column(c.Key("think-box-" + itemID)).FillWidth().Gap(SpaceXS).Children(func() {
		renderDisclosureRow(c, "think-toggle-"+itemID, expanded, iconSpark, dotTone, label, "", func() {
			next := !expanded
			tb.UserOverride = &next
			s.chatList.HoldPlace()
		})

		if expanded {
			trace := strings.TrimSpace(tb.FullText)
			if trace == "" {
				trace = tb.Summary
			}
			if trace == "" {
				trace = i18n.T(loc, "canvas.thinking_trace_empty")
			}
			ui.Column(c.Key("think-trace-"+itemID)).
				FillWidth().
				Padding(SpaceXS, SpaceMD, SpaceXS, SpaceLG).
				BorderWidth(0, 0, 0, 2).
				BorderColor(t.Border).
				Children(func() {
					ui.Text(c, trace).FontSize(FontCaption).TextColor(t.TextMuted).Selectable()
				})
		}
	})
}

// renderToolActivityGroup renders Layer 2/3 semantic grouped tool execution blocks above assistant replies.
// Pure view function: zero goroutines or network I/O; zero ui.Hex() literals.
func (s *Studio) renderToolActivityGroup(c *ui.Context, loc i18n.Locale, itemID string, grp *ToolActivityGroupState) {
	t := c.Theme()
	expanded := grp.IsExpanded()
	tone := toolStepTone(grp.Status)
	label := formatToolGroupHeader(loc, grp)

	trailing := ""
	if grp.Status == "failed" {
		trailing = i18n.T(loc, "canvas.tools_failed_tag")
	} else if grp.Status == "awaiting_approval" {
		trailing = i18n.T(loc, "canvas.tools_approval_tag")
	}

	borderCol := t.Border
	bgCol := t.Surface
	if grp.NeedsAttention() {
		borderCol = toneColor(t, tone).Alpha(AlphaBorder)
		bgCol = toneColor(t, tone).Alpha(AlphaSubtle)
	}

	ui.Column(c.Key("tgrp-"+itemID+"-"+grp.GroupID)).
		FillWidth().
		Padding(SpaceXS, SpaceSM).
		Gap(SpaceXS).
		Radius(RadiusMD).
		Background(bgCol).
		Border(1, borderCol).
		Children(func() {
			renderDisclosureRow(c, "tgrp-toggle-"+itemID+"-"+grp.GroupID, expanded, nil, &tone, label, trailing, func() {
				next := !expanded
				grp.UserOverride = &next
				s.chatList.HoldPlace()
			})

			if expanded && len(grp.Steps) > 0 {
				ui.Column(c.Key("tgrp-steps-"+itemID+"-"+grp.GroupID)).
					FillWidth().
					Padding(SpaceXS, SpaceSM, SpaceXS, SpaceLG).
					Gap(SpaceXS).
					BorderWidth(1, 0, 0, 0).
					BorderColor(t.Border).
					Children(func() {
						for i := range grp.Steps {
							st := grp.Steps[i]
							stepCopy := st
							stepKey := fmt.Sprintf("step-%s-%s-%d", grp.GroupID, st.StepID, i)
							stTone := toolStepTone(st.Status)
							stepOpen := s.expandedStepIDs[st.StepID]

							ui.Column(c.Key(stepKey)).FillWidth().Gap(SpaceXXS).Children(func() {
								ui.ButtonBase(c.Key(stepKey+"-btn")).
									FillWidth().
									Padding(SpaceXXS, SpaceXS).
									Radius(RadiusSM).
									OnClick(func() {
										s.expandedStepIDs[stepCopy.StepID] = !s.expandedStepIDs[stepCopy.StepID]
										s.selectedToolStep = &SelectedToolStep{GroupID: grp.GroupID, Step: stepCopy}
										s.chatList.HoldPlace()
									}).
									Children(func() {
										ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(SpaceSM).Children(func() {
											ui.Row(c).Grow(1).AlignItems(ui.Center).Gap(SpaceSM).Children(func() {
												renderStatusDot(c, stTone)
												renderIcon(c, toolCategoryIcon(st.Category), 12, t.TextMuted)
												ui.Text(c, st.Title).FontSize(FontCaption).TextColor(t.Text).SingleLine()
											})
											metaParts := make([]string, 0, 3)
											if st.DiffSummary != nil && *st.DiffSummary != "" {
												metaParts = append(metaParts, *st.DiffSummary)
											}
											if st.ExitCode != nil {
												metaParts = append(metaParts, i18n.T(loc, "canvas.tools_step_exit", *st.ExitCode))
											}
											if st.DurationMs > 0 {
												metaParts = append(metaParts, formatDurationMs(st.DurationMs))
											}
											if len(metaParts) > 0 {
												ui.Text(c, strings.Join(metaParts, " · ")).
													Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted).SingleLine().Shrink(0)
											}
										})
									})

								if stepOpen {
									ui.Column(c.Key(stepKey+"-detail")).
										FillWidth().
										Padding(SpaceXS, SpaceMD).
										Gap(SpaceXXS).
										Radius(RadiusSM).
										Background(t.Background).
										Border(1, t.Border).
										Children(func() {
											if st.Target != nil && *st.Target != "" {
												renderHairlineKV(c, stepKey+"-tgt", i18n.T(loc, "changes.step_target"), *st.Target, true)
											}
											if st.DiffSummary != nil && *st.DiffSummary != "" {
												renderHairlineKV(c, stepKey+"-diff", i18n.T(loc, "changes.step_diff"), *st.DiffSummary, true)
											}
											if st.ExitCode != nil {
												renderHairlineKV(c, stepKey+"-exit", i18n.T(loc, "changes.step_exit_code"), fmt.Sprintf("%d", *st.ExitCode), true)
											}
											renderHairlineKV(c, stepKey+"-dur", i18n.T(loc, "changes.step_duration"), formatDurationMs(st.DurationMs), true)
										})
								}
							})
						}
					})
			}
		})
}

func formatToolGroupHeader(loc i18n.Locale, grp *ToolActivityGroupState) string {
	counts := map[string]int{}
	for _, st := range grp.Steps {
		counts[st.Category]++
	}
	order := []struct {
		cat string
		key string
	}{
		{"read", "canvas.tools_cat_read"},
		{"edit", "canvas.tools_cat_edit"},
		{"exec", "canvas.tools_cat_exec"},
		{"test", "canvas.tools_cat_test"},
		{"search", "canvas.tools_cat_search"},
		{"mesh", "canvas.tools_cat_mesh"},
	}
	parts := make([]string, 0, len(order))
	for _, o := range order {
		if n := counts[o.cat]; n > 0 {
			parts = append(parts, i18n.T(loc, o.key, n))
		}
	}
	breakdown := strings.Join(parts, " · ")
	dur := formatDurationMs(grp.DurationMs)
	total := grp.TotalCount
	if total == 0 {
		total = uint32(len(grp.Steps))
	}
	done := grp.CompletedCount
	if grp.Status == "running" {
		if breakdown != "" {
			return i18n.T(loc, "canvas.tools_running", done, total, breakdown, dur)
		}
		return i18n.T(loc, "canvas.tools_running_plain", done, total, dur)
	}
	if breakdown != "" {
		return i18n.T(loc, "canvas.tools_completed", total, breakdown, dur)
	}
	if strings.TrimSpace(grp.SemanticLabel) != "" {
		return fmt.Sprintf("%s · %s", grp.SemanticLabel, dur)
	}
	return i18n.T(loc, "canvas.tools_completed_plain", total, dur)
}
