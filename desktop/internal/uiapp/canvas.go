package uiapp

import (
	"strings"
	"time"

	"github.com/egoist/mygo/ui"
	"github.com/egoist/mygo/ui/markdown"

	"github.com/veritaswiki/animus/desktop/internal/channel"
	"github.com/veritaswiki/animus/desktop/internal/daemon"
	"github.com/veritaswiki/animus/desktop/internal/i18n"
)

// renderTitleBar renders the calm, high-restraint native window titlebar.
// Pure view function: zero goroutines or network I/O; zero ui.Hex() literals.
func (s *Studio) renderTitleBar(c *ui.Context, loc i18n.Locale) {
	t := c.Theme()
	bar := c.TitleBar()
	sess := s.activeSession()
	mode := s.client.Mode()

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
			ui.Row(c).AlignItems(ui.Center).Gap(SpaceSM).Children(func() {
				ui.Text(c, s.spec.DisplayName).Bold().FontSize(FontSubhead).SingleLine()
				if s.spec.Channel == channel.Dev {
					renderStatusDot(c, ToneWarning)
					ui.Text(c, i18n.T(loc, "common.dev")).Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted).SingleLine()
				}
				ui.Text(c, "/").FontSize(FontCaption).TextColor(t.Border)
				ui.Text(c, sess.Title).FontSize(FontBody).TextColor(t.TextMuted).SingleLine().MaxWidth(320)
			})

			ui.Spacer(c)

			if elapsed, phase, phaseTone, active := s.sessionActiveElapsed(sess, loc); active {
				ui.Row(c.Key("top-streaming-ind")).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
					renderPulsingDot(c, phaseTone, s.tickSeq)
					ui.Text(c, phase).FontSize(FontCaption).TextColor(toneColor(t, phaseTone)).SingleLine().MaxWidth(220)
					if elapsed > 0 {
						ui.Text(c, formatElapsedTenths(elapsed)).Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted).SingleLine()
					}
				})
			} else if mode == daemon.ModeOffline && !s.reconnecting {
				ui.ButtonBase(c.Key("top-retry-conn")).
					Padding(SpaceXS, SpaceSM).
					Radius(RadiusSM).
					OnClick(func() {
						s.StartBackgroundConnect()
					}).
					Children(func() {
						ui.Row(c).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
							renderStatusDot(c, ToneWarning)
							ui.Text(c, i18n.T(loc, "topbar.offline_reconnect")).FontSize(FontCaption).TextColor(t.TextMuted).SingleLine()
						})
					})
			} else if s.notice != nil && s.notice.Level != ToneDanger && s.notice.Level != ToneWarning && s.notice.Message != "" {
				ui.Text(c, s.notice.Message).FontSize(FontCaption).TextColor(t.TextMuted).SingleLine().MaxWidth(260)
			}

			// On-demand Terminal drawer toggle
			termBg := ui.Transparent
			termFg := t.TextMuted
			if s.showTerminalDrawer {
				termBg = t.SurfaceHover
				termFg = t.Text
			}
			ui.ButtonBase(c.Key("top-terminal-btn")).
				Padding(SpaceXS, SpaceSM).
				Radius(RadiusSM).
				Background(termBg).
				Label(i18n.T(loc, "topbar.terminal")).
				Tooltip(i18n.T(loc, "cmdk.toggle_terminal")).
				OnClick(func() {
					s.openOrToggleTerminalDrawer()
				}).
				Children(func() {
					ui.Row(c).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
						renderIcon(c, iconTerminal, 13, termFg)
						ui.Text(c, i18n.T(loc, "topbar.terminal")).FontSize(FontCaption).TextColor(termFg).SingleLine()
					})
				})

			// Right Context Studio visibility toggle (persists inspectorVisible preference)
			inspLabel := i18n.T(loc, "topbar.show_studio")
			inspBg := ui.Transparent
			inspFg := t.TextMuted
			if s.showInspector {
				inspLabel = i18n.T(loc, "topbar.hide_studio")
				inspBg = t.SurfaceHover
				inspFg = t.Text
			}
			ui.ButtonBase(c.Key("toggle-inspector-btn")).
				Padding(SpaceXS, SpaceSM).
				Radius(RadiusSM).
				Background(inspBg).
				Label(inspLabel).
				Tooltip(i18n.T(loc, "cmdk.toggle_studio")).
				OnClick(func() {
					s.toggleInspectorVisible()
				}).
				Children(func() {
					ui.Row(c).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
						renderIcon(c, iconSidebarRight, 13, inspFg)
						ui.Text(c, inspLabel).FontSize(FontCaption).TextColor(inspFg).SingleLine()
					})
				})
		})
}

