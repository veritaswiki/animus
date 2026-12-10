package main

import (
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"os"
	"strings"
	"time"

	"github.com/veritaswiki/animus/go/internal/flywheel"
	"github.com/veritaswiki/animus/go/internal/kguard"
)

func main() {
	os.Exit(run(os.Args[1:], os.Stdout, os.Stderr))
}

func run(args []string, stdout, stderr io.Writer) int {
	if len(args) == 0 {
		return writeErr(stderr, errors.New("usage: animus-v2 <status|pump|run|watch|approve|reject|enqueue|flywheel|kguard|serve|tui|agent|mem> [flags]"))
	}
	switch args[0] {
	case "status":
		return runHarnessStatus(args[1:], stdout, stderr)
	case "pump", "run":
		return runHarnessPump(args[1:], stdout, stderr)
	case "approve":
		return runHarnessApprove(args[1:], stdout, stderr)
	case "reject":
		return runHarnessReject(args[1:], stdout, stderr)
	case "watch":
		return runHarnessWatch(args[1:], stdout, stderr)
	case "enqueue":
		return runHarnessEnqueue(args[1:], stdout, stderr)
	case "flywheel":
		return runFlywheel(args[1:], stdout, stderr)
	case "kguard":
		return runKguard(args[1:], stdout, stderr)
	case "serve":
		return runServe(args[1:], stdout, stderr)
	case "tui":
		return runTUI(args[1:], stdout, stderr)
	case "agent":
		return runAgentCLI(args[1:], stdout, stderr)
	case "mem":
		return runMem(args[1:], stdout, stderr)
	default:
		return writeErr(stderr, fmt.Errorf("unknown command %q", args[0]))
	}
}

func runFlywheel(args []string, stdout, stderr io.Writer) int {
	if len(args) == 0 {
		return writeErr(stderr, errors.New("usage: animus-v2 flywheel <status|admit|replay|shadow-diff|approve> [flags]"))
	}
	switch args[0] {
	case "status":
		return runFlywheelStatus(args[1:], stdout, stderr)
	case "admit":
		return runFlywheelAdmit(args[1:], stdout, stderr)
	case "replay":
		return runFlywheelReplay(args[1:], stdout, stderr)
	case "shadow-diff":
		return runFlywheelShadowDiff(args[1:], stdout, stderr)
	case "approve":
		return runFlywheelApprove(args[1:], stdout, stderr)
	default:
		return writeErr(stderr, fmt.Errorf("unknown flywheel subcommand %q", args[0]))
	}
}

func runKguard(args []string, stdout, stderr io.Writer) int {
	if len(args) == 0 {
		return writeErr(stderr, errors.New("usage: animus-v2 kguard <check> [flags]"))
	}
	switch args[0] {
	case "check":
		return runKguardCheck(args[1:], stdout, stderr)
	default:
		return writeErr(stderr, fmt.Errorf("unknown kguard subcommand %q", args[0]))
	}
}

func runFlywheelStatus(args []string, stdout, stderr io.Writer) int {
	fs := newFlagSet("flywheel status", stderr)
	logPath := fs.String("log", "", "path to flywheel log")
	if err := parseFlags(fs, args); err != nil {
		return writeErr(stderr, err)
	}
	if strings.TrimSpace(*logPath) == "" {
		return writeErr(stderr, errors.New("--log is required"))
	}
	gate, err := buildGate("", "", "")
	if err != nil {
		return writeErr(stderr, err)
	}
	cp, err := flywheel.NewControlPlane(*logPath, gate)
	if err != nil {
		return writeErr(stderr, err)
	}
	defer func() { _ = cp.Close() }()
	records := cp.Status()
	if records == nil {
		records = []flywheel.TaskRecord{}
	}
	if err := writeJSON(stdout, records); err != nil {
		return writeErr(stderr, err)
	}
	return 0
}

