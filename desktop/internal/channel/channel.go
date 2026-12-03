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

const (
	EnvChannel    = "ANIMUS_CHANNEL"
	EnvProfileDir = "ANIMUS_PROFILE_DIR"
	UpdaterGitHub = "veritaswiki/animus"
)

// Spec holds deterministic isolation coordinates matching crates/animus-protocol/src/channel.rs.
type Spec struct {
	Channel            Channel `json:"channel"`
	ProfileDir         string  `json:"profile_dir"`
	ConfigFile         string  `json:"config_file"`
	GeminiDir          string  `json:"gemini_dir"`
	AppDataDir         string  `json:"app_data_dir"`
	RunDir             string  `json:"run_dir"`
	UDSSocketPath      string  `json:"uds_socket_path"`
	MCPUDSSocketPath   string  `json:"mcp_uds_socket_path"`
	CASDir             string  `json:"cas_dir"`
	TracesDir          string  `json:"traces_dir"`
	BackupsDir         string  `json:"backups_dir"`
	PluginsDir         string  `json:"plugins_dir"`
	StateDir           string  `json:"state_dir"`
	LastGoodPath       string  `json:"last_good_path"`
	HTTPPort           int     `json:"http_port"`
	HTTPBindAddr       string  `json:"http_bind_addr"`
	MacOSBundleID      string  `json:"macos_bundle_id"`
	MacOSAppName       string  `json:"macos_app_name"`
	MacOSPrevAppPath   string  `json:"macos_prev_app_path"`
	SystemdService     string  `json:"systemd_service"`
	LaunchdPlist       string  `json:"launchd_plist"`
	DaemonBinaryName   string  `json:"daemon_binary_name"`
	UpdateTagPrefix    string  `json:"update_tag_prefix"`
	UpdatePrereleases  bool    `json:"update_prereleases"`
	URLScheme          string  `json:"url_scheme"`
	DisplayName        string  `json:"display_name"`
	BadgeText          string  `json:"badge_text"`
	AccentHex          string  `json:"accent_hex"`
	DefaultRelayOrigin string  `json:"default_relay_origin"`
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
	raw := strings.TrimSpace(os.Getenv(EnvChannel))
	if raw == "" {
		return Stable, nil
	}
	return Parse(raw)
}

// Opposite returns the opposite runtime channel for cross-channel boundary checks.
func (c Channel) Opposite() Channel {
	if c == Dev {
		return Stable
	}
	return Dev
}

// ProfileDirName returns ".animus-dev" for Dev and ".animus" for Stable.
func (c Channel) ProfileDirName() string {
	if c == Dev {
		return ".animus-dev"
	}
	return ".animus"
}

// IsDev returns true if c is the development channel.
func (c Channel) IsDev() bool {
	return c == Dev
}

// DeriveSpec returns the isolated paths, port, updater prefix, and macOS bundle metadata for c.
func DeriveSpec(c Channel, homeDir string) (Spec, error) {
	if c != Dev && c != Stable {
		return Spec{}, fmt.Errorf("invalid channel %q", c)
	}
	profileDir := filepath.Join(homeDir, c.ProfileDirName())
	return FromProfileDir(c, profileDir)
}

