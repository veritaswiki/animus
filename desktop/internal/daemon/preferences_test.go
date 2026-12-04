package daemon

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"testing"

	"github.com/veritaswiki/animus/desktop/internal/channel"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

func TestOfflinePreferencesChannelIsolationAnd0600AtomicPersistence(t *testing.T) {
	home := filepath.Join(t.TempDir(), "home")
	devSpec, err := channel.DeriveSpec(channel.Dev, home)
	if err != nil {
		t.Fatalf("DeriveSpec dev: %v", err)
	}
	stableSpec, err := channel.DeriveSpec(channel.Stable, home)
	if err != nil {
		t.Fatalf("DeriveSpec stable: %v", err)
	}

	devClient := NewClient(devSpec)
	stableClient := NewClient(stableSpec)

	// Default when absent.
	gotDefault, err := devClient.GetPreferences(context.Background())
	if err != nil {
		t.Fatalf("GetPreferences default: %v", err)
	}
	if gotDefault.Language != protocol.UiLanguageSystem || !gotDefault.InspectorVisible ||
		gotDefault.ThinkingDisplay != protocol.ThinkingDisplayAutoCollapse || gotDefault.Theme != protocol.UiThemeSystem {
		t.Fatalf("unexpected default preferences: %+v", gotDefault)
	}

	// Patch dev channel offline -> must write strictly 0600 under ~/.animus-dev/preferences.json.
	updated, err := devClient.PatchPreferences(context.Background(), protocol.UiPreferencesPatch{
		Language:         protocol.Ptr(protocol.UiLanguageZhCN),
		ThinkingDisplay:  protocol.Ptr(protocol.ThinkingDisplayAlwaysHide),
		Theme:            protocol.Ptr(protocol.UiThemeDark),
		InspectorVisible: protocol.Ptr(false),
	})
	if err != nil {
		t.Fatalf("PatchPreferences offline: %v", err)
	}
	if updated.Language != protocol.UiLanguageZhCN || updated.ThinkingDisplay != protocol.ThinkingDisplayAlwaysHide ||
		updated.Theme != protocol.UiThemeDark || updated.InspectorVisible || updated.UpdatedAt == nil {
		t.Fatalf("unexpected patched prefs: %+v", updated)
	}

	devPath := PreferencesPath(devSpec)
	if !strings.HasSuffix(filepath.ToSlash(devPath), ".animus-dev/preferences.json") {
		t.Fatalf("unexpected dev preferences path: %q", devPath)
	}
	info, err := os.Stat(devPath)
	if err != nil {
		t.Fatalf("stat dev preferences.json: %v", err)
	}
	if runtime.GOOS != "windows" && info.Mode().Perm() != 0o600 {
		t.Fatalf("preferences.json perm = %04o, want 0600", info.Mode().Perm())
	}

	// Stable channel MUST remain completely isolated from dev channel preferences.
	stablePrefs, err := stableClient.GetPreferences(context.Background())
	if err != nil {
		t.Fatalf("stable GetPreferences: %v", err)
	}
	if stablePrefs.Language != protocol.UiLanguageSystem || !stablePrefs.InspectorVisible || stablePrefs.Theme != protocol.UiThemeSystem {
		t.Fatalf("stable preferences polluted by dev channel: %+v", stablePrefs)
	}

	// Partial patch preserves previous dev preferences.
	second, err := devClient.PatchPreferences(context.Background(), protocol.UiPreferencesPatch{
		Theme: protocol.Ptr(protocol.UiThemeLight),
	})
	if err != nil {
		t.Fatalf("second PatchPreferences: %v", err)
	}
	if second.Language != protocol.UiLanguageZhCN || second.Theme != protocol.UiThemeLight || second.InspectorVisible {
		t.Fatalf("partial patch lost existing fields: %+v", second)
	}
}

func TestOnlinePreferencesGetAndPatchSyncsLocalMirror(t *testing.T) {
	stored := protocol.DefaultUiPreferences()
	var patchSeen bool

	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch {
		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/preferences":
			_ = json.NewEncoder(w).Encode(stored)
		case r.Method == http.MethodPatch && r.URL.Path == "/api/v1/preferences":
			var patch protocol.UiPreferencesPatch
			if err := json.NewDecoder(r.Body).Decode(&patch); err != nil {
				http.Error(w, err.Error(), http.StatusBadRequest)
				return
			}
			patchSeen = true
			stored.ApplyPatch(patch, "2026-06-01T12:00:00.000Z")
			_ = json.NewEncoder(w).Encode(stored)
		default:
			http.NotFound(w, r)
		}
	}))
	defer srv.Close()

	spec, err := channel.DeriveSpec(channel.Dev, filepath.Join(t.TempDir(), "home"))
	if err != nil {
		t.Fatalf("DeriveSpec: %v", err)
	}
	client := NewClient(spec)
	client.UseHTTP(srv.URL, ModeHTTP, "")

	got, err := client.GetPreferences(context.Background())
	if err != nil || got.Language != protocol.UiLanguageSystem {
		t.Fatalf("online GetPreferences failed: %+v err=%v", got, err)
	}

	patched, err := client.PatchPreferences(context.Background(), protocol.UiPreferencesPatch{
		Language:        protocol.Ptr(protocol.UiLanguageZhCN),
		ThinkingDisplay: protocol.Ptr(protocol.ThinkingDisplayAlwaysExpand),
	})
	if err != nil || !patchSeen {
		t.Fatalf("online PatchPreferences failed: patched=%+v patchSeen=%v err=%v", patched, patchSeen, err)
	}
	if patched.Language != protocol.UiLanguageZhCN || patched.ThinkingDisplay != protocol.ThinkingDisplayAlwaysExpand {
		t.Fatalf("unexpected online patched prefs: %+v", patched)
	}

	// Verify online call mirrored locally at 0600 for seamless offline startup.
	localCopy, err := LoadLocalPreferences(spec)
	if err != nil {
		t.Fatalf("LoadLocalPreferences mirror: %v", err)
	}
	if localCopy.Language != protocol.UiLanguageZhCN || localCopy.ThinkingDisplay != protocol.ThinkingDisplayAlwaysExpand {
		t.Fatalf("local mirror did not reflect online patch: %+v", localCopy)
	}
}
