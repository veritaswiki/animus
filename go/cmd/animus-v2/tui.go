package main

import (
	"context"
	"errors"
	"io"
	"strings"
	"time"

	"github.com/veritaswiki/animus/go/internal/agent"
	"github.com/veritaswiki/animus/go/internal/flywheel"
	"github.com/veritaswiki/animus/go/internal/tui"
)

func runTUI(args []string, stdout, stderr io.Writer) int {
	fs := newFlagSet("tui", stderr)
	logPath := fs.String("log", "", "path to flywheel event log")
	envelopePath := fs.String("envelope", "", "path to policy envelope JSON")
	legacyDir := fs.String("legacy-dir", "", "optional directory containing legacy runtime snapshots")
	sessionDir := fs.String("session-dir", "", "optional directory containing session snapshots")
	executorURL := fs.String("executor-url", "", "optional loopback/HTTPS executor endpoint URL")
	modelURL := fs.String("model-url", "", "optional OpenAI-compatible model endpoint URL for /ask")
	model := fs.String("model", "", "optional model identifier for /ask")
	apiKeyEnv := fs.String("api-key-env", "", "optional env var holding model API key for /ask")
	workspace := fs.String("workspace", ".", "workspace root for /ask local tools")
	queuePath := fs.String("queue", "", "optional path to frontier queue JSON for live AutoPump")
	tokenEnv := fs.String("token-env", "", "optional env var holding executor bearer token")
	allowNonLoopback := fs.Bool("allow-non-loopback", false, "explicitly permit non-loopback HTTPS executor URL")
	maxSlots := fs.Int("max-slots", 0, "optional concurrency cap override")
	dryRun := fs.Bool("dry-run", false, "evaluate policy and locks without dispatching")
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

	var execProvider flywheel.PumpExecutor
	if strings.TrimSpace(*executorURL) != "" {
		provider, err := buildHTTPExecutor(*executorURL, *tokenEnv, *allowNonLoopback)
		if err != nil {
			return writeErr(stderr, err)
		}
		execProvider = provider
	}

	var pumpBridge *tui.AutoPumpBridge
	var onPump func(context.Context) error
	if strings.TrimSpace(*queuePath) != "" {
		autoPump, err := flywheel.NewAutoPump(cp, execProvider, flywheel.AutoPumpConfig{
			QueuePath: strings.TrimSpace(*queuePath),
			Owner:     cpOwner,
			MaxSlots:  *maxSlots,
			DryRun:    *dryRun,
		})
		if err != nil {
			return writeErr(stderr, err)
		}
		pumpBridge = tui.NewAutoPumpBridge(autoPump)
		onPump = pumpBridge.Tick
	}

	var agentRunner *agent.Runner
	trimmedModelURL := strings.TrimSpace(*modelURL)
	trimmedModel := strings.TrimSpace(*model)
	if trimmedModelURL != "" || trimmedModel != "" {
		if trimmedModelURL == "" || trimmedModel == "" {
			return writeErr(stderr, errors.New("--model-url and --model must be provided together"))
		}
		client, err := agent.NewClient(agent.ClientConfig{
			BaseURL:          trimmedModelURL,
			Model:            trimmedModel,
			APIKeyEnv:        strings.TrimSpace(*apiKeyEnv),
			AllowNonLoopback: *allowNonLoopback,
		})
		if err != nil {
			return writeErr(stderr, err)
		}
		registry, err := agent.NewWorkspaceToolRegistry(agent.ToolRegistryConfig{
			WorkspaceRoot: strings.TrimSpace(*workspace),
			Gate:          gate,
		})
		if err != nil {
			return writeErr(stderr, err)
		}
		runner, err := agent.NewRunner(client, registry, nil, "")
		if err != nil {
			return writeErr(stderr, err)
		}
		agentRunner = runner
	}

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
		Executor:          execProvider,
		AgentRunner:       agentRunner,
		DryRun:            *dryRun,
		OnPump:            onPump,
		PumpBridge:        pumpBridge,
	}); err != nil {
		return writeErr(stderr, err)
	}
	return 0
}
