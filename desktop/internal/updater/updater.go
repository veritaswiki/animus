// Package updater integrates MyGo v0.9.1 native GPU automatic updates (plugins/updater/native)
// with Animus strict dual-channel release isolation and N-1 last_good.json rollback status.
package updater

import (
	"encoding/json"
	"errors"
	"fmt"
	"log/slog"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"sync/atomic"
	"time"

	"github.com/egoist/mygo"
	mygoupdater "github.com/egoist/mygo/plugins/updater"
	updaternative "github.com/egoist/mygo/plugins/updater/native"

	"github.com/veritaswiki/animus/desktop/internal/channel"
)

// Policy binds the desktop updater strictly to one release channel so dev and stable
// never cross-upgrade each other.
type Policy struct {
	Channel       channel.Channel `json:"channel"`
	GitHubRepo    string          `json:"github_repo"`
	TagPrefix     string          `json:"tag_prefix"`
	Prereleases   bool            `json:"prereleases"`
	BundleID      string          `json:"bundle_id"`
	CheckInterval time.Duration   `json:"check_interval"`
}

// PolicyForSpec derives the immutable channel-locked updater policy.
func PolicyForSpec(spec channel.Spec) Policy {
	interval := 12 * time.Hour
	if spec.Channel == channel.Dev {
		interval = 4 * time.Hour
	}
	return Policy{
		Channel:       spec.Channel,
		GitHubRepo:    channel.UpdaterGitHub,
		TagPrefix:     spec.UpdateTagPrefix,
		Prereleases:   spec.UpdatePrereleases,
		BundleID:      spec.MacOSBundleID,
		CheckInterval: interval,
	}
}

// ValidateReleaseTag rejects any release tag that does not match this channel's strict prefix.
func (p Policy) ValidateReleaseTag(tag string) error {
	tag = strings.TrimSpace(tag)
	if !strings.HasPrefix(tag, p.TagPrefix) {
		return fmt.Errorf("cross-channel update rejected: channel %q requires tag prefix %q, got %q", p.Channel, p.TagPrefix, tag)
	}
	rest := strings.TrimPrefix(tag, p.TagPrefix)
	if rest == "" {
		return fmt.Errorf("invalid release tag %q: empty version suffix", tag)
	}
	if p.Channel == channel.Stable && strings.Contains(rest, "-") {
		return fmt.Errorf("stable channel refuses prerelease tag %q", tag)
	}
	return nil
}

var pluginRegistered atomic.Bool

// NewNativePlugin registers the pure-native GPU update window plugin (zero WebView dependency)
// and enforces prerelease policy according to the active channel.
func NewNativePlugin(spec channel.Spec, iconPNG []byte) mygo.Plugin {
	policy := PolicyForSpec(spec)
	mygo.Updater.SetPrereleases(policy.Prereleases)
	pluginRegistered.Store(true)
	return updaternative.New(mygoupdater.Options{
		Interval:               policy.CheckInterval,
		DisableAutomaticChecks: false,
		Icon:                   iconPNG,
	})
}

// LastGoodState is persisted to ~/.animus[-dev]/state/desktop_last_good.json after the desktop
// boots cleanly and renders its first native GPU frame, enabling N-1 crash recovery visibility.
type LastGoodState struct {
	Channel         channel.Channel `json:"channel"`
	Version         string          `json:"version"`
	Commit          string          `json:"commit,omitempty"`
	BundleID        string          `json:"bundle_id"`
	PreviousVersion string          `json:"previous_version,omitempty"`
	RecordedAt      time.Time       `json:"recorded_at"`
}

// RollbackStatus summarizes live N-1 recovery readiness for the active channel.
type RollbackStatus struct {
	Channel           channel.Channel `json:"channel"`
	Policy            Policy          `json:"policy"`
	UpdaterEnabled    bool            `json:"updater_enabled"`
	AvailableVersion  string          `json:"available_version,omitempty"`
	LastCheck         time.Time       `json:"last_check,omitempty"`
	LastGood          *LastGoodState  `json:"last_good,omitempty"`
	PrevAppPath       string          `json:"prev_app_path"`
	PrevAppPresent    bool            `json:"prev_app_present"`
	LatestConfigBackup string         `json:"latest_config_backup,omitempty"`
	RollbackReady     bool            `json:"rollback_ready"`
	RollbackCommand   string          `json:"rollback_command"`
}

