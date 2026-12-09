package flywheel

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"sync"
	"time"

	"github.com/veritaswiki/animus/go/internal/crypto"
	"github.com/veritaswiki/animus/go/internal/kguard"
	"github.com/veritaswiki/animus/go/internal/swarm"
)

const (
	maxFrontierQueueBytes   int64 = 4 << 20
	defaultAutoPumpOwner          = "autopump-cp"
	defaultAutoPumpMaxSlots       = 4
)

var (
	ErrQueueSymlinkRejected = errors.New("frontier queue symlink rejected")
	ErrQueueTooLarge        = errors.New("frontier queue exceeds 4MB cap")
	ErrEmptyQueuePath       = errors.New("frontier queue path is empty")
)

type PumpExecutor interface {
	ExecutorProvider
	Status(ctx context.Context) (ExecutorPoolStatus, error)
}

type FrontierQueueItem struct {
	ID           string            `json:"id"`
	TaskID       string            `json:"taskId,omitempty"`
	TaskIDSnake  string            `json:"task_id,omitempty"`
	Repo         string            `json:"repo"`
	Status       string            `json:"status"`
	Priority     int               `json:"priority"`
	WriteDomains []string          `json:"writeDomains,omitempty"`
	WriteSnake   []string          `json:"write_domains,omitempty"`
	TargetPaths  []string          `json:"targetPaths,omitempty"`
	TargetSnake  []string          `json:"target_paths,omitempty"`
	PublicEgress bool              `json:"publicEgress,omitempty"`
	PublicSnake  bool              `json:"public_egress,omitempty"`
	InlineText   string            `json:"inlineText,omitempty"`
	InlineSnake  string            `json:"inline_text,omitempty"`
	Command      []string          `json:"command,omitempty"`
	Env          map[string]string `json:"env,omitempty"`
	Summary      string            `json:"summary,omitempty"`
}

func (item FrontierQueueItem) ResolvedTaskID() string {
	for _, candidate := range []string{item.ID, item.TaskID, item.TaskIDSnake} {
		if trimmed := strings.TrimSpace(candidate); trimmed != "" {
			return trimmed
		}
	}
	return ""
}

func (item FrontierQueueItem) ResolvedWriteDomains() []string {
	for _, list := range [][]string{item.WriteDomains, item.WriteSnake, item.TargetPaths, item.TargetSnake} {
		if len(list) == 0 {
			continue
		}
		out := make([]string, 0, len(list))
		for _, entry := range list {
			if trimmed := strings.TrimSpace(entry); trimmed != "" {
				out = append(out, trimmed)
			}
		}
		if len(out) > 0 {
			return out
		}
	}
	return nil
}

func (item FrontierQueueItem) ResolvedPublicEgress() bool {
	return item.PublicEgress || item.PublicSnake
}

func (item FrontierQueueItem) ResolvedInlineText() string {
	if strings.TrimSpace(item.InlineText) != "" {
		return item.InlineText
	}
	return item.InlineSnake
}

type frontierQueueEnvelope struct {
	Items    []FrontierQueueItem `json:"items"`
	Tasks    []FrontierQueueItem `json:"tasks"`
	Queue    []FrontierQueueItem `json:"queue"`
	Frontier []FrontierQueueItem `json:"frontier"`
}

func LoadFrontierQueue(queuePath string) ([]FrontierQueueItem, error) {
	trimmed := strings.TrimSpace(queuePath)
	if trimmed == "" {
		return nil, ErrEmptyQueuePath
	}
	cleanPath := filepath.Clean(trimmed)
	info, err := os.Lstat(cleanPath)
	if err != nil {
		return nil, fmt.Errorf("stat frontier queue: %w", err)
	}
	if info.Mode()&os.ModeSymlink != 0 {
		return nil, ErrQueueSymlinkRejected
	}
	if !info.Mode().IsRegular() {
		return nil, errors.New("frontier queue path must be a regular file")
	}
	if info.Size() > maxFrontierQueueBytes {
		return nil, ErrQueueTooLarge
	}
	f, err := os.Open(cleanPath)
	if err != nil {
		return nil, fmt.Errorf("open frontier queue: %w", err)
	}
	defer func() { _ = f.Close() }()
	raw, err := io.ReadAll(io.LimitReader(f, maxFrontierQueueBytes+1))
	if err != nil {
		return nil, fmt.Errorf("read frontier queue: %w", err)
	}
	if int64(len(raw)) > maxFrontierQueueBytes {
		return nil, ErrQueueTooLarge
	}
	body := bytes.TrimSpace(raw)
	if len(body) == 0 {
		return []FrontierQueueItem{}, nil
	}
	if body[0] == '[' {
		var items []FrontierQueueItem
		if err := json.Unmarshal(body, &items); err != nil {
			return nil, fmt.Errorf("decode frontier queue array: %w", err)
		}
		if items == nil {
			return []FrontierQueueItem{}, nil
		}
		return items, nil
	}
	var env frontierQueueEnvelope
	if err := json.Unmarshal(body, &env); err != nil {
		return nil, fmt.Errorf("decode frontier queue object: %w", err)
	}
	for _, list := range [][]FrontierQueueItem{env.Items, env.Tasks, env.Queue, env.Frontier} {
		if list != nil {
			return list, nil
		}
	}
	return []FrontierQueueItem{}, nil
}

