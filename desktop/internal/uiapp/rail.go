package uiapp

import (
	"strings"

	"github.com/egoist/mygo/ui"

	"github.com/veritaswiki/animus/desktop/internal/daemon"
	"github.com/veritaswiki/animus/desktop/internal/i18n"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

// renderLeftRail renders the de-cluttered Orca/T3-style left rail:
// exclusively focused on finding, switching, and scanning Sessions & Parallel Work Units,
// with a minimal connection health dot + Cmd+K + Settings gear pinned at the bottom.
// Pure view function: zero goroutines or network I/O; zero ui.Hex() literals.
func (s *Studio) renderLeftRail(c *ui.Context, loc i18n.Locale) {
	t := c.Theme()

	ui.Column(c.Key("left-rail-root")).
		Fill().
		Background(t.Surface).
		BorderWidth(0, 1, 0, 0).
		BorderColor(t.Border).
		Children(func() {
			// Top compact search + New Session row
			ui.Row(c.Key("rail-top-bar")).
				FillWidth().
				Padding(SpaceMD, SpaceMD).
				Gap(SpaceXS).
				AlignItems(ui.Center).
				Children(func() {
					ui.SearchField(c.Key("rail-session-filter"), &s.railFilter).
						Grow(1).
						Placeholder(i18n.T(loc, "rail.search_placeholder"))
					ui.Button(c.Key("new-session-btn"), i18n.T(loc, "rail.new_session")).
						Shrink(0).
						OnClick(func() {
							s.createNewSession()
						})
				})

			// Scrollable Sessions & Parallel Work Units list
			ui.Scroll(c.Key("left-rail-scroll")).
				Grow(1).
				FillWidth().
				Padding(SpaceXS, SpaceMD).
				Gap(SpaceLG).
				Children(func() {
					s.renderRailSessions(c, loc)
					s.renderRailParallelUnits(c, loc)
				})

			// Pinned minimal bottom bar: connection health dot + Cmd+K + Settings gear
			s.renderRailFooter(c, loc)
		})
}

func (s *Studio) renderRailSessions(c *ui.Context, loc i18n.Locale) {
	t := c.Theme()
	query := strings.ToLower(strings.TrimSpace(s.railFilter))

	ui.Column(c.Key("rail-sessions-group")).FillWidth().Gap(SpaceXXS).Children(func() {
		ui.Row(c).FillWidth().Padding(SpaceXS, SpaceSM).AlignItems(ui.Center).Justify(ui.SpaceBetween).Children(func() {
			renderSectionHeader(c, i18n.T(loc, "rail.sessions"))
		})

		matched := 0
		for i, sess := range s.sessions {
			if query != "" {
				haystack := strings.ToLower(sess.Title + " " + sess.ID + " " + sess.HostLabel + " " + sess.Branch)
				if !strings.Contains(haystack, query) {
					continue
				}
			}
			matched++
			idx := i
			selected := i == s.activeSessIdx
			sessKey := sess.Key
			if sessKey == "" {
				sessKey = sess.ID
			}
			dotTone := sessionStatusTone(sess, selected && s.streaming)
			elapsed, _, liveTone, sessActive := s.sessionActiveElapsed(sess, loc)
			meta := joinMeta(sess.HostLabel, sess.Branch, sess.UpdatedAt)
			if sessActive && elapsed > 0 {
				meta = joinMeta(formatElapsedTenths(elapsed), sess.HostLabel, sess.Branch)
			}
			if meta == "" {
				meta = sess.ID
			}

			ui.Row(c.Key("sess-row-" + sessKey)).
				FillWidth().
				AlignItems(ui.Center).
				Gap(SpaceXXS).
				Children(func() {
					ui.Box(c).Grow(1).Children(func() {
						renderMinimalRow(c, "sess-"+sessKey, selected, func() {
							s.activeSessIdx = idx
						}, func() {
							ui.Row(c).FillWidth().AlignItems(ui.Center).Gap(SpaceMD).Children(func() {
								if sessActive {
									renderPulsingDot(c, liveTone, s.tickSeq)
								} else {
									renderStatusDot(c, dotTone)
								}
								ui.Column(c).Grow(1).Gap(SpaceXXS).Children(func() {
									titleEl := ui.Text(c, sess.Title).FontSize(FontBody).SingleLine()
									if selected {
										titleEl.Bold().TextColor(t.Text)
									} else {
										titleEl.TextColor(t.Text)
									}
									ui.Text(c, meta).FontSize(FontMicro).TextColor(t.TextMuted).SingleLine()
								})
							})
						})
					})

					// Compact trailing session actions: Fork & Delete
					ui.ButtonBase(c.Key("sess-fork-"+sessKey)).
						Padding(SpaceXS, SpaceXS).
						Radius(RadiusSM).
						Tooltip(i18n.T(loc, "rail.fork_action")).
						Label(i18n.T(loc, "rail.fork_action") + " " + sess.Title).
						OnClick(func() {
							s.activeSessIdx = idx
							s.controlActiveMeshSession(protocol.MeshActionFork)
						}).
						Children(func() {
							renderIcon(c, iconFork, 13, t.TextMuted)
						})

					ui.ButtonBase(c.Key("sess-del-"+sessKey)).
						Padding(SpaceXS, SpaceXS).
						Radius(RadiusSM).
						Tooltip(i18n.T(loc, "rail.delete_action")).
						Label(i18n.T(loc, "rail.delete_action") + " " + sess.Title).
						OnClick(func() {
							s.deleteSession(idx)
						}).
						Children(func() {
							renderIcon(c, iconTrash, 13, t.TextMuted)
						})
				})
		}

		if matched == 0 {
			ui.Text(c, i18n.T(loc, "rail.no_sessions_match")).
				Padding(SpaceSM, SpaceSM).
				FontSize(FontCaption).
				TextColor(t.TextMuted)
		}
	})
}

func (s *Studio) renderRailParallelUnits(c *ui.Context, loc i18n.Locale) {
	ordered := s.orderedNoemaLoci()
	if len(ordered) == 0 {
		return
	}
	t := c.Theme()
	query := strings.ToLower(strings.TrimSpace(s.railFilter))

	var visible []protocol.NoemaLocusDescriptor
	for _, locDesc := range ordered {
		if !locDesc.Role.IsActive() {
			continue
		}
		if query != "" {
			haystack := strings.ToLower(locDesc.LocusID + " " + locDesc.HostID + " " + string(locDesc.Role))
			if !strings.Contains(haystack, query) {
				continue
			}
		}
		visible = append(visible, locDesc)
	}
	if len(visible) == 0 {
		return
	}
	if len(visible) > 6 {
		visible = visible[:6]
	}

	ui.Column(c.Key("rail-units-group")).FillWidth().Gap(SpaceXXS).Children(func() {
		ui.Row(c).FillWidth().Padding(SpaceXS, SpaceSM).AlignItems(ui.Center).Justify(ui.SpaceBetween).Children(func() {
			renderSectionHeader(c, i18n.T(loc, "rail.parallel_units"))
		})
		for _, unit := range visible {
			u := unit
			dotTone := locusRoleTone(u.Role)
			if !u.Healthy {
				dotTone = ToneDanger
			}
			roleText := localizedLocusRole(loc, u.Role)
			subMeta := joinMeta(roleText, u.HostID)

			renderMinimalRow(c, "rail-unit-"+u.LocusID, false, func() {
				s.showInspector = true
				s.previewArtifactItemID = ""
				s.inspectorTab = InspectorTabField
			}, func() {
				ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(SpaceSM).Children(func() {
					ui.Row(c).Grow(1).AlignItems(ui.Center).Gap(SpaceMD).Children(func() {
						renderStatusDot(c, dotTone)
						ui.Column(c).Grow(1).Gap(SpaceXXS).Children(func() {
							ui.Text(c, u.LocusID).FontSize(FontCaption).TextColor(t.Text).SingleLine()
							ui.Text(c, subMeta).FontSize(FontMicro).TextColor(t.TextMuted).SingleLine()
						})
					})
					renderIcon(c, iconChevronRight, 11, t.TextMuted)
				})
			})
		}
	})
}

func (s *Studio) renderRailFooter(c *ui.Context, loc i18n.Locale) {
	t := c.Theme()
	mode := s.client.Mode()
	connTone := ToneWarning
	connKey := "rail.conn_offline"
	switch {
	case s.reconnecting:
		connTone = ToneWarning
		connKey = "rail.conn_reconnecting"
	case mode == daemon.ModeUDS:
		connTone = ToneSuccess
		connKey = "rail.conn_local"
	case mode == daemon.ModeHTTP:
		connTone = ToneSuccess
		connKey = "rail.conn_http"
	case mode == daemon.ModeRelay:
		connTone = ToneAccent
		connKey = "rail.conn_relay"
	}

	ui.Row(c.Key("rail-footer")).
		FillWidth().
		Padding(SpaceSM, SpaceMD).
		Gap(SpaceXS).
		AlignItems(ui.Center).
		Justify(ui.SpaceBetween).
		BorderWidth(1, 0, 0, 0).
		BorderColor(t.Border).
		Children(func() {
			ui.ButtonBase(c.Key("rail-conn-status")).
				Grow(1).
				Padding(SpaceXS, SpaceXS).
				Radius(RadiusSM).
				OnClick(func() {
					s.settingsSection = settingsSecConnection
					s.openSettingsModal()
				}).
				Children(func() {
					ui.Row(c).AlignItems(ui.Center).Gap(SpaceSM).Children(func() {
						renderStatusDot(c, connTone)
						ui.Text(c, i18n.T(loc, connKey)).FontSize(FontCaption).TextColor(t.TextMuted).SingleLine()
					})
				})

			ui.Row(c).AlignItems(ui.Center).Gap(SpaceXS).Shrink(0).Children(func() {
				ui.ButtonBase(c.Key("rail-cmdk-btn")).
					Padding(SpaceXS, SpaceSM).
					Radius(RadiusSM).
					Border(1, t.Border).
					Label(i18n.T(loc, "cmdk.title")).
					Tooltip(i18n.T(loc, "cmdk.title")).
					OnClick(func() {
						s.toggleCommandPalette()
					}).
					Children(func() {
						ui.Text(c, i18n.T(loc, "rail.cmdk_hint")).Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted)
					})

				ui.ButtonBase(c.Key("rail-settings-btn")).
					Padding(SpaceXS, SpaceSM).
					Radius(RadiusSM).
					Border(1, t.Border).
					Label(i18n.T(loc, "rail.settings_btn")).
					Tooltip(i18n.T(loc, "cmdk.open_settings")).
					OnClick(func() {
						s.toggleSettingsModal()
					}).
					Children(func() {
						renderIcon(c, iconGear, 14, t.TextMuted)
					})
			})
		})
}

func sessionStatusTone(sess *SessionRecord, activeStreaming bool) Tone {
	if activeStreaming || sess.Status == "running" {
		return ToneAccent
	}
	switch sess.Status {
	case "awaiting_approval":
		return ToneWarning
	case "error":
		return ToneDanger
	case "completed":
		return ToneSuccess
	default:
		return ToneMuted
	}
}

func localizedLocusRole(loc i18n.Locale, role protocol.LocusRole) string {
	switch role {
	case protocol.LocusRolePrime:
		return i18n.T(loc, "field.role_prime")
	case protocol.LocusRoleActingPrime:
		return i18n.T(loc, "field.role_acting_prime")
	case protocol.LocusRoleShadow:
		return i18n.T(loc, "field.role_shadow")
	case protocol.LocusRoleStandby:
		return i18n.T(loc, "field.role_standby")
	case protocol.LocusRoleFork:
		return i18n.T(loc, "field.role_fork")
	case protocol.LocusRoleDraining:
		return i18n.T(loc, "field.role_draining")
	case protocol.LocusRoleRetired:
		return i18n.T(loc, "field.role_retired")
	default:
		return string(role)
	}
}
