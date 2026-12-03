//go:build !animus_no_terminal

package uiapp

import (
	"fmt"

	"github.com/egoist/mygo/plugins/terminal"
	"github.com/egoist/mygo/ui"

	"github.com/veritaswiki/animus/desktop/internal/channel"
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

func (tb *terminalBackend) toggle(spec channel.Spec) string {
	if tb.term != nil {
		_ = tb.term.Close()
		tb.term = nil
		return "Terminal closed."
	}
	if err := terminal.Load(); err != nil {
		return "Ghostty VT unavailable in this environment: " + err.Error()
	}
	term, err := terminal.New(terminal.Options{
		Env: []string{
			channel.EnvChannel + "=" + string(spec.Channel),
			channel.EnvProfileDir + "=" + spec.ProfileDir,
		},
	})
	if err != nil {
		return "Terminal spawn failed: " + err.Error()
	}
	tb.term = term
	return fmt.Sprintf("Ghostty VT active (%s channel env injected)", spec.Channel)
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

func (tb *terminalBackend) render(c *ui.Context) {
	t := c.Theme()
	if tb.term != nil {
		terminal.View(c.Key("ghostty-vt"), tb.term).
			FillWidth().
			Height(340).
			Radius(RadiusSM).
			Border(1, t.Border)
		return
	}
	renderEmptyState(
		c,
		"term-standby-empty",
		"Zero-CGO libghostty-vt terminal panel",
		"Click Start Terminal to spawn a channel-isolated local PTY or attach to animus-daemon logs.",
	)
}
