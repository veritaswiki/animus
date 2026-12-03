//go:build animus_no_terminal

package uiapp

import (
	"github.com/egoist/mygo/ui"

	"github.com/veritaswiki/animus/desktop/internal/channel"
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

func (tb *terminalBackend) toggle(_ channel.Spec) string {
	return "Embedded terminal disabled in slim build (-tags animus_no_terminal)."
}

func (tb *terminalBackend) clear() {}

func (tb *terminalBackend) close() {}

func (tb *terminalBackend) render(c *ui.Context) {
	renderEmptyState(
		c,
		"term-slim-placeholder",
		"Slim Build Mode (animus_no_terminal)",
		"Embedded Ghostty VT terminal was omitted at compile time via -tags animus_no_terminal. Rebuild without this tag to enable libghostty-vt.",
	)
}
