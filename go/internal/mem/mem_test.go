package mem

import (
	"bytes"
	"compress/gzip"
	"context"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/veritaswiki/animus/go/internal/session"
)

type stubSemanticScorer struct {
	scores map[string]float64
	err    error
}

func (s *stubSemanticScorer) Score(_ context.Context, _ string, docs []RecallDocument) ([]ScoredDoc, error) {
	if s.err != nil {
		return nil, s.err
	}
	out := make([]ScoredDoc, 0, len(docs))
	for _, d := range docs {
		if sc, ok := s.scores[d.ID]; ok {
			out = append(out, ScoredDoc{ID: d.ID, Score: sc})
		}
	}
	return out, nil
}

type stubAsyncDistiller struct {
	states []StateInput
	facts  []FactInput
	err    error
}

func (d *stubAsyncDistiller) Distill(_ context.Context, _ DistillInput) (DistillResult, error) {
	if d.err != nil {
		return DistillResult{}, d.err
	}
	return DistillResult{States: d.states, Facts: d.facts}, nil
}

func assertNoSecretsOnDisk(t *testing.T, root string, secrets []string) {
	t.Helper()
	err := filepath.WalkDir(root, func(path string, d fs.DirEntry, walkErr error) error {
		if walkErr != nil {
			return walkErr
		}
		if d.IsDir() {
			return nil
		}
		raw, err := readFileBounded(path, 8<<20)
		if err != nil {
			return err
		}
		for _, secret := range secrets {
			if bytes.Contains(raw, []byte(secret)) {
				t.Errorf("raw secret leaked in %s", path)
			}
		}
		if strings.HasSuffix(path, ".gz") {
			gz, err := gzip.NewReader(bytes.NewReader(raw))
			if err != nil {
				return err
			}
			plain, err := io.ReadAll(io.LimitReader(gz, 8<<20))
			_ = gz.Close()
			if err != nil {
				return err
			}
			for _, secret := range secrets {
				if bytes.Contains(plain, []byte(secret)) {
					t.Errorf("decompressed secret leaked in %s", path)
				}
			}
		}
		return nil
	})
	if err != nil {
		t.Fatalf("walk %s: %v", root, err)
	}
}

func TestMultiSessionFactCompleteness(t *testing.T) {
	ctx := context.Background()
	store, err := OpenStore(t.TempDir())
	if err != nil {
		t.Fatalf("OpenStore: %v", err)
	}
	engine := NewRecallEngine(store)

	expectedIDs := make(map[string]string, 5)
	baseTime := time.Date(2026, 12, 1, 10, 0, 0, 0, time.UTC)
	for i := 1; i <= 5; i++ {
		sess := fmt.Sprintf("sess-%d", i)
		entry, err := store.AppendFact(ctx, FactInput{
			Topic:     "release-checklist",
			Content:   fmt.Sprintf("Release milestone %d verified telemetry pipeline on cluster-%d", i, i),
			Tier:      TrustE1,
			SessionID: sess,
			Entities:  []string{"telemetry", fmt.Sprintf("cluster-%d", i)},
			Tags:      []string{"release"},
			Weight:    1.0,
			Timestamp: baseTime.Add(time.Duration(i) * time.Minute),
		})
		if err != nil {
			t.Fatalf("AppendFact %d: %v", i, err)
		}
		expectedIDs[entry.ID] = sess
	}

	facts, err := store.ListFacts(ctx, false)
	if err != nil {
		t.Fatalf("ListFacts: %v", err)
	}
	if len(facts) != 5 {
		t.Fatalf("expected 5 facts, got %d", len(facts))
	}

	searchResp, err := engine.Search(ctx, SearchRequest{
		Query:        "telemetry pipeline release milestone",
		Limit:        10,
		BudgetTokens: DefaultTokenBudget,
	})
	if err != nil {
		t.Fatalf("Search: %v", err)
	}
	foundSearch := make(map[string]bool, len(searchResp.Hits))
	for _, r := range searchResp.Hits {
		foundSearch[r.ID] = true
	}
	for id, sess := range expectedIDs {
		if !foundSearch[id] {
			t.Errorf("Search missing fact %s from %s", id, sess)
		}
	}

	timelineResp, err := engine.Timeline(ctx, TimelineRequest{Limit: 10, Ascending: true})
	if err != nil {
		t.Fatalf("Timeline: %v", err)
	}
	if len(timelineResp.Items) != 5 {
		t.Fatalf("expected 5 timeline items, got %d", len(timelineResp.Items))
	}
	for i := 1; i < len(timelineResp.Items); i++ {
		if timelineResp.Items[i].UpdatedAt.Before(timelineResp.Items[i-1].UpdatedAt) {
			t.Fatalf("timeline not sorted ascending")
		}
	}

	sess3, err := engine.Timeline(ctx, TimelineRequest{SessionID: "sess-3", Limit: 10})
	if err != nil {
		t.Fatalf("Timeline session filter: %v", err)
	}
	if len(sess3.Items) != 1 || sess3.Items[0].SessionID != "sess-3" {
		t.Fatalf("expected 1 item for sess-3, got %+v", sess3.Items)
	}
}

