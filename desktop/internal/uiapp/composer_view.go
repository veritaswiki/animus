package uiapp

import (
	"strings"

	"github.com/egoist/mygo/ui"

	"github.com/veritaswiki/animus/desktop/internal/i18n"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

// renderComposer renders the calm, floating editorial Composer dock:
// multi-line prompt input with a minimal single-row control bar:
// Left: Agent readiness selector + Thinking quick-toggle.
// Right: Send when idle, or prominent red Stop (+ lightweight Steer when draft non-empty) while running.
// Pure view function: zero goroutines or network I/O; zero ui.Hex() literals.
func (s *Studio) renderComposer(c *ui.Context, loc i18n.Locale) {
	t := c.Theme()
	host := s.activeMeshHost()
	agent := s.activeMeshAgent()

	hostLabel := s.selectedMeshHostID
	if host != nil {
		hostLabel = host.HostID
	}
	provider := s.selectedMeshProvider
	canSteer := true
	if agent != nil {
		provider = agent.Provider
		canSteer = agent.Capabilities.InteractiveSteer
	}
	if provider == "" {
		provider = protocol.AcpProviderAntigravity
	}
	agentTone, _ := agentReadiness(loc, agent)
	if agent == nil {
		agentTone = ToneSuccess
	}

	targetDisplay := provider.DisplayLabel()
	if hostLabel != "" && (len(s.meshHosts) > 1 || s.isRemoteMeshTargetSelected()) {
		targetDisplay = hostLabel + " · " + provider.DisplayLabel()
	}

	thinkingShortKey := "canvas.thinking_short_auto"
	switch s.prefs.ThinkingDisplay {
	case protocol.ThinkingDisplayAlwaysHide:
		thinkingShortKey = "canvas.thinking_short_hide"
	case protocol.ThinkingDisplayAlwaysExpand:
		thinkingShortKey = "canvas.thinking_short_expand"
	}

	activeTurn := s.hasActiveTurn()

	ui.Box(c.Key("composer-outer")).
		FillWidth().
		Padding(SpaceSM, SpaceXL, SpaceLG, SpaceXL).
		Background(t.Background).
		Children(func() {
			ui.Column(c.Key("composer-dock")).
				FillWidth().
				MaxWidth(EditorialMaxWidth).
				Margin(0, ui.Auto).
				Padding(SpaceMD, SpaceLG).
				Gap(SpaceSM).
				Radius(RadiusLG).
				Background(t.Surface).
				Border(1, t.Border).
				Shadow(0, 2, 8, 0, ui.RGBA(0, 0, 0, 0.06)).
				Children(func() {
					ui.TextArea(c.Key("composer-input"), &s.draft).
						FillWidth().
						Lines(1, 6).
						Placeholder(i18n.T(loc, "canvas.composer_placeholder")).
						OnTextKey(func(k ui.TextKey) bool {
							if k.Key == ui.KeyEnter && k.Mods == 0 && strings.TrimSpace(k.Text()) != "" {
								text := strings.TrimSpace(k.Text())
								k.SetText("")
								s.draft = ""
								if s.hasActiveTurn() && canSteer {
									s.selectedMeshAction = protocol.MeshActionSteer
								}
								s.sendUserMessage(text)
								return true
							}
							return false
						})

					// Minimal single-row control bar (zero button walls)
					ui.Row(c.Key("composer-controls")).
						FillWidth().
						Justify(ui.SpaceBetween).
						AlignItems(ui.Center).
						Gap(SpaceSM).
						Wrap().
						Children(func() {
							ui.Row(c).AlignItems(ui.Center).Gap(SpaceXS).Wrap().Children(func() {
								targetBtn := ui.ButtonBase(c.Key("composer-target-btn")).
									Padding(SpaceXS, SpaceSM).
									Radius(RadiusSM).
									Background(t.SurfaceHover).
									OnClick(func() {
										s.composerTargetOpen = !s.composerTargetOpen
									}).
									Children(func() {
										ui.Row(c).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
											renderStatusDot(c, agentTone)
											ui.Text(c, targetDisplay).
												FontSize(FontCaption).TextColor(t.Text).SingleLine()
											renderIcon(c, iconChevronDown, 12, t.TextMuted)
										})
									})

								ui.Popover(c.Key("composer-target-pop"), targetBtn, &s.composerTargetOpen, func() {
									s.renderComposerTargetPicker(c, loc)
								})

								ui.ButtonBase(c.Key("composer-thinking-btn")).
									Padding(SpaceXS, SpaceSM).
									Radius(RadiusSM).
									OnClick(func() {
										s.cycleThinkingDisplay()
									}).
									Children(func() {
										ui.Row(c).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
											renderIcon(c, iconSpark, 12, t.TextMuted)
											ui.Text(c, i18n.T(loc, thinkingShortKey)).FontSize(FontCaption).TextColor(t.TextMuted).SingleLine()
										})
									})
							})

							ui.Row(c).AlignItems(ui.Center).Gap(SpaceSM).Shrink(0).Children(func() {
								hasDraft := strings.TrimSpace(s.draft) != ""
								if activeTurn {
									if hasDraft && canSteer {
										ui.Button(c.Key("steer-btn"), i18n.T(loc, "canvas.mode_steer")).
											OnClick(func() {
												text := strings.TrimSpace(s.draft)
												if text == "" {
													return
												}
												s.draft = ""
												s.selectedMeshAction = protocol.MeshActionSteer
												s.sendUserMessage(text)
											})
									}
									renderDangerButton(c, "stop-btn", i18n.T(loc, "canvas.composer_stop"), false, func() {
										s.stopActiveTurn()
									})
									return
								}

								ui.PrimaryButton(c.Key("send-btn"), i18n.T(loc, "canvas.composer_send")).
									Disabled(!hasDraft).
									OnClick(func() {
										text := strings.TrimSpace(s.draft)
										if text == "" {
											return
										}
										s.draft = ""
										s.sendUserMessage(text)
									})
							})
						})
				})
		})
}

