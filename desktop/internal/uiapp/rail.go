package uiapp

import (
	"github.com/egoist/mygo/ui"
)

// renderLeftRail renders the left navigation rail (Channel Isolation, Fleet Switcher,
// Sessions, GenUiMode selector, and Quick Actions).
// Pure view function: zero goroutines or network I/O; side effects dispatch through action methods.
func (s *Studio) renderLeftRail(c *ui.Context) {
	t := c.Theme()
	_, badgeFg := channelBadgeColors(t, s.spec.Channel)

	ui.Scroll(c.Key("left-rail-scroll")).
		Fill().
		Background(t.Surface).
		BorderWidth(0, 1, 0, 0).
		BorderColor(t.Border).
		Padding(SpaceLG).
		Gap(SpaceLG).
		Children(func() {
			// 1. Channel Isolation Status Badge Card
			renderCard(c, "channel-card", cardOpts{
				Padding:     SpaceLG,
				Gap:         SpaceXS,
				BorderColor: badgeFg.Alpha(AlphaBorder),
				HasBorder:   true,
			}, func() {
				ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Children(func() {
					ui.Text(c, "Channel Isolation").Bold().FontSize(FontBody)
					renderChannelBadge(c, "rail-ch-badge", s.spec)
				})
				ui.Textf(c, "Bundle: %s", s.spec.MacOSBundleID).Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted)
				ui.Textf(c, "HTTP:   %s", s.spec.HTTPBindAddr).Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted)
				ui.Textf(c, "Profile: ~/%s", s.spec.Channel.ProfileDirName()).Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted)
			})

			// 2. Multi-Harness / A2A Fleet Switcher
			ui.Column(c.Key("fleet-switcher")).FillWidth().Gap(SpaceSM).Children(func() {
				ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Children(func() {
					renderSectionHeader(c, "HARNESS & FLEET")
					ui.Button(c.Key("reconnect-btn"), "Probe").OnClick(func() {
						s.StartBackgroundConnect()
					})
				})
				for i := range s.fleetTargets {
					tgt := s.fleetTargets[i]
					targetCopy := tgt
					renderSelectableCard(c, "target-"+tgt.ID, tgt.ID == s.selectedTarget, func() {
						s.selectFleetTarget(targetCopy)
					}, func() {
						ui.Column(c).FillWidth().Gap(SpaceXXS).Children(func() {
							ui.Text(c, tgt.Name).Bold().FontSize(FontBody).SingleLine()
							ui.Text(c, tgt.Description).FontSize(FontMicro).TextColor(t.TextMuted).SingleLine()
						})
					})
				}
			})

			ui.Divider(c)

			// 3. Session List + New Session
			ui.Column(c.Key("sessions-section")).FillWidth().Gap(SpaceSM).Children(func() {
				ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Children(func() {
					renderSectionHeader(c, "SESSIONS")
					ui.PrimaryButton(c.Key("new-session-btn"), "+ New").OnClick(func() {
						s.createNewSession()
					})
				})
				for i, sess := range s.sessions {
					idx := i
					sessKey := sess.Key
					if sessKey == "" {
						sessKey = sess.ID
					}
					renderSelectableCard(c, "sess-"+sessKey, i == s.activeSessIdx, func() {
						s.activeSessIdx = idx
					}, func() {
						ui.Column(c).FillWidth().Gap(SpaceXXS).Children(func() {
							ui.Text(c, sess.Title).Bold().FontSize(FontBody).SingleLine()
							ui.Textf(c, "%s · %d items", sess.GenUiMode.DisplayLabel(), len(sess.Items)).
								FontSize(FontMicro).TextColor(t.TextMuted)
						})
					})
				}
			})

			ui.Divider(c)

			// 4. GenUiMode 3-tier selector derived directly from activeSession().GenUiMode (SSOT)
			ui.Column(c.Key("genui-mode-section")).FillWidth().Gap(SpaceSM).Children(func() {
				renderSectionHeader(c, "GENUI ENFORCEMENT")
				modeIdx := genUiModeToIndex(s.activeSession().GenUiMode)
				seg := ui.Segmented(c.Key("genui-mode-seg"), &modeIdx, "Strict GenUI", "Compact", "Plain").
					FillWidth().
					Label("Generative UI mode")
				if seg.Changed() {
					s.setActiveGenUiMode(indexToGenUiMode(modeIdx))
				}
			})

			ui.Divider(c)

			// 5. Quick Actions
			ui.Column(c.Key("quick-actions")).FillWidth().Gap(SpaceSM).Children(func() {
				renderSectionHeader(c, "QUICK ACTIONS")
				ui.Button(c.Key("qa-rollover"), "Context Rollover").FillWidth().OnClick(func() {
					s.triggerContextRollover()
				})
				ui.Button(c.Key("qa-updates"), "Check for Updates").FillWidth().OnClick(func() {
					s.checkUpdates()
				})
				ui.Button(c.Key("qa-rollback"), "Rollback Status").FillWidth().OnClick(func() {
					s.showInspector = true
					s.inspectorTab = 0
					s.refreshRollbackStatus()
				})
			})
		})
}
