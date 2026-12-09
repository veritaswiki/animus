package flywheel

import (
	"bufio"
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"math"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"time"
)

const (
	maxLegacyFileBytes           int64 = 4 << 20
	maxLegacyBlackboardLines           = 2000
	legacyOrchestratorFile             = "orchestrator-state.json"
	legacyOrchestratorConfigFile       = "orchestrator-config.json"
	legacyQueueFile                    = "true-frontier-queue.json"
	legacyBlackboardFile               = "flywheel-blackboard.jsonl"
	legacyComplianceFile               = "compliance-monitor-latest.json"
)

var (
	ErrLegacySymlinkRejected = errors.New("legacy snapshot symlink rejected")
	ErrLegacyFileTooLarge    = errors.New("legacy snapshot exceeds size cap")
)

type RingSummary struct {
	Ring   int    `json:"ring"`
	Name   string `json:"name"`
	Status string `json:"status"`
	Detail string `json:"detail"`
	Source string `json:"source"`
}

type LegacyExecutorSummary struct {
	ActiveCount  int    `json:"activeCount"`
	QueuedCount  int    `json:"queuedCount"`
	MaxSlots     int    `json:"maxSlots"`
	CircuitState string `json:"circuitState"`
	WindowBudget int    `json:"windowBudget"`
	WindowUsed   int    `json:"windowUsed"`
}

type LegacyMetricsSummary struct {
	DeduplicatedAlerts  int     `json:"deduplicatedAlerts"`
	VerifiedLandingRate float64 `json:"verifiedLandingRate"`
	VerifiedCount       int     `json:"verifiedCount"`
	TotalLandings       int     `json:"totalLandings"`
	QueueDepth          int     `json:"queueDepth"`
	BlackboardEntries   int     `json:"blackboardEntries"`
}

type LegacyAlert struct {
	Key      string `json:"key"`
	Severity string `json:"severity"`
	Title    string `json:"title"`
	Detail   string `json:"detail,omitempty"`
	Count    int    `json:"count"`
	Source   string `json:"source"`
}

type LegacySnapshot struct {
	Configured     bool                  `json:"configured"`
	AvailableFiles []string              `json:"availableFiles"`
	Warnings       []string              `json:"warnings,omitempty"`
	Rings          []RingSummary         `json:"rings"`
	Executor       LegacyExecutorSummary `json:"executor"`
	Metrics        LegacyMetricsSummary  `json:"metrics"`
	Alerts         []LegacyAlert         `json:"alerts"`
}

func EmptyLegacySnapshot() LegacySnapshot {
	return LegacySnapshot{
		Configured:     false,
		AvailableFiles: []string{},
		Rings: []RingSummary{
			{Ring: 1, Name: "Control Plane & Queue", Status: "unconfigured", Detail: "no snapshot source", Source: "none"},
			{Ring: 2, Name: "Executor Pool", Status: "unconfigured", Detail: "no snapshot source", Source: "none"},
			{Ring: 3, Name: "Verification & Blackboard", Status: "unconfigured", Detail: "no snapshot source", Source: "none"},
			{Ring: 4, Name: "Compliance & Approvals", Status: "unconfigured", Detail: "no snapshot source", Source: "none"},
		},
		Executor: LegacyExecutorSummary{CircuitState: "unconfigured"},
		Alerts:   []LegacyAlert{},
	}
}