type AutoPumpConfig struct {
	QueuePath string
	Owner     string
	MaxSlots  int
	DryRun    bool
}

type PumpDecision struct {
	TaskID   string `json:"taskId"`
	Repo     string `json:"repo"`
	Priority int    `json:"priority"`
	RemoteID string `json:"remoteId,omitempty"`
	Code     string `json:"code,omitempty"`
	Reason   string `json:"reason,omitempty"`
}

type PumpReport struct {
	Dispatched  []PumpDecision `json:"dispatched"`
	Skipped     []PumpDecision `json:"skipped"`
	Blocked     []PumpDecision `json:"blocked"`
	CircuitOpen bool           `json:"circuitOpen"`
	DryRun      bool           `json:"dryRun,omitempty"`
	Evaluated   int            `json:"evaluated"`
	ActiveSlots int            `json:"activeSlots"`
	MaxSlots    int            `json:"maxSlots"`
}

type AutoPump struct {
	cp   *ControlPlane
	exec PumpExecutor
	cfg  AutoPumpConfig
	mu   sync.Mutex
}

func NewAutoPump(cp *ControlPlane, exec PumpExecutor, cfg AutoPumpConfig) (*AutoPump, error) {
	if cp == nil {
		return nil, errors.New("control plane is nil")
	}
	if strings.TrimSpace(cfg.QueuePath) == "" {
		return nil, ErrEmptyQueuePath
	}
	if !cfg.DryRun && exec == nil {
		return nil, errors.New("executor provider is required when dryRun is false")
	}
	if strings.TrimSpace(cfg.Owner) == "" {
		cfg.Owner = defaultAutoPumpOwner
	}
	return &AutoPump{cp: cp, exec: exec, cfg: cfg}, nil
}