func TestSingletonStateConflictAndSupersession(t *testing.T) {
	ctx := context.Background()
	store, err := OpenStore(t.TempDir())
	if err != nil {
		t.Fatalf("OpenStore: %v", err)
	}
	engine := NewRecallEngine(store)

	v1, err := store.PutState(ctx, StateInput{
		Key:       "deploy.region",
		Value:     "us-west-1 primary cluster",
		Tier:      TrustE1,
		SessionID: "sess-1",
		Entities:  []string{"deploy"},
	})
	if err != nil {
		t.Fatalf("PutState v1: %v", err)
	}
	v2, err := store.PutState(ctx, StateInput{
		Key:       "deploy.region",
		Value:     "us-east-1 primary cluster",
		Tier:      TrustE1,
		SessionID: "sess-2",
		Entities:  []string{"deploy"},
	})
	if err != nil {
		t.Fatalf("PutState v2: %v", err)
	}
	v3, err := store.PutState(ctx, StateInput{
		Key:       "deploy.region",
		Value:     "eu-central-1 primary cluster",
		Tier:      TrustE2,
		SessionID: "sess-3",
		Entities:  []string{"deploy"},
	})
	if err != nil {
		t.Fatalf("PutState v3: %v", err)
	}

	active, err := store.GetState(ctx, "deploy.region")
	if err != nil {
		t.Fatalf("GetState: %v", err)
	}
	if active.ID != v3.ID || active.Value != "eu-central-1 primary cluster" || active.Version != 3 {
		t.Fatalf("expected v3 active state, got %+v", active)
	}

	searchResp, err := engine.Search(ctx, SearchRequest{
		Query: "primary cluster deploy",
		Kind:  KindState,
		Limit: 10,
	})
	if err != nil {
		t.Fatalf("Search: %v", err)
	}
	if len(searchResp.Hits) != 1 || searchResp.Hits[0].ID != v3.ID {
		t.Fatalf("expected Search to return only v3 (%s), got %+v", v3.ID, searchResp.Hits)
	}

	history, err := store.ListStates(ctx, true, false)
	if err != nil {
		t.Fatalf("ListStates history: %v", err)
	}
	if len(history) != 3 {
		t.Fatalf("expected 3 history entries, got %d", len(history))
	}
	statusByID := make(map[string]EntryStatus, len(history))
	for _, h := range history {
		statusByID[h.ID] = h.Status
	}
	if statusByID[v1.ID] != StatusSuperseded || statusByID[v2.ID] != StatusSuperseded || statusByID[v3.ID] != StatusActive {
		t.Fatalf("unexpected supersession chain statuses: %+v", statusByID)
	}

	tomb, err := store.DeleteState(ctx, "deploy.region", "sess-4")
	if err != nil {
		t.Fatalf("DeleteState: %v", err)
	}
	if tomb.Status != StatusTombstone {
		t.Fatalf("expected StatusTombstone, got %s", tomb.Status)
	}
	if _, err := store.GetState(ctx, "deploy.region"); !errors.Is(err, ErrNotFound) {
		t.Fatalf("expected ErrNotFound after DeleteState, got %v", err)
	}
}