func ReadLegacySnapshot(dir string) (LegacySnapshot, error) {
	snap := EmptyLegacySnapshot()
	trimmed := strings.TrimSpace(dir)
	if trimmed == "" {
		return snap, nil
	}
	cleanDir := filepath.Clean(trimmed)
	dirInfo, err := os.Lstat(cleanDir)
	if err != nil {
		if os.IsNotExist(err) {
			snap.Warnings = append(snap.Warnings, "legacy directory not found")
		} else {
			snap.Warnings = append(snap.Warnings, "legacy directory unreadable")
		}
		return snap, nil
	}
	if dirInfo.Mode()&os.ModeSymlink != 0 {
		snap.Warnings = append(snap.Warnings, "legacy directory symlink rejected")
		return snap, fmt.Errorf("%w: directory", ErrLegacySymlinkRejected)
	}
	if !dirInfo.IsDir() {
		snap.Warnings = append(snap.Warnings, "legacy path is not a directory")
		return snap, nil
	}
	snap.Configured = true
	var symlinkErr error
	loaders := []struct {
		name  string
		apply func(*LegacySnapshot, []byte)
	}{
		{legacyOrchestratorFile, applyOrchestratorSnapshot},
		{legacyOrchestratorConfigFile, applyOrchestratorConfigSnapshot},
		{legacyQueueFile, applyQueueSnapshot},
		{legacyBlackboardFile, applyBlackboardSnapshot},
		{legacyComplianceFile, applyComplianceSnapshot},
	}
	for _, loader := range loaders {
		raw, ok, readErr := readBoundedRegularFile(filepath.Join(cleanDir, loader.name))
		if readErr != nil {
			if errors.Is(readErr, ErrLegacySymlinkRejected) && symlinkErr == nil {
				symlinkErr = readErr
			}
			snap.Warnings = append(snap.Warnings, readErr.Error())
			continue
		}
		if ok {
			snap.AvailableFiles = append(snap.AvailableFiles, loader.name)
			loader.apply(&snap, raw)
		}
	}
	sort.Strings(snap.AvailableFiles)
	return snap, symlinkErr
}

func readBoundedRegularFile(fullPath string) ([]byte, bool, error) {
	base := filepath.Base(fullPath)
	info, err := os.Lstat(fullPath)
	if err != nil {
		if os.IsNotExist(err) {
			return nil, false, nil
		}
		return nil, false, fmt.Errorf("stat %s: %w", base, err)
	}
	if info.Mode()&os.ModeSymlink != 0 {
		return nil, false, fmt.Errorf("%w: %s", ErrLegacySymlinkRejected, base)
	}
	if !info.Mode().IsRegular() {
		return nil, false, fmt.Errorf("non-regular legacy file skipped: %s", base)
	}
	if info.Size() > maxLegacyFileBytes {
		return nil, false, fmt.Errorf("%w: %s", ErrLegacyFileTooLarge, base)
	}
	f, err := os.Open(fullPath)
	if err != nil {
		return nil, false, fmt.Errorf("open %s: %w", base, err)
	}
	defer func() { _ = f.Close() }()
	data, err := io.ReadAll(io.LimitReader(f, maxLegacyFileBytes+1))
	if err != nil {
		return nil, false, fmt.Errorf("read %s: %w", base, err)
	}
	if int64(len(data)) > maxLegacyFileBytes {
		return nil, false, fmt.Errorf("%w: %s", ErrLegacyFileTooLarge, base)
	}
	return data, true, nil
}

