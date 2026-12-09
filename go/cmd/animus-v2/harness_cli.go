package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"os/signal"
	"path/filepath"
	"strings"
	"syscall"
	"text/tabwriter"
	"time"

	"github.com/veritaswiki/animus/go/internal/flywheel"
	"github.com/veritaswiki/animus/go/internal/kguard"
)

func runHarnessStatus(args []string, stdout, stderr io.Writer) int {
	fs := newFlagSet("status", stderr)
	logPath := fs.String("log", "", "path to flywheel event log")
	legacyDir := fs.String("legacy-dir", "", "optional legacy snapshot directory")
	executorURL := fs.String("executor-url", "", "optional loopback/HTTPS executor endpoint URL")
	tokenEnv := fs.String("token-env", "", "optional env var holding executor bearer token")
	allowNonLoopback := fs.Bool("allow-non-loopback", false, "explicitly permit non-loopback HTTPS executor URL")
	asJSON := fs.Bool("json", false, "emit structured JSON output")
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
	cp, err := flywheel.NewControlPlane(strings.TrimSpace(*logPath), gate)
	if err != nil {
		return writeErr(stderr, err)
	}
	defer func() { _ = cp.Close() }()

	var liveExec *flywheel.ExecutorPoolStatus
	if strings.TrimSpace(*executorURL) != "" {
		provider, err := buildHTTPExecutor(*executorURL, *tokenEnv, *allowNonLoopback)
		if err != nil {
			return writeErr(stderr, err)
		}
		ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
		st, err := provider.Status(ctx)
		cancel()
		if err != nil {
			return writeErr(stderr, err)
		}
		liveExec = &st
	}

	overview := cp.BuildOverview(strings.TrimSpace(*legacyDir), "cli-harness", liveExec)
	if *asJSON {
		if err := writeJSON(stdout, overview); err != nil {
			return writeErr(stderr, err)
		}
		return 0
	}
	renderStatusTable(stdout, overview)
	return 0
}