func runFlywheelAdmit(args []string, stdout, stderr io.Writer) int {
	fs := newFlagSet("flywheel admit", stderr)
	logPath := fs.String("log", "", "path to flywheel log")
	taskID := fs.String("task", "", "task identifier")
	repo := fs.String("repo", "", "repository identifier")
	owner := fs.String("owner", "", "task owner")
	domainsCSV := fs.String("domains", "", "comma-separated write domains")
	if err := parseFlags(fs, args); err != nil {
		return writeErr(stderr, err)
	}
	if strings.TrimSpace(*logPath) == "" {
		return writeErr(stderr, errors.New("--log is required"))
	}
	if strings.TrimSpace(*taskID) == "" {
		return writeErr(stderr, errors.New("--task is required"))
	}
	if strings.TrimSpace(*repo) == "" {
		return writeErr(stderr, errors.New("--repo is required"))
	}
	if strings.TrimSpace(*owner) == "" {
		return writeErr(stderr, errors.New("--owner is required"))
	}
	domains := parseCSV(*domainsCSV)
	if len(domains) == 0 {
		return writeErr(stderr, errors.New("--domains is required"))
	}
	gate, err := buildGate("", "", "")
	if err != nil {
		return writeErr(stderr, err)
	}
	cp, err := flywheel.NewControlPlane(*logPath, gate)
	if err != nil {
		return writeErr(stderr, err)
	}
	defer func() { _ = cp.Close() }()
	rec, err := cp.AdmitTask(strings.TrimSpace(*taskID), strings.TrimSpace(*repo), strings.TrimSpace(*owner), domains)
	if err != nil {
		return writeErr(stderr, err)
	}
	if err := writeJSON(stdout, rec); err != nil {
		return writeErr(stderr, err)
	}
	return 0
}

func runFlywheelReplay(args []string, stdout, stderr io.Writer) int {
	fs := newFlagSet("flywheel replay", stderr)
	logPath := fs.String("log", "", "path to flywheel log")
	if err := parseFlags(fs, args); err != nil {
		return writeErr(stderr, err)
	}
	if strings.TrimSpace(*logPath) == "" {
		return writeErr(stderr, errors.New("--log is required"))
	}
	gate, err := buildGate("", "", "")
	if err != nil {
		return writeErr(stderr, err)
	}
	cp, err := flywheel.NewControlPlane(*logPath, gate)
	if err != nil {
		return writeErr(stderr, err)
	}
	defer func() { _ = cp.Close() }()
	state, err := cp.Replay()
	if err != nil {
		return writeErr(stderr, err)
	}
	if err := writeJSON(stdout, state); err != nil {
		return writeErr(stderr, err)
	}
	return 0
}

func runFlywheelShadowDiff(args []string, stdout, stderr io.Writer) int {
	fs := newFlagSet("flywheel shadow-diff", stderr)
	inputPath := fs.String("input", "", "path to parity cases JSON")
	if err := parseFlags(fs, args); err != nil {
		return writeErr(stderr, err)
	}
	if strings.TrimSpace(*inputPath) == "" {
		return writeErr(stderr, errors.New("--input is required"))
	}
	var cases []flywheel.ParityCase
	if err := readJSONFile(*inputPath, &cases); err != nil {
		return writeErr(stderr, fmt.Errorf("read parity cases: %w", err))
	}
	harness := flywheel.NewShadowParityHarness()
	for _, c := range cases {
		_ = harness.Compare(c)
	}
	summary := harness.Summary()
	if err := writeJSON(stdout, summary); err != nil {
		return writeErr(stderr, err)
	}
	if summary.UnexpectedFalsePass > 0 || summary.UnexpectedFalseFail > 0 {
		return 2
	}
	return 0
}

func runFlywheelApprove(args []string, stdout, stderr io.Writer) int {
	fs := newFlagSet("flywheel approve", stderr)
	logPath := fs.String("log", "", "path to flywheel log")
	taskID := fs.String("task", "", "task identifier")
	approver := fs.String("approver", "", "approver identifier")
	envelopePath := fs.String("envelope", "", "path to policy envelope JSON")
	receiptPath := fs.String("receipt", "", "path to gate receipt JSON")
	repo := fs.String("repo", "", "repository identifier")
	hmacKeyEnv := fs.String("hmac-key-env", "", "environment variable holding HMAC key")
	overlayPath := fs.String("overlay", "", "path to policy overlay")
	if err := parseFlags(fs, args); err != nil {
		return writeErr(stderr, err)
	}
	if strings.TrimSpace(*logPath) == "" {
		return writeErr(stderr, errors.New("--log is required"))
	}
	if strings.TrimSpace(*taskID) == "" {
		return writeErr(stderr, errors.New("--task is required"))
	}
	if strings.TrimSpace(*approver) == "" {
		return writeErr(stderr, errors.New("--approver is required"))
	}
	gate, err := buildGate(*envelopePath, *hmacKeyEnv, *overlayPath)
	if err != nil {
		return writeErr(stderr, err)
	}
	cp, err := flywheel.NewControlPlane(*logPath, gate)
	if err != nil {
		return writeErr(stderr, err)
	}
	defer func() { _ = cp.Close() }()
	req := kguard.PolicyEvaluationRequest{
		Repo:   strings.TrimSpace(*repo),
		NowUTC: time.Now().UTC().Format(time.RFC3339),
	}
	if strings.TrimSpace(*receiptPath) != "" {
		var receipt kguard.GateReceipt
		if err := readJSONFile(*receiptPath, &receipt); err != nil {
			return writeErr(stderr, fmt.Errorf("read receipt: %w", err))
		}
		req.Receipt = &receipt
		if req.Repo == "" && receipt.Repo != "" {
			req.Repo = receipt.Repo
		}
	}
	rec, err := cp.ApproveTask(strings.TrimSpace(*taskID), strings.TrimSpace(*approver), req)
	if err != nil {
		return writeErr(stderr, err)
	}
	if err := writeJSON(stdout, rec); err != nil {
		return writeErr(stderr, err)
	}
	return 0
}

