package monitor

import (
	"errors"
	"fmt"
	"sort"
	"strings"
	"sync"
	"time"
)

type Stage string

const (
	StageQueue   Stage = "queue"
	StageThink   Stage = "think"
	StageToolRTT Stage = "tool_rtt"
	StageVerify  Stage = "verify"
	StageHarvest Stage = "harvest"
	StageIdle    Stage = "idle"
)

func isValidStage(s Stage) bool {
	switch s {
	case StageQueue, StageThink, StageToolRTT, StageVerify, StageHarvest, StageIdle:
		return true
	default:
		return false
	}
}

type TimelineSpan struct {
	TaskID     string
	Stage      Stage
	DurationMs int64
	Landed     bool
}

type StageSummary struct {
	Stage     Stage
	TotalMs   int64
	Share     float64
	SpanCount int
}

type BottleneckProposal struct {
	TargetStage          Stage
	TargetTotalMs        int64
	TargetShare          float64
	TotalDurationMs      int64
	EffectiveLandingRate float64
	StageBreakdown       []StageSummary
	KillDate             time.Time
	AcceptanceCriteria   string
	TargetMaxShare       float64
	MinLandingRate       float64
}

type GanttLedger struct {
	mu    sync.Mutex
	spans []TimelineSpan
}

func NewGanttLedger() *GanttLedger {
	return &GanttLedger{}
}

func (g *GanttLedger) Record(span TimelineSpan) error {
	if strings.TrimSpace(span.TaskID) == "" {
		return errors.New("timeline span requires TaskID")
	}
	if !isValidStage(span.Stage) {
		return errors.New("invalid timeline stage: " + string(span.Stage))
	}
	if span.DurationMs < 0 {
		return errors.New("timeline span DurationMs must be non-negative")
	}
	g.mu.Lock()
	defer g.mu.Unlock()
	g.spans = append(g.spans, span)
	return nil
}

func (g *GanttLedger) Analyze(killDate time.Time) BottleneckProposal {
	g.mu.Lock()
	spans := make([]TimelineSpan, len(g.spans))
	copy(spans, g.spans)
	g.mu.Unlock()

	if len(spans) == 0 {
		return BottleneckProposal{
			KillDate:           killDate,
			AcceptanceCriteria: "FAIL: no timeline spans recorded",
		}
	}

	totals := make(map[Stage]*StageSummary)
	taskLanded := make(map[string]bool)
	var totalDuration int64

	for _, sp := range spans {
		entry, ok := totals[sp.Stage]
		if !ok {
			entry = &StageSummary{Stage: sp.Stage}
			totals[sp.Stage] = entry
		}
		entry.TotalMs += sp.DurationMs
		entry.SpanCount++
		totalDuration += sp.DurationMs
		if sp.Landed {
			taskLanded[sp.TaskID] = true
		} else if _, seen := taskLanded[sp.TaskID]; !seen {
			taskLanded[sp.TaskID] = false
		}
	}

	breakdown := make([]StageSummary, 0, len(totals))
	for _, entry := range totals {
		if totalDuration > 0 {
			entry.Share = float64(entry.TotalMs) / float64(totalDuration)
		}
		breakdown = append(breakdown, *entry)
	}

	sort.Slice(breakdown, func(i, j int) bool {
		if breakdown[i].TotalMs != breakdown[j].TotalMs {
			return breakdown[i].TotalMs > breakdown[j].TotalMs
		}
		return breakdown[i].Stage < breakdown[j].Stage
	})

	landedCount := 0
	for _, ok := range taskLanded {
		if ok {
			landedCount++
		}
	}
	landingRate := 0.0
	if len(taskLanded) > 0 {
		landingRate = float64(landedCount) / float64(len(taskLanded))
	}

	top := breakdown[0]
	targetMaxShare := top.Share * 0.5
	minLandingRate := landingRate
	if minLandingRate < 0.85 {
		minLandingRate = 0.85
	}

	criteria := fmt.Sprintf(
		"PASS if stage=%s share<=%.4f and effective_landing_rate>=%.4f before %s; else FAIL",
		top.Stage,
		targetMaxShare,
		minLandingRate,
		killDate.UTC().Format(time.RFC3339),
	)

	return BottleneckProposal{
		TargetStage:          top.Stage,
		TargetTotalMs:        top.TotalMs,
		TargetShare:          top.Share,
		TotalDurationMs:      totalDuration,
		EffectiveLandingRate: landingRate,
		StageBreakdown:       breakdown,
		KillDate:             killDate,
		AcceptanceCriteria:   criteria,
		TargetMaxShare:       targetMaxShare,
		MinLandingRate:       minLandingRate,
	}
}

func EvaluateBottleneckOutcome(proposal BottleneckProposal, after BottleneckProposal, now time.Time) string {
	if proposal.TargetStage == "" || after.TotalDurationMs == 0 {
		return "FAIL"
	}
	if !proposal.KillDate.IsZero() && now.After(proposal.KillDate) {
		return "FAIL"
	}
	afterShare := 0.0
	for _, s := range after.StageBreakdown {
		if s.Stage == proposal.TargetStage {
			afterShare = s.Share
			break
		}
	}
	if afterShare <= proposal.TargetMaxShare && after.EffectiveLandingRate >= proposal.MinLandingRate {
		return "PASS"
	}
	return "FAIL"
}
