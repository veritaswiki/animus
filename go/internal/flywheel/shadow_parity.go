package flywheel

import (
	"sync"

	"github.com/veritaswiki/animus/go/internal/kguard"
)

type ParityClass string

const (
	ParityExactMatch             ParityClass = "EXACT_MATCH"
	ParityExpectedHardeningBlock ParityClass = "EXPECTED_HARDENING_BLOCK"
	ParityUnexpectedFalsePass    ParityClass = "UNEXPECTED_FALSE_PASS"
	ParityUnexpectedFalseFail    ParityClass = "UNEXPECTED_FALSE_FAIL"
)

type ParityCase struct {
	CaseID            string             `json:"caseId"`
	LegacyAllow       bool               `json:"legacyAllow"`
	V2Verdict         kguard.GateVerdict `json:"v2Verdict"`
	HardeningExpected bool               `json:"hardeningExpected"`
}

type ParityDiff struct {
	CaseID      string      `json:"caseId"`
	Class       ParityClass `json:"class"`
	LegacyAllow bool        `json:"legacyAllow"`
	V2Allow     bool        `json:"v2Allow"`
	V2Code      string      `json:"v2Code,omitempty"`
	StreakAfter int         `json:"streakAfter"`
}

type ParitySummary struct {
	Total                  int          `json:"total"`
	Streak                 int          `json:"streak"`
	ExactMatch             int          `json:"exactMatch"`
	ExpectedHardeningBlock int          `json:"expectedHardeningBlock"`
	UnexpectedFalsePass    int          `json:"unexpectedFalsePass"`
	UnexpectedFalseFail    int          `json:"unexpectedFalseFail"`
	Diffs                  []ParityDiff `json:"diffs"`
}

type ShadowParityHarness struct {
	mu     sync.Mutex
	streak int
	total  int
	counts map[ParityClass]int
	diffs  []ParityDiff
}

func NewShadowParityHarness() *ShadowParityHarness {
	return &ShadowParityHarness{
		counts: make(map[ParityClass]int),
		diffs:  make([]ParityDiff, 0),
	}
}

func (h *ShadowParityHarness) Compare(c ParityCase) ParityDiff {
	h.mu.Lock()
	defer h.mu.Unlock()

	v2Allow := c.V2Verdict.IsAllow()
	var class ParityClass
	switch {
	case c.LegacyAllow == v2Allow:
		class = ParityExactMatch
		h.streak++
	case c.LegacyAllow && !v2Allow && c.HardeningExpected:
		class = ParityExpectedHardeningBlock
		h.streak++
	case !c.LegacyAllow && v2Allow:
		class = ParityUnexpectedFalsePass
		h.streak = 0
	default:
		class = ParityUnexpectedFalseFail
		h.streak = 0
	}

	h.total++
	h.counts[class]++
	diff := ParityDiff{
		CaseID:      c.CaseID,
		Class:       class,
		LegacyAllow: c.LegacyAllow,
		V2Allow:     v2Allow,
		V2Code:      c.V2Verdict.Code,
		StreakAfter: h.streak,
	}
	h.diffs = append(h.diffs, diff)
	return diff
}

func (h *ShadowParityHarness) Streak() int {
	h.mu.Lock()
	defer h.mu.Unlock()
	return h.streak
}

func (h *ShadowParityHarness) Summary() ParitySummary {
	h.mu.Lock()
	defer h.mu.Unlock()

	diffsCopy := make([]ParityDiff, len(h.diffs))
	copy(diffsCopy, h.diffs)
	return ParitySummary{
		Total:                  h.total,
		Streak:                 h.streak,
		ExactMatch:             h.counts[ParityExactMatch],
		ExpectedHardeningBlock: h.counts[ParityExpectedHardeningBlock],
		UnexpectedFalsePass:    h.counts[ParityUnexpectedFalsePass],
		UnexpectedFalseFail:    h.counts[ParityUnexpectedFalseFail],
		Diffs:                  diffsCopy,
	}
}
