package channel

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestParseStrict(t *testing.T) {
	if got, err := Parse("dev"); err != nil || got != Dev {
		t.Fatalf("Parse(dev) = (%q, %v), want (%q, nil)", got, err, Dev)
	}
	if got, err := Parse("STABLE"); err != nil || got != Stable {
		t.Fatalf("Parse(STABLE) = (%q, %v), want (%q, nil)", got, err, Stable)
	}
	if _, err := Parse("beta"); err == nil {
		t.Fatalf("Parse(beta) expected error, got nil")
	}
	if _, err := Parse(""); err == nil {
		t.Fatalf("Parse(\"\") expected error, got nil")
	}
}

func TestDeriveSpecMatchesProtocolTable7(t *testing.T) {
	home := filepath.Join(t.TempDir(), "home")

	dev, err := DeriveSpec(Dev, home)
	if err != nil {
		t.Fatalf("DeriveSpec(Dev) error: %v", err)
	}
	if dev.HTTPPort != 17421 || dev.HTTPBindAddr != "127.0.0.1:17421" {
		t.Fatalf("unexpected dev http binding: %+v", dev)
	}
	if dev.MacOSBundleID != "wiki.veritas.animus.dev" || dev.MacOSAppName != "Animus Dev.app" {
		t.Fatalf("unexpected dev macOS bundle metadata: %+v", dev)
	}
	if dev.ProfileDir != filepath.Join(home, ".animus-dev") {
		t.Fatalf("unexpected dev profile dir: %s", dev.ProfileDir)
	}
	if dev.UDSSocketPath != filepath.Join(home, ".animus-dev", "run", "animus-daemon.sock") {
		t.Fatalf("unexpected dev UDS path: %s", dev.UDSSocketPath)
	}
	if dev.UpdateTagPrefix != "desktop-dev-v" || !dev.UpdatePrereleases {
		t.Fatalf("unexpected dev updater settings: %+v", dev)
	}
	if dev.BadgeText != "[DEV]" || dev.AppDataDir != "antigravity-acp-dev" {
		t.Fatalf("unexpected dev metadata: %+v", dev)
	}

	stable, err := DeriveSpec(Stable, home)
	if err != nil {
		t.Fatalf("DeriveSpec(Stable) error: %v", err)
	}
	if stable.HTTPPort != 17420 || stable.HTTPBindAddr != "127.0.0.1:17420" {
		t.Fatalf("unexpected stable http binding: %+v", stable)
	}
	if stable.MacOSBundleID != "wiki.veritas.animus" || stable.MacOSAppName != "Animus.app" {
		t.Fatalf("unexpected stable macOS bundle metadata: %+v", stable)
	}
	if stable.ProfileDir != filepath.Join(home, ".animus") {
		t.Fatalf("unexpected stable profile dir: %s", stable.ProfileDir)
	}
	if stable.UDSSocketPath != filepath.Join(home, ".animus", "run", "animus-daemon.sock") {
		t.Fatalf("unexpected stable UDS path: %s", stable.UDSSocketPath)
	}
	if stable.UpdateTagPrefix != "desktop-v" || stable.UpdatePrereleases {
		t.Fatalf("unexpected stable updater settings: %+v", stable)
	}
	if stable.BadgeText != "[STABLE]" || stable.AppDataDir != "antigravity-acp-stable" {
		t.Fatalf("unexpected stable metadata: %+v", stable)
	}

	if dev.HTTPPort == stable.HTTPPort || dev.MacOSBundleID == stable.MacOSBundleID || dev.UDSSocketPath == stable.UDSSocketPath {
		t.Fatalf("dev and stable channels must never collide")
	}
}

func TestEnsureIsolatedRejectsOppositeChannel(t *testing.T) {
	home := filepath.Join(t.TempDir(), "home")

	if _, err := EnsureIsolated(Dev, home, filepath.Join(home, ".animus")); err == nil {
		t.Fatal("expected dev targeting .animus to fail")
	}
	if _, err := EnsureIsolated(Stable, home, filepath.Join(home, ".animus-dev", "nested")); err == nil {
		t.Fatal("expected stable targeting .animus-dev/nested to fail")
	}

	ok, err := EnsureIsolated(Dev, home, filepath.Join(home, ".animus-dev"))
	if err != nil {
		t.Fatalf("expected dev targeting .animus-dev to pass, got %v", err)
	}
	if ok.Channel != Dev {
		t.Fatalf("expected Dev channel, got %q", ok.Channel)
	}
}

func TestMyGoConfigMatchesDualChannelContract(t *testing.T) {
	cfgPath := filepath.Join("..", "..", "mygo.config.ts")
	raw, err := os.ReadFile(cfgPath)
	if err != nil {
		t.Fatalf("read mygo.config.ts: %v", err)
	}
	src := string(raw)
	requiredTokens := []string{
		"ANIMUS_CHANNEL",
		"Animus Dev",
		"wiki.veritas.animus.dev",
		"wiki.veritas.animus",
		"assets/icon-dev.png",
		"assets/icon.png",
		"desktop-dev-v",
		"desktop-v",
		`minimumSystemVersion: "13.0"`,
		"./cmd/animus-desktop",
	}
	for _, tok := range requiredTokens {
		if !strings.Contains(src, tok) {
			t.Errorf("mygo.config.ts missing required token %q", tok)
		}
	}
}
