package monitor

import (
	"errors"
	"sort"
	"strings"
	"sync"
	"time"
)

type ConstraintKind string

const (
	ConstraintPhysicalLaw         ConstraintKind = "PhysicalLaw"
	ConstraintSecurityBoundary    ConstraintKind = "SecurityBoundary"
	ConstraintTemporaryWorkaround ConstraintKind = "TemporaryWorkaround"
)

func isValidConstraintKind(k ConstraintKind) bool {
	switch k {
	case ConstraintPhysicalLaw, ConstraintSecurityBoundary, ConstraintTemporaryWorkaround:
		return true
	default:
		return false
	}
}

type Constraint struct {
	ID            string
	Kind          ConstraintKind
	Description   string
	RetireTrigger string
	KillDate      time.Time
	Retired       bool
	RetiredReason string
}

type ConstraintLedger struct {
	mu          sync.Mutex
	constraints map[string]*Constraint
}

func NewConstraintLedger() *ConstraintLedger {
	return &ConstraintLedger{
		constraints: make(map[string]*Constraint),
	}
}

func (l *ConstraintLedger) Register(c Constraint) error {
	id := strings.TrimSpace(c.ID)
	if id == "" {
		return errors.New("constraint ID must not be empty")
	}
	if !isValidConstraintKind(c.Kind) {
		return errors.New("invalid constraint kind: " + string(c.Kind))
	}
	if c.Kind == ConstraintTemporaryWorkaround {
		if strings.TrimSpace(c.RetireTrigger) == "" {
			return errors.New("TemporaryWorkaround requires RetireTrigger")
		}
		if c.KillDate.IsZero() {
			return errors.New("TemporaryWorkaround requires KillDate")
		}
	}

	l.mu.Lock()
	defer l.mu.Unlock()
	if _, exists := l.constraints[id]; exists {
		return errors.New("duplicate constraint ID: " + id)
	}
	copyVal := c
	copyVal.ID = id
	copyVal.RetireTrigger = strings.TrimSpace(c.RetireTrigger)
	copyVal.Retired = false
	copyVal.RetiredReason = ""
	l.constraints[id] = &copyVal
	return nil
}

func (l *ConstraintLedger) OnCapabilityUpgrade(capability string, now time.Time) []Constraint {
	capTrim := strings.TrimSpace(capability)
	l.mu.Lock()
	defer l.mu.Unlock()

	var retired []Constraint
	for _, c := range l.constraints {
		if c.Retired || c.Kind != ConstraintTemporaryWorkaround {
			continue
		}
		triggerMatched := capTrim != "" && strings.EqualFold(c.RetireTrigger, capTrim)
		expired := !c.KillDate.IsZero() && !now.Before(c.KillDate)
		if !triggerMatched && !expired {
			continue
		}
		c.Retired = true
		if triggerMatched {
			c.RetiredReason = "capability_upgrade:" + capTrim
		} else {
			c.RetiredReason = "kill_date_elapsed"
		}
		retired = append(retired, *c)
	}

	sort.Slice(retired, func(i, j int) bool {
		return retired[i].ID < retired[j].ID
	})
	return retired
}

func (l *ConstraintLedger) ActiveConstraints() []Constraint {
	l.mu.Lock()
	defer l.mu.Unlock()
	var out []Constraint
	for _, c := range l.constraints {
		if !c.Retired {
			out = append(out, *c)
		}
	}
	sort.Slice(out, func(i, j int) bool {
		return out[i].ID < out[j].ID
	})
	return out
}
