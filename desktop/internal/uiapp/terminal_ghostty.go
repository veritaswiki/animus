//go:build !animus_no_terminal

package uiapp

import (
	"github.com/egoist/mygo/plugins/terminal"
	"github.com/egoist/mygo/ui"

	"github.com/veritaswiki/animus/desktop/internal/channel"
	"github.com/veritaswiki/animus/desktop/internal/i18n"
)

// terminalBackend encapsulates the zero-CGO Ghostty VT terminal plugin so default builds
// include full embedded PTY support while `-tags animus_no_terminal` omits libghostty-vt.
type terminalBackend struct {
	term *terminal.Terminal
}

func (tb *terminalBackend) supported() bool {
	return true
}

func (tb *terminalBackend) active() bool {
	return tb.term != nil
}

func (tb *terminalBackend) toggle(spec channel.Spec, loc i18n.Locale) string {
	if tb.term != nil {
		_ = tb.term.Close()
		tb.term = nil
		return i18n.T(loc, "terminal.closed_msg")
	}
	if err := terminal.Load(); err != nil {
		return i18n.T(loc, "terminal.unavailable_msg", err.Error())
	}
	term, err := terminal.New(terminal.Options{
		Env: []string{
			channel.EnvChannel + "=" + string(spec.Channel),
			channel.EnvProfileDir + "=" + spec.ProfileDir,
		},
	})
	if err != nil {
		return i18n.T(loc, "terminal.spawn_failed_msg", err.Error())
	}
	tb.term = term
	return i18n.T(loc, "terminal.active_msg", string(spec.Channel))
}

func (tb *terminalBackend) clear() {
	if tb.term != nil {
		tb.term.ClearScreen()
	}
}

func (tb *terminalBackend) close() {
	if tb.term != nil {
		_ = tb.term.Close()
		tb.term = nil
	}
}

func (tb *terminalBackend) render(c *ui.Context, loc i18n.Locale) {
	t := c.Theme()
	if tb.term != nil {
		terminal.View(c.Key("ghostty-vt"), tb.term).
			FillWidth().
			Height(220).
			Radius(RadiusSM).
			Border(1, t.Border)
		return
	}
	renderEmptyState(
		c,
		"term-standby-empty",
		i18n.T(loc, "terminal.standby_title"),
		i18n.T(loc, "terminal.standby_body"),
	)
}