func (p *AutoPump) PumpOnce(ctx context.Context) (PumpReport, error) {
	p.mu.Lock()
	defer p.mu.Unlock()

	report := PumpReport{
		Dispatched: []PumpDecision{},
		Skipped:    []PumpDecision{},
		Blocked:    []PumpDecision{},
		DryRun:     p.cfg.DryRun,
	}

	items, err := LoadFrontierQueue(p.cfg.QueuePath)
	if err != nil {
		return report, err
	}

	var poolStatus ExecutorPoolStatus
	if p.exec != nil {
		poolStatus, err = p.exec.Status(ctx)
		if err != nil {
			report.CircuitOpen = true
			return report, fmt.Errorf("executor status check failed: %w", err)
		}
		if poolStatus.IsCircuitOpen() {
			report.CircuitOpen = true
			return report, nil
		}
	}

	existingTasks, simLocks, cpActive := p.snapshotControlPlaneForPump()
	activeSlots := max(cpActive, poolStatus.ActiveCount)
	maxSlots := p.resolveMaxSlots(poolStatus.MaxSlots)
	windowBounded := poolStatus.WindowBudget > 0
	windowRemaining := max(0, poolStatus.WindowBudget-poolStatus.WindowUsed)
	nowUTC := time.Now().UTC().Format(time.RFC3339)

	for _, item := range filterAndSortReadyItems(items) {
		report.Evaluated++
		taskID := item.ResolvedTaskID()
		repo := strings.TrimSpace(item.Repo)
		domains := item.ResolvedWriteDomains()

		if taskID == "" || repo == "" || len(domains) == 0 {
			report.Blocked = append(report.Blocked, PumpDecision{
				TaskID: taskID, Repo: repo, Priority: item.Priority,
				Code: kguard.DenyMalformedInput, Reason: "queue item requires non-empty id, repo, and writeDomains",
			})
			continue
		}
		if existingTasks[taskID] {
			report.Skipped = append(report.Skipped, PumpDecision{
				TaskID: taskID, Repo: repo, Priority: item.Priority,
				Code: "ALREADY_ADMITTED", Reason: "task already exists in control plane event log",
			})
			continue
		}
		if verdict := p.evaluatePolicy(item, repo, domains, nowUTC); !verdict.IsAllow() {
			report.Blocked = append(report.Blocked, PumpDecision{
				TaskID: taskID, Repo: repo, Priority: item.Priority, Code: verdict.Code, Reason: verdict.Reason,
			})
			continue
		}

		lockTable := simLocks[repo]
		if lockTable == nil {
			lockTable = swarm.NewWriteLockTable()
			simLocks[repo] = lockTable
		}
		if err := lockTable.Acquire(taskID, domains); err != nil {
			report.Skipped = append(report.Skipped, PumpDecision{
				TaskID: taskID, Repo: repo, Priority: item.Priority,
				Code: kguard.DenyWriteDomainOverlap, Reason: err.Error(),
			})
			continue
		}
		if activeSlots >= maxSlots {
			lockTable.Release(taskID)
			report.Skipped = append(report.Skipped, PumpDecision{
				TaskID: taskID, Repo: repo, Priority: item.Priority,
				Code: "EXECUTOR_SLOTS_FULL", Reason: fmt.Sprintf("active slots %d reached cap %d", activeSlots, maxSlots),
			})
			continue
		}
		if windowBounded && windowRemaining <= 0 {
			lockTable.Release(taskID)
			report.Skipped = append(report.Skipped, PumpDecision{
				TaskID: taskID, Repo: repo, Priority: item.Priority,
				Code: "WINDOW_BUDGET_EXHAUSTED", Reason: "executor window budget exhausted",
			})
			continue
		}
		if p.cfg.DryRun {
			existingTasks[taskID] = true
			activeSlots++
			if windowBounded {
				windowRemaining--
			}
			report.Dispatched = append(report.Dispatched, PumpDecision{
				TaskID: taskID, Repo: repo, Priority: item.Priority, Reason: "dry-run eligible",
			})
			continue
		}

		halt := p.admitAndDispatch(ctx, item, taskID, repo, domains, lockTable, existingTasks, &report)
		if halt {
			break
		}
		if existingTasks[taskID] {
			activeSlots++
			if windowBounded {
				windowRemaining--
			}
		}
	}

	report.ActiveSlots = activeSlots
	report.MaxSlots = maxSlots
	return report, nil
}

func (p *AutoPump) admitAndDispatch(
	ctx context.Context,
	item FrontierQueueItem,
	taskID, repo string,
	domains []string,
	lockTable *swarm.WriteLockTable,
	existingTasks map[string]bool,
	report *PumpReport,
) bool {
	if _, err := p.cp.AdmitTask(taskID, repo, p.cfg.Owner, domains); err != nil {
		lockTable.Release(taskID)
		if strings.Contains(err.Error(), kguard.DenyWriteDomainOverlap) || errors.Is(err, ErrTaskAlreadyExists) {
			report.Skipped = append(report.Skipped, PumpDecision{
				TaskID: taskID, Repo: repo, Priority: item.Priority,
				Code: kguard.DenyWriteDomainOverlap, Reason: err.Error(),
			})
		} else {
			report.Blocked = append(report.Blocked, PumpDecision{
				TaskID: taskID, Repo: repo, Priority: item.Priority, Code: "ADMIT_FAILED", Reason: err.Error(),
			})
		}
		return false
	}

	handle, dispatchErr := p.exec.Submit(ctx, ExecutionSpec{
		TaskID: taskID, Repo: repo, WriteDomains: domains, Command: item.Command, Env: item.Env,
	})
	if dispatchErr != nil {
		lockTable.Release(taskID)
		if errors.Is(dispatchErr, ErrExecutorCircuitOpen) {
			_, _ = p.cp.Transition(Event{
				TaskID: taskID, Repo: repo, Type: "task.circuit_broken",
				Owner: p.cfg.Owner, StateClass: ClassControlPlane, ToState: StateCircuitBroken, Reason: dispatchErr.Error(),
			})
			report.CircuitOpen = true
			report.Blocked = append(report.Blocked, PumpDecision{
				TaskID: taskID, Repo: repo, Priority: item.Priority, Code: "CIRCUIT_OPEN", Reason: dispatchErr.Error(),
			})
			return true
		}
		_, _ = p.cp.Transition(Event{
			TaskID: taskID, Repo: repo, Type: "task.dispatch_failed",
			Owner: p.cfg.Owner, StateClass: ClassControlPlane, ToState: StateRejected, Reason: dispatchErr.Error(),
		})
		report.Blocked = append(report.Blocked, PumpDecision{
			TaskID: taskID, Repo: repo, Priority: item.Priority, Code: "DISPATCH_FAILED", Reason: dispatchErr.Error(),
		})
		return false
	}

	if _, err := p.cp.Transition(Event{
		TaskID: taskID, Repo: repo, Type: "task.dispatched",
		Owner: p.cfg.Owner, StateClass: ClassControlPlane, ToState: StateDispatched,
		Payload: map[string]string{"remoteId": handle.RemoteID},
	}); err != nil {
		lockTable.Release(taskID)
		report.Blocked = append(report.Blocked, PumpDecision{
			TaskID: taskID, Repo: repo, Priority: item.Priority, Code: "TRANSITION_FAILED", Reason: err.Error(),
		})
		return false
	}

	existingTasks[taskID] = true
	report.Dispatched = append(report.Dispatched, PumpDecision{
		TaskID: taskID, Repo: repo, Priority: item.Priority, RemoteID: handle.RemoteID,
	})
	return false
}