func applyOrchestratorSnapshot(snap *LegacySnapshot, raw []byte) {
	var doc map[string]any
	if err := json.Unmarshal(raw, &doc); err != nil || doc == nil {
		snap.Warnings = append(snap.Warnings, "malformed "+legacyOrchestratorFile)
		snap.Rings[1] = RingSummary{Ring: 2, Name: "Executor Pool", Status: "degraded", Detail: "malformed snapshot", Source: legacyOrchestratorFile}
		return
	}
	active := firstInt(doc, "activeCount", "active_count", "activeExecutors", "active_executors", "inFlight", "in_flight")
	if active == 0 {
		if arr, ok := firstSlice(doc, "active", "activeTasks", "active_tasks", "running"); ok {
			active = len(arr)
		}
	}
	queued := firstInt(doc, "queuedCount", "queued_count", "queuedTasks", "queued_tasks")
	if queued == 0 {
		if arr, ok := firstSlice(doc, "queued", "queue"); ok {
			queued = len(arr)
		}
	}
	if taskMap, ok := doc["tasks"].(map[string]any); ok {
		mapActive, mapQueued := countOrchestratorTaskMap(taskMap)
		if active == 0 {
			active = mapActive
		}
		if queued == 0 {
			queued = mapQueued
		}
	}
	circuit := strings.ToLower(strings.TrimSpace(firstString(doc, "circuitState", "circuit_state", "circuit", "status")))
	if circuit == "" {
		if cm, ok := doc["circuit"].(map[string]any); ok {
			circuit = strings.ToLower(strings.TrimSpace(firstString(cm, "state", "status")))
		}
	}
	if circuit == "" {
		circuit = "closed"
		if tripped, ok := firstBool(doc, "circuitOpen", "circuit_open", "halted"); ok && tripped {
			circuit = "open"
		}
	}
	snap.Executor.ActiveCount = active
	if queued > 0 || snap.Executor.QueuedCount == 0 {
		snap.Executor.QueuedCount = queued
	}
	if maxSlots := firstInt(doc, "maxSlots", "max_slots", "maxConcurrency", "max_concurrency", "concurrency"); maxSlots > 0 {
		snap.Executor.MaxSlots = maxSlots
	}
	if budget := firstInt(doc, "windowBudget", "window_budget", "budget", "slotBudget", "slot_budget"); budget > 0 {
		snap.Executor.WindowBudget = budget
	}
	used := firstInt(doc, "windowUsed", "window_used", "budgetUsed", "budget_used")
	if used == 0 {
		if tsList, ok := firstSlice(doc, "new_window_timestamps_ms", "dispatch_window_timestamps_ms"); ok {
			used = countRecentWindowTimestamps(tsList, time.Now().UnixMilli()-3600_000)
		}
	}
	snap.Executor.WindowUsed = used
	snap.Executor.CircuitState = circuit
	ringStatus := "healthy"
	if circuit == "open" || circuit == "halted" || circuit == "tripped" {
		ringStatus = "halted"
	} else if circuit == "degraded" || circuit == "half_open" {
		ringStatus = "degraded"
	}
	snap.Rings[1] = RingSummary{Ring: 2, Name: "Executor Pool", Status: ringStatus, Detail: fmt.Sprintf("active %d · queued %d · circuit %s", active, snap.Executor.QueuedCount, circuit), Source: legacyOrchestratorFile}
}

func applyOrchestratorConfigSnapshot(snap *LegacySnapshot, raw []byte) {
	var doc map[string]any
	if err := json.Unmarshal(raw, &doc); err != nil || doc == nil {
		return
	}
	if snap.Executor.MaxSlots == 0 {
		snap.Executor.MaxSlots = firstInt(doc, "max_concurrency", "maxConcurrency", "max_slots", "maxSlots")
	}
	if snap.Executor.WindowBudget == 0 {
		snap.Executor.WindowBudget = firstInt(doc, "max_new_windows_60m", "max_new_windows_10m", "window_budget", "windowBudget")
	}
}

func countOrchestratorTaskMap(tasks map[string]any) (int, int) {
	active, queued := 0, 0
	for _, entry := range tasks {
		m, ok := entry.(map[string]any)
		if !ok {
			continue
		}
		switch strings.ToLower(strings.TrimSpace(firstString(m, "status", "state"))) {
		case "running", "active", "dispatched", "launching":
			active++
		case "queued", "pending":
			queued++
		}
	}
	return active, queued
}

func countRecentWindowTimestamps(list []any, cutoffMs int64) int {
	count := 0
	for _, entry := range list {
		if ts, ok := entry.(float64); ok && int64(ts) >= cutoffMs {
			count++
		}
	}
	return count
}