// FromProfileDir constructs a deterministic Spec anchored at an explicit out-of-repo profile directory.
func FromProfileDir(c Channel, profileDir string) (Spec, error) {
	runDir := filepath.Join(profileDir, "run")
	stateDir := filepath.Join(profileDir, "state")

	switch c {
	case Dev:
		return Spec{
			Channel:            Dev,
			ProfileDir:         profileDir,
			ConfigFile:         filepath.Join(profileDir, "config.toml"),
			GeminiDir:          filepath.Join(profileDir, "gemini"),
			AppDataDir:         "antigravity-acp-dev",
			RunDir:             runDir,
			UDSSocketPath:      filepath.Join(runDir, "animus-daemon.sock"),
			MCPUDSSocketPath:   filepath.Join(runDir, "animus-mcp.sock"),
			CASDir:             filepath.Join(profileDir, "cas"),
			TracesDir:          filepath.Join(profileDir, "traces"),
			BackupsDir:         filepath.Join(profileDir, "backups"),
			PluginsDir:         filepath.Join(profileDir, "plugins"),
			StateDir:           stateDir,
			LastGoodPath:       filepath.Join(stateDir, "desktop_last_good.json"),
			HTTPPort:           17421,
			HTTPBindAddr:       "127.0.0.1:17421",
			MacOSBundleID:      "wiki.veritas.animus.dev",
			MacOSAppName:       "Animus Dev.app",
			MacOSPrevAppPath:   "/Applications/Animus Dev.prev.app",
			SystemdService:     "animus-daemon-dev.service",
			LaunchdPlist:       "wiki.veritas.animus.dev.daemon.plist",
			DaemonBinaryName:   "animus-daemon-dev",
			UpdateTagPrefix:    "desktop-dev-v",
			UpdatePrereleases:  true,
			URLScheme:          "animus-dev",
			DisplayName:        "Animus Dev",
			BadgeText:          "[DEV]",
			AccentHex:          "#d97706",
			DefaultRelayOrigin: "https://app.animus.wiki",
		}, nil
	case Stable:
		return Spec{
			Channel:            Stable,
			ProfileDir:         profileDir,
			ConfigFile:         filepath.Join(profileDir, "config.toml"),
			GeminiDir:          filepath.Join(profileDir, "gemini"),
			AppDataDir:         "antigravity-acp-stable",
			RunDir:             runDir,
			UDSSocketPath:      filepath.Join(runDir, "animus-daemon.sock"),
			MCPUDSSocketPath:   filepath.Join(runDir, "animus-mcp.sock"),
			CASDir:             filepath.Join(profileDir, "cas"),
			TracesDir:          filepath.Join(profileDir, "traces"),
			BackupsDir:         filepath.Join(profileDir, "backups"),
			PluginsDir:         filepath.Join(profileDir, "plugins"),
			StateDir:           stateDir,
			LastGoodPath:       filepath.Join(stateDir, "desktop_last_good.json"),
			HTTPPort:           17420,
			HTTPBindAddr:       "127.0.0.1:17420",
			MacOSBundleID:      "wiki.veritas.animus",
			MacOSAppName:       "Animus.app",
			MacOSPrevAppPath:   "/Applications/Animus.prev.app",
			SystemdService:     "animus-daemon.service",
			LaunchdPlist:       "wiki.veritas.animus.daemon.plist",
			DaemonBinaryName:   "animus-daemon",
			UpdateTagPrefix:    "desktop-v",
			UpdatePrereleases:  false,
			URLScheme:          "animus",
			DisplayName:        "Animus",
			BadgeText:          "[STABLE]",
			AccentHex:          "#0891b2",
			DefaultRelayOrigin: "https://app.animus.wiki",
		}, nil
	default:
		return Spec{}, fmt.Errorf("invalid channel %q", c)
	}
}

// EnsureIsolated validates that candidateProfileDir does not collide with the opposite channel's
// default directory under homeDir, mirroring ChannelSpec::ensure_isolated in Rust.
func EnsureIsolated(c Channel, homeDir, candidateProfileDir string) (Spec, error) {
	if c != Dev && c != Stable {
		return Spec{}, fmt.Errorf("invalid channel %q", c)
	}
	forbidden := filepath.Clean(filepath.Join(homeDir, c.Opposite().ProfileDirName()))
	candidate := filepath.Clean(candidateProfileDir)
	if absForbidden, err := filepath.Abs(forbidden); err == nil {
		forbidden = absForbidden
	}
	if absCandidate, err := filepath.Abs(candidate); err == nil {
		candidate = absCandidate
	}
	if candidate == forbidden || strings.HasPrefix(candidate, forbidden+string(filepath.Separator)) {
		return Spec{}, fmt.Errorf("cross-channel violation: channel %q cannot target opposite channel directory %q", c, candidate)
	}
	return FromProfileDir(c, filepath.Clean(candidateProfileDir))
}

// ResolveFromEnv resolves the active Spec honoring ANIMUS_CHANNEL and optional ANIMUS_PROFILE_DIR,
// enforcing strict cross-channel isolation.
func ResolveFromEnv(overrideChannel string) (Spec, error) {
	var (
		ch  Channel
		err error
	)
	if strings.TrimSpace(overrideChannel) != "" {
		ch, err = Parse(overrideChannel)
	} else {
		ch, err = FromEnv()
	}
	if err != nil {
		return Spec{}, err
	}

	home, err := os.UserHomeDir()
	if err != nil {
		return Spec{}, fmt.Errorf("resolve home dir: %w", err)
	}

	if customProfile := strings.TrimSpace(os.Getenv(EnvProfileDir)); customProfile != "" {
		return EnsureIsolated(ch, home, customProfile)
	}
	return DeriveSpec(ch, home)
}