func (p *AutoPump) resolveMaxSlots(executorMax int) int {
	limit := p.cfg.MaxSlots
	if executorMax > 0 && (limit <= 0 || executorMax < limit) {
		limit = executorMax
	}
	if limit <= 0 {
		limit = defaultAutoPumpMaxSlots
	}
	return limit
}

func (p *AutoPump) snapshotControlPlaneForPump() (map[string]bool, map[string]*swarm.WriteLockTable, int) {
	p.cp.mu.Lock()
	defer p.cp.mu.Unlock()

	existing := make(map[string]bool, len(p.cp.state.Tasks))
	active := 0
	for id, rec := range p.cp.state.Tasks {
		existing[id] = true
		if !IsTerminalState(rec.State) {
			active++
		}
	}
	simLocks := make(map[string]*swarm.WriteLockTable, len(p.cp.locks))
	for repo, tbl := range p.cp.locks {
		cloned := swarm.NewWriteLockTable()
		for owner, prefixes := range tbl.Snapshot() {
			_ = cloned.Acquire(owner, prefixes)
		}
		simLocks[repo] = cloned
	}
	return existing, simLocks, active
}

func (p *AutoPump) evaluatePolicy(item FrontierQueueItem, repo string, domains []string, nowUTC string) kguard.GateVerdict {
	inlineText := item.ResolvedInlineText()
	for _, domain := range domains {
		if isSensitiveSecretPath(domain) {
			return kguard.DenyVerdict(kguard.DenySensitiveSecretFile, "sensitive secret path forbidden: "+domain)
		}
	}
	if secrets := crypto.DetectSensitivePatterns(inlineText); len(secrets) > 0 {
		return kguard.DenyVerdict(kguard.DenyPublicEgressLeak, "sensitive secret pattern detected: "+strings.Join(secrets, ", "))
	}
	p.cp.mu.Lock()
	gate := p.cp.gate
	p.cp.mu.Unlock()
	if gate == nil {
		return kguard.AllowVerdict()
	}
	admitGate := *gate
	admitGate.Envelope.RequireSignedReceipt = false
	return admitGate.Evaluate(kguard.PolicyEvaluationRequest{
		Repo: repo, PublicEgress: item.ResolvedPublicEgress(), ModifiedPaths: domains,
		InlineText: inlineText, Argv: item.Command, NowUTC: nowUTC,
	})
}

func isSensitiveSecretPath(raw string) bool {
	norm := strings.ToLower(strings.TrimSpace(strings.ReplaceAll(raw, "\\", "/")))
	base := filepath.Base(norm)
	if base == ".env" || strings.HasPrefix(base, ".env.") || base == "id_rsa" || base == "id_ed25519" {
		return true
	}
	for _, ext := range []string{".pem", ".key", ".p12", ".pfx"} {
		if strings.HasSuffix(base, ext) {
			return true
		}
	}
	return strings.Contains(norm, "/.ssh/") || strings.HasPrefix(norm, ".ssh/")
}

func filterAndSortReadyItems(items []FrontierQueueItem) []FrontierQueueItem {
	ready := make([]FrontierQueueItem, 0, len(items))
	for _, item := range items {
		if strings.ToLower(strings.TrimSpace(item.Status)) == "ready" {
			ready = append(ready, item)
		}
	}
	sort.SliceStable(ready, func(i, j int) bool {
		if ready[i].Priority != ready[j].Priority {
			return ready[i].Priority < ready[j].Priority
		}
		return ready[i].ResolvedTaskID() < ready[j].ResolvedTaskID()
	})
	return ready
}
