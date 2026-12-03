package assets

import _ "embed"

//go:embed icon.png
var StableIconPNG []byte

//go:embed icon-dev.png
var DevIconPNG []byte

// IconForChannel returns the embedded PNG app icon for "dev" or "stable".
func IconForChannel(isDev bool) []byte {
	if isDev {
		return DevIconPNG
	}
	return StableIconPNG
}
