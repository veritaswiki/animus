package flywheel

import (
	"encoding/json"
	"fmt"
	"sort"
	"sync"
	"time"

	"github.com/veritaswiki/animus/go/internal/kguard"
)

type ServerConfig struct {
	ListenAddr        string
	AllowNonLoopback  bool
	LegacyDir         string
	AuthToken         string
	ControlPlaneOwner string
	ApproverOwner     string
}

type HealthResponse struct {
	Status           string `json:"status"`
	Owner            string `json:"owner"`
	ActiveWriteLocks int    `json:"activeWriteLocks"`
	SSESubscribers   int    `json:"sseSubscribers"`
	LastSeq          uint64 `json:"lastSeq"`
}

type WriteLockEntry struct {
	Repo     string   `json:"repo"`
	TaskID   string   `json:"taskId"`
	Prefixes []string `json:"prefixes"`
}

type ApprovalItem struct {
	ID              string `json:"id"`
	Title           string `json:"title,omitempty"`
	TaskID          string `json:"taskId,omitempty"`
	Repo            string `json:"repo,omitempty"`
	State           string `json:"state,omitempty"`
	Severity        string `json:"severity,omitempty"`
	Reason          string `json:"reason,omitempty"`
	Source          string `json:"source"`
	RequiresReceipt bool   `json:"requiresReceipt"`
	Actionable      bool   `json:"actionable"`
	Count           int    `json:"count"`
}

type ExecutorOverview struct {
	ActiveCount  int    `json:"activeCount"`
	QueuedCount  int    `json:"queuedCount"`
	MaxSlots     int    `json:"maxSlots"`
	CircuitState string `json:"circuitState"`
	WindowBudget int    `json:"windowBudget"`
	WindowUsed   int    `json:"windowUsed"`
	Owner        string `json:"owner"`
}

type MetricsOverview struct {
	TotalTasks          int     `json:"totalTasks"`
	ActiveTasks         int     `json:"activeTasks"`
	ActiveWriteLocks    int     `json:"activeWriteLocks"`
	PendingApprovals    int     `json:"pendingApprovals"`
	DeduplicatedAlerts  int     `json:"deduplicatedAlerts"`
	VerifiedLandingRate float64 `json:"verifiedLandingRate"`
	LastSeq             uint64  `json:"lastSeq"`
	EventCount          int     `json:"eventCount"`
	LegacyConfigured    bool    `json:"legacyConfigured"`
}

type OverviewResponse struct {
	Rings        []RingSummary    `json:"rings"`
	Tasks        []TaskRecord     `json:"tasks"`
	WriteLocks   []WriteLockEntry `json:"writeLocks"`
	Approvals    []ApprovalItem   `json:"approvals"`
	Executor     ExecutorOverview `json:"executor"`
	Metrics      MetricsOverview  `json:"metrics"`
	RecentEvents []Event          `json:"recentEvents"`
	Warnings     []string         `json:"warnings,omitempty"`
}

type AdmitRequest struct {
	TaskID       string   `json:"taskId"`
	Repo         string   `json:"repo"`
	Owner        string   `json:"owner,omitempty"`
	WriteDomains []string `json:"writeDomains"`
	PublicEgress bool     `json:"publicEgress,omitempty"`
	InlineText   string   `json:"inlineText,omitempty"`
	Argv         []string `json:"argv,omitempty"`
}

type ApproveRequest struct {
	TaskID        string              `json:"taskId"`
	Action        string              `json:"action"`
	Approver      string              `json:"approver,omitempty"`
	Reason        string              `json:"reason,omitempty"`
	Repo          string              `json:"repo,omitempty"`
	PublicEgress  bool                `json:"publicEgress,omitempty"`
	ModifiedPaths []string            `json:"modifiedPaths,omitempty"`
	Receipt       *kguard.GateReceipt `json:"receipt,omitempty"`
}

type apiError struct {
	Error string `json:"error"`
	Code  string `json:"code,omitempty"`
}

type sseMessage struct {
	Event string
	Data  []byte
}

