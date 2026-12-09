package kguard

import (
	"encoding/json"
	"errors"
	"fmt"
	"sort"
	"strings"
	"sync"

	"github.com/veritaswiki/animus/go/internal/policy"
)

type DeprecationStatus string

const (
	DeprecationRetireReady  DeprecationStatus = "RETIRE_READY"
	DeprecationRetainActive DeprecationStatus = "RETAIN_ACTIVE"
)

type SLOCMetrics struct {
	TotalProdLOC *int `json:"total_prod_loc"`
	PureProdSLOC *int `json:"pure_prod_sloc"`
	TestSLOC     *int `json:"test_sloc"`
}

type DeprecationEntry struct {
	ID             string      `json:"id"`
	LegacyTarget   string      `json:"legacy_target"`
	RequiredProbes []string    `json:"required_probes"`
	Metrics        SLOCMetrics `json:"metrics"`
}

type DeprecationVerdict struct {
	ID            string            `json:"id"`
	Status        DeprecationStatus `json:"status"`
	FailedProbes  []string          `json:"failed_probes,omitempty"`
	TotalProdLOC  int               `json:"total_prod_loc"`
	PureProdSLOC  int               `json:"pure_prod_sloc"`
	TestSLOC      int               `json:"test_sloc"`
	RejectCode    string            `json:"reject_code,omitempty"`
	RejectMessage string            `json:"reject_message,omitempty"`
}

type DeprecationLedgerEvaluator struct{}

func NewDeprecationLedgerEvaluator() *DeprecationLedgerEvaluator {
	return &DeprecationLedgerEvaluator{}
}

func (e *DeprecationLedgerEvaluator) EvaluateRaw(rawJSON []byte, probes map[string]bool) (DeprecationVerdict, error) {
	if len(strings.TrimSpace(string(rawJSON))) == 0 {
		return DeprecationVerdict{
			Status:        DeprecationRetainActive,
			RejectCode:    DenyMalformedInput,
			RejectMessage: "empty deprecation ledger entry",
		}, errors.New(DenyMalformedInput + ": empty deprecation ledger entry")
	}
	var tree map[string]any
	if err := json.Unmarshal(rawJSON, &tree); err != nil {
		return DeprecationVerdict{
			Status:        DeprecationRetainActive,
			RejectCode:    DenyMalformedInput,
			RejectMessage: err.Error(),
		}, fmt.Errorf("%s: %w", DenyMalformedInput, err)
	}
	if key, found := findForbiddenScheduleKey(tree); found {
		msg := fmt.Sprintf("deprecation entry contains forbidden calendar/schedule field %q", key)
		return DeprecationVerdict{
			Status:        DeprecationRetainActive,
			RejectCode:    DenyForbiddenScheduleField,
			RejectMessage: msg,
		}, fmt.Errorf("%s: %s", DenyForbiddenScheduleField, msg)
	}

	var entry DeprecationEntry
	if err := json.Unmarshal(rawJSON, &entry); err != nil {
		return DeprecationVerdict{
			Status:        DeprecationRetainActive,
			RejectCode:    DenyMalformedInput,
			RejectMessage: err.Error(),
		}, fmt.Errorf("%s: %w", DenyMalformedInput, err)
	}
	if strings.TrimSpace(entry.ID) == "" || strings.TrimSpace(entry.LegacyTarget) == "" {
		return DeprecationVerdict{
			ID:            entry.ID,
			Status:        DeprecationRetainActive,
			RejectCode:    DenyMalformedInput,
			RejectMessage: "id and legacy_target are required",
		}, errors.New(DenyMalformedInput + ": id and legacy_target are required")
	}
	if entry.Metrics.TotalProdLOC == nil || entry.Metrics.PureProdSLOC == nil || entry.Metrics.TestSLOC == nil {
		return DeprecationVerdict{
			ID:            entry.ID,
			Status:        DeprecationRetainActive,
			RejectCode:    DenyMalformedInput,
			RejectMessage: "non-null 3-way SLOC metrics are required",
		}, errors.New(DenyMalformedInput + ": non-null 3-way SLOC metrics are required")
	}
	totalLoc := *entry.Metrics.TotalProdLOC
	pureSloc := *entry.Metrics.PureProdSLOC
	testSloc := *entry.Metrics.TestSLOC
	if totalLoc <= 0 || pureSloc <= 0 || testSloc < 0 || pureSloc > totalLoc {
		return DeprecationVerdict{
			ID:            entry.ID,
			Status:        DeprecationRetainActive,
			RejectCode:    DenyMalformedInput,
			RejectMessage: "invalid 3-way SLOC values",
		}, errors.New(DenyMalformedInput + ": invalid 3-way SLOC values")
	}
	if len(entry.RequiredProbes) == 0 {
		return DeprecationVerdict{
			ID:            entry.ID,
			Status:        DeprecationRetainActive,
			RejectCode:    DenyMalformedInput,
			RejectMessage: "at least one binary capability probe is required",
		}, errors.New(DenyMalformedInput + ": at least one binary capability probe is required")
	}

	var failed []string
	for _, probeID := range entry.RequiredProbes {
		pid := strings.TrimSpace(probeID)
		if pid == "" || !probes[pid] {
			failed = append(failed, pid)
		}
	}
	sort.Strings(failed)

	status := DeprecationRetireReady
	if len(failed) > 0 {
		status = DeprecationRetainActive
	}
	return DeprecationVerdict{
		ID:           entry.ID,
		Status:       status,
		FailedProbes: failed,
		TotalProdLOC: totalLoc,
		PureProdSLOC: pureSloc,
		TestSLOC:     testSloc,
	}, nil
}

