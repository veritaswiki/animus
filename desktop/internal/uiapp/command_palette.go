package uiapp

import (
	"fmt"
	"strings"

	"github.com/egoist/mygo/ui"

	"github.com/veritaswiki/animus/desktop/internal/i18n"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

type paletteCommand struct {
	id       string
	category string
	title    string
	hint     string
	keywords string
	run      func()
}

// renderCommandPaletteModal renders the global Cmd+K command palette with instant filtering
// and keyboard navigation across sessions, targets, operations, preferences, and panels.
// Pure view function: zero goroutines or network I/O; zero ui.Hex() literals.
func (s *Studio) renderCommandPaletteModal(c *ui.Context, loc i18n.Locale) {
	t := c.Theme()
	commands := s.filteredPaletteCommands(loc)
	if s.cmdPaletteSelected >= len(commands) {
		s.cmdPaletteSelected = 0
	}
	if s.cmdPaletteSelected < 0 {
		s.cmdPaletteSelected = 0
	}

	ui.Modal(c.Key("cmdk-modal"), &s.cmdPaletteOpen, func() {
		ui.Column(c.Key("cmdk-shell")).
			Width(560).
			MaxHeight(520).
			Radius(RadiusLG).
			Background(t.Surface).
			Border(1, t.Border).
			Shadow(0, 14, 36, 0, ui.RGBA(0, 0, 0, 0.28)).
			Clip().
			OnShortcut(0, ui.KeyDown, func() {
				if len(commands) > 0 {
					s.cmdPaletteSelected = (s.cmdPaletteSelected + 1) % len(commands)
				}
			}).
			OnShortcut(0, ui.KeyUp, func() {
				if len(commands) > 0 {
					s.cmdPaletteSelected = (s.cmdPaletteSelected - 1 + len(commands)) % len(commands)
				}
			}).
			OnShortcut(0, ui.KeyEnter, func() {
				if len(commands) > 0 && s.cmdPaletteSelected >= 0 && s.cmdPaletteSelected < len(commands) {
					cmd := commands[s.cmdPaletteSelected]
					s.cmdPaletteOpen = false
					cmd.run()
				}
			}).
			Children(func() {
				// Top search input
				ui.Row(c.Key("cmdk-header")).
					FillWidth().
					Padding(SpaceMD, SpaceLG).
					Gap(SpaceSM).
					AlignItems(ui.Center).
					BorderWidth(0, 0, 1, 0).
					BorderColor(t.Border).
					Children(func() {
						renderIcon(c, iconCommand, 14, t.TextMuted)
						in := ui.TextInput(c.Key("cmdk-query"), &s.cmdPaletteQuery).
							Grow(1).
							AutoFocus().
							Placeholder(i18n.T(loc, "cmdk.placeholder"))
						if in.Changed() {
							s.cmdPaletteSelected = 0
						}
						if in.Submitted() && len(commands) > 0 && s.cmdPaletteSelected < len(commands) {
							cmd := commands[s.cmdPaletteSelected]
							s.cmdPaletteOpen = false
							cmd.run()
						}
						ui.ButtonBase(c.Key("cmdk-close-btn")).
							Padding(SpaceXS, SpaceXS).
							Radius(RadiusSM).
							Label(i18n.T(loc, "common.close")).
							OnClick(func() {
								s.cmdPaletteOpen = false
							}).
							Children(func() {
								renderIcon(c, iconClose, 13, t.TextMuted)
							})
					})

				// Command list
				ui.Scroll(c.Key("cmdk-scroll")).
					FillWidth().
					Grow(1).
					Padding(SpaceSM, SpaceMD).
					Gap(SpaceXXS).
					Children(func() {
						if len(commands) == 0 {
							ui.Text(c, i18n.T(loc, "cmdk.empty")).
								Padding(SpaceLG, SpaceMD).
								FontSize(FontBody).
								TextColor(t.TextMuted)
							return
						}
						lastCat := ""
						for i, cmd := range commands {
							cRef := cmd
							if cmd.category != lastCat {
								lastCat = cmd.category
								ui.Box(c.Key(fmt.Sprintf("cmdk-cat-%d", i))).Padding(SpaceSM, SpaceSM, SpaceXXS, SpaceSM).Children(func() {
									renderSectionHeader(c, cmd.category)
								})
							}
							selected := i == s.cmdPaletteSelected
							renderMinimalRow(c, "cmdk-item-"+cmd.id, selected, func() {
								s.cmdPaletteOpen = false
								cRef.run()
							}, func() {
								ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Gap(SpaceMD).Children(func() {
									el := ui.Text(c, cRef.title).FontSize(FontBody).SingleLine()
									if selected {
										el.Bold().TextColor(t.Text)
									} else {
										el.TextColor(t.Text)
									}
									if cRef.hint != "" {
										ui.Text(c, cRef.hint).Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted).SingleLine().Shrink(0)
									}
								})
							})
						}
					})
			})
	})
}

