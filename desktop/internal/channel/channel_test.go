package channel

import (
	"path/filepath"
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
}

func TestDeriveSpecMatchesProtocolTable7(t *testing.T) {
	home := "/tmp/animus-go-test"

	dev, err := DeriveSpec(Dev, home)
	if err != nil {
		t.Fatalf("DeriveSpec(Dev) error: %v", err)
	}
	if dev.HTTPPort != 17421 || dev.MacOSBundleID != "wiki.veritas.animus.dev" {
		t.Fatalf("unexpected dev spec: %+v", dev)
	}
	if dev.ProfileDir != filepath.Join(home, ".animus-dev") {
		t.Fatalf("unexpected dev profile dir: %s", dev.ProfileDir)
	}

	stable, err := DeriveSpec(Stable, home)
	if err != nil {
		t.Fatalf("DeriveSpec(Stable) error: %v", err)
	}
	if stable.HTTPPort != 17420 || stable.MacOSBundleID != "wiki.veritas.animus" {
		t.Fatalf("unexpected stable spec: %+v", stable)
	}
	if stable.ProfileDir != filepath.Join(home, ".animus") {
		t.Fatalf("unexpected stable profile dir: %s", stable.ProfileDir)
	}
}
