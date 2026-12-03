package uiapp

import (
	"github.com/egoist/mygo"
	"github.com/egoist/mygo/ui"

	"github.com/veritaswiki/animus/desktop/internal/channel"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

// ThemeMode selects system-following or explicit light/dark appearance.
type ThemeMode int

const (
	ThemeModeSystem ThemeMode = iota
	ThemeModeLight
	ThemeModeDark
)

func (m ThemeMode) Label() string {
	switch m {
	case ThemeModeLight:
		return "Light"
	case ThemeModeDark:
		return "Dark"
	default:
		return "System"
	}
}

func (m ThemeMode) Next() ThemeMode {
	return (m + 1) % 3
}

// SyncNativeThemeSource updates mygo.Theme (window chrome + embedded WebView prefers-color-scheme).
func SyncNativeThemeSource(mode ThemeMode) {
	switch mode {
	case ThemeModeLight:
		mygo.Theme.SetSource(mygo.ThemeLight)
	case ThemeModeDark:
		mygo.Theme.SetSource(mygo.ThemeDark)
	default:
		mygo.Theme.SetSource(mygo.ThemeSystem)
	}
}

// ApplyChannelTheme builds and installs the channel-aware adaptive light/dark theme for the current frame.
func ApplyChannelTheme(c *ui.Context, mode ThemeMode, spec channel.Spec) *ui.Theme {
	useDark := c.Theme().Dark
	switch mode {
	case ThemeModeLight:
		useDark = false
	case ThemeModeDark:
		useDark = true
	}

	var base *ui.Theme
	if useDark {
		base = ui.DarkTheme()
	} else {
		base = ui.LightTheme()
	}

	accent := ui.Hex(spec.AccentHex)
	if spec.Channel == channel.Stable && useDark {
		accent = ui.Hex("#38bdf8")
	} else if spec.Channel == channel.Dev && useDark {
		accent = ui.Hex("#f59e0b")
	}

	derived := *base.WithPreferences(c.Preferences()).WithAccent(accent)
	derived.Radius = 8
	derived.Spacing = 4
	c.SetTheme(&derived)
	return c.Theme()
}

func channelBadgeColors(t *ui.Theme, ch channel.Channel) (bg, fg ui.Color) {
	if ch == channel.Dev {
		if t.Dark {
			return ui.Hex("#78350f"), ui.Hex("#fde68a")
		}
		return ui.Hex("#fef3c7"), ui.Hex("#92400e")
	}
	if t.Dark {
		return ui.Hex("#164e63"), ui.Hex("#a5f3fc")
	}
	return ui.Hex("#e0f2fe"), ui.Hex("#075985")
}

func severityColor(t *ui.Theme, sev *protocol.Severity) ui.Color {
	if sev == nil {
		return t.Accent
	}
	switch *sev {
	case protocol.SeveritySuccess:
		return t.Success
	case protocol.SeverityWarning:
		return t.Warning
	case protocol.SeverityError:
		return t.Danger
	default:
		return t.Accent
	}
}

func kpiToneColor(t *ui.Theme, tone protocol.KpiTone) ui.Color {
	switch tone {
	case protocol.KpiTonePositive:
		return t.Success
	case protocol.KpiToneWarning:
		return t.Warning
	case protocol.KpiToneNegative:
		return t.Danger
	default:
		return t.TextMuted
	}
}

func dagStateColors(t *ui.Theme, st protocol.DagNodeState) (bg, fg ui.Color) {
	switch st {
	case protocol.DagNodeStateSucceeded:
		return t.Success.Alpha(0.18), t.Success
	case protocol.DagNodeStateRunning:
		return t.Accent.Alpha(0.18), t.Accent
	case protocol.DagNodeStateGateFailed, protocol.DagNodeStateCircuitBroken:
		return t.Danger.Alpha(0.18), t.Danger
	case protocol.DagNodeStateSkipped:
		return t.Border, t.TextMuted
	default:
		return t.Warning.Alpha(0.16), t.Warning
	}
}

func laneColors(t *ui.Theme, lane protocol.ApprovalLane) (bg, fg ui.Color) {
	switch lane {
	case protocol.ApprovalLaneOpen:
		return t.Success.Alpha(0.16), t.Success
	case protocol.ApprovalLaneClosed:
		return t.Danger.Alpha(0.18), t.Danger
	default:
		return t.Warning.Alpha(0.18), t.Warning
	}
}

func verdictColors(t *ui.Theme, v protocol.AttributionVerdict) (bg, fg ui.Color) {
	switch v {
	case protocol.VerdictAttributed:
		return t.Success.Alpha(0.16), t.Success
	case protocol.VerdictConfounded:
		return t.Danger.Alpha(0.18), t.Danger
	default:
		return t.Border, t.TextMuted
	}
}
