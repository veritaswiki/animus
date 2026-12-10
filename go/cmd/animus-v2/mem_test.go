package main

import (
	"bytes"
	"encoding/json"
	"strings"
	"testing"

	"github.com/veritaswiki/animus/go/internal/mem"
)

func TestMemCLIEndToEnd(t *testing.T) {
	dir := t.TempDir()

	runCLI := func(args ...string) []byte {
		t.Helper()
		var stdout, stderr bytes.Buffer
		code := run(args, &stdout, &stderr)
		if code != 0 {
			t.Fatalf("animus-v2 %s exited %d: stderr=%s", strings.Join(args, " "), code, stderr.String())
		}
		return stdout.Bytes()
	}

	rawState1 := runCLI("mem", "state", "--dir", dir, "--set", "--key", "env.region", "--value", "us-west-1", "--session", "s1", "--entities", "region")
	var st1 mem.StateEntry
	if err := json.Unmarshal(rawState1, &st1); err != nil {
		t.Fatalf("decode state1: %v", err)
	}
	if st1.Key != "env.region" || st1.Version != 1 {
		t.Fatalf("unexpected state1: %+v", st1)
	}

	rawState2 := runCLI("mem", "state", "--dir", dir, "--set", "--key", "env.region", "--value", "eu-central-1", "--tier", "E2", "--session", "s2", "--entities", "region")
	var st2 mem.StateEntry
	if err := json.Unmarshal(rawState2, &st2); err != nil {
		t.Fatalf("decode state2: %v", err)
	}
	if st2.Version != 2 || st2.Value != "eu-central-1" {
		t.Fatalf("unexpected state2: %+v", st2)
	}

	rawGetState := runCLI("mem", "state", "--dir", dir, "--get", "--key", "env.region")
	var active mem.StateEntry
	if err := json.Unmarshal(rawGetState, &active); err != nil {
		t.Fatalf("decode get state: %v", err)
	}
	if active.ID != st2.ID {
		t.Fatalf("expected active ID %s, got %s", st2.ID, active.ID)
	}

	rawFact := runCLI("mem", "fact", "--dir", dir, "--add", "--topic", "deploy", "--content", "Verified rollout checksum on eu-central-1", "--session", "s2", "--entities", "rollout", "--aliases", "cutover")
	var fc mem.FactEntry
	if err := json.Unmarshal(rawFact, &fc); err != nil {
		t.Fatalf("decode fact: %v", err)
	}
	if fc.ID == "" || fc.Topic != "deploy" {
		t.Fatalf("unexpected fact: %+v", fc)
	}

	rawTOC := runCLI("mem", "toc", "--dir", dir)
	var toc mem.TOCResponse
	if err := json.Unmarshal(rawTOC, &toc); err != nil {
		t.Fatalf("decode toc: %v", err)
	}
	if toc.TotalStates != 1 || toc.TotalFacts != 1 {
		t.Fatalf("unexpected toc: %+v", toc)
	}

	rawSearch := runCLI("mem", "search", "--dir", dir, "--query", "cutover", "--budget", "3000")
	var searchResp mem.SearchResponse
	if err := json.Unmarshal(rawSearch, &searchResp); err != nil {
		t.Fatalf("decode search: %v", err)
	}
	if len(searchResp.Hits) != 1 || searchResp.Hits[0].ID != fc.ID {
		t.Fatalf("expected alias search to find fact %s, got %+v", fc.ID, searchResp.Hits)
	}

	rawTimeline := runCLI("mem", "timeline", "--dir", dir, "--session", "s2", "--asc")
	var tl mem.TimelineResponse
	if err := json.Unmarshal(rawTimeline, &tl); err != nil {
		t.Fatalf("decode timeline: %v", err)
	}
	if len(tl.Items) != 2 {
		t.Fatalf("expected 2 timeline items for s2, got %d", len(tl.Items))
	}

	rawGet := runCLI("mem", "get", "--dir", dir, "--id", fc.ID)
	var view mem.RecordView
	if err := json.Unmarshal(rawGet, &view); err != nil {
		t.Fatalf("decode get: %v", err)
	}
	if view.Kind != mem.KindFact || view.Fact == nil || view.Fact.ID != fc.ID {
		t.Fatalf("unexpected get view: %+v", view)
	}

	rawCompact := runCLI("mem", "compact", "--dir", dir)
	var compactOut struct {
		Compact mem.CompactStats `json:"compact"`
		Stats   mem.StoreStats   `json:"stats"`
	}
	if err := json.Unmarshal(rawCompact, &compactOut); err != nil {
		t.Fatalf("decode compact: %v", err)
	}
	if compactOut.Compact.RemovedStates != 1 {
		t.Fatalf("expected 1 superseded state compacted, got %+v", compactOut.Compact)
	}
}
