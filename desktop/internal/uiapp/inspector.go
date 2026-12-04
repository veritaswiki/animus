package uiapp

import (
	"fmt"

	"github.com/egoist/mygo/ui"

	"github.com/veritaswiki/animus/desktop/internal/i18n"
)

// renderInspector renders the collapsible 4-panel Context Studio (Pulse | Changes | Field | Approvals)
// or the independent Artifact Side Preview when activated.
// Pure view function: zero goroutines or network I/O; zero ui.Hex() literals.
func (s *Studio) renderInspector(c *ui.Context, loc i18n.Locale) {
	t := c.Theme()

	ui.Column(c.Key("inspector-root")).
		Fill().
		Background(t.Surface).
		BorderWidth(0, 0, 0, 1).
		BorderColor(t.Border).
		Children(func() {
			// If an independent Artifact Side Preview is open, dedicate the right surface to it cleanly.
			if s.previewArtifactItemID != "" {
				s.renderArtifactSidePreview(c, loc)
				return
			}

			pendingApprovals := s.pendingApprovalCount()

			// Clean 4-panel single-row tab strip (zero wrapping, zero pills)
			ui.Row(c.Key("inspector-tabs")).
				FillWidth().
				Padding(SpaceSM, SpaceMD).
				Gap(SpaceXS).
				AlignItems(ui.Center).
				BorderWidth(0, 0, 1, 0).
				BorderColor(t.Border).
				Children(func() {
					tabs := []struct {
						idx   int
						label string
						badge int
					}{
						{InspectorTabPulse, i18n.T(loc, "studio.tab_pulse"), 0},
						{InspectorTabChanges, i18n.T(loc, "studio.tab_changes"), 0},
						{InspectorTabField, i18n.T(loc, "studio.tab_field"), 0},
						{InspectorTabApprovals, i18n.T(loc, "studio.tab_approvals"), pendingApprovals},
					}
					for _, tab := range tabs {
						tabIdx := tab.idx
						active := s.inspectorTab == tabIdx
						bg := ui.Transparent
						fg := t.TextMuted
						if active {
							bg = t.SurfaceHover
							fg = t.Text
						}
						ui.ButtonBase(c.Key(fmt.Sprintf("insp-tab-%d", tabIdx))).
							Grow(1).
							Padding(SpaceXS, SpaceSM).
							Radius(RadiusSM).
							Background(bg).
							Label(tab.label).
							OnClick(func() {
								s.inspectorTab = tabIdx
							}).
							Children(func() {
								ui.Row(c).FillWidth().Justify(ui.Center).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
									el := ui.Text(c, tab.label).FontSize(FontCaption).TextColor(fg).SingleLine()
									if active {
										el.Bold()
									}
									if tab.badge > 0 {
										renderStatusDot(c, ToneWarning)
										ui.Textf(c, "%d", tab.badge).Font("monospace").FontSize(FontMicro).TextColor(t.Warning)
									}
								})
							})
					}
				})

			// Active panel scroll container
			ui.Scroll(c.Key("inspector-scroll")).
				Grow(1).
				FillWidth().
				Padding(SpaceLG).
				Gap(SpaceLG).
				Children(func() {
					switch s.inspectorTab {
					case InspectorTabPulse:
						s.renderPulsePanel(c, loc)
					case InspectorTabChanges:
						s.renderChangesPanel(c, loc)
					case InspectorTabField:
						s.renderFieldPanel(c, loc)
					case InspectorTabApprovals:
						s.renderApprovalsPanel(c, loc)
					}
				})
		})
}

func (s *Studio) renderArtifactSidePreview(c *ui.Context, loc i18n.Locale) {
	t := c.Theme()
	item := s.findTimelineItemByID(s.previewArtifactItemID)

	ui.Row(c.Key("artifact-preview-bar")).
		FillWidth().
		Padding(SpaceSM, SpaceLG).
		AlignItems(ui.Center).
		Justify(ui.SpaceBetween).
		BorderWidth(0, 0, 1, 0).
		BorderColor(t.Border).
		Children(func() {
			ui.Row(c).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
				renderIcon(c, iconSplit, 13, t.TextMuted)
				ui.Text(c, i18n.T(loc, "studio.artifact_title")).Bold().FontSize(FontCaption)
			})
			ui.Button(c.Key("artifact-preview-back"), i18n.T(loc, "studio.artifact_back")).OnClick(func() {
				s.closeArtifactPreview()
			})
		})

	ui.Scroll(c.Key("artifact-preview-scroll")).Grow(1).FillWidth().Padding(SpaceLG).Gap(SpaceMD).Children(func() {
		if item == nil {
			ui.Text(c, i18n.T(loc, "common.none")).FontSize(FontCaption).TextColor(t.TextMuted)
			return
		}
		if item.Kind == TimelineWidget && item.WidgetEntry != nil {
			entry := item.WidgetEntry
			ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Children(func() {
				ui.Text(c, entry.Title).Bold().FontSize(FontSubhead)
				ui.Row(c).AlignItems(ui.Center).Gap(SpaceXXS).Children(func() {
					renderIcon(c, iconShield, 12, t.TextMuted)
					ui.Text(c, i18n.T(loc, "canvas.artifact_sandbox")).FontSize(FontMicro).TextColor(t.TextMuted)
				})
			})
			if entry.View != nil {
				ui.WebView(c.Key("side-wv-"+entry.ID), entry.View).
					FillWidth().
					Height(max(entry.CurrentHeight(), 360)).
					Radius(RadiusMD).
					Border(1, t.Border)
			} else {
				renderEmptyState(c, "side-wv-fallback-"+entry.ID, entry.Summary, i18n.T(loc, "canvas.artifact_fallback"))
			}
			return
		}
		if item.Kind == TimelineCard && item.Card != nil {
			RenderCardSchema(c, "side-"+item.ID, loc, item.Card, s.cardState, s.submitApproval, s.handleCardAction)
		}
	})
}