func runKguardCheck(args []string, stdout, stderr io.Writer) int {
	fs := newFlagSet("kguard check", stderr)
	envelopePath := fs.String("envelope", "", "path to policy envelope JSON")
	requestPath := fs.String("request", "", "path to evaluation request JSON")
	hmacKeyEnv := fs.String("hmac-key-env", "", "environment variable holding HMAC key")
	overlayPath := fs.String("overlay", "", "path to policy overlay")
	if err := parseFlags(fs, args); err != nil {
		return writeErr(stderr, err)
	}
	if strings.TrimSpace(*envelopePath) == "" {
		return writeErr(stderr, errors.New("--envelope is required"))
	}
	if strings.TrimSpace(*requestPath) == "" {
		return writeErr(stderr, errors.New("--request is required"))
	}
	gate, err := buildGate(*envelopePath, *hmacKeyEnv, *overlayPath)
	if err != nil {
		return writeErr(stderr, err)
	}
	var req kguard.PolicyEvaluationRequest
	if err := readJSONFile(*requestPath, &req); err != nil {
		return writeErr(stderr, fmt.Errorf("read evaluation request: %w", err))
	}
	if strings.TrimSpace(req.NowUTC) == "" {
		req.NowUTC = time.Now().UTC().Format(time.RFC3339)
	}
	verdict := gate.Evaluate(req)
	if err := writeJSON(stdout, verdict); err != nil {
		return writeErr(stderr, err)
	}
	if verdict.IsAllow() {
		return 0
	}
	return 2
}

func buildGate(envelopePath, hmacKeyEnv, overlayPath string) (*kguard.AxiomReachabilityGate, error) {
	var env kguard.PolicyEnvelopeV2
	var err error
	if trimmed := strings.TrimSpace(envelopePath); trimmed != "" {
		env, err = kguard.LoadPolicyEnvelopeFile(trimmed)
		if err != nil {
			return nil, fmt.Errorf("load policy envelope: %w", err)
		}
	} else {
		env = kguard.DefaultPolicyEnvelopeV2()
	}
	var hmacKey []byte
	if keyVar := strings.TrimSpace(hmacKeyEnv); keyVar != "" {
		rawKey := os.Getenv(keyVar)
		if rawKey == "" {
			return nil, fmt.Errorf("environment variable %q is unset or empty", keyVar)
		}
		hmacKey = []byte(rawKey)
	}
	auth := kguard.NewReceiptAuthority(hmacKey, nil)
	gate, err := kguard.NewAxiomReachabilityGate(env, auth, strings.TrimSpace(overlayPath))
	if err != nil {
		return nil, fmt.Errorf("initialize reachability gate: %w", err)
	}
	return gate, nil
}

func newFlagSet(name string, stderr io.Writer) *flag.FlagSet {
	fs := flag.NewFlagSet(name, flag.ContinueOnError)
	fs.SetOutput(stderr)
	return fs
}

func parseFlags(fs *flag.FlagSet, args []string) error {
	if err := fs.Parse(args); err != nil {
		return err
	}
	if fs.NArg() > 0 {
		return fmt.Errorf("unexpected positional arguments: %s", strings.Join(fs.Args(), " "))
	}
	return nil
}

func readJSONFile(path string, dst any) error {
	raw, err := os.ReadFile(path)
	if err != nil {
		return err
	}
	return json.Unmarshal(raw, dst)
}

func writeJSON(w io.Writer, v any) error {
	enc := json.NewEncoder(w)
	enc.SetIndent("", "  ")
	return enc.Encode(v)
}

func writeErr(w io.Writer, err error) int {
	_, _ = fmt.Fprintf(w, "error: %v\n", err)
	return 1
}

func parseCSV(raw string) []string {
	parts := strings.Split(raw, ",")
	out := make([]string, 0, len(parts))
	for _, part := range parts {
		if trimmed := strings.TrimSpace(part); trimmed != "" {
			out = append(out, trimmed)
		}
	}
	return out
}