func TestE0QuarantineAndSecretRedaction(t *testing.T) {
	ctx := context.Background()
	dir := t.TempDir()
	store, err := OpenStore(dir, StoreOptions{BlobThreshold: 128})
	if err != nil {
		t.Fatalf("OpenStore: %v", err)
	}
	engine := NewRecallEngine(store)

	synthOpenAI := strings.Join([]string{"sk", strings.Repeat("a", 24)}, "-")
	synthAWS := "AKIA" + strings.Repeat("Z", 16)
	synthGH := strings.Join([]string{"ghp", strings.Repeat("b", 36)}, "_")
	secrets := []string{synthOpenAI, synthAWS, synthGH}

	baseline, err := store.PutState(ctx, StateInput{
		Key:       "gateway.auth",
		Value:     "vault-managed-token-v1",
		Tier:      TrustE1,
		SessionID: "sess-trusted",
		Entities:  []string{"gateway"},
	})
	if err != nil {
		t.Fatalf("PutState E1: %v", err)
	}

	qState, err := store.PutState(ctx, StateInput{
		Key:       "gateway.auth",
		Value:     fmt.Sprintf("untrusted override token=%s aws=%s", synthOpenAI, synthAWS),
		Tier:      TrustE0,
		SessionID: "sess-untrusted",
		Entities:  []string{"gateway"},
	})
	if err != nil {
		t.Fatalf("PutState E0: %v", err)
	}
	if qState.Status != StatusQuarantined {
		t.Fatalf("expected StatusQuarantined, got %s", qState.Status)
	}

	largeUntrusted := fmt.Sprintf("untrusted dump %s %s %s %s", synthOpenAI, synthAWS, synthGH, strings.Repeat("padding-data ", 20))
	qFact, err := store.AppendFact(ctx, FactInput{
		Topic:     "untrusted-log",
		Content:   largeUntrusted,
		Tier:      TrustE0,
		SessionID: "sess-untrusted",
		Entities:  []string{"gateway"},
	})
	if err != nil {
		t.Fatalf("AppendFact E0: %v", err)
	}
	if qFact.Status != StatusQuarantined {
		t.Fatalf("expected StatusQuarantined, got %s", qFact.Status)
	}

	assertNoSecretsOnDisk(t, dir, secrets)

	gotState, err := store.GetState(ctx, "gateway.auth")
	if err != nil {
		t.Fatalf("GetState: %v", err)
	}
	if gotState.ID != baseline.ID || gotState.Value != "vault-managed-token-v1" {
		t.Fatalf("E0 state overwrote active E1 state: got %+v", gotState)
	}

	if _, err := engine.Get(ctx, qState.ID, false); !errors.Is(err, ErrNotFound) {
		t.Fatalf("expected E0 Get to fail closed, got %v", err)
	}
	if view, err := engine.Get(ctx, qState.ID, true); err != nil || view.State == nil {
		t.Fatalf("expected E0 Get with includeQuarantined=true to succeed, got %v", err)
	}

	searchDef, err := engine.Search(ctx, SearchRequest{Query: "untrusted override dump"})
	if err != nil {
		t.Fatalf("Search default: %v", err)
	}
	if len(searchDef.Hits) != 0 {
		t.Fatalf("expected 0 hits for E0 without includeQuarantined, got %d", len(searchDef.Hits))
	}

	tocDef, err := engine.TOC(ctx, TOCRequest{})
	if err != nil {
		t.Fatalf("TOC default: %v", err)
	}
	if tocDef.TotalStates != 1 || tocDef.TotalFacts != 0 {
		t.Fatalf("expected 1 active state and 0 active facts in default TOC, got %+v", tocDef)
	}

	promoted, err := store.PromoteState(ctx, qState.ID, TrustE2)
	if err != nil {
		t.Fatalf("PromoteState: %v", err)
	}
	if promoted.Tier != TrustE2 || promoted.Status != StatusActive {
		t.Fatalf("unexpected promoted state: %+v", promoted)
	}
	afterPromote, err := store.GetState(ctx, "gateway.auth")
	if err != nil {
		t.Fatalf("GetState after promote: %v", err)
	}
	if afterPromote.ID != qState.ID {
		t.Fatalf("expected promoted state to be active, got %+v", afterPromote)
	}
}