type AlertResult struct {
	Fingerprint  string
	Occurrences  int
	EmittedAlert bool
	Ticket       *policy.PaveTheRoadTicket
}

type NativeComplianceEvaluator struct {
	Enforce bool
	mu      sync.Mutex
	sensor  *policy.FrictionSensor
	seen    map[string]int
}

func NewNativeComplianceEvaluator() *NativeComplianceEvaluator {
	return &NativeComplianceEvaluator{
		Enforce: true,
		sensor:  policy.NewFrictionSensor(),
		seen:    make(map[string]int),
	}
}

func (n *NativeComplianceEvaluator) RecordViolation(fingerprint, category, summary string) (AlertResult, error) {
	count, ticket, err := n.sensor.RecordFailure(fingerprint, category, summary)
	if err != nil {
		return AlertResult{}, err
	}
	n.mu.Lock()
	n.seen[strings.TrimSpace(fingerprint)] = count
	n.mu.Unlock()

	return AlertResult{
		Fingerprint:  strings.TrimSpace(fingerprint),
		Occurrences:  count,
		EmittedAlert: count == 1,
		Ticket:       ticket,
	}, nil
}

func (n *NativeComplianceEvaluator) Tickets() []policy.PaveTheRoadTicket {
	return n.sensor.Tickets()
}

var allowedGoDirectivePrefixes = []string{
	"//go:",
	"// INVARIANT:",
	"// SAFETY:",
	"// SLICE-SAFE:",
	"// SPDX-License-Identifier:",
}

func (n *NativeComplianceEvaluator) CheckGoSourceNoProseComments(filename, src string) GateVerdict {
	if strings.HasSuffix(strings.TrimSpace(filename), "_test.go") {
		return AllowVerdict()
	}
	i := 0
	length := len(src)
	line := 1
	for i < length {
		ch := src[i]
		if ch == '\n' {
			line++
			i++
			continue
		}
		if ch == '"' {
			i++
			for i < length {
				if src[i] == '\\' && i+1 < length {
					i += 2
					continue
				}
				if src[i] == '"' {
					i++
					break
				}
				if src[i] == '\n' {
					line++
				}
				i++
			}
			continue
		}
		if ch == '`' {
			i++
			for i < length && src[i] != '`' {
				if src[i] == '\n' {
					line++
				}
				i++
			}
			if i < length {
				i++
			}
			continue
		}
		if ch == '\'' {
			i++
			for i < length {
				if src[i] == '\\' && i+1 < length {
					i += 2
					continue
				}
				if src[i] == '\'' {
					i++
					break
				}
				i++
			}
			continue
		}
		if ch == '/' && i+1 < length && src[i+1] == '*' {
			return DenyVerdict(DenyProseComment, fmt.Sprintf("%s:%d: forbidden block comment in production Go file", filename, line))
		}
		if ch == '/' && i+1 < length && src[i+1] == '/' {
			start := i
			i += 2
			for i < length && src[i] != '\n' {
				i++
			}
			comment := src[start:i]
			allowed := false
			for _, prefix := range allowedGoDirectivePrefixes {
				if strings.HasPrefix(comment, prefix) {
					allowed = true
					break
				}
			}
			if !allowed {
				return DenyVerdict(DenyProseComment, fmt.Sprintf("%s:%d: forbidden prose comment in production Go file", filename, line))
			}
			continue
		}
		i++
	}
	return AllowVerdict()
}