// renderCenterCanvas renders the editorial conversation flow, Smart Sticky Scroll,
// optional Terminal drawer, and unified Composer dock.
func (s *Studio) renderCenterCanvas(c *ui.Context, loc i18n.Locale) {
	t := c.Theme()
	sess := s.activeSession()

	ui.Column(c.Key("center-canvas")).Fill().Background(t.Background).Children(func() {
		if s.notice != nil && (s.notice.Level == ToneDanger || s.notice.Level == ToneWarning) {
			renderStatusBanner(c, "status-banner", loc, s.notice, s.clearNotice)
		}

		if s.reconnecting {
			ui.Row(c.Key("reconnecting-strip")).
				FillWidth().
				Padding(SpaceXS, SpaceXL).
				Gap(SpaceMD).
				AlignItems(ui.Center).
				Justify(ui.SpaceBetween).
				Background(t.Warning.Alpha(AlphaSubtle)).
				BorderWidth(0, 0, 1, 0).
				BorderColor(t.Border).
				Children(func() {
					ui.Row(c).AlignItems(ui.Center).Gap(SpaceSM).Children(func() {
						renderStatusDot(c, ToneWarning)
						ui.Text(c, s.connBanner).FontSize(FontCaption).TextColor(t.TextMuted).SingleLine()
					})
					ui.Button(c.Key("wiz-retry-uds"), i18n.T(loc, "canvas.offline_retry")).OnClick(func() {
						s.StartBackgroundConnect()
					})
				})
		}

		// Editorial reading stage: centered Welcome Stage when empty, virtualized stream otherwise.
		items := sess.Items
		if len(items) == 0 {
			s.renderWelcomeStage(c, loc)
		} else {
			ui.List(c.Key("chat-list"), &s.chatList, len(items), func(i int) {
				if i >= 0 && i < len(items) {
					s.renderTimelineItem(c, loc, sess, items[i], i == len(items)-1)
				}
			}).Grow(1).FillWidth().Padding(SpaceXL, SpaceXL, Space2XL, SpaceXL).Gap(Space2XL)

			// Ensure pending approvals remain visible even if the latest item is not an assistant turn.
			lastItem := items[len(items)-1]
			if (lastItem.Kind != TimelineMarkdown || lastItem.IsUser || lastItem.IsSystem) && s.hasPendingApprovalForSession(sess) {
				ui.Box(c.Key("tail-approvals-wrap")).
					FillWidth().
					Padding(0, SpaceXL, SpaceMD, SpaceXL).
					Children(func() {
						ui.Column(c).FillWidth().MaxWidth(EditorialMaxWidth).Margin(0, ui.Auto).Children(func() {
							s.renderInlinePendingApprovals(c, loc, sess, "tail")
						})
					})
			}

			first, last := s.chatList.Visible()
			if last >= first && !s.chatList.AtEnd() {
				ui.Row(c.Key("jump-to-bottom-bar")).
					FillWidth().
					Padding(SpaceXS, SpaceXL).
					Justify(ui.Center).
					AlignItems(ui.Center).
					Children(func() {
						ui.ButtonBase(c.Key("jump-to-bottom-btn")).
							Padding(SpaceXS, SpaceLG).
							Radius(RadiusLG).
							Background(t.Surface).
							Border(1, t.Border).
							Label(i18n.T(loc, "canvas.jump_to_bottom")).
							OnClick(func() {
								s.chatList.ScrollToEnd()
							}).
							Children(func() {
								ui.Row(c).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
									renderIcon(c, iconArrowDown, 13, t.Text)
									ui.Text(c, i18n.T(loc, "canvas.jump_to_bottom")).FontSize(FontCaption).TextColor(t.Text).SingleLine()
								})
							})
					})
			}
		}

		if s.showTerminalDrawer {
			s.renderTerminalDrawer(c, loc)
		}

		s.renderComposer(c, loc)
	})
}

func (s *Studio) renderTimelineItem(c *ui.Context, loc i18n.Locale, sess *SessionRecord, item *TimelineItem, isLast bool) {
	ui.Column(c.Key("tl-wrap-"+item.ID)).
		FillWidth().
		MaxWidth(EditorialMaxWidth).
		Margin(0, ui.Auto).
		Gap(SpaceSM).
		Children(func() {
			switch item.Kind {
			case TimelineMarkdown:
				if item.IsUser {
					s.renderUserMessage(c, loc, item)
					return
				}
				s.renderAssistantTurn(c, loc, sess, item, isLast)

			case TimelineCard:
				RenderCardSchema(c, "tl-"+item.ID, loc, item.Card, s.cardState, s.submitApproval, s.handleCardAction)

			case TimelineWidget:
				s.renderTier2WidgetCard(c, loc, item)
			}
		})
}