func applyQueueSnapshot(snap *LegacySnapshot, raw []byte) {
	trimmed := bytes.TrimSpace(raw)
	if len(trimmed) == 0 {
		snap.Rings[0] = RingSummary{Ring: 1, Name: "Control Plane & Queue", Status: "healthy", Detail: "queue empty", Source: legacyQueueFile}
		return
	}
	depth, status := 0, "healthy"
	if trimmed[0] == '[' {
		var items []any
		if err := json.Unmarshal(trimmed, &items); err != nil {
			snap.Warnings = append(snap.Warnings, "malformed "+legacyQueueFile)
			snap.Rings[0] = RingSummary{Ring: 1, Name: "Control Plane & Queue", Status: "degraded", Detail: "malformed queue", Source: legacyQueueFile}
			return
		}
		depth = countQueuedItems(items)
	} else {
		var doc map[string]any
		if err := json.Unmarshal(trimmed, &doc); err != nil || doc == nil {
			snap.Warnings = append(snap.Warnings, "malformed "+legacyQueueFile)
			snap.Rings[0] = RingSummary{Ring: 1, Name: "Control Plane & Queue", Status: "degraded", Detail: "malformed queue", Source: legacyQueueFile}
			return
		}
		if items, ok := firstSlice(doc, "items", "tasks", "queue", "frontier"); ok {
			depth = countQueuedItems(items)
		} else {
			depth = firstInt(doc, "queueDepth", "queue_depth", "depth", "count")
		}
		if s := strings.ToLower(strings.TrimSpace(firstString(doc, "status"))); s == "halted" || s == "degraded" {
			status = s
		}
	}
	snap.Metrics.QueueDepth = depth
	if depth > snap.Executor.QueuedCount {
		snap.Executor.QueuedCount = depth
	}
	snap.Rings[0] = RingSummary{Ring: 1, Name: "Control Plane & Queue", Status: status, Detail: fmt.Sprintf("frontier depth %d", depth), Source: legacyQueueFile}
}

func countQueuedItems(items []any) int {
	count := 0
	for _, entry := range items {
		m, ok := entry.(map[string]any)
		if !ok {
			count++
			continue
		}
		st := strings.ToLower(strings.TrimSpace(firstString(m, "status", "state")))
		if st == "" || st == "ready" || st == "queued" || st == "pending" || st == "running" || st == "active" || st == "dispatched" {
			count++
		}
	}
	return count
}

func applyBlackboardSnapshot(snap *LegacySnapshot, raw []byte) {
	scanner := bufio.NewScanner(bytes.NewReader(raw))
	scanner.Buffer(make([]byte, 0, 16*1024), 512*1024)
	entries, totalLandings, verified, malformed := 0, 0, 0, 0
	for scanner.Scan() && entries < maxLegacyBlackboardLines {
		line := bytes.TrimSpace(scanner.Bytes())
		if len(line) == 0 {
			continue
		}
		var row map[string]any
		if err := json.Unmarshal(line, &row); err != nil || row == nil {
			malformed++
			continue
		}
		entries++
		if passed, ok := firstBool(row, "verified", "passed", "ok"); ok {
			totalLandings++
			if passed {
				verified++
			}
			continue
		}
		switch strings.ToLower(strings.TrimSpace(firstString(row, "outcome", "status", "verdict", "result"))) {
		case "verified", "passed", "merged", "allow", "ok",
			"harvested_public_pr_landed", "harvested_private_local_merged",
			"harvested_private_branch_ready", "local_harvest_verified",
			"pr_merged", "readonly_audit_consumed":
			totalLandings++
			verified++
		case "failed", "rejected", "deny", "error", "circuit_broken",
			"public_pr_land_failed", "gate_failed_consumed",
			"patch_apply_failed_consumed", "harvest_failed",
			"worktree_lost_before_harvest":
			totalLandings++
		}
	}
	snap.Metrics.BlackboardEntries, snap.Metrics.TotalLandings, snap.Metrics.VerifiedCount = entries, totalLandings, verified
	if totalLandings > 0 {
		snap.Metrics.VerifiedLandingRate = math.Round((float64(verified)/float64(totalLandings))*1000) / 10
	}
	ringStatus := "healthy"
	if malformed > 0 && entries == 0 {
		ringStatus = "degraded"
		snap.Warnings = append(snap.Warnings, "malformed "+legacyBlackboardFile)
	} else if totalLandings > 0 && verified < totalLandings {
		ringStatus = "degraded"
		if verified == 0 {
			ringStatus = "halted"
		}
	}
	snap.Rings[2] = RingSummary{Ring: 3, Name: "Verification & Blackboard", Status: ringStatus, Detail: fmt.Sprintf("%d/%d verified (%.1f%%)", verified, totalLandings, snap.Metrics.VerifiedLandingRate), Source: legacyBlackboardFile}
}

