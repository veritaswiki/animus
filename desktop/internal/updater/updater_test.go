package updater

import (
	"crypto/sha256"
	"encoding/hex"
	"fmt"
	"os"
	"path/filepath"
	"testing"

	"github.com/veritaswiki/animus/desktop/internal/channel"
)

func TestChannelPolicyRouteADEC01RejectsCrossChannelTags(t *testing.T) {
	home := t.TempDir()
	stableSpec, _ := channel.DeriveSpec(channel.Stable, home)
	devSpec, _ := channel.DeriveSpec(channel.Dev, home)

	stablePolicy := PolicyForSpec(stableSpec)
	devPolicy := PolicyForSpec(devSpec)

	if stablePolicy.TagPrefix != "v" || devPolicy.TagPrefix != "dev-v" {
		t.Fatalf("unexpected Route A prefixes: stable=%q dev=%q", stablePolicy.TagPrefix, devPolicy.TagPrefix)
	}

	// Stable accepts strict vX.Y.Z only.
	if err := stablePolicy.ValidateReleaseTag("v0.2.0"); err != nil {
		t.Fatalf("stable should accept v0.2.0: %v", err)
	}
	for _, bad := range []string{"dev-v0.2.0-dev.1", "v0.2.0-rc.1", "desktop-v0.2.0", "v0.2", "v"} {
		if err := stablePolicy.ValidateReleaseTag(bad); err == nil {
			t.Errorf("stable must reject tag %q", bad)
		}
	}

	// Dev accepts dev-vX.Y.Z and dev-vX.Y.Z-<pre>.
	for _, good := range []string{"dev-v0.2.0-dev.1", "dev-v0.2.0"} {
		if err := devPolicy.ValidateReleaseTag(good); err != nil {
			t.Fatalf("dev should accept %q: %v", good, err)
		}
	}
	for _, bad := range []string{"v0.2.0", "desktop-dev-v0.2.0-dev.1", "dev-v", "dev-v0.2"} {
		if err := devPolicy.ValidateReleaseTag(bad); err == nil {
			t.Errorf("dev must reject tag %q", bad)
		}
	}
}