func (s *Studio) renderUserMessage(c *ui.Context, loc i18n.Locale, item *TimelineItem) {
	t := c.Theme()
	ui.Column(c.Key("tl-"+item.ID)).
		FillWidth().
		Padding(SpaceLG, SpaceXL).
		Gap(SpaceXS).
		Radius(RadiusLG).
		Background(t.SurfaceHover).
		Children(func() {
			ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Children(func() {
				ui.Text(c, i18n.T(loc, "canvas.author_you")).Bold().FontSize(FontCaption).TextColor(t.TextMuted)
				ui.Text(c, item.Timestamp).FontSize(FontMicro).TextColor(t.TextMuted)
			})
			ui.Text(c, item.Markdown).FontSize(FontBody).TextColor(t.Text).Selectable()
		})
}

func (s *Studio) renderAssistantTurn(c *ui.Context, loc i18n.Locale, sess *SessionRecord, item *TimelineItem, isLast bool) {
	t := c.Theme()
	author := item.Author
	if author == "" || author == "Animus" {
		author = i18n.T(loc, "canvas.author_assistant")
	} else if item.IsSystem {
		author = i18n.T(loc, "canvas.author_system")
	}

	elapsedText := ""
	if !item.Done && !item.StartedAt.IsZero() {
		elapsedText = formatElapsedTenths(time.Since(item.StartedAt))
	}
	phase := strings.TrimSpace(item.PhaseLabel)
	turnTone := ToneAccent
	if !item.Done && (sess.Status == "awaiting_approval" || s.hasPendingApprovalForSession(sess)) {
		turnTone = ToneWarning
		if phase == "" {
			phase = i18n.T(loc, "canvas.phase_approval")
		}
	} else if !item.Done && phase == "" {
		phase = i18n.T(loc, "topbar.streaming")
	}

	ui.Column(c.Key("tl-"+item.ID)).
		FillWidth().
		Padding(SpaceXS, SpaceXS).
		Gap(SpaceMD).
		Children(func() {
			ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Gap(SpaceSM).Children(func() {
				ui.Row(c).AlignItems(ui.Center).Gap(SpaceSM).Children(func() {
					if !item.Done {
						renderPulsingDot(c, turnTone, s.tickSeq)
					}
					ui.Text(c, author).Bold().FontSize(FontCaption).TextColor(t.TextMuted)
					if !item.Done && phase != "" {
						ui.Text(c, phase).FontSize(FontCaption).TextColor(toneColor(t, turnTone)).SingleLine()
					}
				})
				if !item.Done && elapsedText != "" {
					ui.Text(c, elapsedText).Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted).SingleLine()
				} else {
					ui.Text(c, item.Timestamp).FontSize(FontMicro).TextColor(t.TextMuted)
				}
			})

			if item.Thinking != nil && item.Thinking.IsVisible(s.prefs.ThinkingDisplay) {
				s.renderThinkingDisclosure(c, loc, item.ID, item.Thinking)
			}

			for _, grp := range item.ToolGroups {
				s.renderToolActivityGroup(c, loc, item.ID, grp)
			}

			// Surface pending approvals directly inline inside the active or latest assistant turn.
			if !item.Done || isLast {
				s.renderInlinePendingApprovals(c, loc, sess, "inline-"+item.ID)
			}

			if strings.TrimSpace(item.Markdown) != "" {
				s.currentMarkdownItemID = item.ID
				var mdEl ui.Element
				if item.Done {
					mdEl = markdown.View(c.Key("md-"+item.ID), item.Markdown, &s.mdOpts)
				} else {
					mdEl = markdown.Stream(c.Key("md-"+item.ID), item.Markdown, &s.mdOpts)
				}
				s.currentMarkdownItemID = ""
				if item.Done && markdown.Revealed(mdEl) && item.ArtifactRef != nil {
					ui.Text(c, item.ArtifactRef.Summary).FontSize(FontMicro).TextColor(t.TextMuted)
				}
			} else if !item.Done && item.Thinking == nil && len(item.ToolGroups) == 0 && !s.hasPendingApprovalForSession(sess) {
				// 0ms immediate live response feedback before the first token arrives.
				liveLine := phase
				if elapsedText != "" {
					liveLine = phase + " · " + elapsedText
				}
				ui.Text(c, liveLine).FontSize(FontBody).TextColor(t.TextMuted)
			}

			if item.ErrorMessage != "" {
				s.renderActiveTurnError(c, loc, item)
			}
			if item.Interrupted {
				ui.Text(c, i18n.T(loc, "canvas.stopped_by_user")).FontSize(FontCaption).TextColor(t.TextMuted)
			}
		})
}

