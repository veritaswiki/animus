package uiapp

import (
	"path/filepath"
	"strings"

	"github.com/egoist/mygo/ui"

	"github.com/veritaswiki/animus/desktop/internal/daemon"
	"github.com/veritaswiki/animus/desktop/internal/i18n"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

// Pure view file: zero goroutines (`go func(`) or network I/O; zero ui.Hex() literals.

type welcomeStarter struct {
	id        string
	titleKey  string
	descKey   string
	promptKey string
}

var defaultWelcomeStarters = []welcomeStarter{
	{
		id:        "git-status",
		titleKey:  "welcome.starter_1_title",
		descKey:   "welcome.starter_1_desc",
		promptKey: "welcome.starter_1_prompt",
	},
	{
		id:        "env-health",
		titleKey:  "welcome.starter_2_title",
		descKey:   "welcome.starter_2_desc",
		promptKey: "welcome.starter_2_prompt",
	},
	{
		id:        "arch-overview",
		titleKey:  "welcome.starter_3_title",
		descKey:   "welcome.starter_3_desc",
		promptKey: "welcome.starter_3_prompt",
	},
}

// renderWelcomeStage renders the calm, centered empty-session stage with live connection status,
// ready agent, active workspace path, and 3 hairline-divided executable quick-start prompts.
func (s *Studio) renderWelcomeStage(c *ui.Context, loc i18n.Locale) {
	t := c.Theme()
	connTone, connLabel := s.connectionStatusSummary(loc)
	agTone, agLabel := s.activeAgentReadinessSummary(loc)
	cwdDisplay := s.activeWorkspaceDisplayPath()

	ui.Column(c.Key("welcome-stage")).
		Grow(1).
		FillWidth().
		Padding(Space2XL, SpaceXL).
		Justify(ui.Center).
		AlignItems(ui.Center).
		Children(func() {
			ui.Column(c.Key("welcome-inner")).
				FillWidth().
				MaxWidth(580).
				Gap(SpaceXL).
				Children(func() {
					// Display headline + live environment metadata line (zero eyebrow kickers or badges)
					ui.Column(c.Key("welcome-hero")).FillWidth().Gap(SpaceSM).Children(func() {
						ui.Text(c, i18n.T(loc, "welcome.heading")).
							Bold().
							FontSize(FontMetric).
							TextColor(t.Text)

						ui.Row(c.Key("welcome-meta")).
							FillWidth().
							AlignItems(ui.Center).
							Gap(SpaceSM).
							Wrap().
							Children(func() {
								ui.Row(c).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
									renderStatusDot(c, connTone)
									ui.Text(c, connLabel).FontSize(FontCaption).TextColor(t.TextMuted).SingleLine()
								})
								ui.Text(c, "·").FontSize(FontCaption).TextColor(t.Border)
								ui.Row(c).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
									renderStatusDot(c, agTone)
									ui.Text(c, agLabel).FontSize(FontCaption).TextColor(t.TextMuted).SingleLine()
								})
								if cwdDisplay != "" {
									ui.Text(c, "·").FontSize(FontCaption).TextColor(t.Border)
									ui.Text(c, cwdDisplay).Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted).SingleLine()
								}
							})
					})

					// 3 executable quick-start prompts separated cleanly by 1px hairline dividers
					ui.Column(c.Key("welcome-starters")).FillWidth().Gap(0).Children(func() {
						ui.Divider(c)
						for i, st := range defaultWelcomeStarters {
							prompt := i18n.T(loc, st.promptKey)
							ui.ButtonBase(c.Key("welcome-starter-"+st.id)).
								FillWidth().
								Padding(SpaceLG, SpaceSM).
								Radius(RadiusSM).
								OnClick(func() {
									s.sendUserMessage(prompt)
								}).
								Children(func() {
									ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(SpaceMD).Children(func() {
										ui.Column(c).Grow(1).Gap(SpaceXXS).Children(func() {
											ui.Text(c, i18n.T(loc, st.titleKey)).Bold().FontSize(FontBody).TextColor(t.Text)
											ui.Text(c, i18n.T(loc, st.descKey)).FontSize(FontCaption).TextColor(t.TextMuted)
										})
										renderIcon(c, iconChevronRight, 14, t.TextMuted)
									})
								})
							if i < len(defaultWelcomeStarters)-1 {
								ui.Divider(c)
							}
						}
						ui.Divider(c)
					})
				})
		})
}

