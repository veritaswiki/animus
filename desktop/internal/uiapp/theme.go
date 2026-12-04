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
	SpaceSM  float32 = 8
	SpaceMD  float32 = 10
	SpaceLG  float32 = 14
	SpaceXL  float32 = 20
	Space2XL float32 = 28

	RadiusSM float32 = 6
	RadiusMD float32 = 10
	RadiusLG float32 = 14

	FontMicro   float32 = 11.5
	FontCaption float32 = 12.5
	FontBody    float32 = 14
	FontSubhead float32 = 15.5
	FontTitle   float32 = 18
	FontMetric  float32 = 24

	AlphaSubtle float32 = 0.06
	AlphaTint   float32 = 0.10
	AlphaBadge  float32 = 0.14
	AlphaBorder float32 = 0.42

	EditorialMaxWidth float32 = 780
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
	var accent ui.Color
	if useDark {
		base = ui.DarkTheme()
		// Deep Obsidian Ink — crisp cobalt accent.
		accent = ui.Hex("#4F8CFF")
	} else {
		base = ui.LightTheme()
		// Warm Architectural Paper & Ink — deep ultramarine accent.
		accent = ui.Hex("#1D4ED8")
	}
	_ = spec

	derived := *base.WithPreferences(c.Preferences()).WithAccent(accent)
	if useDark {
		// Deep Obsidian Ink neutral canvas (WCAG AA >5.5:1 muted, >14:1 primary).
		derived.Background = ui.Hex("#111110")
		derived.Surface = ui.Hex("#181816")
		derived.SurfaceHover = ui.Hex("#22221F")
		derived.SurfacePressed = ui.Hex("#2B2B27")
		derived.Border = ui.Hex("#282824")
		derived.Text = ui.Hex("#EEEDE8")
		derived.TextMuted = ui.Hex("#9B9991")
		derived.Success = ui.Hex("#34D399")
		derived.Warning = ui.Hex("#FBBF24")
		derived.Danger = ui.Hex("#F87171")
	} else {
		// Warm Architectural Paper & Ink neutral canvas (WCAG AA >5.5:1 muted, >14:1 primary).
		derived.Background = ui.Hex("#F7F6F2")
		derived.Surface = ui.Hex("#FFFFFF")
		derived.SurfaceHover = ui.Hex("#EFECE6")
		derived.SurfacePressed = ui.Hex("#E5E2DA")
		derived.Border = ui.Hex("#E2DFD7")
		derived.Text = ui.Hex("#161615")
		derived.TextMuted = ui.Hex("#62605A")
		derived.Success = ui.Hex("#15803D")
		derived.Warning = ui.Hex("#B45309")
		derived.Danger = ui.Hex("#DC2626")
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