type sseHub struct {
	mu   sync.Mutex
	subs map[chan sseMessage]struct{}
}

func (h *sseHub) subscribe() chan sseMessage {
	ch := make(chan sseMessage, 8)
	h.mu.Lock()
	h.subs[ch] = struct{}{}
	h.mu.Unlock()
	return ch
}

func (h *sseHub) unsubscribe(ch chan sseMessage) {
	h.mu.Lock()
	delete(h.subs, ch)
	h.mu.Unlock()
}

func (h *sseHub) count() int {
	h.mu.Lock()
	defer h.mu.Unlock()
	return len(h.subs)
}

func (h *sseHub) broadcast(event string, data []byte) {
	msg := sseMessage{Event: event, Data: data}
	h.mu.Lock()
	defer h.mu.Unlock()
	for ch := range h.subs {
		select {
		case ch <- msg:
		default:
		}
	}
}

func (s *CockpitServer) broadcastOverview() {
	if raw, err := json.Marshal(s.buildOverview()); err == nil {
		s.hub.broadcast("overview", raw)
	}
}

func (cp *ControlPlane) RecentEvents(limit int) ([]Event, error) {
	cp.mu.Lock()
	defer cp.mu.Unlock()
	events, err := cp.log.ReadAll()
	if err != nil {
		return nil, err
	}
	if events == nil {
		return []Event{}, nil
	}
	if limit > 0 && len(events) > limit {
		events = events[len(events)-limit:]
	}
	return events, nil
}

func (cp *ControlPlane) snapshotSummary(defaultOwner string) ([]WriteLockEntry, uint64, string) {
	cp.mu.Lock()
	defer cp.mu.Unlock()
	repos := make([]string, 0, len(cp.locks))
	for repo := range cp.locks {
		repos = append(repos, repo)
	}
	sort.Strings(repos)
	locks := make([]WriteLockEntry, 0)
	for _, repo := range repos {
		snap := cp.locks[repo].Snapshot()
		owners := make([]string, 0, len(snap))
		for id := range snap {
			owners = append(owners, id)
		}
		sort.Strings(owners)
		for _, id := range owners {
			locks = append(locks, WriteLockEntry{Repo: repo, TaskID: id, Prefixes: snap[id]})
		}
	}
	owner := cp.owners[ClassControlPlane]
	if owner == "" {
		owner = defaultOwner
	}
	return locks, cp.state.LastSeq, owner
}

func (cp *ControlPlane) EvaluateAdmissionGate(req AdmitRequest) kguard.GateVerdict {
	cp.mu.Lock()
	gate := cp.gate
	cp.mu.Unlock()
	if gate == nil {
		return kguard.AllowVerdict()
	}
	admitGate := *gate
	admitGate.Envelope.RequireSignedReceipt = false
	return admitGate.Evaluate(kguard.PolicyEvaluationRequest{
		Repo: req.Repo, PublicEgress: req.PublicEgress, ModifiedPaths: req.WriteDomains,
		InlineText: req.InlineText, Argv: req.Argv, NowUTC: time.Now().UTC().Format(time.RFC3339),
	})
}