func (s *Studio) connectionStatusSummary(loc i18n.Locale) (Tone, string) {
	mode := s.client.Mode()
	switch {
	case s.reconnecting:
		return ToneWarning, i18n.T(loc, "rail.conn_reconnecting")
	case mode == daemon.ModeUDS:
		return ToneSuccess, i18n.T(loc, "rail.conn_local")
	case mode == daemon.ModeHTTP:
		return ToneSuccess, i18n.T(loc, "rail.conn_http")
	case mode == daemon.ModeRelay:
		return ToneAccent, i18n.T(loc, "rail.conn_relay")
	default:
		return ToneWarning, i18n.T(loc, "rail.conn_offline")
	}
}

func agentReadiness(loc i18n.Locale, ag *protocol.MeshAgentDescriptor) (Tone, string) {
	if ag == nil {
		return ToneMuted, i18n.T(loc, "canvas.agent_not_installed")
	}
	if ag.Available && ag.Status == protocol.MeshAgentReady {
		return ToneSuccess, i18n.T(loc, "canvas.agent_ready")
	}
	if ag.Available && ag.Status == protocol.MeshAgentBusy {
		return ToneWarning, i18n.T(loc, "canvas.agent_busy")
	}
	if ag.Status == protocol.MeshAgentDegraded {
		return ToneWarning, i18n.T(loc, "canvas.agent_needs_login")
	}
	return ToneMuted, i18n.T(loc, "canvas.agent_not_installed")
}

func (s *Studio) activeAgentReadinessSummary(loc i18n.Locale) (Tone, string) {
	ag := s.activeMeshAgent()
	provider := s.selectedMeshProvider
	if ag != nil && ag.Provider != "" {
		provider = ag.Provider
	}
	if provider == "" {
		provider = protocol.AcpProviderAntigravity
	}
	if ag == nil {
		return ToneSuccess, provider.DisplayLabel()
	}
	tone, stateLabel := agentReadiness(loc, ag)
	return tone, provider.DisplayLabel() + " · " + stateLabel
}

func (s *Studio) activeWorkspaceDisplayPath() string {
	cwd := ""
	if sess := s.activeSession(); sess != nil && strings.TrimSpace(sess.Cwd) != "" {
		cwd = strings.TrimSpace(sess.Cwd)
	} else if s.workspaceChanges != nil && strings.TrimSpace(s.workspaceChanges.Cwd) != "" {
		cwd = strings.TrimSpace(s.workspaceChanges.Cwd)
	} else if strings.TrimSpace(s.initialCwd) != "" {
		cwd = strings.TrimSpace(s.initialCwd)
	}
	if cwd == "" {
		return ""
	}
	base := filepath.Base(cwd)
	parent := filepath.Base(filepath.Dir(cwd))
	if parent != "" && parent != "." && parent != "/" && parent != base {
		return parent + "/" + base
	}
	return base
}

