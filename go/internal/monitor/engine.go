package monitor

import (
	"context"
	"errors"
	"fmt"
	"path"
	"sort"
	"strings"
	"sync"
	"time"
)

const (
	DefaultReconcileInterval = 30 * time.Second
	DefaultRemediator        = "auto-remediator"
)

type ComplianceError struct {
	Code       int
	Violations []string
}

func (e *ComplianceError) Error() string {
	return fmt.Sprintf("HTTP %d: %s", e.Code, strings.Join(e.Violations, "; "))
}

type DispatchRequest struct {
	TaskID        string
	What          string
	Why           string
	ExecutableDoD []string
	WriteDomains  []string
	Assignee      string
}

type ComplianceEvent struct {
	Kind        string
	Fingerprint string
	Severity    string
	Summary     string
	Assignee    string
	Timestamp   time.Time
}

type HealthSnapshot struct {
	StaleProcesses    []string
	ZombieWorktrees   []string
	HotPoolActive     bool
	HotPoolReuseRate  float64
	ConfigDrifted     bool
	ConfigDriftDetail string
}

type Alert struct {
	Fingerprint string
	Severity    string
	Summary     string
	Assignee    string
	Count       int
	Open        bool
	FirstSeen   time.Time
	LastSeen    time.Time
	ResolvedAt  time.Time
}

type Engine struct {
	mu     sync.Mutex
	alerts map[string]*Alert
	nowFn  func() time.Time
}

func NewEngine() *Engine {
	return &Engine{
		alerts: make(map[string]*Alert),
		nowFn:  time.Now,
	}
}

func normalizeDomain(raw string) (string, error) {
	trimmed := strings.TrimSpace(raw)
	if trimmed == "" {
		return "", errors.New("empty write domain")
	}
	cleaned := path.Clean(strings.ReplaceAll(trimmed, "\\", "/"))
	cleaned = strings.TrimPrefix(cleaned, "./")
	cleaned = strings.TrimSuffix(cleaned, "/")
	if cleaned == "" || cleaned == "." || cleaned == ".." || strings.HasPrefix(cleaned, "../") || strings.HasPrefix(cleaned, "/") {
		return "", errors.New("invalid relative write domain")
	}
	return cleaned, nil
}

func domainsOverlap(a, b string) bool {
	if a == b {
		return true
	}
	return strings.HasPrefix(b, a+"/") || strings.HasPrefix(a, b+"/")
}

func (e *Engine) PreDispatchCheck(req DispatchRequest) *ComplianceError {
	var violations []string
	if strings.TrimSpace(req.TaskID) == "" {
		violations = append(violations, "TaskID must not be empty")
	}
	if strings.TrimSpace(req.What) == "" {
		violations = append(violations, "What must not be empty")
	}
	if strings.TrimSpace(req.Why) == "" {
		violations = append(violations, "Why must not be empty")
	}
	hasDoD := false
	for _, d := range req.ExecutableDoD {
		if strings.TrimSpace(d) != "" {
			hasDoD = true
			break
		}
	}
	if !hasDoD {
		violations = append(violations, "ExecutableDoD must not be empty")
	}
	if strings.EqualFold(strings.TrimSpace(req.Assignee), "human") {
		violations = append(violations, "system tasks and alerts must not be assigned to human")
	}

	normalized := make([]string, 0, len(req.WriteDomains))
	for _, raw := range req.WriteDomains {
		norm, err := normalizeDomain(raw)
		if err != nil {
			violations = append(violations, "invalid write domain: "+raw)
			continue
		}
		for _, prev := range normalized {
			if domainsOverlap(prev, norm) {
				violations = append(violations, "overlapping write domains: "+prev+" and "+norm)
			}
		}
		normalized = append(normalized, norm)
	}

	if len(violations) > 0 {
		return &ComplianceError{
			Code:       422,
			Violations: violations,
		}
	}
	return nil
}

func (e *Engine) EvaluateEvent(ev ComplianceEvent) error {
	if strings.EqualFold(strings.TrimSpace(ev.Assignee), "human") {
		return errors.New("forbidden assignment of system alert to human")
	}
	fp := strings.TrimSpace(ev.Fingerprint)
	if fp == "" {
		fp = strings.TrimSpace(ev.Kind)
	}
	if fp == "" {
		return errors.New("compliance event requires fingerprint or kind")
	}
	if ev.Kind == "health_recovered" {
		e.ResolveAlert(fp)
		return nil
	}
	severity := strings.TrimSpace(ev.Severity)
	if severity == "" {
		severity = "warn"
	}
	summary := strings.TrimSpace(ev.Summary)
	if summary == "" {
		summary = ev.Kind
	}
	e.ReportAlert(fp, severity, summary)
	return nil
}

