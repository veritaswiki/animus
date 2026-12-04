//go:build animus_no_terminal

package uiapp

import (
	"github.com/egoist/mygo/ui"

	"github.com/veritaswiki/animus/desktop/internal/channel"
	"github.com/veritaswiki/animus/desktop/internal/i18n"
)

// terminalBackend provides a zero-dependency placeholder when compiled with
// `-tags animus_no_terminal` to exclude libghostty-vt from slim desktop builds.
type terminalBackend struct{}

func (tb *terminalBackend) supported() bool {
	return false
}

func (tb *terminalBackend) active() bool {
	return false
}

func (tb *terminalBackend) toggle(_ channel.Spec, loc i18n.Locale) string {
	return i18n.T(loc, "terminal.slim_disabled_msg")
}

func (tb *terminalBackend) clear() {}

func (tb *terminalBackend) close() {}

func (tb *terminalBackend) render(c *ui.Context, loc i18n.Locale) {
	renderEmptyState(
		c,
		"term-slim-placeholder",
		i18n.T(loc, "terminal.slim_title"),
		i18n.T(loc, "terminal.slim_body"),
	)
}