// renderInlinePendingApprovals renders prominent, restrained inline approval gate cards
// directly inside the conversation timeline so users can inspect and Approve/Deny immediately.
func (s *Studio) renderInlinePendingApprovals(c *ui.Context, loc i18n.Locale, sess *SessionRecord, keyPrefix string) {
	pending := s.pendingApprovalsForSession(sess)
	if len(pending) == 0 {
		return
	}
	t := c.Theme()

	ui.Column(c.Key(keyPrefix + "-approvals")).FillWidth().Gap(SpaceMD).Children(func() {
		for _, prop := range pending {
			p := prop
			pid := p.ProposalID
			cardKey := keyPrefix + "-apr-" + pid
			expanded := s.expandedApprovalIDs[pid]
			diffSHA := ""
			preview := strings.TrimSpace(p.UnifiedDiff)
			if meta, ok := s.cardState.ApprovalMeta(pid); ok {
				diffSHA = meta.DiffSHA256
				if preview == "" {
					preview = strings.TrimSpace(meta.FullDiff)
				}
			}

			ui.Column(c.Key(cardKey)).
				FillWidth().
				Padding(SpaceLG).
				Gap(SpaceSM).
				Radius(RadiusMD).
				Background(t.Surface).
				Border(1, t.Warning.Alpha(AlphaBorder)).
				Children(func() {
					// Gate header: amber indicator + label + tool/action coordinate
					ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(SpaceSM).Wrap().Children(func() {
						ui.Row(c).AlignItems(ui.Center).Gap(SpaceSM).Children(func() {
							renderPulsingDot(c, ToneWarning, s.tickSeq)
							ui.Text(c, i18n.T(loc, "canvas.inline_approval_title")).Bold().FontSize(FontCaption).TextColor(t.Warning)
						})
						if p.TargetPath != "" {
							ui.Text(c, p.TargetPath).Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted).SingleLine()
						}
					})

					// Human-readable request summary
					ui.Text(c, p.Title).FontSize(FontBody).TextColor(t.Text).Selectable()

					// Expandable command / diff preview
					if preview != "" {
						toggleLabel := i18n.T(loc, "canvas.inline_approval_show")
						if expanded {
							toggleLabel = i18n.T(loc, "canvas.inline_approval_hide")
						}
						renderDisclosureRow(c, cardKey+"-toggle", expanded, iconShield, nil, toggleLabel, "", func() {
							s.expandedApprovalIDs[pid] = !s.expandedApprovalIDs[pid]
							s.chatList.HoldPlace()
						})
						if expanded {
							shown := preview
							if len(shown) > 1200 {
								shown = shown[:1200] + "\n…"
							}
							ui.Box(c.Key(cardKey+"-preview")).
								FillWidth().
								Padding(SpaceSM, SpaceMD).
								Radius(RadiusSM).
								Background(t.Background).
								Children(func() {
									ui.Text(c, shown).Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted).Selectable()
								})
						}
					}

					// Approve / Deny buttons
					ui.Row(c).FillWidth().Justify(ui.End).AlignItems(ui.Center).Gap(SpaceSM).Children(func() {
						ui.Button(c.Key(cardKey+"-deny"), i18n.T(loc, "canvas.inline_approval_deny")).
							OnClick(func() {
								s.submitApproval(pid, "reject:"+pid, "reject", diffSHA)
							})
						ui.PrimaryButton(c.Key(cardKey+"-approve"), i18n.T(loc, "canvas.inline_approval_approve")).
							OnClick(func() {
								s.submitApproval(pid, "approve:"+pid, "approve", diffSHA)
							})
					})
				})
		}
	})
}

// renderActiveTurnError renders a calm inline error notice with a 1-click Retry button.
func (s *Studio) renderActiveTurnError(c *ui.Context, loc i18n.Locale, item *TimelineItem) {
	t := c.Theme()
	retryPrompt := item.RetryPrompt
	ui.Column(c.Key("err-"+item.ID)).
		FillWidth().
		Padding(SpaceMD, SpaceLG).
		Gap(SpaceSM).
		Radius(RadiusSM).
		Background(t.Danger.Alpha(AlphaSubtle)).
		BorderWidth(0, 0, 0, 3).
		BorderColor(t.Danger).
		Children(func() {
			ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(SpaceSM).Children(func() {
				ui.Row(c).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
					renderStatusDot(c, ToneDanger)
					ui.Text(c, i18n.T(loc, "canvas.turn_error_title")).Bold().FontSize(FontCaption).TextColor(t.Danger)
				})
				if strings.TrimSpace(retryPrompt) != "" {
					ui.Button(c.Key("retry-"+item.ID), i18n.T(loc, "common.retry")).
						OnClick(func() {
							s.sendUserMessage(retryPrompt)
						})
				}
			})
			ui.Text(c, item.ErrorMessage).FontSize(FontCaption).TextColor(t.Text).Selectable()
		})
}