func (s *Studio) renderTier2WidgetCard(c *ui.Context, loc i18n.Locale, item *TimelineItem) {
	t := c.Theme()
	entry := item.WidgetEntry
	if entry == nil {
		return
	}

	renderCard(c, "tl-w-"+item.ID, cardOpts{
		Surface:   true,
		HasBorder: true,
		Padding:   SpaceLG,
		Gap:       SpaceMD,
		Radius:    RadiusLG,
	}, func() {
		ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(SpaceMD).Wrap().Children(func() {
			ui.Row(c).AlignItems(ui.Center).Gap(SpaceSM).Children(func() {
				ui.Text(c, entry.Title).Bold().FontSize(FontSubhead)
				ui.Row(c).AlignItems(ui.Center).Gap(SpaceXXS).Children(func() {
					renderIcon(c, iconShield, 12, t.TextMuted)
					ui.Text(c, i18n.T(loc, "canvas.artifact_sandbox")).FontSize(FontMicro).TextColor(t.TextMuted).SingleLine()
				})
			})
			entryRef := entry
			itemID := item.ID
			ui.Row(c).Gap(SpaceXS).Children(func() {
				ui.Button(c.Key("preview-side-"+entry.ID), i18n.T(loc, "canvas.artifact_open_side")).OnClick(func() {
					s.openArtifactPreview(itemID)
				})
				ui.Button(c.Key("cap-"+entry.ID), i18n.T(loc, "canvas.artifact_self_check")).OnClick(func() {
					res, err := s.widgetHost.CaptureSelfCheck(entryRef)
					if err != nil {
						s.setNotice(ToneDanger, i18n.T(loc, "notice.capture_failed", err.Error()))
					} else {
						s.setNotice(ToneSuccess, i18n.T(loc, "notice.capture_done", res.WidgetID, res.Bytes, shortDigest(res.SHA256)))
					}
				})
				if entry.View != nil {
					ui.Button(c.Key("reload-"+entry.ID), i18n.T(loc, "canvas.artifact_reload")).OnClick(func() {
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
			ui.Column(c.Key("wv-fallback-"+entry.ID)).
				FillWidth().
				Padding(SpaceMD, SpaceLG).
				Gap(SpaceXS).
				Radius(RadiusMD).
				Background(t.Background).
				Border(1, t.Border).
				Children(func() {
					ui.Text(c, entry.Summary).FontSize(FontBody)
					ui.Text(c, i18n.T(loc, "canvas.artifact_fallback")).FontSize(FontMicro).TextColor(t.TextMuted)
				})
		}

		if entry.LastCapture != nil {
			ui.Text(c, i18n.T(loc, "canvas.artifact_capture_info",
				entry.LastCapture.Bytes, shortDigest(entry.LastCapture.SHA256), entry.LastCapture.CapturedAt.Format("15:04:05"))).
				Font("monospace").FontSize(FontMicro).TextColor(t.Success)
		}
	})
}

func (s *Studio) renderTerminalDrawer(c *ui.Context, loc i18n.Locale) {
	t := c.Theme()
	statusKey := "terminal.status_standby"
	statusTone := ToneMuted
	switch {
	case !s.term.supported():
		statusKey = "terminal.status_slim"
		statusTone = ToneWarning
	case s.term.active():
		statusKey = "terminal.status_live"
		statusTone = ToneSuccess
	}

	ui.Column(c.Key("terminal-drawer")).
		FillWidth().
		Padding(SpaceMD, SpaceXL).
		Gap(SpaceSM).
		Background(t.Surface).
		BorderWidth(1, 0, 0, 0).
		BorderColor(t.Border).
		Children(func() {
			ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(SpaceSM).Children(func() {
				ui.Row(c).AlignItems(ui.Center).Gap(SpaceSM).Children(func() {
					renderIcon(c, iconTerminal, 13, t.TextMuted)
					ui.Text(c, i18n.T(loc, "terminal.title")).Bold().FontSize(FontCaption)
					renderStatusDot(c, statusTone)
					ui.Text(c, i18n.T(loc, statusKey)).FontSize(FontMicro).TextColor(t.TextMuted)
				})
				ui.Row(c).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
					if s.term.supported() {
						if !s.term.active() {
							ui.PrimaryButton(c.Key("term-start-btn"), i18n.T(loc, "terminal.start")).OnClick(func() {
								s.toggleTerminal()
							})
						} else {
							ui.Button(c.Key("term-stop-btn"), i18n.T(loc, "terminal.stop")).OnClick(func() {
								s.toggleTerminal()
							})
							ui.Button(c.Key("term-clear-btn"), i18n.T(loc, "common.clear")).OnClick(func() {
								s.term.clear()
							})
						}
					}
					ui.ButtonBase(c.Key("term-drawer-close")).
						Padding(SpaceXS, SpaceXS).
						Radius(RadiusSM).
						Label(i18n.T(loc, "common.close")).
						OnClick(func() {
							s.showTerminalDrawer = false
						}).
						Children(func() {
							renderIcon(c, iconClose, 13, t.TextMuted)
						})
				})
			})
			if s.termStatus != "" {
				ui.Text(c, s.termStatus).Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted)
			}
			s.term.render(c, loc)
		})
}