// ReadLastGood reads desktop_last_good.json from spec.LastGoodPath and validates channel match.
func ReadLastGood(spec channel.Spec) (*LastGoodState, error) {
	raw, err := os.ReadFile(spec.LastGoodPath)
	if err != nil {
		return nil, err
	}
	var st LastGoodState
	if err := json.Unmarshal(raw, &st); err != nil {
		return nil, fmt.Errorf("decode last_good.json: %w", err)
	}
	if st.Channel != "" && st.Channel != spec.Channel {
		return nil, fmt.Errorf("cross-channel last_good.json mismatch: expected %q, found %q", spec.Channel, st.Channel)
	}
	return &st, nil
}

// RecordLastGood atomically updates spec.LastGoodPath, preserving PreviousVersion on upgrades.
func RecordLastGood(spec channel.Spec, version, commit string) (*LastGoodState, error) {
	if err := os.MkdirAll(filepath.Dir(spec.LastGoodPath), 0o700); err != nil {
		return nil, fmt.Errorf("create state dir: %w", err)
	}

	var prevVersion string
	if existing, err := ReadLastGood(spec); err == nil {
		if existing.Version != "" && existing.Version != version {
			prevVersion = existing.Version
		} else {
			prevVersion = existing.PreviousVersion
		}
	}

	st := &LastGoodState{
		Channel:         spec.Channel,
		Version:         version,
		Commit:          commit,
		BundleID:        spec.MacOSBundleID,
		PreviousVersion: prevVersion,
		RecordedAt:      time.Now().UTC(),
	}
	raw, err := json.MarshalIndent(st, "", "  ")
	if err != nil {
		return nil, err
	}
	tmpPath := spec.LastGoodPath + ".tmp"
	if err := os.WriteFile(tmpPath, append(raw, '\n'), 0o600); err != nil {
		return nil, err
	}
	if err := os.Rename(tmpPath, spec.LastGoodPath); err != nil {
		_ = os.Remove(tmpPath)
		return nil, err
	}
	return st, nil
}

// InspectRollbackStatus gathers last_good.json, N-1 .prev.app backup presence, config backups,
// and live mygo.Updater plugin status for display in the desktop UI.
func InspectRollbackStatus(spec channel.Spec) RollbackStatus {
	policy := PolicyForSpec(spec)
	status := RollbackStatus{
		Channel:         spec.Channel,
		Policy:          policy,
		UpdaterEnabled:  mygo.Updater.Enabled(),
		PrevAppPath:     spec.MacOSPrevAppPath,
		RollbackCommand: "scripts/install-stable-macos.sh --rollback",
	}
	if pluginRegistered.Load() {
		status.AvailableVersion = mygoupdater.AvailableVersion()
		status.LastCheck = mygoupdater.LastCheck()
	}
	if spec.Channel == channel.Dev {
		status.RollbackCommand = "animus-dev rollback --channel dev"
	}

	if lg, err := ReadLastGood(spec); err == nil {
		status.LastGood = lg
	} else if !errors.Is(err, os.ErrNotExist) {
		slog.Warn("ignoring unreadable or mismatched last_good.json", "path", spec.LastGoodPath, "err", err)
	}

	if info, err := os.Stat(spec.MacOSPrevAppPath); err == nil && info.IsDir() {
		status.PrevAppPresent = true
	}

	status.LatestConfigBackup = latestConfigBackup(spec.BackupsDir)
	status.RollbackReady = status.PrevAppPresent || status.LatestConfigBackup != "" || (status.LastGood != nil && status.LastGood.PreviousVersion != "")
	return status
}

func latestConfigBackup(backupsDir string) string {
	entries, err := os.ReadDir(backupsDir)
	if err != nil {
		return ""
	}
	var names []string
	for _, e := range entries {
		if e.IsDir() && strings.HasPrefix(e.Name(), "config-") {
			names = append(names, e.Name())
		}
	}
	if len(names) == 0 {
		return ""
	}
	sort.Strings(names)
	return filepath.Join(backupsDir, names[len(names)-1])
}
