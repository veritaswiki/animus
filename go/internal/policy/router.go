package policy

import (
	"errors"
	"fmt"
	"strings"
	"time"
)

var (
	ErrInvalidTaskKind     = errors.New("invalid task kind")
	ErrInvalidEntrypoint   = errors.New("invalid route entrypoint")
	ErrInvalidModelFloor   = errors.New("invalid model floor")
	ErrUnknownConnector    = errors.New("unknown connector")
	ErrModelFloorViolation = errors.New("requested tier or reasoning effort below connector floor")
)

type TaskKind string

const (
	Deterministic      TaskKind = "deterministic"
	HeavyReasoning     TaskKind = "heavy_reasoning"
	CrossFileImpl      TaskKind = "cross_file_impl"
	DeepAudit          TaskKind = "deep_audit"
	RedLaneFinalReview TaskKind = "red_lane_final_review"
)

type ExecutionSurface string

const (
	CodeNode        ExecutionSurface = "code_node"
	RemoteConnector ExecutionSurface = "remote_connector"
	LocalBounded    ExecutionSurface = "local_bounded"
)

type ModelTier int

const (
	TierFlashLite ModelTier = iota + 1
	TierFlash
	TierPro
	TierNeon
	TierCarbon
)

func (t ModelTier) String() string {
	switch t {
	case TierFlashLite:
		return "flash_lite"
	case TierFlash:
		return "flash"
	case TierPro:
		return "pro"
	case TierNeon:
		return "neon"
	case TierCarbon:
		return "carbon"
	default:
		return "unknown"
	}
}

func (t ModelTier) Valid() bool {
	return t >= TierFlashLite && t <= TierCarbon
}

type ReasoningEffort int

const (
	EffortLow ReasoningEffort = iota + 1
	EffortMedium
	EffortHigh
	EffortXHigh
)

func (e ReasoningEffort) String() string {
	switch e {
	case EffortLow:
		return "low"
	case EffortMedium:
		return "medium"
	case EffortHigh:
		return "high"
	case EffortXHigh:
		return "xhigh"
	default:
		return "unknown"
	}
}

func (e ReasoningEffort) Valid() bool {
	return e >= EffortLow && e <= EffortXHigh
}

type RouteEntrypoint string

const (
	NewSession     RouteEntrypoint = "new_session"
	ReuseSession   RouteEntrypoint = "reuse_session"
	SpawnSubagent  RouteEntrypoint = "spawn_subagent"
	ReadonlyReview RouteEntrypoint = "readonly_review"
)

type ModelFloor struct {
	Connector string
	MinTier   ModelTier
	MinEffort ReasoningEffort
}

type RouteRequest struct {
	TaskKind        TaskKind
	Entrypoint      RouteEntrypoint
	Connector       string
	RequestedTier   ModelTier
	RequestedEffort ReasoningEffort
	PreferLocal     bool
}

type RouteDecision struct {
	Surface   ExecutionSurface
	Connector string
	Tier      ModelTier
	Effort    ReasoningEffort
	LLMCalls  int
	Reason    string
}

type ComplianceEvent struct {
	Code            string
	Entrypoint      RouteEntrypoint
	Connector       string
	RequestedTier   ModelTier
	FloorTier       ModelTier
	RequestedEffort ReasoningEffort
	FloorEffort     ReasoningEffort
	Message         string
	Timestamp       time.Time
}

type Router struct {
	floors map[string]ModelFloor
}

func NewRouter(floors map[string]ModelFloor) (*Router, error) {
	cloned := make(map[string]ModelFloor, len(floors))
	for k, floor := range floors {
		name := strings.TrimSpace(k)
		if name == "" {
			name = strings.TrimSpace(floor.Connector)
		}
		if name == "" || !floor.MinTier.Valid() || !floor.MinEffort.Valid() {
			return nil, ErrInvalidModelFloor
		}
		cloned[name] = ModelFloor{
			Connector: name,
			MinTier:   floor.MinTier,
			MinEffort: floor.MinEffort,
		}
	}
	return &Router{floors: cloned}, nil
}