func TestSemanticScorerRRFEntityAliasAndAdapter(t *testing.T) {
	ctx := context.Background()
	store, err := OpenStore(t.TempDir())
	if err != nil {
		t.Fatalf("OpenStore: %v", err)
	}

	zeroLexFact, err := store.AppendFact(ctx, FactInput{
		Topic:     "architecture",
		Content:   "Zero-downtime blue-green traffic shifting across regional ingress gateways",
		Tier:      TrustE2,
		SessionID: "sess-arch",
		Entities:  []string{"ingress-controller"},
		Aliases:   []string{"edge-router", "lb-mesh"},
		Tags:      []string{"infra"},
	})
	if err != nil {
		t.Fatalf("AppendFact zeroLex: %v", err)
	}
	_, err = store.AppendFact(ctx, FactInput{
		Topic:     "unrelated",
		Content:   "Weekly coffee bean inventory checklist for office kitchen",
		Tier:      TrustE1,
		SessionID: "sess-misc",
	})
	if err != nil {
		t.Fatalf("AppendFact unrelated: %v", err)
	}

	scorer := &stubSemanticScorer{
		scores: map[string]float64{
			zeroLexFact.ID: 0.94,
		},
	}
	distiller := &stubAsyncDistiller{
		states: []StateInput{{Key: "distilled.mode", Value: "canary", Tier: TrustE1}},
		facts:  []FactInput{{Topic: "distilled", Content: "Canary rollout verified", Tier: TrustE1}},
	}
	engine := NewRecallEngine(store, RecallConfig{
		Scorer:    scorer,
		Distiller: distiller,
	})

	resp, err := engine.Search(ctx, SearchRequest{
		Query: "seamless deployment cutover strategy",
		Limit: 5,
	})
	if err != nil {
		t.Fatalf("Search semantic: %v", err)
	}
	if len(resp.Hits) != 1 || resp.Hits[0].ID != zeroLexFact.ID || resp.Hits[0].SemanticScore != 0.94 {
		t.Fatalf("expected RRF semantic hit %s on zero-lexical-overlap query, got %+v", zeroLexFact.ID, resp.Hits)
	}

	aliasEngine := NewRecallEngine(store)
	aliasResp, err := aliasEngine.Search(ctx, SearchRequest{Query: "edge-router"})
	if err != nil {
		t.Fatalf("Search alias: %v", err)
	}
	if len(aliasResp.Hits) != 1 || aliasResp.Hits[0].ID != zeroLexFact.ID {
		t.Fatalf("expected entity/alias expansion to recall %s, got %+v", zeroLexFact.ID, aliasResp.Hits)
	}

	summary, err := engine.DistillAndRecord(ctx, DistillInput{SessionID: "sess-distill", Turns: []string{"turn1"}})
	if err != nil {
		t.Fatalf("DistillAndRecord: %v", err)
	}
	if summary.StatesWritten != 1 || summary.FactsWritten != 1 {
		t.Fatalf("unexpected distill summary: %+v", summary)
	}

	var adapter session.MemoryStore = NewSessionMemoryAdapter(store, aliasEngine)
	if err := adapter.Record(ctx, session.MemoryEntry{
		Key:    "session.pref",
		Value:  "dark-mode-enabled",
		Weight: 1.0,
		Tags:   []string{"ui"},
	}); err != nil {
		t.Fatalf("adapter.Record: %v", err)
	}
	recalled, err := adapter.Recall(ctx, "dark-mode", 5)
	if err != nil {
		t.Fatalf("adapter.Recall: %v", err)
	}
	if len(recalled) == 0 || recalled[0].Key != "session.pref" {
		t.Fatalf("expected adapter.Recall to find session.pref, got %+v", recalled)
	}
	pruned, err := adapter.Decay(ctx, 0.5, 0.8)
	if err != nil {
		t.Fatalf("adapter.Decay: %v", err)
	}
	if pruned < 1 {
		t.Fatalf("expected adapter.Decay to prune entries below 0.8, got %d", pruned)
	}
}

