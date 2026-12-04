package uiapp

import (
	"fmt"
	"strings"

	"github.com/egoist/mygo/ui"

	"github.com/veritaswiki/animus/desktop/internal/i18n"
)

// statusNotice represents a structured user-visible status or error banner with optional retry.
type statusNotice struct {
	Level      Tone
	Message    string
	RetryLabel string
	OnRetry    func()
}

// cardOpts configures the restrained hairline surface container helper.
type cardOpts struct {
	Surface     bool // true uses t.Surface, false uses t.Background
	Padding     float32
	PaddingH    float32
	Gap         float32
	Radius      float32
	BorderColor ui.Color
	HasBorder   bool
	Elevated    bool
	Clip        bool
}

// renderCard renders a restrained 90/10 hairline container using design tokens.
// Pure immediate-mode function: never caches ui.Element or *ui.Context.
func renderCard(c *ui.Context, key string, opts cardOpts, children func()) {
	t := c.Theme()
	bg := t.Background
	if opts.Surface {
		bg = t.Surface
	}
	padV := opts.Padding
	if padV == 0 {
		padV = SpaceLG
	}
	padH := opts.PaddingH
	if padH == 0 {
		padH = padV
	}
	gap := opts.Gap
	if gap == 0 {
		gap = SpaceMD
	}
	radius := opts.Radius
	if radius == 0 {
		radius = RadiusMD
	}
	border := t.Border
	if opts.HasBorder {
		border = opts.BorderColor
	}

	col := ui.Column(c.Key(key)).
		FillWidth().
		Padding(padV, padH).
		Gap(gap).
		Radius(radius).
		Background(bg).
		Border(1, border)
	if opts.Elevated {
		col.Shadow(0, 1, 3, 0, ui.RGBA(0, 0, 0, 0.06))
	}
	if opts.Clip {
		col.Clip()
	}
	col.Children(children)
}

// renderStatusDot renders a crisp 6px semantic indicator dot (Zero-Pill Iron Law).
func renderStatusDot(c *ui.Context, tone Tone) {
	t := c.Theme()
	ui.Box(c).Size(6, 6).Radius(3).Background(toneColor(t, tone)).Shrink(0)
}

// renderMinimalRow renders a flat, breathable navigation/list row with zero card-in-card borders.
func renderMinimalRow(c *ui.Context, key string, selected bool, onClick func(), children func()) {
	t := c.Theme()
	bg := ui.Transparent
	if selected {
		bg = t.SurfaceHover
	}
	ui.ButtonBase(c.Key(key)).
		FillWidth().
		Padding(SpaceSM, SpaceMD).
		Radius(RadiusSM).
		Background(bg).
		OnClick(onClick).
		Children(children)
}

// renderHairlineKV renders a clean key-value telemetry row separated cleanly without pill clutter.
func renderHairlineKV(c *ui.Context, key, label, value string, mono bool) {
	t := c.Theme()
	ui.Row(c.Key(key)).
		FillWidth().
		Padding(SpaceXS, 0).
		Justify(ui.SpaceBetween).
		AlignItems(ui.Center).
		Gap(SpaceMD).
		Children(func() {
			ui.Text(c, label).FontSize(FontCaption).TextColor(t.TextMuted).SingleLine()
			valEl := ui.Text(c, value).FontSize(FontCaption).TextColor(t.Text).SingleLine()
			if mono {
				valEl.Font("monospace")
			}
		})
}

// renderDisclosureRow renders a calm single-line progressive disclosure trigger (Thinking, Tool Group, Advanced).
func renderDisclosureRow(
	c *ui.Context,
	key string,
	open bool,
	icon *ui.SVG,
	dotTone *Tone,
	label string,
	trailing string,
	onToggle func(),
) {
	t := c.Theme()
	chev := iconChevronRight
	if open {
		chev = iconChevronDown
	}
	ui.ButtonBase(c.Key(key)).
		FillWidth().
		Padding(SpaceXS, SpaceSM).
		Radius(RadiusSM).
		Background(ui.Transparent).
		OnClick(onToggle).
		Children(func() {
			ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(SpaceSM).Children(func() {
				ui.Row(c).Grow(1).AlignItems(ui.Center).Gap(SpaceSM).Children(func() {
					if dotTone != nil {
						renderStatusDot(c, *dotTone)
					}
					if icon != nil {
						renderIcon(c, icon, 13, t.TextMuted)
					}
					ui.Text(c, label).FontSize(FontCaption).TextColor(t.TextMuted).SingleLine()
				})
				ui.Row(c).AlignItems(ui.Center).Gap(SpaceXS).Shrink(0).Children(func() {
					if trailing != "" {
						ui.Text(c, trailing).Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted).SingleLine()
					}
					renderIcon(c, chev, 12, t.TextMuted)
				})
			})
		})
}

// renderBadge is reserved strictly for Tier 1 CardSchema blocks and explicit approval verdicts.
func renderBadge(c *ui.Context, key, text string, tone Tone) {
	t := c.Theme()
	bg, fg := toneBadgeColors(t, tone)
	if key != "" {
		ui.Badge(c.Key(key), text).Background(bg).TextColor(fg)
		return
	}
	ui.Badge(c, text).Background(bg).TextColor(fg)
}

