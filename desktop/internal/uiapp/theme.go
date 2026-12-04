package uiapp

import (
	"github.com/egoist/mygo"
	"github.com/egoist/mygo/ui"

	"github.com/veritaswiki/animus/desktop/internal/channel"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

// Design system scale tokens (single source of truth for desktop/internal/uiapp).
// Only theme.go may call ui.Hex() to define raw palette colors.
const (
	SpaceXXS float32 = 2
	SpaceXS  float32 = 4
	SpaceSM  float32 = 6
	SpaceMD  float32 = 8
	SpaceLG  float32 = 12
	SpaceXL  float32 = 16
	Space2XL float32 = 24

	RadiusSM float32 = 6
	RadiusMD float32 = 8
	RadiusLG float32 = 10

	FontMicro   float32 = 10.5
	FontCaption float32 = 11.5
	FontBody    float32 = 12.5
	FontSubhead float32 = 13.5
	FontTitle   float32 = 14.5
	FontMetric  float32 = 17

	AlphaSubtle float32 = 0.06
	AlphaTint   float32 = 0.10
	AlphaBadge  float32 = 0.14
	AlphaBorder float32 = 0.42

	EditorialMaxWidth float32 = 760
)

// Tone represents semantic color intent mapped consistently onto light and dark themes.
type Tone int

const (
	ToneNeutral Tone = iota
	ToneMuted
	ToneAccent
	ToneSuccess
	ToneWarning
	ToneDanger

	ToneInfo = ToneAccent
)

// ThemeMode selects system-following or explicit light/dark appearance.
type ThemeMode int

const (
	ThemeModeSystem ThemeMode = iota
	ThemeModeLight
	ThemeModeDark
)

func themeModeFromPref(m protocol.UiThemeMode) ThemeMode {
	switch m {
	case protocol.UiThemeLight:
		return ThemeModeLight
	case protocol.UiThemeDark:
		return ThemeModeDark
	default:
		return ThemeModeSystem
	}
}

func prefFromThemeMode(m ThemeMode) protocol.UiThemeMode {
	switch m {
	case ThemeModeLight:
		return protocol.UiThemeLight
	case ThemeModeDark:
		return protocol.UiThemeDark
	default:
		return protocol.UiThemeSystem
	}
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

// ApplyChannelTheme builds and installs the 90/10 neutral high-contrast theme for the current frame.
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
		accent = ui.Hex("#fbbf24")
	}

	derived := *base.WithPreferences(c.Preferences()).WithAccent(accent)
	if useDark {
		// 90/10 Obsidian Graphite neutral canvas (WCAG AA >= 4.5:1 for primary & muted text).
		derived.Background = ui.Hex("#090b10")
		derived.Surface = ui.Hex("#10131a")
		derived.SurfaceHover = ui.Hex("#161b26")
		derived.SurfacePressed = ui.Hex("#1e2534")
		derived.Border = ui.Hex("#202736")
		derived.Text = ui.Hex("#f1f5f9")
		derived.TextMuted = ui.Hex("#94a3b8")
		derived.Success = ui.Hex("#34d399")
		derived.Warning = ui.Hex("#fbbf24")
		derived.Danger = ui.Hex("#f87171")
	} else {
		// 90/10 Warm Porcelain neutral canvas (WCAG AA >= 4.5:1 for primary & muted text).
		derived.Background = ui.Hex("#fafaf9")
		derived.Surface = ui.Hex("#ffffff")
		derived.SurfaceHover = ui.Hex("#f4f4f6")
		derived.SurfacePressed = ui.Hex("#e7e9ef")
		derived.Border = ui.Hex("#e2e6ee")
		derived.Text = ui.Hex("#0c0f16")
		derived.TextMuted = ui.Hex("#4b5563")
		derived.Success = ui.Hex("#059669")
		derived.Warning = ui.Hex("#b45309")
		derived.Danger = ui.Hex("#dc2626")
	}
	derived.Radius = RadiusMD
	derived.Spacing = SpaceXS
	c.SetTheme(&derived)
	return c.Theme()
}

func toneColor(t *ui.Theme, tone Tone) ui.Color {
	switch tone {
	case ToneAccent:
		return t.Accent
	case ToneSuccess:
		return t.Success
	case ToneWarning:
		return t.Warning
	case ToneDanger:
		return t.Danger
	case ToneNeutral:
		return t.Text
	default:
		return t.TextMuted
	}
}

