package uiapp

import (
	"github.com/egoist/mygo/ui"

	"github.com/veritaswiki/animus/desktop/internal/channel"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

// statusNotice represents a structured user-visible status or error banner with optional retry.
type statusNotice struct {
	Level      Tone
	Message    string
	RetryLabel string
	OnRetry    func()
}

// cardOpts configures the shared surfaceCard container helper.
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

// renderCard renders a consistent surface container card using design tokens.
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

// renderBadge renders a semantic badge using theme tokens.
func renderBadge(c *ui.Context, key, text string, tone Tone) {
	t := c.Theme()
	bg, fg := toneBadgeColors(t, tone)
	if key != "" {
		ui.Badge(c.Key(key), text).Background(bg).TextColor(fg)
		return
	}
	ui.Badge(c, text).Background(bg).TextColor(fg)
}

// renderMonoBadge renders a monospace semantic badge using theme tokens.
func renderMonoBadge(c *ui.Context, key, text string, tone Tone) {
	t := c.Theme()
	bg, fg := toneBadgeColors(t, tone)
	if key != "" {
		ui.Badge(c.Key(key), text).Font("monospace").Background(bg).TextColor(fg)
		return
	}
	ui.Badge(c, text).Font("monospace").Background(bg).TextColor(fg)
}

// renderChannelBadge renders the canonical channel badge consistently across TitleBar, Rail, and Inspector.
func renderChannelBadge(c *ui.Context, key string, spec channel.Spec) {
	t := c.Theme()
	bg, fg := channelBadgeColors(t, spec.Channel)
	if key != "" {
		ui.Badge(c.Key(key), spec.BadgeText).Background(bg).TextColor(fg)
		return
	}
	ui.Badge(c, spec.BadgeText).Background(bg).TextColor(fg)
}

// renderNoemaRoleBadge renders a color-coded badge for a NOEMA locus sovereignty role.
func renderNoemaRoleBadge(c *ui.Context, key string, role protocol.LocusRole) {
	t := c.Theme()
	bg, fg := noemaRoleBadgeColors(t, role)
	lbl := role.DisplayLabel()
	if key != "" {
		ui.Badge(c.Key(key), lbl).Font("monospace").Background(bg).TextColor(fg)
		return
	}
	ui.Badge(c, lbl).Font("monospace").Background(bg).TextColor(fg)
}

// renderSelectableCard renders a unified selectable list row (Fleet targets, Sessions, Proposals).
func renderSelectableCard(c *ui.Context, key string, selected bool, onClick func(), children func()) {
	t := c.Theme()
	bg := t.Background
	border := t.Border
	if selected {
		bg = t.Accent.Alpha(AlphaTint)
		border = t.Accent
	}
	ui.ButtonBase(c.Key(key)).
		FillWidth().
		Padding(SpaceMD, SpaceLG).
		Radius(RadiusMD).
		Background(bg).
		Border(1, border).
		OnClick(onClick).
		Children(children)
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

// renderSectionHeader renders a consistent uppercase sidebar/section heading.
func renderSectionHeader(c *ui.Context, text string) {
	t := c.Theme()
	ui.Text(c, text).Bold().FontSize(FontMicro).TextColor(t.TextMuted)
}

// renderEmptyState renders a structured empty/standby container for Inspector tabs.
func renderEmptyState(c *ui.Context, key, title, body string) {
	t := c.Theme()
	renderCard(c, key, cardOpts{Surface: true, Padding: SpaceLG, Gap: SpaceXS, Radius: RadiusSM}, func() {
		ui.Text(c, title).Bold().FontSize(FontBody)
		ui.Text(c, body).FontSize(FontCaption).TextColor(t.TextMuted)
	})
}

// renderStatusBanner renders a graded info/warning/danger notice bar with optional retry and dismiss.
func renderStatusBanner(c *ui.Context, key string, notice *statusNotice, onDismiss func()) {
	if notice == nil || notice.Message == "" {
		return
	}
	t := c.Theme()
	accent := toneColor(t, notice.Level)
	label := "INFO"
	switch notice.Level {
	case ToneSuccess:
		label = "OK"
	case ToneWarning:
		label = "WARNING"
	case ToneDanger:
		label = "ERROR"
	}

	ui.Row(c.Key(key)).
		FillWidth().
		Padding(SpaceMD, SpaceLG).
		Gap(SpaceMD).
		AlignItems(ui.Center).
		Justify(ui.SpaceBetween).
		Background(accent.Alpha(AlphaTint)).
		BorderWidth(0, 0, 1, 0).
		BorderColor(accent.Alpha(AlphaBorder)).
		Children(func() {
			ui.Row(c).Grow(1).AlignItems(ui.Center).Gap(SpaceMD).Children(func() {
				renderBadge(c, key+"-lvl", label, notice.Level)
				ui.Text(c, notice.Message).FontSize(FontCaption).TextColor(t.Text).SingleLine()
			})
			ui.Row(c).Gap(SpaceSM).Children(func() {
				if notice.OnRetry != nil && notice.RetryLabel != "" {
					retryFn := notice.OnRetry
					ui.Button(c.Key(key+"-retry"), notice.RetryLabel).OnClick(retryFn)
				}
				if onDismiss != nil {
					ui.Button(c.Key(key+"-dismiss"), "Dismiss").OnClick(onDismiss)
				}
			})
		})
}
