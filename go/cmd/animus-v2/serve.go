package main

import (
	"context"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"os"
	"os/signal"
	"strings"
	"syscall"
	"time"

	"github.com/veritaswiki/animus/go/internal/flywheel"
)

const defaultServeListenAddr = "127.0.0.1:17422"

func runServe(args []string, stdout, stderr io.Writer) int {
	fs := newFlagSet("serve", stderr)
	listenAddr := fs.String("listen", defaultServeListenAddr, "loopback listen address")
	logPath := fs.String("log", "", "path to flywheel event log")
	envelopePath := fs.String("envelope", "", "path to policy envelope JSON")
	legacyDir := fs.String("legacy-dir", "", "optional directory containing legacy runtime snapshots")
	tokenEnv := fs.String("token-env", "", "optional env var holding bearer token for write routes")
	hmacKeyEnv := fs.String("hmac-key-env", "", "optional env var holding HMAC receipt verification key")
	overlayPath := fs.String("overlay", "", "optional path to private policy overlay")
	allowNonLoopback := fs.Bool("allow-non-loopback", false, "explicitly permit binding non-loopback address")
	owner := fs.String("owner", "cockpit-cp", "control plane owner identifier")
	approver := fs.String("approver", "cockpit-approver", "approver owner identifier")
	if err := parseFlags(fs, args); err != nil {
		return writeErr(stderr, err)
	}
	if strings.TrimSpace(*logPath) == "" {
		return writeErr(stderr, errors.New("--log is required"))
	}
	if err := flywheel.ValidateListenAddr(*listenAddr, *allowNonLoopback); err != nil {
		return writeErr(stderr, err)
	}

	var authToken string
	if envName := strings.TrimSpace(*tokenEnv); envName != "" {
		authToken = strings.TrimSpace(os.Getenv(envName))
		if authToken == "" {
			return writeErr(stderr, fmt.Errorf("environment variable %q is unset or empty", envName))
		}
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
		cpOwner = "cockpit-cp"
	}
	appOwner := strings.TrimSpace(*approver)
	if appOwner == "" {
		appOwner = "cockpit-approver"
	}
	cp.SetStateClassOwner(flywheel.ClassControlPlane, cpOwner)
	cp.SetStateClassOwner(flywheel.ClassApprover, appOwner)

	cockpit, err := flywheel.NewCockpitServer(cp, flywheel.ServerConfig{
		ListenAddr:        strings.TrimSpace(*listenAddr),
		AllowNonLoopback:  *allowNonLoopback,
		LegacyDir:         strings.TrimSpace(*legacyDir),
		AuthToken:         authToken,
		ControlPlaneOwner: cpOwner,
		ApproverOwner:     appOwner,
	})
	if err != nil {
		return writeErr(stderr, err)
	}
	defer func() { _ = cockpit.Close() }()

	ln, err := net.Listen("tcp", strings.TrimSpace(*listenAddr))
	if err != nil {
		return writeErr(stderr, fmt.Errorf("listen %s: %w", *listenAddr, err))
	}

	httpSrv := &http.Server{
		Handler:           cockpit.Handler(),
		ReadHeaderTimeout: 5 * time.Second,
	}

	sigCtx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()

	errCh := make(chan error, 1)
	go func() {
		errCh <- httpSrv.Serve(ln)
	}()

	_, _ = fmt.Fprintf(stdout, "animus-v2 cockpit listening on http://%s\n", ln.Addr().String())

	select {
	case <-sigCtx.Done():
		_ = cockpit.Close()
		shutCtx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
		defer cancel()
		_ = httpSrv.Shutdown(shutCtx)
		return 0
	case srvErr := <-errCh:
		if srvErr != nil && !errors.Is(srvErr, http.ErrServerClosed) {
			return writeErr(stderr, srvErr)
		}
		return 0
	}
}