// renderPulsePanel renders Panel 1: Context & Efficiency Pulse.
func (s *Studio) renderPulsePanel(c *ui.Context, loc i18n.Locale) {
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

	statusKey := "pulse.status_healthy"
	statusTone := ToneSuccess
	if m.RolloverRecommended {
		statusKey = "pulse.status_rollover"
		statusTone = ToneWarning
	}

	renderCard(c, "pulse-meter-card", cardOpts{Padding: SpaceLG, Gap: SpaceMD}, func() {
		ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Children(func() {
			ui.Text(c, i18n.T(loc, "pulse.heading")).Bold().FontSize(FontSubhead)
			ui.Row(c).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
				renderStatusDot(c, statusTone)
				ui.Text(c, i18n.T(loc, statusKey)).FontSize(FontCaption).TextColor(toneColor(t, statusTone))
			})
		})

		// Context window utilization bar (e.g. 15% · 148k / 1.0M)
		ui.Column(c).FillWidth().Gap(SpaceXS).Children(func() {
			ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Children(func() {
				ui.Text(c, i18n.T(loc, "pulse.context_window")).FontSize(FontCaption).TextColor(t.TextMuted)
				ui.Text(c, i18n.T(loc, "pulse.meter_usage", util*100, formatTokenCount(m.InputTokens), formatTokenCount(m.ContextWindowTokens))).
					Font("monospace").FontSize(FontCaption).Bold()
			})
			ui.Progress(c.Key("ctx-progress"), min(max(util, 0), 1)).
				FillWidth().
				Height(SpaceSM).
				TextColor(utilCol).
				Label(i18n.T(loc, "pulse.context_window"))
		})

		// KV prompt cache hit ratio bar
		ui.Column(c).FillWidth().Gap(SpaceXS).Children(func() {
			ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Children(func() {
				ui.Text(c, i18n.T(loc, "pulse.kv_cache")).FontSize(FontCaption).TextColor(t.TextMuted)
				ui.Textf(c, "%.1f%% · %s", cache*100, i18n.T(loc, "pulse.cached_tokens", formatTokenCount(m.CacheReadTokens))).
					Font("monospace").FontSize(FontCaption).Bold()
			})
			ui.Progress(c.Key("cache-progress"), min(max(cache, 0), 1)).
				FillWidth().
				Height(SpaceSM).
				TextColor(t.Accent).
				Label(i18n.T(loc, "pulse.kv_cache"))
		})

		// Clean 3-metric hairline grid: Turn · Output · Latency
		ui.Row(c).FillWidth().Gap(SpaceSM).Children(func() {
			ui.Column(c).Grow(1).Padding(SpaceMD).Gap(SpaceXXS).Radius(RadiusSM).Background(t.Surface).Border(1, t.Border).Children(func() {
				ui.Text(c, i18n.T(loc, "pulse.turn_label")).FontSize(FontMicro).TextColor(t.TextMuted)
				ui.Textf(c, "#%d", m.Turn).Bold().FontSize(FontTitle)
			})
			ui.Column(c).Grow(1).Padding(SpaceMD).Gap(SpaceXXS).Radius(RadiusSM).Background(t.Surface).Border(1, t.Border).Children(func() {
				ui.Text(c, i18n.T(loc, "pulse.output_tokens")).FontSize(FontMicro).TextColor(t.TextMuted)
				ui.Text(c, formatTokenCount(m.OutputTokens)).Bold().FontSize(FontTitle)
			})
			latText := "—"
			if s.lastDispatchLatencyMs > 0 {
				latText = formatDurationMs(s.lastDispatchLatencyMs)
			}
			ui.Column(c).Grow(1).Padding(SpaceMD).Gap(SpaceXXS).Radius(RadiusSM).Background(t.Surface).Border(1, t.Border).Children(func() {
				ui.Text(c, i18n.T(loc, "pulse.latency_label")).FontSize(FontMicro).TextColor(t.TextMuted)
				ui.Text(c, latText).Bold().FontSize(FontTitle)
			})
		})

		// One-click Context Handoff (Rollover)
		ui.PrimaryButton(c.Key("inspector-rollover-btn"), i18n.T(loc, "pulse.rollover_btn")).
			FillWidth().
			OnClick(func() {
				s.triggerContextRollover()
			})

		// Collapsible raw telemetry line (tucked out of sight by default)
		rawToggle := i18n.T(loc, "pulse.technical_show")
		if s.showRawMeter {
			rawToggle = i18n.T(loc, "pulse.technical_hide")
		}
		renderDisclosureRow(c, "pulse-raw-toggle", s.showRawMeter, nil, nil, rawToggle, "", func() {
			s.showRawMeter = !s.showRawMeter
		})
		if s.showRawMeter {
			ui.Box(c).FillWidth().Padding(SpaceSM, SpaceMD).Radius(RadiusSM).Background(t.Surface).Border(1, t.Border).Children(func() {
				ui.Text(c, m.FormatMeterLine()).Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted).Selectable()
			})
		}
	})
}
