package uiapp

import (
	"strings"

	"github.com/egoist/mygo/ui"

	"github.com/veritaswiki/animus/desktop/internal/i18n"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

// renderComposer renders the unified bottom editorial Composer control dock:
// multi-line prompt input with integrated Host/Agent picker, mode selector,
// Thinking quick-toggle, and Send/Stop action.
// Pure view function: zero goroutines or network I/O; zero ui.Hex() literals.
func (s *Studio) renderComposer(c *ui.Context, loc i18n.Locale) {
	t := c.Theme()
	host := s.activeMeshHost()
	agent := s.activeMeshAgent()

	hostLabel := s.selectedMeshHostID
	if host != nil {
		hostLabel = host.HostID
	}
	if hostLabel == "" {
		hostLabel = "local"
	}
	provider := s.selectedMeshProvider
	canSteer := true
	canFork := true
	if agent != nil {
		provider = agent.Provider
		canSteer = agent.Capabilities.InteractiveSteer
		canFork = agent.Capabilities.ForkSession
	}
	if provider == "" {
		provider = protocol.AcpProviderAntigravity
	}

	thinkingShortKey := "canvas.thinking_short_auto"
	switch s.prefs.ThinkingDisplay {
	case protocol.ThinkingDisplayAlwaysHide:
		thinkingShortKey = "canvas.thinking_short_hide"
	case protocol.ThinkingDisplayAlwaysExpand:
		thinkingShortKey = "canvas.thinking_short_expand"
	}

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
				Shadow(0, 1, 4, 0, ui.RGBA(0, 0, 0, 0.05)).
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
								s.sendUserMessage(text)
								return true
							}
							return false
						})

					// Integrated single-row dock controls: Host/Agent · Mode · Thinking · Send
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
											renderStatusDot(c, ToneSuccess)
											ui.Textf(c, "%s · %s", hostLabel, provider.DisplayLabel()).
												FontSize(FontMicro).TextColor(t.Text).SingleLine()
											renderIcon(c, iconChevronDown, 11, t.TextMuted)
										})
									})

								ui.Popover(c.Key("composer-target-pop"), targetBtn, &s.composerTargetOpen, func() {
									s.renderComposerTargetPicker(c, loc)
								})

								s.renderComposerModeBtn(c, "mesh-ctrl-prompt", i18n.T(loc, "canvas.mode_prompt"),
									s.selectedMeshAction == protocol.MeshActionPrompt || s.selectedMeshAction == "", false, func() {
										s.controlActiveMeshSession(protocol.MeshActionPrompt)
									})
								s.renderComposerModeBtn(c, "mesh-ctrl-steer", i18n.T(loc, "canvas.mode_steer"),
									s.selectedMeshAction == protocol.MeshActionSteer, !canSteer, func() {
										s.controlActiveMeshSession(protocol.MeshActionSteer)
									})
								s.renderComposerModeBtn(c, "mesh-ctrl-interrupt", i18n.T(loc, "canvas.mode_interrupt"),
									false, false, func() {
										s.controlActiveMeshSession(protocol.MeshActionInterrupt)
									})
								s.renderComposerModeBtn(c, "mesh-ctrl-fork", i18n.T(loc, "canvas.mode_fork"),
									false, !canFork, func() {
										s.controlActiveMeshSession(protocol.MeshActionFork)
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
											ui.Text(c, i18n.T(loc, thinkingShortKey)).FontSize(FontMicro).TextColor(t.TextMuted).SingleLine()
										})
									})
							})

							ui.Row(c).AlignItems(ui.Center).Gap(SpaceXS).Shrink(0).Children(func() {
								hasDraft := strings.TrimSpace(s.draft) != ""
								if s.streaming {
									renderDangerButton(c, "stop-btn", i18n.T(loc, "canvas.composer_stop"), false, func() {
										s.streaming = false
										s.finishStreamingItem(s.activeSession())
										s.setNotice(ToneWarning, i18n.T(loc, "notice.stream_interrupted"))
									})
								}
								if !s.streaming || hasDraft {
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
								}
							})
						})
				})
		})
}

func (s *Studio) renderComposerModeBtn(c *ui.Context, key, label string, active, disabled bool, onClick func()) {
	t := c.Theme()
	bg := ui.Transparent
	fg := t.TextMuted
	if active {
		bg = t.Accent.Alpha(AlphaTint)
		fg = t.Accent
	}
	ui.ButtonBase(c.Key(key)).
		Padding(SpaceXS, SpaceSM).
		Radius(RadiusSM).
		Background(bg).
		Disabled(disabled).
		Label(label).
		OnClick(onClick).
		Children(func() {
			el := ui.Text(c, label).FontSize(FontMicro).TextColor(fg).SingleLine()
			if active {
				el.Bold()
			}
		})
}

func (s *Studio) renderComposerTargetPicker(c *ui.Context, loc i18n.Locale) {
	t := c.Theme()
	ui.Column(c.Key("target-picker-body")).
		Width(280).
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
					ui.Row(c).FillWidth().AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
						dot := ToneMuted
						if h.Online {
							dot = ToneSuccess
						}
						renderStatusDot(c, dot)
						ui.Text(c, h.HostID).Bold().FontSize(FontCaption).TextColor(t.Text)
					})
					for _, ag := range h.Agents {
						agentCopy := ag
						selected := h.HostID == s.selectedMeshHostID && ag.AgentID == s.selectedMeshAgentID
						renderMinimalRow(c, "tp-ag-"+ag.AgentID, selected, func() {
							s.selectMeshAgent(h.HostID, agentCopy)
							s.composerTargetOpen = false
						}, func() {
							ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Children(func() {
								ui.Text(c, agentCopy.Provider.DisplayLabel()).FontSize(FontCaption).TextColor(t.Text)
								renderStatusDot(c, meshAgentStatusTone(agentCopy.Status))
							})
						})
					}
				})
			}
		})
}
