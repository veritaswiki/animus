package main

import (
	"context"
	"errors"
	"fmt"
	"io"
	"strings"
	"time"

	"github.com/veritaswiki/animus/go/internal/agent"
	"github.com/veritaswiki/animus/go/internal/crypto"
	"github.com/veritaswiki/animus/go/internal/session"
)

func runAgentCLI(args []string, stdout, stderr io.Writer) int {
	fs := newFlagSet("agent", stderr)
	modelURL := fs.String("model-url", "", "OpenAI-compatible model endpoint URL")
	model := fs.String("model", "", "model identifier")
	prompt := fs.String("prompt", "", "user prompt to execute")
	apiKeyEnv := fs.String("api-key-env", "", "optional env var holding model API key")
	allowNonLoopback := fs.Bool("allow-non-loopback", false, "explicitly permit non-loopback HTTPS endpoint")
	workspace := fs.String("workspace", ".", "workspace root for local tools")
	sessionDir := fs.String("session-dir", "", "optional session store directory")
	sessionID := fs.String("session", "default", "session identifier when --session-dir is set")
	maxSteps := fs.Int("max-steps", 8, "maximum agent tool-calling steps")
	timeout := fs.Duration("timeout", 60*time.Second, "turn execution timeout")
	envelopePath := fs.String("envelope", "", "optional path to policy envelope JSON")
	hmacKeyEnv := fs.String("hmac-key-env", "", "optional env var holding HMAC key")
	overlayPath := fs.String("overlay", "", "optional path to private policy overlay")
	repo := fs.String("repo", "animus", "repository identifier for kguard")
	approvalToken := fs.String("approval-token", "", "optional explicit approval token for mutating tools")
	asJSON := fs.Bool("json", false, "emit structured JSON output")
	if err := parseFlags(fs, args); err != nil {
		return writeErr(stderr, err)
	}
	if strings.TrimSpace(*modelURL) == "" {
		return writeErr(stderr, errors.New("--model-url is required"))
	}
	if strings.TrimSpace(*model) == "" {
		return writeErr(stderr, errors.New("--model is required"))
	}
	if strings.TrimSpace(*prompt) == "" {
		return writeErr(stderr, errors.New("--prompt is required"))
	}
	if *timeout <= 0 {
		return writeErr(stderr, errors.New("--timeout must be positive"))
	}

	gate, err := buildGate(*envelopePath, *hmacKeyEnv, *overlayPath)
	if err != nil {
		return writeErr(stderr, err)
	}
	client, err := agent.NewClient(agent.ClientConfig{
		BaseURL:          strings.TrimSpace(*modelURL),
		Model:            strings.TrimSpace(*model),
		APIKeyEnv:        strings.TrimSpace(*apiKeyEnv),
		AllowNonLoopback: *allowNonLoopback,
		Timeout:          *timeout,
	})
	if err != nil {
		return writeErr(stderr, err)
	}
	registry, err := agent.NewWorkspaceToolRegistry(agent.ToolRegistryConfig{
		WorkspaceRoot: strings.TrimSpace(*workspace),
		Gate:          gate,
		Repo:          strings.TrimSpace(*repo),
	})
	if err != nil {
		return writeErr(stderr, err)
	}

	var store *session.Store
	if dir := strings.TrimSpace(*sessionDir); dir != "" {
		st, err := session.NewStore(dir)
		if err != nil {
			return writeErr(stderr, err)
		}
		store = st
	}

	runner, err := agent.NewRunner(client, registry, store, "")
	if err != nil {
		return writeErr(stderr, err)
	}

	ctx, cancel := context.WithTimeout(context.Background(), *timeout)
	defer cancel()

	streamed := false
	var onEvent func(agent.TurnEvent)
	if !*asJSON {
		onEvent = func(ev agent.TurnEvent) {
			switch ev.Kind {
			case agent.EventDelta:
				redacted, _ := crypto.RedactSensitive(ev.Delta)
				_, _ = io.WriteString(stdout, redacted)
				streamed = true
			case agent.EventToolCall:
				_, _ = fmt.Fprintf(stderr, "[tool] %s\n", ev.ToolName)
			}
		}
	}

	reqSessionID := ""
	if store != nil {
		reqSessionID = strings.TrimSpace(*sessionID)
	}

	result, err := runner.RunTurn(ctx, agent.TurnRequest{
		Prompt:        strings.TrimSpace(*prompt),
		SessionID:     reqSessionID,
		MaxSteps:      *maxSteps,
		ApprovalToken: strings.TrimSpace(*approvalToken),
		OnEvent:       onEvent,
	})
	if err != nil {
		return writeErr(stderr, err)
	}

	if *asJSON {
		if err := writeJSON(stdout, result); err != nil {
			return writeErr(stderr, err)
		}
		return 0
	}
	if !streamed && result.FinalText != "" {
		_, _ = io.WriteString(stdout, result.FinalText)
	}
	if !strings.HasSuffix(result.FinalText, "\n") {
		_, _ = io.WriteString(stdout, "\n")
	}
	return 0
}