func (s *Studio) filteredPaletteCommands(loc i18n.Locale) []paletteCommand {
	all := s.buildPaletteCommands(loc)
	q := strings.ToLower(strings.TrimSpace(s.cmdPaletteQuery))
	if q == "" {
		return all
	}
	out := make([]paletteCommand, 0, len(all))
	for _, cmd := range all {
		hay := strings.ToLower(cmd.title + " " + cmd.category + " " + cmd.hint + " " + cmd.keywords)
		if strings.Contains(hay, q) {
			out = append(out, cmd)
		}
	}
	return out
}

func (s *Studio) buildPaletteCommands(loc i18n.Locale) []paletteCommand {
	catSessions := i18n.T(loc, "cmdk.cat_sessions")
	catTargets := i18n.T(loc, "cmdk.cat_targets")
	catOps := i18n.T(loc, "cmdk.cat_operations")
	catPrefs := i18n.T(loc, "cmdk.cat_preferences")
	catPanels := i18n.T(loc, "cmdk.cat_panels")

	cmds := make([]paletteCommand, 0, 32)

	// 1. Sessions & Parallel Work Units
	cmds = append(cmds,
		paletteCommand{
			id:       "new-session",
			category: catSessions,
			title:    i18n.T(loc, "cmdk.new_session"),
			keywords: "new session create 新建 会话",
			run:      s.createNewSession,
		},
		paletteCommand{
			id:       "fork-session",
			category: catSessions,
			title:    i18n.T(loc, "cmdk.fork_session"),
			keywords: "fork branch session 分叉 分支 会话",
			run: func() {
				s.controlActiveMeshSession(protocol.MeshActionFork)
			},
		},
		paletteCommand{
			id:       "delete-session",
			category: catSessions,
			title:    i18n.T(loc, "cmdk.delete_session"),
			keywords: "delete remove session 删除 会话",
			run: func() {
				s.deleteSession(s.activeSessIdx)
			},
		},
	)
	for i, sess := range s.sessions {
		idx := i
		cmds = append(cmds, paletteCommand{
			id:       "sess-" + sess.ID,
			category: catSessions,
			title:    i18n.T(loc, "cmdk.switch_session", sess.Title),
			hint:     sess.ID,
			keywords: "session switch 切换 会话 " + sess.Title + " " + sess.ID,
			run: func() {
				s.activeSessIdx = idx
			},
		})
	}
	for _, unit := range s.orderedNoemaLoci() {
		if !unit.Role.IsActive() {
			continue
		}
		u := unit
		cmds = append(cmds, paletteCommand{
			id:       "unit-" + u.LocusID,
			category: catSessions,
			title:    i18n.T(loc, "cmdk.focus_unit", u.LocusID),
			hint:     localizedLocusRole(loc, u.Role),
			keywords: "locus parallel unit field noema 并行 单元 " + u.LocusID + " " + u.HostID,
			run: func() {
				s.showInspector = true
				s.previewArtifactItemID = ""
				s.inspectorTab = InspectorTabField
			},
		})
	}

	// 2. Host & Agent Targets
	for _, host := range s.meshHosts {
		h := host
		for _, ag := range h.Agents {
			agentCopy := ag
			cmds = append(cmds, paletteCommand{
				id:       "target-" + h.HostID + "-" + agentCopy.AgentID,
				category: catTargets,
				title:    i18n.T(loc, "cmdk.select_target", h.HostID, agentCopy.Provider.DisplayLabel()),
				hint:     string(agentCopy.Provider),
				keywords: "host agent target acp switch 主机 代理 " + h.HostID + " " + string(agentCopy.Provider),
				run: func() {
					s.selectMeshAgent(h.HostID, agentCopy)
				},
			})
		}
	}

	// 3. Operations & Continuity
	cmds = append(cmds,
		paletteCommand{
			id:       "op-rollover",
			category: catOps,
			title:    i18n.T(loc, "cmdk.rollover"),
			keywords: "rollover handoff context 上下文 接力",
			run:      s.triggerContextRollover,
		},
		paletteCommand{
			id:       "op-hot-reload",
			category: catOps,
			title:    i18n.T(loc, "cmdk.hot_reload"),
			keywords: "hot reload config 热更新 重载",
			run:      s.triggerHotReload,
		},
		paletteCommand{
			id:       "op-mitosis",
			category: catOps,
			title:    i18n.T(loc, "cmdk.mitosis_upgrade"),
			keywords: "mitosis zero downtime upgrade handover 有丝分裂 零停机 升级",
			run: func() {
				s.showInspector = true
				s.previewArtifactItemID = ""
				s.inspectorTab = InspectorTabField
				s.triggerMitosisUpgrade(false)
			},
		},
		paletteCommand{
			id:       "op-terminal",
			category: catOps,
			title:    i18n.T(loc, "cmdk.toggle_terminal"),
			keywords: "terminal shell pty ghostty 终端",
			run:      s.openOrToggleTerminalDrawer,
		},
		paletteCommand{
			id:       "op-updates",
			category: catOps,
			title:    i18n.T(loc, "cmdk.check_updates"),
			keywords: "update check version 更新",
			run:      s.checkUpdates,
		},
		paletteCommand{
			id:       "op-reconnect",
			category: catOps,
			title:    i18n.T(loc, "cmdk.reconnect"),
			keywords: "reconnect probe daemon 重连 服务",
			run:      s.StartBackgroundConnect,
		},
	)

	// 4. Preferences (Language, Theme, Thinking Display)
	cmds = append(cmds,
		paletteCommand{
			id:       "pref-lang-zh",
			category: catPrefs,
			title:    i18n.T(loc, "cmdk.lang_zh"),
			hint:     "zh-CN",
			keywords: "language chinese zh 中文 简体",
			run:      func() { s.setLanguagePreference(protocol.UiLanguageZhCN) },
		},
		paletteCommand{
			id:       "pref-lang-en",
			category: catPrefs,
			title:    i18n.T(loc, "cmdk.lang_en"),
			hint:     "en",
			keywords: "language english en 英文",
			run:      func() { s.setLanguagePreference(protocol.UiLanguageEn) },
		},
		paletteCommand{
			id:       "pref-lang-sys",
			category: catPrefs,
			title:    i18n.T(loc, "cmdk.lang_system"),
			hint:     "system",
			keywords: "language system auto 语言 跟随系统",
			run:      func() { s.setLanguagePreference(protocol.UiLanguageSystem) },
		},
		paletteCommand{
			id:       "pref-theme-dark",
			category: catPrefs,
			title:    i18n.T(loc, "cmdk.theme_dark"),
			keywords: "theme dark night 主题 深色 暗色",
			run:      func() { s.setThemePreference(protocol.UiThemeDark) },
		},
		paletteCommand{
			id:       "pref-theme-light",
			category: catPrefs,
			title:    i18n.T(loc, "cmdk.theme_light"),
			keywords: "theme light day 主题 浅色 亮色",
			run:      func() { s.setThemePreference(protocol.UiThemeLight) },
		},
		paletteCommand{
			id:       "pref-theme-sys",
			category: catPrefs,
			title:    i18n.T(loc, "cmdk.theme_system"),
			keywords: "theme system auto 主题 跟随系统",
			run:      func() { s.setThemePreference(protocol.UiThemeSystem) },
		},
		paletteCommand{
			id:       "pref-thinking",
			category: catPrefs,
			title:    i18n.T(loc, "cmdk.cycle_thinking"),
			keywords: "thinking reasoning collapse hide expand 思考 摘要",
			run:      s.cycleThinkingDisplay,
		},
	)

	// 5. Workspace & Panels
	cmds = append(cmds,
		paletteCommand{
			id:       "ws-toggle-studio",
			category: catPanels,
			title:    i18n.T(loc, "cmdk.toggle_studio"),
			hint:     "⌘⇧\\",
			keywords: "inspector studio right panel toggle 工作台 侧栏",
			run:      s.toggleInspectorVisible,
		},
		paletteCommand{
			id:       "ws-settings",
			category: catPanels,
			title:    i18n.T(loc, "cmdk.open_settings"),
			hint:     "⌘,",
			keywords: "settings preferences config 设置 偏好",
			run:      s.openSettingsModal,
		},
		paletteCommand{
			id:       "ws-panel-pulse",
			category: catPanels,
			title:    i18n.T(loc, "cmdk.panel_pulse"),
			keywords: "pulse context meter tokens 脉冲 上下文",
			run: func() {
				s.showInspector = true
				s.previewArtifactItemID = ""
				s.inspectorTab = InspectorTabPulse
			},
		},
		paletteCommand{
			id:       "ws-panel-changes",
			category: catPanels,
			title:    i18n.T(loc, "cmdk.panel_changes"),
			keywords: "changes diff delivery pr gates 变更 交付 门禁",
			run: func() {
				s.showInspector = true
				s.previewArtifactItemID = ""
				s.inspectorTab = InspectorTabChanges
			},
		},
		paletteCommand{
			id:       "ws-panel-field",
			category: catPanels,
			title:    i18n.T(loc, "cmdk.panel_field"),
			keywords: "field loci mesh hosts agents 协作 拓扑 主机",
			run: func() {
				s.showInspector = true
				s.previewArtifactItemID = ""
				s.inspectorTab = InspectorTabField
			},
		},
		paletteCommand{
			id:       "ws-panel-approvals",
			category: catPanels,
			title:    i18n.T(loc, "cmdk.panel_approvals"),
			keywords: "approvals memory rules permissions 审批 记忆 权限",
			run: func() {
				s.showInspector = true
				s.previewArtifactItemID = ""
				s.inspectorTab = InspectorTabApprovals
			},
		},
	)

	return cmds
}
