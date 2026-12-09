package main

import (
	"context"
	"errors"
	"io"
	"strings"
	"time"

	"github.com/veritaswiki/animus/go/internal/flywheel"
	"github.com/veritaswiki/animus/go/internal/tui"
)

func runTUI(args []string, stdout, stderr io.Writer) int {
	fs := newFlagSet("tui", stderr)
	logPath := fs.String("log", "", "path to flywheel event log")
	envelopePath := fs.String("envelope", "", "path to policy envelope JSON")
	legacyDir := fs.String("legacy-dir", "", "optional directory containing legacy runtime snapshots")
	sessionDir := fs.String("session-dir", "", "optional directory containing session snapshots")
	hmacKeyEnv := fs.String("hmac-key-env", "", "optional env var holding HMAC receipt verification key")
	overlayPath := fs.String("overlay", "", "optional path to private policy overlay")
	owner := fs.String("owner", "tui-cp", "control plane owner identifier")
	approver := fs.String("approver", "tui-approver", "approver owner identifier")
	snapshot := fs.Bool("snapshot", false, "emit one rendered frame and exit 0 for non-TTY pipes")
	width := fs.Int("width", 0, "viewport width override")
	height := fs.Int("height", 0, "viewport height override")
	refresh := fs.Duration("refresh", 2*time.Second, "refresh interval")
	if err := parseFlags(fs, args); err != nil {
		return writeErr(stderr, err)
	}
	if strings.TrimSpace(*logPath) == "" {
		return writeErr(stderr, errors.New("--log is required"))
	}

	gate, err := buildGate(*envelopePath, *hmacKeyEnv, *overlayPath)
	if err != nil {
		return writeErr(stderr, err)
	}
	cp, err := flywheel.NewControlPlane(strings.TrimSpace(*logPath), gate)
	if err != nil {
		return writeErr(stderr, err)
	}
	defer func() { _ = cp.Close() }()

	cpOwner := strings.TrimSpace(*owner)
	if cpOwner == "" {
		cpOwner = "tui-cp"
	}
	appOwner := strings.TrimSpace(*approver)
	if appOwner == "" {
		appOwner = "tui-approver"
	}
	cp.SetStateClassOwner(flywheel.ClassControlPlane, cpOwner)
	cp.SetStateClassOwner(flywheel.ClassApprover, appOwner)

	if err := tui.Run(context.Background(), tui.Config{
		ControlPlane:      cp,
		LegacyDir:         strings.TrimSpace(*legacyDir),
		SessionDir:        strings.TrimSpace(*sessionDir),
		ControlPlaneOwner: cpOwner,
		ApproverOwner:     appOwner,
		Width:             *width,
		Height:            *height,
		RefreshInterval:   *refresh,
		Snapshot:          *snapshot,
		Out:               stdout,
	}); err != nil {
		return writeErr(stderr, err)
	}
	return 0
}
