package policy

import (
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"strings"
	"sync"
	"time"
)

var (
	ErrEmptyFingerprint       = errors.New("failure fingerprint cannot be empty")
	ErrProseWorkaroundBlocked = errors.New("prose-only rule workaround blocked; implement L1 gate instead")
)

const frictionThreshold = 2

type PaveTheRoadTicket struct {
	ID                string
	Fingerprint       string
	Occurrences       int
	Category          string
	Summary           string
	EnforcementTarget string
	CreatedAt         time.Time
}

type FrictionSensor struct {
	mu      sync.Mutex
	counts  map[string]int
	tickets map[string]PaveTheRoadTicket
	order   []string
}

func NewFrictionSensor() *FrictionSensor {
	return &FrictionSensor{
		counts:  make(map[string]int),
		tickets: make(map[string]PaveTheRoadTicket),
		order:   make([]string, 0),
	}
}

func (f *FrictionSensor) RecordFailure(fingerprint, category, summary string) (int, *PaveTheRoadTicket, error) {
	fp := strings.TrimSpace(fingerprint)
	if fp == "" {
		return 0, nil, ErrEmptyFingerprint
	}

	f.mu.Lock()
	defer f.mu.Unlock()

	f.counts[fp]++
	count := f.counts[fp]

	if count < frictionThreshold {
		return count, nil, nil
	}

	existing, ok := f.tickets[fp]
	if ok {
		existing.Occurrences = count
		if strings.TrimSpace(summary) != "" {
			existing.Summary = summary
		}
		f.tickets[fp] = existing
		copyTicket := existing
		return count, &copyTicket, nil
	}

	ticket := PaveTheRoadTicket{
		ID:                formatTicketID(fp),
		Fingerprint:       fp,
		Occurrences:       count,
		Category:          strings.TrimSpace(category),
		Summary:           strings.TrimSpace(summary),
		EnforcementTarget: "L1_GATE",
		CreatedAt:         time.Now().UTC(),
	}
	f.tickets[fp] = ticket
	f.order = append(f.order, fp)
	copyTicket := ticket
	return count, &copyTicket, nil
}

func (f *FrictionSensor) AllowProseRuleWorkaround(fingerprint string) error {
	fp := strings.TrimSpace(fingerprint)
	if fp == "" {
		return ErrEmptyFingerprint
	}

	f.mu.Lock()
	defer f.mu.Unlock()

	if f.counts[fp] >= frictionThreshold {
		return fmt.Errorf("%w: fingerprint=%s occurrences=%d", ErrProseWorkaroundBlocked, fp, f.counts[fp])
	}
	return nil
}

func (f *FrictionSensor) Count(fingerprint string) int {
	fp := strings.TrimSpace(fingerprint)
	if fp == "" {
		return 0
	}

	f.mu.Lock()
	defer f.mu.Unlock()

	return f.counts[fp]
}

func (f *FrictionSensor) Tickets() []PaveTheRoadTicket {
	f.mu.Lock()
	defer f.mu.Unlock()

	out := make([]PaveTheRoadTicket, 0, len(f.order))
	for _, fp := range f.order {
		if ticket, ok := f.tickets[fp]; ok {
			out = append(out, ticket)
		}
	}
	return out
}

func formatTicketID(fingerprint string) string {
	sum := sha256.Sum256([]byte(fingerprint))
	return "PTR-" + hex.EncodeToString(sum[:6])
}