func (e *Engine) ReportAlert(fingerprint, severity, summary string) Alert {
	fp := strings.TrimSpace(fingerprint)
	if fp == "" {
		fp = "unnamed-alert"
	}
	sev := strings.TrimSpace(severity)
	if sev == "" {
		sev = "warn"
	}
	sum := strings.TrimSpace(summary)

	e.mu.Lock()
	defer e.mu.Unlock()
	now := e.nowFn()
	if existing, ok := e.alerts[fp]; ok && existing.Open {
		existing.Count++
		existing.Severity = sev
		if sum != "" {
			existing.Summary = sum
		}
		existing.Assignee = DefaultRemediator
		existing.LastSeen = now
		return *existing
	}
	alert := &Alert{
		Fingerprint: fp,
		Severity:    sev,
		Summary:     sum,
		Assignee:    DefaultRemediator,
		Count:       1,
		Open:        true,
		FirstSeen:   now,
		LastSeen:    now,
	}
	e.alerts[fp] = alert
	return *alert
}

func (e *Engine) AssignAlert(fingerprint, assignee string) error {
	target := strings.TrimSpace(assignee)
	if target == "" || strings.EqualFold(target, "human") {
		return errors.New("hard invariant violation: alert assignee must not be human")
	}
	e.mu.Lock()
	defer e.mu.Unlock()
	alert, ok := e.alerts[strings.TrimSpace(fingerprint)]
	if !ok {
		return errors.New("alert not found")
	}
	alert.Assignee = target
	return nil
}

func (e *Engine) ResolveAlert(fingerprint string) bool {
	e.mu.Lock()
	defer e.mu.Unlock()
	alert, ok := e.alerts[strings.TrimSpace(fingerprint)]
	if !ok || !alert.Open {
		return false
	}
	alert.Open = false
	alert.ResolvedAt = e.nowFn()
	return true
}

func (e *Engine) GetAlert(fingerprint string) (Alert, bool) {
	e.mu.Lock()
	defer e.mu.Unlock()
	alert, ok := e.alerts[strings.TrimSpace(fingerprint)]
	if !ok {
		return Alert{}, false
	}
	return *alert, true
}

func (e *Engine) OpenAlerts() []Alert {
	e.mu.Lock()
	defer e.mu.Unlock()
	var out []Alert
	for _, a := range e.alerts {
		if a.Open {
			out = append(out, *a)
		}
	}
	sort.Slice(out, func(i, j int) bool {
		return out[i].Fingerprint < out[j].Fingerprint
	})
	return out
}

func (e *Engine) applySnapshot(snap HealthSnapshot) {
	if len(snap.StaleProcesses) > 0 {
		e.ReportAlert("reconcile:stale-process", "critical", "stale processes detected: "+strings.Join(snap.StaleProcesses, ","))
	} else {
		e.ResolveAlert("reconcile:stale-process")
	}

	if len(snap.ZombieWorktrees) > 0 {
		e.ReportAlert("reconcile:zombie-worktree", "warn", "zombie worktrees detected: "+strings.Join(snap.ZombieWorktrees, ","))
	} else {
		e.ResolveAlert("reconcile:zombie-worktree")
	}

	if snap.HotPoolActive && snap.HotPoolReuseRate <= 0 {
		e.ReportAlert("reconcile:hot-pool-reuse-zero", "critical", "hot-pool reuse rate dropped to zero")
	} else {
		e.ResolveAlert("reconcile:hot-pool-reuse-zero")
	}

	if snap.ConfigDrifted {
		detail := strings.TrimSpace(snap.ConfigDriftDetail)
		if detail == "" {
			detail = "runtime config drift detected"
		}
		e.ReportAlert("reconcile:config-drift", "warn", detail)
	} else {
		e.ResolveAlert("reconcile:config-drift")
	}
}

func (e *Engine) Reconcile(ctx context.Context, interval time.Duration, probeFn func(context.Context) (HealthSnapshot, error)) error {
	if probeFn == nil {
		return errors.New("probeFn must not be nil")
	}
	if interval <= 0 {
		interval = DefaultReconcileInterval
	}

	runProbe := func() {
		snap, err := probeFn(ctx)
		if err != nil {
			if ctx.Err() == nil {
				e.ReportAlert("reconcile:probe-error", "warn", err.Error())
			}
			return
		}
		e.ResolveAlert("reconcile:probe-error")
		e.applySnapshot(snap)
	}

	runProbe()
	ticker := time.NewTicker(interval)
	defer ticker.Stop()

	for {
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-ticker.C:
			runProbe()
		}
	}
}
