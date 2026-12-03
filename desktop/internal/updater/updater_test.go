package updater

import (
	"os"
	"path/filepath"
	"testing"

	"github.com/veritaswiki/animus/desktop/internal/channel"
)

func TestChannelPolicyRejectsCrossChannelTags(t *testing.T) {
	home := t.TempDir()
	stableSpec, _ := channel.DeriveSpec(channel.Stable, home)
	devSpec, _ := channel.DeriveSpec(channel.Dev, home)

	stablePolicy := PolicyForSpec(stableSpec)
	devPolicy := PolicyForSpec(devSpec)

	if err := stablePolicy.ValidateReleaseTag("desktop-v0.2.0"); err != nil {
		t.Fatalf("stable should accept desktop-v0.2.0: %v", err)
	}
	if err := stablePolicy.ValidateReleaseTag("desktop-dev-v0.2.0-dev.1"); err == nil {
		t.Fatal("stable must reject dev tag prefix")
	}
	if err := stablePolicy.ValidateReleaseTag("desktop-v0.2.0-rc.1"); err == nil {
		t.Fatal("stable must reject prerelease suffix")
	}

	if err := devPolicy.ValidateReleaseTag("desktop-dev-v0.2.0-dev.1"); err != nil {
		t.Fatalf("dev should accept desktop-dev-v tag: %v", err)
	}
	if err := devPolicy.ValidateReleaseTag("desktop-v0.2.0"); err == nil {
		t.Fatal("dev must reject stable tag prefix")
	}
}

func TestLastGoodPersistenceAndRollbackInspection(t *testing.T) {
	home := t.TempDir()
	spec, err := channel.DeriveSpec(channel.Stable, home)
	if err != nil {
		t.Fatalf("DeriveSpec: %v", err)
	}

	first, err := RecordLastGood(spec, "0.1.0", "aaa1111")
	if err != nil {
		t.Fatalf("RecordLastGood(0.1.0): %v", err)
	}
	if first.Version != "0.1.0" || first.PreviousVersion != "" {
		t.Fatalf("unexpected first last_good: %+v", first)
	}

	second, err := RecordLastGood(spec, "0.2.0", "bbb2222")
	if err != nil {
		t.Fatalf("RecordLastGood(0.2.0): %v", err)
	}
	if second.Version != "0.2.0" || second.PreviousVersion != "0.1.0" {
		t.Fatalf("expected PreviousVersion=0.1.0, got %+v", second)
	}

	// Simulate an installer config backup directory.
	backupDir := filepath.Join(spec.BackupsDir, "config-v0.1.0-20261203T120000Z")
	if err := os.MkdirAll(backupDir, 0o700); err != nil {
		t.Fatalf("mkdir backupDir: %v", err)
	}

	status := InspectRollbackStatus(spec)
	if !status.RollbackReady {
		t.Fatalf("expected RollbackReady=true, got %+v", status)
	}
	if status.LastGood == nil || status.LastGood.Version != "0.2.0" {
		t.Fatalf("unexpected LastGood in status: %+v", status.LastGood)
	}
	if status.LatestConfigBackup != backupDir {
		t.Fatalf("LatestConfigBackup = %q, want %q", status.LatestConfigBackup, backupDir)
	}

	// Cross-channel read check: writing a dev file into stable path must fail validation.
	devSpec, _ := channel.DeriveSpec(channel.Dev, home)
	devSpec.LastGoodPath = spec.LastGoodPath
	if _, err := ReadLastGood(devSpec); err == nil {
		t.Fatal("expected cross-channel last_good.json read to fail")
	}
}
