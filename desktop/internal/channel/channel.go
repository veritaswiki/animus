package channel

import (
	"fmt"
	"os"
	"path/filepath"
	"strings"
)

// Channel represents the strict dual-channel isolation mode ("dev" or "stable").
type Channel string

const (
	Dev    Channel = "dev"
	Stable Channel = "stable"
)

// Spec holds deterministic isolation coordinates matching crates/animus-protocol.
type Spec struct {
	Channel       Channel `json:"channel"`
	ProfileDir    string  `json:"profile_dir"`
	UDSSocketPath string  `json:"uds_socket_path"`
	HTTPPort      int     `json:"http_port"`
	HTTPBindAddr  string  `json:"http_bind_addr"`
	MacOSBundleID string  `json:"macos_bundle_id"`
	MacOSAppName  string  `json:"macos_app_name"`
}

// Parse strictly parses a channel name without silent fallback.
func Parse(raw string) (Channel, error) {
	switch strings.ToLower(strings.TrimSpace(raw)) {
	case "dev":
		return Dev, nil
	case "stable":
		return Stable, nil
	default:
		return "", fmt.Errorf("invalid channel %q: expected 'dev' or 'stable'", raw)
	}
}

// FromEnv reads ANIMUS_CHANNEL or defaults to Stable when unset.
func FromEnv() (Channel, error) {
	raw := strings.TrimSpace(os.Getenv("ANIMUS_CHANNEL"))
	if raw == "" {
		return Stable, nil
	}
	return Parse(raw)
}

// DeriveSpec returns the isolated paths, port, and macOS bundle metadata for c.
func DeriveSpec(c Channel, homeDir string) (Spec, error) {
	switch c {
	case Dev:
		profileDir := filepath.Join(homeDir, ".animus-dev")
		return Spec{
			Channel:       Dev,
			ProfileDir:    profileDir,
			UDSSocketPath: filepath.Join(profileDir, "run", "animus-daemon.sock"),
			HTTPPort:      17421,
			HTTPBindAddr:  "127.0.0.1:17421",
			MacOSBundleID: "wiki.veritas.animus.dev",
			MacOSAppName:  "Animus Dev.app",
		}, nil
	case Stable:
		profileDir := filepath.Join(homeDir, ".animus")
		return Spec{
			Channel:       Stable,
			ProfileDir:    profileDir,
			UDSSocketPath: filepath.Join(profileDir, "run", "animus-daemon.sock"),
			HTTPPort:      17420,
			HTTPBindAddr:  "127.0.0.1:17420",
			MacOSBundleID: "wiki.veritas.animus",
			MacOSAppName:  "Animus.app",
		}, nil
	default:
		return Spec{}, fmt.Errorf("invalid channel %q", c)
	}
}