func TestRouteAReleaseAssetsAndSHA256SUMSVerification(t *testing.T) {
	home := t.TempDir()
	stableSpec, _ := channel.DeriveSpec(channel.Stable, home)
	policy := PolicyForSpec(stableSpec)

	assets, err := policy.ReleaseAssetsFor("v0.2.0", "darwin", "arm64")
	if err != nil {
		t.Fatalf("ReleaseAssetsFor: %v", err)
	}
	if assets.AppTarball != "Animus-v0.2.0-darwin-arm64.tar.gz" {
		t.Fatalf("AppTarball = %q, want Animus-v0.2.0-darwin-arm64.tar.gz", assets.AppTarball)
	}
	if assets.AppZip != "Animus-v0.2.0-darwin-arm64.zip" {
		t.Fatalf("AppZip = %q, want Animus-v0.2.0-darwin-arm64.zip", assets.AppZip)
	}
	if assets.RustTarball != "animus-v0.2.0-aarch64-apple-darwin.tar.gz" {
		t.Fatalf("RustTarball = %q, want animus-v0.2.0-aarch64-apple-darwin.tar.gz", assets.RustTarball)
	}
	if assets.ChecksumsFile != "SHA256SUMS" {
		t.Fatalf("ChecksumsFile = %q, want SHA256SUMS", assets.ChecksumsFile)
	}
	if gotURL := assets.DownloadURL(assets.AppTarball); gotURL != "https://github.com/veritaswiki/animus/releases/download/v0.2.0/Animus-v0.2.0-darwin-arm64.tar.gz" {
		t.Fatalf("unexpected download URL: %q", gotURL)
	}

	appBytes := []byte("animus-darwin-arm64-release-payload")
	rustBytes := []byte("animus-rust-bundle-payload")
	appHash := sha256.Sum256(appBytes)
	rustHash := sha256.Sum256(rustBytes)

	manifest := fmt.Sprintf("%s  %s\n%s *%s\n",
		hex.EncodeToString(appHash[:]), assets.AppTarball,
		hex.EncodeToString(rustHash[:]), assets.RustTarball,
	)
	sums, err := ParseSHA256SUMS([]byte(manifest))
	if err != nil {
		t.Fatalf("ParseSHA256SUMS: %v", err)
	}

	if err := VerifyArtifactSHA256(sums, assets.AppTarball, appBytes); err != nil {
		t.Fatalf("VerifyArtifactSHA256 valid payload failed: %v", err)
	}
	if err := VerifyArtifactSHA256(sums, assets.AppTarball, []byte("tampered")); err == nil {
		t.Fatal("expected tampered payload to fail SHA256SUMS check")
	}
	if err := VerifyArtifactSHA256(sums, "Animus-v0.2.0-missing.tar.gz", appBytes); err == nil {
		t.Fatal("expected missing asset to fail closed")
	}

	// Verify streaming file check as well.
	tmpFile := filepath.Join(t.TempDir(), assets.RustTarball)
	if err := os.WriteFile(tmpFile, rustBytes, 0o600); err != nil {
		t.Fatalf("write tmp artifact: %v", err)
	}
	if err := VerifyArtifactFileSHA256(sums, assets.RustTarball, tmpFile); err != nil {
		t.Fatalf("VerifyArtifactFileSHA256 failed: %v", err)
	}

	// Reject malformed / conflicting SHA256SUMS.
	if _, err := ParseSHA256SUMS([]byte("not-a-hash  file.tar.gz\n")); err == nil {
		t.Fatal("expected invalid hex digest to fail ParseSHA256SUMS")
	}
	conflict := fmt.Sprintf("%s  %s\n%s  %s\n",
		hex.EncodeToString(appHash[:]), assets.AppTarball,
		hex.EncodeToString(rustHash[:]), assets.AppTarball,
	)
	if _, err := ParseSHA256SUMS([]byte(conflict)); err == nil {
		t.Fatal("expected conflicting duplicate SHA256SUMS entry to fail")
	}
}

func TestLastGoodPersistenceAndAtomicRollback(t *testing.T) {
	home := t.TempDir()
	spec, err := channel.DeriveSpec(channel.Stable, home)
	if err != nil {
		t.Fatalf("DeriveSpec: %v", err)
	}

	first, err := RecordLastGood(spec, "0.1.1", "aaa1111")
	if err != nil {
		t.Fatalf("RecordLastGood(0.1.1): %v", err)
	}
	if first.Version != "0.1.1" || first.PreviousVersion != "" {
		t.Fatalf("unexpected first last_good: %+v", first)
	}

	second, err := RecordLastGood(spec, "0.2.0", "bbb2222")
	if err != nil {
		t.Fatalf("RecordLastGood(0.2.0): %v", err)
	}
	if second.Version != "0.2.0" || second.PreviousVersion != "0.1.1" {
		t.Fatalf("expected PreviousVersion=0.1.1, got %+v", second)
	}

	backupDir := filepath.Join(spec.BackupsDir, "config-v0.1.1-20261203T120000Z")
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

	// Atomic N-1 bundle swap test.
	appsDir := t.TempDir()
	curApp := filepath.Join(appsDir, "Animus.app")
	prevApp := filepath.Join(appsDir, "Animus.prev.app")
	_ = os.MkdirAll(curApp, 0o755)
	_ = os.MkdirAll(prevApp, 0o755)
	_ = os.WriteFile(filepath.Join(curApp, "version.txt"), []byte("0.2.0"), 0o600)
	_ = os.WriteFile(filepath.Join(prevApp, "version.txt"), []byte("0.1.1"), 0o600)

	if err := PerformAtomicRollback(curApp, prevApp); err != nil {
		t.Fatalf("PerformAtomicRollback: %v", err)
	}
	got, err := os.ReadFile(filepath.Join(curApp, "version.txt"))
	if err != nil || string(got) != "0.1.1" {
		t.Fatalf("expected restored 0.1.1 bundle, got %q err=%v", string(got), err)
	}
}
