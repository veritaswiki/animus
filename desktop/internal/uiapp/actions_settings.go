package uiapp

import (
	"context"
	"time"

	"github.com/veritaswiki/animus/desktop/internal/daemon"
	"github.com/veritaswiki/animus/desktop/internal/i18n"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

func (s *Studio) applyPreferencesState(prefs protocol.UiPreferences) {
	s.prefs = prefs
	s.themeMode = themeModeFromPref(prefs.Theme)
	s.showInspector = prefs.InspectorVisible
	if s.win.Load() != nil {
		SyncNativeThemeSource(s.themeMode)
	}
}

func (s *Studio) patchPreferences(patch protocol.UiPreferencesPatch) {
	now := time.Now().UTC().Format("2006-01-02T15:04:05.000Z")
	s.prefs.ApplyPatch(patch, now)
	s.applyPreferencesState(s.prefs)

	// Always persist immediately to channel-isolated local profile (0600) so preferences
	// survive restarts even when offline or if the daemon does not yet support /preferences.
	_ = daemon.SaveLocalPreferences(s.spec, s.prefs)

	if s.client.Mode() == daemon.ModeOffline {
		return
	}

	s.runAsync(5*time.Second, func(ctx context.Context) {
		updated, err := s.client.PatchPreferences(ctx, patch)
		if err != nil {
			// Local 0600 mirror is already updated; only warn on non-404 sync failures.
			if !isHTTPNotFound(err) {
				s.RunOnUI(func() {
					s.setNotice(ToneWarning, i18n.T(s.activeLocale(), "notice.prefs_sync_failed", err.Error()))
				})
			}
			return
		}
		if updated != nil {
			s.RunOnUI(func() {
				s.applyPreferencesState(*updated)
			})
		}
	})
}

func (s *Studio) setThemePreference(mode protocol.UiThemeMode) {
	if !mode.Valid() {
		return
	}
	s.patchPreferences(protocol.UiPreferencesPatch{Theme: protocol.Ptr(mode)})
}

func (s *Studio) setLanguagePreference(lang protocol.UiLanguage) {
	if !lang.Valid() {
		return
	}
	s.patchPreferences(protocol.UiPreferencesPatch{Language: protocol.Ptr(lang)})
}

func (s *Studio) setThinkingDisplayPreference(mode protocol.ThinkingDisplayMode) {
	if !mode.Valid() {
		return
	}
	s.patchPreferences(protocol.UiPreferencesPatch{ThinkingDisplay: protocol.Ptr(mode)})
}

func (s *Studio) cycleThinkingDisplay() {
	s.setThinkingDisplayPreference(s.prefs.ThinkingDisplay.Next())
}

func (s *Studio) setInspectorVisible(visible bool) {
	if !visible {
		s.previewArtifactItemID = ""
	}
	s.patchPreferences(protocol.UiPreferencesPatch{InspectorVisible: protocol.Ptr(visible)})
}

func (s *Studio) toggleInspectorVisible() {
	s.setInspectorVisible(!s.showInspector)
}

func (s *Studio) openSettingsModal() {
	s.cmdPaletteOpen = false
	s.settingsOpen = true
}

func (s *Studio) toggleSettingsModal() {
	if s.settingsOpen {
		s.settingsOpen = false
		return
	}
	s.openSettingsModal()
}

func (s *Studio) openCommandPalette() {
	s.settingsOpen = false
	s.cmdPaletteQuery = ""
	s.cmdPaletteSelected = 0
	s.cmdPaletteOpen = true
}

func (s *Studio) toggleCommandPalette() {
	if s.cmdPaletteOpen {
		s.cmdPaletteOpen = false
		return
	}
	s.openCommandPalette()
}

func (s *Studio) openArtifactPreview(itemID string) {
	s.previewArtifactItemID = itemID
	if !s.showInspector {
		s.showInspector = true
	}
}

func (s *Studio) closeArtifactPreview() {
	s.previewArtifactItemID = ""
}
