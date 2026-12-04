package uiapp

import (
	"fmt"
	"strings"

	"github.com/egoist/mygo/ui"

	"github.com/veritaswiki/animus/desktop/internal/i18n"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

const (
	settingsSecAppearance = "appearance"
	settingsSecOutput     = "output"
	settingsSecConnection = "connection"
	settingsSecSecurity   = "security"
	settingsSecAdvanced   = "advanced"
)

type settingsSearchItem struct {
	section  string
	keywords string
	render   func(c *ui.Context, loc i18n.Locale)
}

// renderSettingsModal renders the restrained 5-section Settings dialog with cross-section search.
// Pure view function: zero goroutines or network I/O; zero ui.Hex() literals.
func (s *Studio) renderSettingsModal(c *ui.Context, loc i18n.Locale) {
	t := c.Theme()

	ui.Modal(c.Key("settings-modal"), &s.settingsOpen, func() {
		ui.Column(c.Key("settings-shell")).
			Width(680).
			MaxHeight(600).
			Radius(RadiusLG).
			Background(t.Surface).
			Border(1, t.Border).
			Shadow(0, 12, 32, 0, ui.RGBA(0, 0, 0, 0.24)).
			Clip().
			Children(func() {
				// Header: Title + Cross-Section Search + Close
				ui.Row(c.Key("settings-header")).
					FillWidth().
					Padding(SpaceMD, SpaceLG).
					Gap(SpaceMD).
					AlignItems(ui.Center).
					BorderWidth(0, 0, 1, 0).
					BorderColor(t.Border).
					Children(func() {
						ui.Row(c).AlignItems(ui.Center).Gap(SpaceSM).Shrink(0).Children(func() {
							renderIcon(c, iconGear, 15, t.TextMuted)
							ui.Text(c, i18n.T(loc, "settings.title")).Bold().FontSize(FontTitle)
						})
						ui.SearchField(c.Key("settings-search"), &s.settingsSearch).
							Grow(1).
							Placeholder(i18n.T(loc, "settings.search_placeholder"))
						ui.ButtonBase(c.Key("settings-close-btn")).
							Padding(SpaceXS, SpaceXS).
							Radius(RadiusSM).
							Label(i18n.T(loc, "common.close")).
							OnClick(func() {
								s.settingsOpen = false
							}).
							Children(func() {
								renderIcon(c, iconClose, 14, t.TextMuted)
							})
					})

				query := strings.ToLower(strings.TrimSpace(s.settingsSearch))
				if query != "" {
					s.renderSettingsSearchResults(c, loc, query)
					return
				}

				// Standard 2-column restrained navigation + active section pane
				ui.Row(c.Key("settings-body")).FillWidth().Grow(1).Children(func() {
					// Left section navigation
					ui.Column(c.Key("settings-nav")).
						Width(184).
						FillHeight().
						Padding(SpaceMD).
						Gap(SpaceXXS).
						Background(t.Background).
						BorderWidth(0, 1, 0, 0).
						BorderColor(t.Border).
						Children(func() {
							sections := []struct {
								id  string
								key string
							}{
								{settingsSecAppearance, "settings.sec_appearance"},
								{settingsSecOutput, "settings.sec_output"},
								{settingsSecConnection, "settings.sec_connection"},
								{settingsSecSecurity, "settings.sec_security"},
								{settingsSecAdvanced, "settings.sec_advanced"},
							}
							for _, sec := range sections {
								secID := sec.id
								active := s.settingsSection == secID
								renderMinimalRow(c, "set-nav-"+secID, active, func() {
									s.settingsSection = secID
								}, func() {
									el := ui.Text(c, i18n.T(loc, sec.key)).FontSize(FontCaption).SingleLine()
									if active {
										el.Bold().TextColor(t.Text)
									} else {
										el.TextColor(t.TextMuted)
									}
								})
							}
						})

					// Right scrollable active section content
					ui.Scroll(c.Key("settings-pane-scroll")).
						Grow(1).
						FillHeight().
						Padding(SpaceLG, SpaceXL).
						Gap(SpaceLG).
						Children(func() {
							switch s.settingsSection {
							case settingsSecOutput:
								s.renderSettingsOutputSection(c, loc)
							case settingsSecConnection:
								s.renderSettingsConnectionSection(c, loc)
							case settingsSecSecurity:
								s.renderSettingsSecuritySection(c, loc)
							case settingsSecAdvanced:
								s.renderSettingsAdvancedSection(c, loc, false)
							default:
								s.renderSettingsAppearanceSection(c, loc)
							}
						})
				})
			})
	})
}

func (s *Studio) settingsItems(loc i18n.Locale) []settingsSearchItem {
	return []settingsSearchItem{
		{
			section:  settingsSecAppearance,
			keywords: strings.ToLower(i18n.T(loc, "settings.theme_label") + " " + i18n.T(loc, "settings.theme_desc") + " theme appearance dark light system 外观 主题 深色 浅色"),
			render:   s.renderSettingThemeItem,
		},
		{
			section:  settingsSecAppearance,
			keywords: strings.ToLower(i18n.T(loc, "settings.lang_label") + " " + i18n.T(loc, "settings.lang_desc") + " language locale chinese english i18n 语言 中文 英文"),
			render:   s.renderSettingLanguageItem,
		},
		{
			section:  settingsSecOutput,
			keywords: strings.ToLower(i18n.T(loc, "settings.thinking_label") + " " + i18n.T(loc, "settings.thinking_desc") + " thinking reasoning collapse hide expand 思考 推理 折叠 隐藏 展开"),
			render:   s.renderSettingThinkingItem,
		},
		{
			section:  settingsSecOutput,
			keywords: strings.ToLower(i18n.T(loc, "settings.card_density_label") + " " + i18n.T(loc, "settings.card_density_desc") + " genui card compact plain 回复 卡片 纯文本"),
			render:   s.renderSettingCardDensityItem,
		},
		{
			section:  settingsSecConnection,
			keywords: strings.ToLower(i18n.T(loc, "settings.channel_label") + " " + i18n.T(loc, "settings.transport_label") + " channel socket uds http relay endpoint 通道 连接 套接字 中继"),
			render:   s.renderSettingChannelTransportItem,
		},
		{
			section:  settingsSecConnection,
			keywords: strings.ToLower(i18n.T(loc, "settings.relay_url_label") + " relay token url 中继 地址 令牌"),
			render:   s.renderSettingRelayItem,
		},
		{
			section:  settingsSecSecurity,
			keywords: strings.ToLower(i18n.T(loc, "settings.approval_policy_label") + " " + i18n.T(loc, "settings.sandbox_policy_label") + " security approval sandbox diff 安全 审批 沙箱"),
			render:   s.renderSettingSecurityPoliciesItem,
		},
		{
			section:  settingsSecSecurity,
			keywords: strings.ToLower(i18n.T(loc, "settings.updates_label") + " updates rollback recovery 更新 回滚 恢复"),
			render:   s.renderSettingUpdatesItem,
		},
		{
			section:  settingsSecAdvanced,
			keywords: strings.ToLower(i18n.T(loc, "settings.sec_advanced") + " " + i18n.T(loc, "settings.advanced_ops_heading") + " advanced diagnostics ops bundle agent peer dispatch 高级 诊断 节点 派发"),
			render: func(c *ui.Context, l i18n.Locale) {
				s.renderSettingsAdvancedSection(c, l, true)
			},
		},
	}
}

func (s *Studio) renderSettingsSearchResults(c *ui.Context, loc i18n.Locale, query string) {
	t := c.Theme()
	items := s.settingsItems(loc)
	var matched []settingsSearchItem
	for _, it := range items {
		if strings.Contains(it.keywords, query) {
			matched = append(matched, it)
		}
	}

	ui.Scroll(c.Key("settings-search-scroll")).
		FillWidth().
		Grow(1).
		Padding(SpaceLG, SpaceXL).
		Gap(SpaceLG).
		Children(func() {
			if len(matched) == 0 {
				ui.Text(c, i18n.T(loc, "settings.no_results")).FontSize(FontBody).TextColor(t.TextMuted)
				return
			}
			for i, it := range matched {
				ui.Column(c.Key(fmt.Sprintf("set-match-%d", i))).FillWidth().Gap(SpaceMD).Children(func() {
					it.render(c, loc)
					if i < len(matched)-1 {
						ui.Divider(c)
					}
				})
			}
		})
}

func (s *Studio) renderSettingsAppearanceSection(c *ui.Context, loc i18n.Locale) {
	renderSectionHeader(c, i18n.T(loc, "settings.sec_appearance"))
	s.renderSettingThemeItem(c, loc)
	ui.Divider(c)
	s.renderSettingLanguageItem(c, loc)
}

func (s *Studio) renderSettingThemeItem(c *ui.Context, loc i18n.Locale) {
	t := c.Theme()
	themeIdx := 0
	switch s.prefs.Theme {
	case protocol.UiThemeDark:
		themeIdx = 1
	case protocol.UiThemeLight:
		themeIdx = 2
	}

	ui.Column(c.Key("set-item-theme")).FillWidth().Gap(SpaceSM).Children(func() {
		ui.Text(c, i18n.T(loc, "settings.theme_label")).Bold().FontSize(FontBody)
		ui.Text(c, i18n.T(loc, "settings.theme_desc")).FontSize(FontCaption).TextColor(t.TextMuted)
		seg := ui.Segmented(c.Key("set-theme-seg"), &themeIdx,
			i18n.T(loc, "settings.theme_system"),
			i18n.T(loc, "settings.theme_dark"),
			i18n.T(loc, "settings.theme_light"),
		).FillWidth().Label(i18n.T(loc, "settings.theme_label"))
		if seg.Changed() {
			switch themeIdx {
			case 1:
				s.setThemePreference(protocol.UiThemeDark)
			case 2:
				s.setThemePreference(protocol.UiThemeLight)
			default:
				s.setThemePreference(protocol.UiThemeSystem)
			}
		}
	})
}

func (s *Studio) renderSettingLanguageItem(c *ui.Context, loc i18n.Locale) {
	t := c.Theme()
	langIdx := 0
	switch s.prefs.Language {
	case protocol.UiLanguageZhCN:
		langIdx = 1
	case protocol.UiLanguageEn:
		langIdx = 2
	}

	ui.Column(c.Key("set-item-lang")).FillWidth().Gap(SpaceSM).Children(func() {
		ui.Text(c, i18n.T(loc, "settings.lang_label")).Bold().FontSize(FontBody)
		ui.Text(c, i18n.T(loc, "settings.lang_desc")).FontSize(FontCaption).TextColor(t.TextMuted)
		seg := ui.Segmented(c.Key("set-lang-seg"), &langIdx,
			i18n.T(loc, "settings.lang_system"),
			i18n.T(loc, "settings.lang_zh_cn"),
			i18n.T(loc, "settings.lang_en"),
		).FillWidth().Label(i18n.T(loc, "settings.lang_label"))
		if seg.Changed() {
			switch langIdx {
			case 1:
				s.setLanguagePreference(protocol.UiLanguageZhCN)
			case 2:
				s.setLanguagePreference(protocol.UiLanguageEn)
			default:
				s.setLanguagePreference(protocol.UiLanguageSystem)
			}
		}
	})
}

func (s *Studio) renderSettingsOutputSection(c *ui.Context, loc i18n.Locale) {
	renderSectionHeader(c, i18n.T(loc, "settings.sec_output"))
	s.renderSettingThinkingItem(c, loc)
	ui.Divider(c)
	s.renderSettingCardDensityItem(c, loc)
}

func (s *Studio) renderSettingThinkingItem(c *ui.Context, loc i18n.Locale) {
	t := c.Theme()
	thinkIdx := 0
	switch s.prefs.ThinkingDisplay {
	case protocol.ThinkingDisplayAlwaysHide:
		thinkIdx = 1
	case protocol.ThinkingDisplayAlwaysExpand:
		thinkIdx = 2
	}

	ui.Column(c.Key("set-item-thinking")).FillWidth().Gap(SpaceSM).Children(func() {
		ui.Text(c, i18n.T(loc, "settings.thinking_label")).Bold().FontSize(FontBody)
		ui.Text(c, i18n.T(loc, "settings.thinking_desc")).FontSize(FontCaption).TextColor(t.TextMuted)
		seg := ui.Segmented(c.Key("set-thinking-seg"), &thinkIdx,
			i18n.T(loc, "settings.thinking_auto"),
			i18n.T(loc, "settings.thinking_hide"),
			i18n.T(loc, "settings.thinking_expand"),
		).FillWidth().Label(i18n.T(loc, "settings.thinking_label"))
		if seg.Changed() {
			switch thinkIdx {
			case 1:
				s.setThinkingDisplayPreference(protocol.ThinkingDisplayAlwaysHide)
			case 2:
				s.setThinkingDisplayPreference(protocol.ThinkingDisplayAlwaysExpand)
			default:
				s.setThinkingDisplayPreference(protocol.ThinkingDisplayAutoCollapse)
			}
		}
	})
}

func (s *Studio) renderSettingCardDensityItem(c *ui.Context, loc i18n.Locale) {
	t := c.Theme()
	modeIdx := genUiModeToIndex(s.activeSession().GenUiMode)

	ui.Column(c.Key("set-item-density")).FillWidth().Gap(SpaceSM).Children(func() {
		ui.Text(c, i18n.T(loc, "settings.card_density_label")).Bold().FontSize(FontBody)
		ui.Text(c, i18n.T(loc, "settings.card_density_desc")).FontSize(FontCaption).TextColor(t.TextMuted)
		seg := ui.Segmented(c.Key("genui-mode-seg"), &modeIdx,
			i18n.T(loc, "settings.density_strict"),
			i18n.T(loc, "settings.density_compact"),
			i18n.T(loc, "settings.density_plain"),
		).FillWidth().Label(i18n.T(loc, "settings.card_density_label"))
		if seg.Changed() {
			s.setActiveGenUiMode(indexToGenUiMode(modeIdx))
		}
	})
}

func (s *Studio) renderSettingsConnectionSection(c *ui.Context, loc i18n.Locale) {
	renderSectionHeader(c, i18n.T(loc, "settings.sec_connection"))
	s.renderSettingChannelTransportItem(c, loc)
	ui.Divider(c)
	s.renderSettingRelayItem(c, loc)
}

func (s *Studio) renderSettingChannelTransportItem(c *ui.Context, loc i18n.Locale) {
	ui.Column(c.Key("set-item-conn")).FillWidth().Gap(SpaceSM).Children(func() {
		chLabel := i18n.T(loc, "common.stable")
		if s.spec.Channel.IsDev() {
			chLabel = i18n.T(loc, "common.dev")
		}
		renderHairlineKV(c, "set-kv-ch", i18n.T(loc, "settings.channel_label"), chLabel, false)
		renderHairlineKV(c, "set-kv-prof", i18n.T(loc, "settings.channel_profile"), "~/"+s.spec.Channel.ProfileDirName(), true)
		renderHairlineKV(c, "set-kv-ep", i18n.T(loc, "settings.channel_endpoint"), s.client.Endpoint(), true)

		ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Children(func() {
			ui.Text(c, i18n.T(loc, "settings.transport_label")).Bold().FontSize(FontBody)
			ui.Button(c.Key("reconnect-btn"), i18n.T(loc, "settings.probe_btn")).OnClick(func() {
				s.StartBackgroundConnect()
			})
		})

		targetIdx := 0
		for i, tgt := range s.fleetTargets {
			if tgt.ID == s.selectedTarget {
				targetIdx = i
				break
			}
		}
		seg := ui.Segmented(c.Key("transport-seg"), &targetIdx,
			i18n.T(loc, "settings.transport_uds"),
			i18n.T(loc, "settings.transport_http"),
			i18n.T(loc, "settings.transport_relay"),
		).FillWidth().Label(i18n.T(loc, "settings.transport_label"))
		if seg.Changed() && targetIdx >= 0 && targetIdx < len(s.fleetTargets) {
			s.selectFleetTarget(s.fleetTargets[targetIdx])
		}
	})
}

func (s *Studio) renderSettingRelayItem(c *ui.Context, loc i18n.Locale) {
	ui.Column(c.Key("set-item-relay")).FillWidth().Gap(SpaceSM).Children(func() {
		ui.Text(c, i18n.T(loc, "settings.relay_url_label")).Bold().FontSize(FontBody)
		ui.TextInput(c.Key("relay-url-input"), &s.relayURL).
			FillWidth().
			Placeholder("https://app.animus.wiki")
		ui.TextInput(c.Key("relay-token-input"), &s.relayToken).
			FillWidth().
			Password().
			Placeholder(i18n.T(loc, "settings.relay_token_label"))
		ui.Row(c).FillWidth().Gap(SpaceSM).Children(func() {
			ui.PrimaryButton(c.Key("relay-connect-btn"), i18n.T(loc, "settings.relay_connect_btn")).
				Grow(1).
				OnClick(func() {
					s.connectRelay()
				})
			ui.Button(c.Key("relay-fetch-card-btn"), i18n.T(loc, "settings.relay_fetch_btn")).
				Grow(1).
				OnClick(func() {
					s.fetchActiveAgentCard()
				})
		})
	})
}

func (s *Studio) renderSettingsSecuritySection(c *ui.Context, loc i18n.Locale) {
	renderSectionHeader(c, i18n.T(loc, "settings.sec_security"))
	s.renderSettingSecurityPoliciesItem(c, loc)
	ui.Divider(c)
	s.renderSettingUpdatesItem(c, loc)
}

func (s *Studio) renderSettingSecurityPoliciesItem(c *ui.Context, loc i18n.Locale) {
	t := c.Theme()
	ui.Column(c.Key("set-item-sec")).FillWidth().Gap(SpaceMD).Children(func() {
		ui.Column(c).FillWidth().Gap(SpaceXXS).Children(func() {
			ui.Text(c, i18n.T(loc, "settings.approval_policy_label")).Bold().FontSize(FontBody)
			ui.Text(c, i18n.T(loc, "settings.approval_policy_desc")).FontSize(FontCaption).TextColor(t.TextMuted)
		})
		ui.Column(c).FillWidth().Gap(SpaceXXS).Children(func() {
			ui.Text(c, i18n.T(loc, "settings.sandbox_policy_label")).Bold().FontSize(FontBody)
			ui.Text(c, i18n.T(loc, "settings.sandbox_policy_desc")).FontSize(FontCaption).TextColor(t.TextMuted)
		})
	})
}

func (s *Studio) renderSettingUpdatesItem(c *ui.Context, loc i18n.Locale) {
	t := c.Theme()
	rb := s.rollback
	statusText := i18n.T(loc, "settings.rollback_initial")
	statusTone := ToneMuted
	if rb.RollbackReady {
		statusText = i18n.T(loc, "settings.rollback_ready")
		statusTone = ToneSuccess
	}

	ui.Column(c.Key("set-item-updates")).FillWidth().Gap(SpaceSM).Children(func() {
		ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Children(func() {
			ui.Text(c, i18n.T(loc, "settings.updates_label")).Bold().FontSize(FontBody)
			ui.Row(c).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
				renderStatusDot(c, statusTone)
				ui.Text(c, statusText).FontSize(FontCaption).TextColor(t.TextMuted)
			})
		})
		ui.Row(c).Gap(SpaceSM).Children(func() {
			ui.Button(c.Key("settings-check-updates"), i18n.T(loc, "settings.updates_check_btn")).OnClick(func() {
				s.checkUpdates()
			})
			ui.Button(c.Key("settings-refresh-rollback"), i18n.T(loc, "settings.rollback_refresh_btn")).OnClick(func() {
				s.refreshRollbackStatus()
			})
		})
	})
}