// renderMonoBadge renders a restrained monospace tag strictly for Tier 1 CardSchema data cells.
func renderMonoBadge(c *ui.Context, key, text string, tone Tone) {
	t := c.Theme()
	bg, fg := toneBadgeColors(t, tone)
	if key != "" {
		ui.Badge(c.Key(key), text).Font("monospace").Background(bg).TextColor(fg)
		return
	}
	ui.Badge(c, text).Font("monospace").Background(bg).TextColor(fg)
}

// renderDangerButton renders a consistent destructive-intent action button.
func renderDangerButton(c *ui.Context, key, label string, disabled bool, onClick func()) {
	t := c.Theme()
	ui.Button(c.Key(key), label).
		Disabled(disabled).
		Background(t.Danger.Alpha(AlphaBadge)).
		TextColor(t.Danger).
		Border(1, t.Danger.Alpha(AlphaBorder)).
		OnClick(onClick)
}

// renderSectionHeader renders a quiet uppercase section label.
func renderSectionHeader(c *ui.Context, text string) {
	t := c.Theme()
	ui.Text(c, text).Bold().FontSize(FontMicro).TextColor(t.TextMuted).SingleLine()
}

// renderEmptyState renders a calm empty/standby container.
func renderEmptyState(c *ui.Context, key, title, body string) {
	t := c.Theme()
	renderCard(c, key, cardOpts{Surface: false, Padding: SpaceLG, Gap: SpaceXS, Radius: RadiusSM}, func() {
		ui.Text(c, title).Bold().FontSize(FontBody)
		ui.Text(c, body).FontSize(FontCaption).TextColor(t.TextMuted)
	})
}

// renderStatusBanner renders a graded info/warning/danger notice bar with optional retry and dismiss.
func renderStatusBanner(c *ui.Context, key string, loc i18n.Locale, notice *statusNotice, onDismiss func()) {
	if notice == nil || notice.Message == "" {
		return
	}
	t := c.Theme()
	accent := toneColor(t, notice.Level)
	levelKey := "common.info"
	switch notice.Level {
	case ToneSuccess:
		levelKey = "common.ok"
	case ToneWarning:
		levelKey = "common.warning"
	case ToneDanger:
		levelKey = "common.error"
	}

	ui.Row(c.Key(key)).
		FillWidth().
		Padding(SpaceSM, SpaceXL).
		Gap(SpaceMD).
		AlignItems(ui.Center).
		Justify(ui.SpaceBetween).
		Background(accent.Alpha(AlphaTint)).
		BorderWidth(0, 0, 1, 0).
		BorderColor(accent.Alpha(AlphaBorder)).
		Children(func() {
			ui.Row(c).Grow(1).AlignItems(ui.Center).Gap(SpaceSM).Children(func() {
				renderStatusDot(c, notice.Level)
				ui.Text(c, i18n.T(loc, levelKey)).Bold().FontSize(FontCaption).TextColor(accent).Shrink(0)
				ui.Text(c, notice.Message).FontSize(FontCaption).TextColor(t.Text).SingleLine()
			})
			ui.Row(c).Gap(SpaceSM).Shrink(0).Children(func() {
				if notice.OnRetry != nil && notice.RetryLabel != "" {
					retryFn := notice.OnRetry
					ui.Button(c.Key(key+"-retry"), notice.RetryLabel).OnClick(retryFn)
				}
				if onDismiss != nil {
					ui.Button(c.Key(key+"-dismiss"), i18n.T(loc, "common.dismiss")).OnClick(onDismiss)
				}
			})
		})
}

// formatDurationMs formats milliseconds as crisp human text ("180ms", "0.9s", "3.8s").
func formatDurationMs(ms uint64) string {
	if ms < 1000 {
		return fmt.Sprintf("%dms", ms)
	}
	secs := float64(ms) / 1000.0
	if secs < 60 {
		return fmt.Sprintf("%.1fs", secs)
	}
	mins := int(secs) / 60
	rem := int(secs) % 60
	return fmt.Sprintf("%dm%ds", mins, rem)
}

// formatTokenCount formats token counts cleanly ("76k", "1.0M", "642").
func formatTokenCount(n uint64) string {
	switch {
	case n >= 1_000_000:
		return fmt.Sprintf("%.1fM", float64(n)/1_000_000.0)
	case n >= 1_000:
		v := float64(n) / 1_000.0
		if v >= 100 {
			return fmt.Sprintf("%.0fk", v)
		}
		return fmt.Sprintf("%.1fk", v)
	default:
		return fmt.Sprintf("%d", n)
	}
}

func joinMeta(parts ...string) string {
	clean := make([]string, 0, len(parts))
	for _, p := range parts {
		if s := strings.TrimSpace(p); s != "" {
			clean = append(clean, s)
		}
	}
	return strings.Join(clean, " · ")
}
