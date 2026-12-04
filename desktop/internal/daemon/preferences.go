package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"time"

	"github.com/veritaswiki/animus/desktop/internal/channel"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

// PreferencesFilename is the canonical channel-isolated UI preferences filename inside <profile_dir>.
const PreferencesFilename = "preferences.json"

// Canonical preferences wire aliases rooted in internal/protocol.
type (
	UiPreferences      = protocol.UiPreferences
	UiPreferencesPatch = protocol.UiPreferencesPatch
)

// PreferencesPath returns <profile_dir>/preferences.json for the active isolated channel.
func PreferencesPath(spec channel.Spec) string {
	return filepath.Join(spec.ProfileDir, PreferencesFilename)
}

// LoadLocalPreferences reads channel-isolated preferences from <profile_dir>/preferences.json,
// returning protocol.DefaultUiPreferences() when the file does not exist or is empty.
func LoadLocalPreferences(spec channel.Spec) (protocol.UiPreferences, error) {
	if strings.TrimSpace(spec.ProfileDir) == "" {
		return protocol.DefaultUiPreferences(), nil
	}
	path := PreferencesPath(spec)
	raw, err := os.ReadFile(path)
	if err != nil {
		if errors.Is(err, os.ErrNotExist) {
			return protocol.DefaultUiPreferences(), nil
		}
		return protocol.DefaultUiPreferences(), fmt.Errorf("read preferences %q: %w", path, err)
	}
	if len(strings.TrimSpace(string(raw))) == 0 {
		return protocol.DefaultUiPreferences(), nil
	}
	var prefs protocol.UiPreferences
	if err := json.Unmarshal(raw, &prefs); err != nil {
		return protocol.DefaultUiPreferences(), fmt.Errorf("decode preferences %q: %w", path, err)
	}
	return prefs, nil
}

// SaveLocalPreferences atomically writes prefs to <profile_dir>/preferences.json with strict 0600 permissions.
func SaveLocalPreferences(spec channel.Spec, prefs protocol.UiPreferences) error {
	if strings.TrimSpace(spec.ProfileDir) == "" {
		return errors.New("profile directory is empty")
	}
	if err := os.MkdirAll(spec.ProfileDir, 0o700); err != nil {
		return fmt.Errorf("create profile dir %q: %w", spec.ProfileDir, err)
	}
	if runtime.GOOS != "windows" {
		_ = os.Chmod(spec.ProfileDir, 0o700)
	}

	encoded, err := json.MarshalIndent(prefs, "", "  ")
	if err != nil {
		return fmt.Errorf("marshal preferences: %w", err)
	}
	encoded = append(encoded, '\n')

	target := PreferencesPath(spec)
	tmp, err := os.CreateTemp(spec.ProfileDir, ".preferences-*.tmp")
	if err != nil {
		return fmt.Errorf("create temp preferences file: %w", err)
	}
	tmpPath := tmp.Name()
	cleanup := true
	defer func() {
		if cleanup {
			_ = os.Remove(tmpPath)
		}
	}()

	if runtime.GOOS != "windows" {
		if err := tmp.Chmod(0o600); err != nil {
			_ = tmp.Close()
			return fmt.Errorf("chmod temp preferences 0600: %w", err)
		}
	}
	if _, err := tmp.Write(encoded); err != nil {
		_ = tmp.Close()
		return fmt.Errorf("write temp preferences: %w", err)
	}
	if err := tmp.Sync(); err != nil {
		_ = tmp.Close()
		return fmt.Errorf("sync temp preferences: %w", err)
	}
	if err := tmp.Close(); err != nil {
		return fmt.Errorf("close temp preferences: %w", err)
	}
	if err := os.Rename(tmpPath, target); err != nil {
		return fmt.Errorf("rename preferences into place: %w", err)
	}
	cleanup = false
	if runtime.GOOS != "windows" {
		if err := os.Chmod(target, 0o600); err != nil {
			return fmt.Errorf("chmod preferences 0600: %w", err)
		}
	}
	return nil
}

// PatchLocalPreferences loads, merges patch, stamps updatedAt, and persists atomically at 0600.
func PatchLocalPreferences(spec channel.Spec, patch protocol.UiPreferencesPatch) (protocol.UiPreferences, error) {
	prefs, err := LoadLocalPreferences(spec)
	if err != nil {
		return prefs, err
	}
	now := time.Now().UTC().Format("2006-01-02T15:04:05.000Z")
	prefs.ApplyPatch(patch, now)
	if err := SaveLocalPreferences(spec, prefs); err != nil {
		return prefs, err
	}
	return prefs, nil
}

// GetPreferences retrieves channel-isolated UI preferences from GET /api/v1/preferences
// when connected, mirroring them locally at 0600, or loads from <profile>/preferences.json when offline.
func (c *Client) GetPreferences(ctx context.Context) (*protocol.UiPreferences, error) {
	spec := c.Spec()
	if c.Mode() == ModeOffline {
		prefs, err := LoadLocalPreferences(spec)
		if err != nil {
			return nil, err
		}
		return &prefs, nil
	}
	var out protocol.UiPreferences
	if err := c.doJSON(ctx, jsonRequestOpts{
		method: http.MethodGet,
		path:   "/api/v1/preferences",
	}, &out); err != nil {
		return nil, err
	}
	_ = SaveLocalPreferences(spec, out)
	return &out, nil
}

// PatchPreferences updates channel-isolated UI preferences via PATCH /api/v1/preferences
// when connected (mirroring locally at 0600), or persists directly to <profile>/preferences.json when offline.
func (c *Client) PatchPreferences(ctx context.Context, patch protocol.UiPreferencesPatch) (*protocol.UiPreferences, error) {
	spec := c.Spec()
	if c.Mode() == ModeOffline {
		updated, err := PatchLocalPreferences(spec, patch)
		if err != nil {
			return nil, err
		}
		return &updated, nil
	}
	var out protocol.UiPreferences
	if err := c.doJSON(ctx, jsonRequestOpts{
		method: http.MethodPatch,
		path:   "/api/v1/preferences",
		body:   patch,
	}, &out); err != nil {
		return nil, err
	}
	_ = SaveLocalPreferences(spec, out)
	return &out, nil
}