func runHarnessPump(args []string, stdout, stderr io.Writer) int {
	fs := newFlagSet("pump", stderr)
	once := fs.Bool("once", true, "execute a single deterministic pump tick")
	dryRun := fs.Bool("dry-run", false, "evaluate policy and locks without dispatching")
	executorURL := fs.String("executor-url", "", "loopback/HTTPS executor endpoint URL")
	tokenEnv := fs.String("token-env", "", "optional env var holding executor bearer token")
	allowNonLoopback := fs.Bool("allow-non-loopback", false, "explicitly permit non-loopback HTTPS executor URL")
	queuePath := fs.String("queue", "", "path to frontier queue JSON")
	logPath := fs.String("log", "", "path to flywheel event log")
	envelopePath := fs.String("envelope", "", "optional path to policy envelope JSON")
	overlayPath := fs.String("overlay", "", "optional path to policy overlay JSON")
	hmacKeyEnv := fs.String("hmac-key-env", "", "optional env var holding HMAC key")
	owner := fs.String("owner", "autopump-cp", "control plane single-writer owner")
	maxSlots := fs.Int("max-slots", 0, "optional concurrency cap override")
	asJSON := fs.Bool("json", false, "emit structured JSON output")
	if err := parseFlags(fs, args); err != nil {
		return writeErr(stderr, err)
	}
	if !*once {
		return writeErr(stderr, errors.New("--once is required for single-tick pump"))
	}
	if strings.TrimSpace(*logPath) == "" {
		return writeErr(stderr, errors.New("--log is required"))
	}
	if strings.TrimSpace(*queuePath) == "" {
		return writeErr(stderr, errors.New("--queue is required"))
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

	var execProvider flywheel.PumpExecutor
	if strings.TrimSpace(*executorURL) != "" {
		provider, err := buildHTTPExecutor(*executorURL, *tokenEnv, *allowNonLoopback)
		if err != nil {
			return writeErr(stderr, err)
		}
		execProvider = provider
	} else if !*dryRun {
		return writeErr(stderr, errors.New("--executor-url is required unless --dry-run is set"))
	}

	pump, err := flywheel.NewAutoPump(cp, execProvider, flywheel.AutoPumpConfig{
		QueuePath: strings.TrimSpace(*queuePath),
		Owner:     strings.TrimSpace(*owner),
		MaxSlots:  *maxSlots,
		DryRun:    *dryRun,
	})
	if err != nil {
		return writeErr(stderr, err)
	}

	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	report, err := pump.PumpOnce(ctx)
	cancel()
	if err != nil {
		return writeErr(stderr, err)
	}
	if *asJSON {
		if err := writeJSON(stdout, report); err != nil {
			return writeErr(stderr, err)
		}
	} else {
		renderPumpReport(stdout, report)
	}
	if report.CircuitOpen {
		return 2
	}
	return 0
}

func runHarnessApprove(args []string, stdout, stderr io.Writer) int {
	fs := newFlagSet("approve", stderr)
	logPath := fs.String("log", "", "path to flywheel event log")
	taskID := fs.String("task", "", "task identifier")
	approver := fs.String("approver", "", "approver identifier")
	envelopePath := fs.String("envelope", "", "path to policy envelope JSON")
	receiptPath := fs.String("receipt", "", "path to gate receipt JSON")
	repo := fs.String("repo", "", "repository identifier")
	hmacKeyEnv := fs.String("hmac-key-env", "", "env var holding HMAC receipt key")
	overlayPath := fs.String("overlay", "", "optional path to policy overlay JSON")
	publicEgress := fs.Bool("public-egress", false, "evaluate public egress rules")
	domainsCSV := fs.String("domains", "", "optional comma-separated modified paths")
	asJSON := fs.Bool("json", false, "emit structured JSON output")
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
	cp, err := flywheel.NewControlPlane(strings.TrimSpace(*logPath), gate)
	if err != nil {
		return writeErr(stderr, err)
	}
	defer func() { _ = cp.Close() }()

	req := kguard.PolicyEvaluationRequest{
		Repo:          strings.TrimSpace(*repo),
		PublicEgress:  *publicEgress,
		ModifiedPaths: parseCSV(*domainsCSV),
		NowUTC:        time.Now().UTC().Format(time.RFC3339),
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
	if *asJSON {
		if err := writeJSON(stdout, rec); err != nil {
			return writeErr(stderr, err)
		}
		return 0
	}
	_, _ = fmt.Fprintf(stdout, "APPROVED\t%s\trepo=%s\tstate=%s\tapprover=%s\n", rec.TaskID, rec.Repo, rec.State, rec.ApprovedBy)
	return 0
}

func runHarnessReject(args []string, stdout, stderr io.Writer) int {
	fs := newFlagSet("reject", stderr)
	logPath := fs.String("log", "", "path to flywheel event log")
	taskID := fs.String("task", "", "task identifier")
	approver := fs.String("approver", "", "approver identifier")
	reason := fs.String("reason", "rejected via cli", "rejection reason")
	repo := fs.String("repo", "", "optional repository identifier")
	asJSON := fs.Bool("json", false, "emit structured JSON output")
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
	gate, err := buildGate("", "", "")
	if err != nil {
		return writeErr(stderr, err)
	}
	cp, err := flywheel.NewControlPlane(strings.TrimSpace(*logPath), gate)
	if err != nil {
		return writeErr(stderr, err)
	}
	defer func() { _ = cp.Close() }()

	rec, err := cp.Transition(flywheel.Event{
		TaskID:     strings.TrimSpace(*taskID),
		Repo:       strings.TrimSpace(*repo),
		Type:       "task.rejected",
		Owner:      strings.TrimSpace(*approver),
		StateClass: flywheel.ClassApprover,
		ToState:    flywheel.StateRejected,
		Reason:     strings.TrimSpace(*reason),
	})
	if err != nil {
		return writeErr(stderr, err)
	}
	if *asJSON {
		if err := writeJSON(stdout, rec); err != nil {
			return writeErr(stderr, err)
		}
		return 0
	}
	_, _ = fmt.Fprintf(stdout, "REJECTED\t%s\trepo=%s\tstate=%s\treason=%s\n", rec.TaskID, rec.Repo, rec.State, rec.Reason)
	return 0
}

func runHarnessWatch(args []string, stdout, stderr io.Writer) int {
	fs := newFlagSet("watch", stderr)
	logPath := fs.String("log", "", "path to flywheel event log")
	interval := fs.Duration("interval", time.Second, "poll interval")
	once := fs.Bool("once", false, "print current tail once and exit")
	tail := fs.Int("tail", 20, "maximum initial events to show")
	asJSON := fs.Bool("json", false, "emit newline-delimited JSON events")
	if err := parseFlags(fs, args); err != nil {
		return writeErr(stderr, err)
	}
	if strings.TrimSpace(*logPath) == "" {
		return writeErr(stderr, errors.New("--log is required"))
	}
	if *interval <= 0 {
		return writeErr(stderr, errors.New("--interval must be positive"))
	}
	if *tail <= 0 {
		*tail = 20
	}

	evLog, err := flywheel.OpenEventLog(strings.TrimSpace(*logPath))
	if err != nil {
		return writeErr(stderr, err)
	}
	defer func() { _ = evLog.Close() }()

	emitEvents := func(events []flywheel.Event) uint64 {
		var last uint64
		for _, ev := range events {
			if *asJSON {
				raw, mErr := json.Marshal(ev)
				if mErr == nil {
					_, _ = fmt.Fprintf(stdout, "%s\n", raw)
				}
			} else {
				_, _ = fmt.Fprintf(stdout, "#%d\t%s\t%s\t%s\t%s->%s\t%s\n",
					ev.Seq, ev.TimestampUTC, ev.TaskID, ev.Repo, ev.FromState, ev.ToState, ev.Owner)
			}
			if ev.Seq > last {
				last = ev.Seq
			}
		}
		return last
	}

	initial, err := evLog.ReadAll()
	if err != nil {
		return writeErr(stderr, err)
	}
	if len(initial) > *tail {
		initial = initial[len(initial)-*tail:]
	}
	lastSeq := emitEvents(initial)
	if *once {
		return 0
	}

	sigCtx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	ticker := time.NewTicker(*interval)
	defer ticker.Stop()

	for {
		select {
		case <-sigCtx.Done():
			return 0
		case <-ticker.C:
			all, readErr := evLog.ReadAll()
			if readErr != nil {
				return writeErr(stderr, readErr)
			}
			var delta []flywheel.Event
			for _, ev := range all {
				if ev.Seq > lastSeq {
					delta = append(delta, ev)
				}
			}
			if nextSeq := emitEvents(delta); nextSeq > lastSeq {
				lastSeq = nextSeq
			}
		}
	}
}

func runHarnessEnqueue(args []string, stdout, stderr io.Writer) int {
	fs := newFlagSet("enqueue", stderr)
	queuePath := fs.String("queue", "", "path to frontier queue JSON")
	taskID := fs.String("task", "", "task identifier")
	repo := fs.String("repo", "", "repository identifier")
	priority := fs.Int("priority", 100, "ascending dispatch priority")
	domainsCSV := fs.String("domains", "", "comma-separated write domains")
	publicEgress := fs.Bool("public-egress", false, "mark item as public egress")
	summary := fs.String("summary", "", "optional short summary")
	asJSON := fs.Bool("json", false, "emit structured JSON output")
	if err := parseFlags(fs, args); err != nil {
		return writeErr(stderr, err)
	}
	cleanQueue := filepath.Clean(strings.TrimSpace(*queuePath))
	if cleanQueue == "." || strings.TrimSpace(*queuePath) == "" {
		return writeErr(stderr, errors.New("--queue is required"))
	}
	id := strings.TrimSpace(*taskID)
	repoName := strings.TrimSpace(*repo)
	domains := parseCSV(*domainsCSV)
	if id == "" || repoName == "" || len(domains) == 0 {
		return writeErr(stderr, errors.New("--task, --repo, and --domains are required"))
	}

	var items []flywheel.FrontierQueueItem
	if _, statErr := os.Lstat(cleanQueue); statErr == nil {
		loaded, loadErr := flywheel.LoadFrontierQueue(cleanQueue)
		if loadErr != nil {
			return writeErr(stderr, loadErr)
		}
		items = loaded
	} else if !os.IsNotExist(statErr) {
		return writeErr(stderr, statErr)
	}
	for _, existing := range items {
		if existing.ResolvedTaskID() == id {
			return writeErr(stderr, fmt.Errorf("task %q already exists in queue", id))
		}
	}

	item := flywheel.FrontierQueueItem{
		ID:           id,
		Repo:         repoName,
		Status:       "ready",
		Priority:     *priority,
		WriteDomains: domains,
		PublicEgress: *publicEgress,
		Summary:      strings.TrimSpace(*summary),
	}
	items = append(items, item)
	if err := writeQueueAtomic(cleanQueue, items); err != nil {
		return writeErr(stderr, err)
	}
	if *asJSON {
		if err := writeJSON(stdout, item); err != nil {
			return writeErr(stderr, err)
		}
		return 0
	}
	_, _ = fmt.Fprintf(stdout, "ENQUEUED\t%s\trepo=%s\tpriority=%d\tdomains=%s\n", item.ID, item.Repo, item.Priority, strings.Join(item.WriteDomains, ","))
	return 0
}

func buildHTTPExecutor(rawURL, tokenEnv string, allowNonLoopback bool) (*flywheel.HTTPExecutorProvider, error) {
	var token string
	if envName := strings.TrimSpace(tokenEnv); envName != "" {
		token = strings.TrimSpace(os.Getenv(envName))
		if token == "" {
			return nil, fmt.Errorf("environment variable %q is unset or empty", envName)
		}
	}
	return flywheel.NewHTTPExecutorProvider(flywheel.HTTPExecutorConfig{
		EndpointURL:      strings.TrimSpace(rawURL),
		BearerToken:      token,
		AllowNonLoopback: allowNonLoopback,
	})
}

func writeQueueAtomic(queuePath string, items []flywheel.FrontierQueueItem) error {
	dir := filepath.Dir(queuePath)
	if err := os.MkdirAll(dir, 0o700); err != nil {
		return err
	}
	raw, err := json.MarshalIndent(map[string]any{"items": items}, "", "  ")
	if err != nil {
		return err
	}
	raw = append(raw, '\n')
	tmp := queuePath + ".tmp"
	if err := os.WriteFile(tmp, raw, 0o600); err != nil {
		return err
	}
	return os.Rename(tmp, queuePath)
}

func renderStatusTable(w io.Writer, ov flywheel.OverviewResponse) {
	tw := tabwriter.NewWriter(w, 0, 4, 2, ' ', 0)
	_, _ = fmt.Fprintln(tw, "RINGS")
	_, _ = fmt.Fprintln(tw, "RING\tNAME\tSTATUS\tSOURCE\tDETAIL")
	for _, r := range ov.Rings {
		_, _ = fmt.Fprintf(tw, "R%d\t%s\t%s\t%s\t%s\n", r.Ring, r.Name, r.Status, r.Source, r.Detail)
	}
	_, _ = fmt.Fprintln(tw, "\nEXECUTOR")
	_, _ = fmt.Fprintln(tw, "OWNER\tCIRCUIT\tACTIVE\tQUEUED\tMAX_SLOTS\tWINDOW")
	_, _ = fmt.Fprintf(tw, "%s\t%s\t%d\t%d\t%d\t%d/%d\n",
		ov.Executor.Owner, ov.Executor.CircuitState, ov.Executor.ActiveCount, ov.Executor.QueuedCount, ov.Executor.MaxSlots, ov.Executor.WindowUsed, ov.Executor.WindowBudget)
	_, _ = fmt.Fprintln(tw, "\nTASKS")
	_, _ = fmt.Fprintln(tw, "TASK_ID\tREPO\tSTATE\tOWNER\tDOMAINS")
	for _, t := range ov.Tasks {
		_, _ = fmt.Fprintf(tw, "%s\t%s\t%s\t%s\t%s\n", t.TaskID, t.Repo, t.State, t.Owner, strings.Join(t.WriteDomains, ","))
	}
	_, _ = fmt.Fprintln(tw, "\nLOCKS")
	_, _ = fmt.Fprintln(tw, "REPO\tTASK_ID\tPREFIXES")
	for _, l := range ov.WriteLocks {
		_, _ = fmt.Fprintf(tw, "%s\t%s\t%s\n", l.Repo, l.TaskID, strings.Join(l.Prefixes, ","))
	}
	_, _ = fmt.Fprintln(tw, "\nALERTS")
	_, _ = fmt.Fprintln(tw, "ID\tSEVERITY\tSOURCE\tCOUNT\tREASON")
	for _, a := range ov.Approvals {
		_, _ = fmt.Fprintf(tw, "%s\t%s\t%s\t%d\t%s\n", a.ID, a.Severity, a.Source, a.Count, a.Reason)
	}
	_ = tw.Flush()
}

func renderPumpReport(w io.Writer, rep flywheel.PumpReport) {
	tw := tabwriter.NewWriter(w, 0, 4, 2, ' ', 0)
	_, _ = fmt.Fprintf(tw, "PUMP\tevaluated=%d\tdispatched=%d\tskipped=%d\tblocked=%d\tcircuit_open=%t\tslots=%d/%d\n",
		rep.Evaluated, len(rep.Dispatched), len(rep.Skipped), len(rep.Blocked), rep.CircuitOpen, rep.ActiveSlots, rep.MaxSlots)
	for _, d := range rep.Dispatched {
		_, _ = fmt.Fprintf(tw, "DISPATCHED\t%s\t%s\tp=%d\tremote=%s\t%s\n", d.TaskID, d.Repo, d.Priority, d.RemoteID, d.Reason)
	}
	for _, s := range rep.Skipped {
		_, _ = fmt.Fprintf(tw, "SKIPPED\t%s\t%s\tp=%d\tcode=%s\t%s\n", s.TaskID, s.Repo, s.Priority, s.Code, s.Reason)
	}
	for _, b := range rep.Blocked {
		_, _ = fmt.Fprintf(tw, "BLOCKED\t%s\t%s\tp=%d\tcode=%s\t%s\n", b.TaskID, b.Repo, b.Priority, b.Code, b.Reason)
	}
	_ = tw.Flush()
}