func (s *Studio) renderComposerTargetPicker(c *ui.Context, loc i18n.Locale) {
	t := c.Theme()
	ui.Column(c.Key("target-picker-body")).
		Width(300).
		Padding(SpaceMD).
		Gap(SpaceSM).
		Children(func() {
			renderSectionHeader(c, i18n.T(loc, "canvas.target_picker_title"))
			if len(s.meshHosts) == 0 {
				ui.Text(c, i18n.T(loc, "canvas.no_hosts_discovered")).FontSize(FontCaption).TextColor(t.TextMuted)
				return
			}
			for _, host := range s.meshHosts {
				h := host
				ui.Column(c.Key("tp-host-" + h.HostID)).FillWidth().Gap(SpaceXXS).Children(func() {
					ui.Row(c).FillWidth().AlignItems(ui.Center).Gap(SpaceXS).Padding(SpaceXXS, SpaceXS).Children(func() {
						dot := ToneMuted
						if h.Online {
							dot = ToneSuccess
						}
						renderStatusDot(c, dot)
						ui.Text(c, h.HostID).Bold().FontSize(FontCaption).TextColor(t.TextMuted)
					})
					for _, ag := range h.Agents {
						agentCopy := ag
						selected := h.HostID == s.selectedMeshHostID && ag.AgentID == s.selectedMeshAgentID
						rTone, rLabel := agentReadiness(loc, &agentCopy)
						renderMinimalRow(c, "tp-ag-"+ag.AgentID, selected, func() {
							s.selectMeshAgent(h.HostID, agentCopy)
							s.composerTargetOpen = false
						}, func() {
							ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Gap(SpaceSM).Children(func() {
								ui.Row(c).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
									renderStatusDot(c, rTone)
									nameEl := ui.Text(c, agentCopy.Provider.DisplayLabel()).FontSize(FontCaption).TextColor(t.Text)
									if selected {
										nameEl.Bold()
									}
								})
								ui.Text(c, rLabel).FontSize(FontMicro).TextColor(toneColor(t, rTone)).SingleLine()
							})
						})
					}
				})
			}
		})
}
