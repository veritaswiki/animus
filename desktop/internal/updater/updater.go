// Package updater integrates MyGo v0.9.1 native GPU automatic updates (plugins/updater/native)
// with Animus Route A (DEC-01) dual-channel release isolation (`v` for stable, `dev-v` for dev),
// SHA256SUMS artifact verification aligned with `.github/workflows/release.yml`, and N-1 atomic rollback.
package updater

import (
	"crypto/sha256"
	"crypto/subtle"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"os"
	"path/filepath"
	"regexp"
	"sort"
	"strings"
	"sync/atomic"
	"time"

	"github.com/egoist/mygo"
	mygoupdater "github.com/egoist/mygo/plugins/updater"
	updaternative "github.com/egoist/mygo/plugins/updater/native"

	"github.com/veritaswiki/animus/desktop/internal/channel"
)

const ChecksumsFilename = "SHA256SUMS"

var (
	stableSemVerTagRe = regexp.MustCompile(`^v[0-9]+\.[0-9]+\.[0-9]+$`)
	devSemVerTagRe    = regexp.MustCompile(`^dev-v[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?$`)
	sha256HexRe       = regexp.MustCompile(`^[0-9a-f]{64}$`)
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

// ReleaseAssets describes Route A GitHub Release artifact filenames matching `.github/workflows/release.yml`.
type ReleaseAssets struct {
	Tag           string `json:"tag"`
	BaseURL       string `json:"base_url"`
	ChecksumsFile string `json:"checksums_file"`
	AppTarball    string `json:"app_tarball"`
	AppZip        string `json:"app_zip"`
	RustTarball   string `json:"rust_tarball,omitempty"`
}

// DownloadURL constructs the GitHub Release asset download URL for assetName.
func (a ReleaseAssets) DownloadURL(assetName string) string {
	return strings.TrimRight(a.BaseURL, "/") + "/" + strings.TrimLeft(assetName, "/")
}

// PolicyForSpec derives the immutable channel-locked updater policy aligned with DEC-01 Route A.
func PolicyForSpec(spec channel.Spec) Policy {
	interval := 12 * time.Hour
	prefix := spec.UpdateTagPrefix
	if spec.Channel == channel.Dev {
		interval = 4 * time.Hour
		if prefix == "" {
			prefix = "dev-v"
		}
	} else if prefix == "" {
		prefix = "v"
	}
	return Policy{
		Channel:       spec.Channel,
		GitHubRepo:    channel.UpdaterGitHub,
		TagPrefix:     prefix,
		Prereleases:   spec.UpdatePrereleases,
		BundleID:      spec.MacOSBundleID,
		CheckInterval: interval,
	}
}

// ValidateReleaseTag enforces Route A (DEC-01) release tag discipline:
//   - stable: strict SemVer `vX.Y.Z` (matching `.github/workflows/release.yml` & `scripts/install-stable-macos.sh`)
//   - dev:    strict `dev-vX.Y.Z` or `dev-vX.Y.Z-<prerelease>`
func (p Policy) ValidateReleaseTag(tag string) error {
	tag = strings.TrimSpace(tag)
	if !strings.HasPrefix(tag, p.TagPrefix) {
		return fmt.Errorf("cross-channel update rejected: channel %q requires tag prefix %q, got %q", p.Channel, p.TagPrefix, tag)
	}
	rest := strings.TrimPrefix(tag, p.TagPrefix)
	if rest == "" {
		return fmt.Errorf("invalid release tag %q: empty version suffix", tag)
	}
	switch p.Channel {
	case channel.Stable:
		if strings.Contains(rest, "-") {
			return fmt.Errorf("stable channel refuses prerelease tag %q", tag)
		}
		if !stableSemVerTagRe.MatchString(tag) {
			return fmt.Errorf("stable channel requires strict SemVer tag vX.Y.Z, got %q", tag)
		}
	case channel.Dev:
		if !devSemVerTagRe.MatchString(tag) {
			return fmt.Errorf("dev channel requires tag dev-vX.Y.Z[-prerelease], got %q", tag)
		}
	default:
		return fmt.Errorf("unsupported updater channel %q", p.Channel)
	}
	return nil
}

// ReleaseAssetsFor derives the exact Route A artifact names emitted by `.github/workflows/release.yml`.
func (p Policy) ReleaseAssetsFor(tag, goos, goarch string) (ReleaseAssets, error) {
	if err := p.ValidateReleaseTag(tag); err != nil {
		return ReleaseAssets{}, err
	}
	goos = strings.ToLower(strings.TrimSpace(goos))
	goarch = strings.ToLower(strings.TrimSpace(goarch))
	if goos == "" || goarch == "" {
		return ReleaseAssets{}, errors.New("goos and goarch are required")
	}

	rustTarget := ""
	switch goos + "/" + goarch {
	case "darwin/arm64":
		rustTarget = "aarch64-apple-darwin"
	case "linux/amd64":
		rustTarget = "x86_64-unknown-linux-gnu"
	case "linux/arm64":
		rustTarget = "aarch64-unknown-linux-gnu"
	}

	assets := ReleaseAssets{
		Tag:           tag,
		BaseURL:       fmt.Sprintf("https://github.com/%s/releases/download/%s", p.GitHubRepo, tag),
		ChecksumsFile: ChecksumsFilename,
		AppTarball:    fmt.Sprintf("Animus-%s-%s-%s.tar.gz", tag, goos, goarch),
		AppZip:        fmt.Sprintf("Animus-%s-%s-%s.zip", tag, goos, goarch),
	}
	if rustTarget != "" {
		assets.RustTarball = fmt.Sprintf("animus-%s-%s.tar.gz", tag, rustTarget)
	}
	return assets, nil
}

// ParseSHA256SUMS parses standard `sha256sum` / `shasum -a 256` output into a map[filename]hexDigest.
// Fails closed on malformed lines, invalid digests, empty manifests, or conflicting duplicate entries.
func ParseSHA256SUMS(raw []byte) (map[string]string, error) {
	sums := map[string]string{}
	for idx, line := range strings.Split(string(raw), "\n") {
		trimmed := strings.TrimSpace(line)
		if trimmed == "" || strings.HasPrefix(trimmed, "#") {
			continue
		}
		fields := strings.Fields(trimmed)
		if len(fields) < 2 {
			return nil, fmt.Errorf("SHA256SUMS line %d: malformed entry %q", idx+1, trimmed)
		}
		digest := strings.ToLower(fields[0])
		if !sha256HexRe.MatchString(digest) {
			return nil, fmt.Errorf("SHA256SUMS line %d: invalid SHA-256 hex digest %q", idx+1, fields[0])
		}
		name := strings.TrimPrefix(fields[1], "*")
		name = strings.TrimPrefix(name, "./")
		if name == "" {
			return nil, fmt.Errorf("SHA256SUMS line %d: empty artifact filename", idx+1)
		}
		if prev, exists := sums[name]; exists && prev != digest {
			return nil, fmt.Errorf("SHA256SUMS line %d: conflicting duplicate digest for %q", idx+1, name)
		}
		sums[name] = digest
	}
	if len(sums) == 0 {
		return nil, errors.New("SHA256SUMS contains no valid entries")
	}
	return sums, nil
}

// VerifyArtifactSHA256 verifies payload against the expected digest for assetName in parsed SHA256SUMS.
func VerifyArtifactSHA256(sums map[string]string, assetName string, payload []byte) error {
	expected, ok := sums[assetName]
	if !ok {
		return fmt.Errorf("SHA256SUMS missing required asset %q", assetName)
	}
	sum := sha256.Sum256(payload)
	actual := hex.EncodeToString(sum[:])
	if subtle.ConstantTimeCompare([]byte(actual), []byte(strings.ToLower(expected))) != 1 {
		return fmt.Errorf("SHA256SUMS mismatch for %q: got %s, want %s", assetName, actual, expected)
	}
	return nil
}

// VerifyArtifactFileSHA256 streams filePath through SHA-256 and verifies it against sums[assetName].
func VerifyArtifactFileSHA256(sums map[string]string, assetName, filePath string) error {
	expected, ok := sums[assetName]
	if !ok {
		return fmt.Errorf("SHA256SUMS missing required asset %q", assetName)
	}
	f, err := os.Open(filePath)
	if err != nil {
		return fmt.Errorf("open artifact %q: %w", filePath, err)
	}
	defer f.Close()

	h := sha256.New()
	if _, err := io.Copy(h, f); err != nil {
		return fmt.Errorf("hash artifact %q: %w", filePath, err)
	}
	actual := hex.EncodeToString(h.Sum(nil))
	if subtle.ConstantTimeCompare([]byte(actual), []byte(strings.ToLower(expected))) != 1 {
		return fmt.Errorf("SHA256SUMS mismatch for %q: got %s, want %s", assetName, actual, expected)
	}
	return nil
}

// PerformAtomicRollback swaps prevAppPath back into appTargetPath using a temporary staging path,
// matching `scripts/install-stable-macos.sh --rollback` atomic N-1 restoration semantics.
func PerformAtomicRollback(appTargetPath, prevAppPath string) error {
	if _, err := os.Stat(prevAppPath); err != nil {
		return fmt.Errorf("previous N-1 bundle missing at %q: %w", prevAppPath, err)
	}
	tmpSwap := appTargetPath + ".rollback-tmp"
	_ = os.RemoveAll(tmpSwap)

	hadCurrent := false
	if _, err := os.Stat(appTargetPath); err == nil {
		if err := os.Rename(appTargetPath, tmpSwap); err != nil {
			return fmt.Errorf("stage current bundle for rollback: %w", err)
		}
		hadCurrent = true
	}
	if err := os.Rename(prevAppPath, appTargetPath); err != nil {
		if hadCurrent {
			_ = os.Rename(tmpSwap, appTargetPath)
		}
		return fmt.Errorf("restore N-1 bundle %q -> %q: %w", prevAppPath, appTargetPath, err)
	}
	if hadCurrent {
		_ = os.RemoveAll(tmpSwap)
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
	Channel            channel.Channel `json:"channel"`
	Policy             Policy          `json:"policy"`
	UpdaterEnabled     bool            `json:"updater_enabled"`
	AvailableVersion   string          `json:"available_version,omitempty"`
	LastCheck          time.Time       `json:"last_check,omitempty"`
	LastGood           *LastGoodState  `json:"last_good,omitempty"`
	PrevAppPath        string          `json:"prev_app_path"`
	PrevAppPresent     bool            `json:"prev_app_present"`
	LatestConfigBackup string          `json:"latest_config_backup,omitempty"`
	RollbackReady      bool            `json:"rollback_ready"`
	RollbackCommand    string          `json:"rollback_command"`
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