func (s *Studio) renderSettingsAdvancedSection(c *ui.Context, loc i18n.Locale, forceExpand bool) {
	t := c.Theme()
	open := forceExpand || s.settingsAdvancedOpen

	ui.Column(c.Key("set-item-advanced")).FillWidth().Gap(SpaceMD).Children(func() {
		toggleLabel := i18n.T(loc, "settings.advanced_toggle_show")
		if open {
			toggleLabel = i18n.T(loc, "settings.advanced_toggle_hide")
		}
		renderDisclosureRow(c, "settings-advanced-toggle", open, nil, nil, toggleLabel, "v"+s.version, func() {
			s.settingsAdvancedOpen = !s.settingsAdvancedOpen
		})

		if !open {
			return
		}

		// Technical coordinates & rollback command
		rb := s.rollback
		renderHairlineKV(c, "adv-bundle", i18n.T(loc, "settings.advanced_bundle_id"), rb.Policy.BundleID, true)
		renderHairlineKV(c, "adv-feed", i18n.T(loc, "settings.advanced_update_feed"), fmt.Sprintf("%s (%s*)", rb.Policy.GitHubRepo, rb.Policy.TagPrefix), true)
		ui.Column(c).FillWidth().Gap(SpaceXXS).Children(func() {
			ui.Text(c, i18n.T(loc, "settings.advanced_rollback_cmd")).FontSize(FontCaption).TextColor(t.TextMuted)
			ui.Text(c, rb.RollbackCommand).Font("monospace").FontSize(FontMicro).TextColor(t.Text).Selectable()
		})

		if ops := s.opsStatus; ops != nil {
			ui.Divider(c)
			ui.Text(c, i18n.T(loc, "settings.advanced_ops_heading")).Bold().FontSize(FontCaption)
			ui.Textf(c, "v%s · pool %d · sessions %d · uptime %ds", ops.DaemonVersion, ops.AcpPoolReady, ops.ActiveSessions, ops.UptimeSecs).
				Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted)
		}

		ui.Divider(c)
		ui.Text(c, i18n.T(loc, "settings.advanced_agent_heading")).Bold().FontSize(FontCaption)
		if s.activeAgentCard == nil {
			ui.Text(c, i18n.T(loc, "settings.advanced_no_agent")).FontSize(FontCaption).TextColor(t.TextMuted)
		} else {
			card := s.activeAgentCard
			ui.Textf(c, "%s (v%s)", card.Name, card.Version).Bold().FontSize(FontCaption)
			ui.Text(c, card.Description).FontSize(FontMicro).TextColor(t.TextMuted)
		}

		ui.Divider(c)
		ui.Text(c, i18n.T(loc, "settings.advanced_dispatch_heading")).Bold().FontSize(FontCaption)
		ui.Select(c.Key("a2a-target-select"), &s.a2aTarget, s.fleetPeerIDs).FillWidth()
		ui.TextInput(c.Key("a2a-prompt-input"), &s.a2aPrompt).
			FillWidth().
			Placeholder(i18n.T(loc, "settings.advanced_dispatch_placeholder"))
		ui.Button(c.Key("a2a-send-btn"), i18n.T(loc, "settings.advanced_dispatch_btn")).
			FillWidth().
			OnClick(func() {
				s.dispatchA2ATask()
			})
		if len(s.a2aTasks) > 0 {
			for i := len(s.a2aTasks) - 1; i >= 0 && i >= len(s.a2aTasks)-4; i-- {
				tk := s.a2aTasks[i]
				renderHairlineKV(c, "adv-tk-"+tk.ID, tk.ID, localizedTaskState(loc, tk.Status.State), true)
			}
		}
	})
}

func localizedTaskState(loc i18n.Locale, st protocol.TaskState) string {
	switch st {
	case protocol.TaskStateSubmitted:
		return i18n.T(loc, "settings.task_state_submitted")
	case protocol.TaskStateWorking:
		return i18n.T(loc, "settings.task_state_working")
	case protocol.TaskStateCompleted:
		return i18n.T(loc, "settings.task_state_completed")
	case protocol.TaskStateFailed:
		return i18n.T(loc, "settings.task_state_failed")
	case protocol.TaskStateCanceled:
		return i18n.T(loc, "settings.task_state_canceled")
	case protocol.TaskStateInputRequired:
		return i18n.T(loc, "settings.task_state_input")
	case protocol.TaskStateRejected:
		return i18n.T(loc, "settings.task_state_rejected")
	case protocol.TaskStateAuthRequired:
		return i18n.T(loc, "settings.task_state_auth")
	default:
		return i18n.T(loc, "settings.task_state_unknown")
	}
}