func applyComplianceSnapshot(snap *LegacySnapshot, raw []byte) {
	var doc map[string]any
	if err := json.Unmarshal(raw, &doc); err != nil || doc == nil {
		snap.Warnings = append(snap.Warnings, "malformed "+legacyComplianceFile)
		snap.Rings[3] = RingSummary{Ring: 4, Name: "Compliance & Approvals", Status: "degraded", Detail: "malformed snapshot", Source: legacyComplianceFile}
		return
	}
	dedup := make(map[string]*LegacyAlert)
	if list, ok := firstSlice(doc, "alerts", "violations", "findings", "issues"); ok {
		for _, item := range list {
			obj, ok := item.(map[string]any)
			if !ok {
				continue
			}
			key := strings.TrimSpace(firstString(obj, "fingerprint", "dedupKey", "dedup_key", "key", "id", "code", "rule_id", "title"))
			title := strings.TrimSpace(firstString(obj, "title", "rule_id", "code", "id", "message"))
			if title == "" {
				title = key
			}
			if key == "" {
				key = title
			}
			if key == "" {
				continue
			}
			sev := strings.ToLower(strings.TrimSpace(firstString(obj, "severity", "level")))
			if sev == "" {
				sev = "warning"
			}
			if existing, exists := dedup[key]; exists {
				existing.Count++
			} else {
				dedup[key] = &LegacyAlert{Key: key, Severity: sev, Title: title, Detail: strings.TrimSpace(firstString(obj, "summary", "detail", "message", "reason", "description")), Count: 1, Source: legacyComplianceFile}
			}
		}
	}
	keys := make([]string, 0, len(dedup))
	for k := range dedup {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	alerts := make([]LegacyAlert, 0, len(keys))
	hasCritical := false
	for _, k := range keys {
		a := *dedup[k]
		if a.Severity == "critical" || a.Severity == "error" || a.Severity == "red" || a.Severity == "p0_block" || a.Severity == "p0" {
			hasCritical = true
		}
		alerts = append(alerts, a)
	}
	snap.Alerts, snap.Metrics.DeduplicatedAlerts = alerts, len(alerts)
	docStatus := strings.ToLower(strings.TrimSpace(firstString(doc, "status")))
	ringStatus := "healthy"
	if docStatus == "halted" || docStatus == "fail" || docStatus == "failed" || hasCritical {
		ringStatus = "halted"
	} else if docStatus == "degraded" || docStatus == "warn" || len(alerts) > 0 {
		ringStatus = "degraded"
	}
	snap.Rings[3] = RingSummary{Ring: 4, Name: "Compliance & Approvals", Status: ringStatus, Detail: fmt.Sprintf("%d deduplicated alert(s)", len(alerts)), Source: legacyComplianceFile}
}

func firstString(m map[string]any, keys ...string) string {
	for _, k := range keys {
		if s, ok := m[k].(string); ok {
			return s
		}
	}
	return ""
}

func firstInt(m map[string]any, keys ...string) int {
	for _, k := range keys {
		switch n := m[k].(type) {
		case float64:
			return int(n)
		case int:
			return n
		case int64:
			return int(n)
		}
	}
	return 0
}

func firstBool(m map[string]any, keys ...string) (bool, bool) {
	for _, k := range keys {
		if b, ok := m[k].(bool); ok {
			return b, true
		}
	}
	return false, false
}

func firstSlice(m map[string]any, keys ...string) ([]any, bool) {
	for _, k := range keys {
		if arr, ok := m[k].([]any); ok {
			return arr, true
		}
	}
	return nil, false
}