func TestConcurrencyRoundtripGzipBlobCompactAndSymlinkRejection(t *testing.T) {
	ctx := context.Background()
	dir := t.TempDir()
	store, err := OpenStore(dir, StoreOptions{BlobThreshold: 128})
	if err != nil {
		t.Fatalf("OpenStore: %v", err)
	}

	largePayload := strings.Repeat("compressible-telemetry-record-payload-", 40)
	v1, err := store.PutState(ctx, StateInput{
		Key:   "large.blob",
		Value: largePayload + "v1",
		Tier:  TrustE1,
	})
	if err != nil {
		t.Fatalf("PutState large v1: %v", err)
	}
	if !strings.HasPrefix(v1.BlobRef, BlobRefPrefix) {
		t.Fatalf("expected blob offload ref, got %q", v1.BlobRef)
	}
	blobHex := strings.TrimPrefix(v1.BlobRef, BlobRefPrefix)
	blobPath := filepath.Join(dir, "blobs", blobHex+".gz")
	blobInfo, err := os.Stat(blobPath)
	if err != nil {
		t.Fatalf("stat blob file: %v", err)
	}
	if int(blobInfo.Size()) >= len(largePayload) {
		t.Fatalf("expected gzip compression to shrink blob (%d >= %d)", blobInfo.Size(), len(largePayload))
	}

	_, err = store.PutState(ctx, StateInput{
		Key:   "large.blob",
		Value: largePayload + "v2",
		Tier:  TrustE2,
	})
	if err != nil {
		t.Fatalf("PutState large v2: %v", err)
	}

	var wg sync.WaitGroup
	engine := NewRecallEngine(store)
	for g := 0; g < 6; g++ {
		wg.Add(1)
		go func(worker int) {
			defer wg.Done()
			for i := 0; i < 4; i++ {
				_, _ = store.AppendFact(ctx, FactInput{
					Topic:     fmt.Sprintf("worker-%d", worker),
					Content:   fmt.Sprintf("concurrent observation %d-%d", worker, i),
					SessionID: fmt.Sprintf("sess-%d", worker),
				})
				_, _ = engine.Search(ctx, SearchRequest{Query: "concurrent observation", Limit: 5})
			}
		}(g)
	}
	wg.Wait()

	compactStats, err := store.Compact(ctx)
	if err != nil {
		t.Fatalf("Compact: %v", err)
	}
	if compactStats.RemovedStates != 1 || compactStats.RemovedBlobs != 1 {
		t.Fatalf("expected 1 superseded state and 1 orphan blob removed, got %+v", compactStats)
	}

	reopened, err := OpenStore(dir, StoreOptions{BlobThreshold: 128})
	if err != nil {
		t.Fatalf("OpenStore roundtrip: %v", err)
	}
	got, err := reopened.GetState(ctx, "large.blob")
	if err != nil {
		t.Fatalf("GetState after reopen: %v", err)
	}
	if got.Value != largePayload+"v2" {
		t.Fatalf("hydrated blob mismatch after reopen")
	}

	symDir := filepath.Join(t.TempDir(), "sym-link")
	if err := os.Symlink(dir, symDir); err != nil {
		t.Fatalf("os.Symlink: %v", err)
	}
	if _, err := OpenStore(symDir); !errors.Is(err, ErrSymlinkRejected) {
		t.Fatalf("expected ErrSymlinkRejected for symlink dir, got %v", err)
	}
}