func (r *Router) Floor(connector string) (ModelFloor, bool) {
	floor, ok := r.floors[strings.TrimSpace(connector)]
	return floor, ok
}

func (r *Router) Route(req RouteRequest) (RouteDecision, *ComplianceEvent, error) {
	if !isValidEntrypoint(req.Entrypoint) {
		return RouteDecision{}, nil, ErrInvalidEntrypoint
	}
	if !isValidTaskKind(req.TaskKind) {
		return RouteDecision{}, nil, ErrInvalidTaskKind
	}

	if req.TaskKind == Deterministic {
		return RouteDecision{
			Surface:  CodeNode,
			LLMCalls: 0,
			Reason:   "deterministic_code_node",
		}, nil, nil
	}

	connector := strings.TrimSpace(req.Connector)
	floor, ok := r.floors[connector]
	if !ok {
		return RouteDecision{}, nil, fmt.Errorf("%w: %s", ErrUnknownConnector, connector)
	}

	tierDowngrade := req.RequestedTier != 0 && req.RequestedTier < floor.MinTier
	effortDowngrade := req.RequestedEffort != 0 && req.RequestedEffort < floor.MinEffort
	if tierDowngrade || effortDowngrade {
		code := "MODEL_TIER_DOWNGRADE_BLOCKED"
		if tierDowngrade && effortDowngrade {
			code = "MODEL_AND_EFFORT_DOWNGRADE_BLOCKED"
		} else if effortDowngrade {
			code = "REASONING_EFFORT_DOWNGRADE_BLOCKED"
		}
		event := &ComplianceEvent{
			Code:            code,
			Entrypoint:      req.Entrypoint,
			Connector:       connector,
			RequestedTier:   req.RequestedTier,
			FloorTier:       floor.MinTier,
			RequestedEffort: req.RequestedEffort,
			FloorEffort:     floor.MinEffort,
			Message: fmt.Sprintf(
				"entrypoint=%s connector=%s requested=(%s,%s) floor=(%s,%s)",
				req.Entrypoint,
				connector,
				req.RequestedTier.String(),
				req.RequestedEffort.String(),
				floor.MinTier.String(),
				floor.MinEffort.String(),
			),
			Timestamp: time.Now().UTC(),
		}
		return RouteDecision{}, event, fmt.Errorf("%w: %s", ErrModelFloorViolation, event.Message)
	}

	effectiveTier := floor.MinTier
	if req.RequestedTier != 0 {
		if !req.RequestedTier.Valid() {
			return RouteDecision{}, nil, ErrInvalidModelFloor
		}
		effectiveTier = req.RequestedTier
	}
	effectiveEffort := floor.MinEffort
	if req.RequestedEffort != 0 {
		if !req.RequestedEffort.Valid() {
			return RouteDecision{}, nil, ErrInvalidModelFloor
		}
		effectiveEffort = req.RequestedEffort
	}

	surface := RemoteConnector
	reason := "heavy_task_remote_connector"
	if req.PreferLocal && !isHeavyTask(req.TaskKind) {
		surface = LocalBounded
		reason = "local_bounded_execution"
	}

	return RouteDecision{
		Surface:   surface,
		Connector: connector,
		Tier:      effectiveTier,
		Effort:    effectiveEffort,
		LLMCalls:  1,
		Reason:    reason,
	}, nil, nil
}

func isValidEntrypoint(ep RouteEntrypoint) bool {
	switch ep {
	case NewSession, ReuseSession, SpawnSubagent, ReadonlyReview:
		return true
	default:
		return false
	}
}

func isValidTaskKind(kind TaskKind) bool {
	switch kind {
	case Deterministic, HeavyReasoning, CrossFileImpl, DeepAudit, RedLaneFinalReview:
		return true
	default:
		return false
	}
}

func isHeavyTask(kind TaskKind) bool {
	switch kind {
	case HeavyReasoning, CrossFileImpl, DeepAudit, RedLaneFinalReview:
		return true
	default:
		return false
	}
}