func (cp *ControlPlane) BuildOverview(legacyDir, defaultOwner string, execStatus *ExecutorPoolStatus) OverviewResponse {
	tasks := cp.Status()
	if tasks == nil {
		tasks = []TaskRecord{}
	}
	locks, lastSeq, owner := cp.snapshotSummary(defaultOwner)
	cp.mu.Lock()
	eventCount := cp.state.EventCount
	requireReceipt := cp.gate != nil && cp.gate.Envelope.RequireSignedReceipt
	cp.mu.Unlock()

	recent, _ := cp.RecentEvents(maxRecentEvents)
	legacy, legacyErr := ReadLegacySnapshot(legacyDir)
	warnings := append([]string(nil), legacy.Warnings...)
	if legacyErr != nil && len(warnings) == 0 {
		warnings = append(warnings, legacyErr.Error())
	}

	activeTasks := 0
	approvals := make([]ApprovalItem, 0)
	for _, t := range tasks {
		if !IsTerminalState(t.State) {
			activeTasks++
		}
		if t.State == StateAwaitingApproval || t.State == StateVerified {
			reason := t.Reason
			if reason == "" {
				reason = "awaiting red-light approval"
			}
			approvals = append(approvals, ApprovalItem{
				ID: "task:" + t.TaskID, TaskID: t.TaskID, Repo: t.Repo, State: string(t.State),
				Severity: "warning", Reason: reason, Source: "control-plane",
				RequiresReceipt: requireReceipt, Actionable: true, Count: 1,
			})
		}
	}
	for _, a := range legacy.Alerts {
		reason := a.Detail
		if reason == "" {
			reason = a.Title
		}
		approvals = append(approvals, ApprovalItem{ID: "alert:" + a.Key, Title: a.Title, Severity: a.Severity, Reason: reason, Source: a.Source, Count: a.Count})
	}
	rings := append([]RingSummary(nil), legacy.Rings...)
	if len(rings) >= 1 && rings[0].Status == "unconfigured" {
		rings[0] = RingSummary{Ring: 1, Name: "Control Plane & Queue", Status: "healthy", Detail: fmt.Sprintf("%d active tasks · %d locks", activeTasks, len(locks)), Source: "control-plane"}
	}
	execOverview := ExecutorOverview{
		ActiveCount: legacy.Executor.ActiveCount, QueuedCount: legacy.Executor.QueuedCount, MaxSlots: legacy.Executor.MaxSlots,
		CircuitState: legacy.Executor.CircuitState, WindowBudget: legacy.Executor.WindowBudget, WindowUsed: legacy.Executor.WindowUsed, Owner: owner,
	}
	if execStatus != nil {
		execOverview.ActiveCount = execStatus.ActiveCount
		execOverview.QueuedCount = execStatus.QueuedCount
		execOverview.MaxSlots = execStatus.MaxSlots
		execOverview.CircuitState = execStatus.CircuitState
		execOverview.WindowBudget = execStatus.WindowBudget
		execOverview.WindowUsed = execStatus.WindowUsed
		if len(rings) >= 2 {
			r2Status := "healthy"
			if execStatus.IsCircuitOpen() {
				r2Status = "halted"
			} else if execStatus.CircuitState == CircuitHalfOpen || !execStatus.Healthy {
				r2Status = "degraded"
			}
			rings[1] = RingSummary{
				Ring: 2, Name: "Executor Pool", Status: r2Status,
				Detail: fmt.Sprintf("active %d/%d · queued %d · circuit %s", execStatus.ActiveCount, execStatus.MaxSlots, execStatus.QueuedCount, execStatus.CircuitState),
				Source: "http-executor",
			}
		}
	}
	if len(rings) >= 4 && rings[3].Status == "unconfigured" && len(approvals) > 0 {
		rings[3] = RingSummary{Ring: 4, Name: "Compliance & Approvals", Status: "degraded", Detail: fmt.Sprintf("%d pending approval(s)", len(approvals)), Source: "control-plane"}
	}
	return OverviewResponse{
		Rings: rings, Tasks: tasks, WriteLocks: locks, Approvals: approvals,
		Executor: execOverview,
		Metrics: MetricsOverview{
			TotalTasks: len(tasks), ActiveTasks: activeTasks, ActiveWriteLocks: len(locks), PendingApprovals: len(approvals),
			DeduplicatedAlerts: legacy.Metrics.DeduplicatedAlerts, VerifiedLandingRate: legacy.Metrics.VerifiedLandingRate,
			LastSeq: lastSeq, EventCount: eventCount, LegacyConfigured: legacy.Configured,
		},
		RecentEvents: recent, Warnings: warnings,
	}
}

func (s *CockpitServer) snapshotControlPlaneSummary() ([]WriteLockEntry, uint64, string) {
	return s.cp.snapshotSummary(s.cfg.ControlPlaneOwner)
}

func (s *CockpitServer) buildOverview() OverviewResponse {
	return s.cp.BuildOverview(s.cfg.LegacyDir, s.cfg.ControlPlaneOwner, nil)
}