func toneBadgeColors(t *ui.Theme, tone Tone) (bg, fg ui.Color) {
	switch tone {
	case ToneAccent:
		return t.Accent.Alpha(AlphaBadge), t.Accent
	case ToneSuccess:
		return t.Success.Alpha(AlphaBadge), t.Success
	case ToneWarning:
		return t.Warning.Alpha(AlphaBadge), t.Warning
	case ToneDanger:
		return t.Danger.Alpha(AlphaBadge), t.Danger
	case ToneNeutral:
		return t.SurfaceHover, t.Text
	default:
		return t.SurfaceHover, t.TextMuted
	}
}

func severityTone(sev *protocol.Severity) Tone {
	if sev == nil {
		return ToneAccent
	}
	switch *sev {
	case protocol.SeveritySuccess:
		return ToneSuccess
	case protocol.SeverityWarning:
		return ToneWarning
	case protocol.SeverityError:
		return ToneDanger
	default:
		return ToneAccent
	}
}

func kpiTone(tone protocol.KpiTone) Tone {
	switch tone {
	case protocol.KpiTonePositive:
		return ToneSuccess
	case protocol.KpiToneWarning:
		return ToneWarning
	case protocol.KpiToneNegative:
		return ToneDanger
	default:
		return ToneMuted
	}
}

func dagStateTone(st protocol.DagNodeState) Tone {
	switch st {
	case protocol.DagNodeStateSucceeded:
		return ToneSuccess
	case protocol.DagNodeStateRunning:
		return ToneAccent
	case protocol.DagNodeStateGateFailed, protocol.DagNodeStateCircuitBroken:
		return ToneDanger
	case protocol.DagNodeStateSkipped:
		return ToneMuted
	default:
		return ToneWarning
	}
}

func laneTone(lane protocol.ApprovalLane) Tone {
	switch lane {
	case protocol.ApprovalLaneOpen:
		return ToneSuccess
	case protocol.ApprovalLaneClosed:
		return ToneDanger
	default:
		return ToneWarning
	}
}

func verdictTone(v protocol.AttributionVerdict) Tone {
	switch v {
	case protocol.VerdictAttributed:
		return ToneSuccess
	case protocol.VerdictConfounded:
		return ToneDanger
	default:
		return ToneMuted
	}
}

func meshAgentStatusTone(st protocol.MeshAgentStatus) Tone {
	switch st {
	case protocol.MeshAgentReady:
		return ToneSuccess
	case protocol.MeshAgentBusy:
		return ToneWarning
	case protocol.MeshAgentDegraded:
		return ToneDanger
	default:
		return ToneMuted
	}
}

func selfPrStageTone(stage protocol.SelfPrStage) Tone {
	switch stage {
	case protocol.SelfPrStageHotReloaded, protocol.SelfPrStageDryRunComplete:
		return ToneSuccess
	case protocol.SelfPrStageAwaitingApproval, protocol.SelfPrStagePrOpened:
		return ToneWarning
	case protocol.SelfPrStageAutoReverted, protocol.SelfPrStageRejected:
		return ToneDanger
	default:
		return ToneAccent
	}
}

func toolStepTone(status string) Tone {
	switch status {
	case "completed":
		return ToneSuccess
	case "running":
		return ToneAccent
	case "awaiting_approval":
		return ToneWarning
	case "failed":
		return ToneDanger
	default:
		return ToneMuted
	}
}

func locusRoleTone(role protocol.LocusRole) Tone {
	switch role {
	case protocol.LocusRolePrime:
		return ToneAccent
	case protocol.LocusRoleActingPrime:
		return ToneSuccess
	case protocol.LocusRoleDraining:
		return ToneWarning
	case protocol.LocusRoleRetired:
		return ToneMuted
	default:
		return ToneNeutral
	}
}

func mitosisStageTone(stage protocol.MitosisStage) Tone {
	switch stage {
	case protocol.MitosisStagePrimaryReclaimed:
		return ToneSuccess
	case protocol.MitosisStageRolledBackToShadow, protocol.MitosisStageShadowActingPrime, protocol.MitosisStagePrimaryUpgrading:
		return ToneWarning
	case protocol.MitosisStageAborted:
		return ToneDanger
	default:
		return ToneAccent
	}
}
