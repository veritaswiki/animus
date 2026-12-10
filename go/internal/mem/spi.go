package mem

import (
	"context"
	"errors"
	"math"
	"strings"
	"time"

	"github.com/veritaswiki/animus/go/internal/session"
)

type RecallDocument struct {
	ID         string     `json:"id"`
	Kind       RecordKind `json:"kind"`
	KeyOrTopic string     `json:"key_or_topic"`
	Text       string     `json:"text"`
	Tier       TrustTier  `json:"tier"`
	SessionID  string     `json:"session_id,omitempty"`
	Entities   []string   `json:"entities,omitempty"`
	Aliases    []string   `json:"aliases,omitempty"`
	Tags       []string   `json:"tags,omitempty"`
	Weight     float64    `json:"weight"`
	CreatedAt  time.Time  `json:"created_at"`
	UpdatedAt  time.Time  `json:"updated_at"`
}

type ScoredDoc struct {
	ID    string  `json:"id"`
	Score float64 `json:"score"`
}

type SemanticScorer interface {
	Score(ctx context.Context, query string, docs []RecallDocument) ([]ScoredDoc, error)
}

type DistillInput struct {
	SessionID string            `json:"session_id"`
	Turns     []string          `json:"turns"`
	Metadata  map[string]string `json:"metadata,omitempty"`
}

type DistillResult struct {
	States []StateInput `json:"states,omitempty"`
	Facts  []FactInput  `json:"facts,omitempty"`
}

type DistillSummary struct {
	StatesWritten int `json:"states_written"`
	FactsWritten  int `json:"facts_written"`
}

type AsyncDistiller interface {
	Distill(ctx context.Context, input DistillInput) (DistillResult, error)
}

type SessionMemoryAdapter struct {
	store  *Store
	engine *RecallEngine
}

var _ session.MemoryStore = (*SessionMemoryAdapter)(nil)

func NewSessionMemoryAdapter(store *Store, engine *RecallEngine) *SessionMemoryAdapter {
	if engine == nil && store != nil {
		engine = NewRecallEngine(store)
	}
	return &SessionMemoryAdapter{
		store:  store,
		engine: engine,
	}
}

func (a *SessionMemoryAdapter) Record(ctx context.Context, entry session.MemoryEntry) error {
	if err := ctx.Err(); err != nil {
		return err
	}
	if a == nil || a.store == nil {
		return ErrInvalidInput
	}
	key := strings.TrimSpace(entry.Key)
	if key == "" {
		return session.ErrInvalidMemoryKey
	}
	_, err := a.store.PutState(ctx, StateInput{
		Key:       key,
		Value:     entry.Value,
		Weight:    entry.Weight,
		Tags:      cloneStringSlice(entry.Tags),
		Tier:      TrustE1,
		Timestamp: entry.UpdatedAt,
	})
	return err
}

func (a *SessionMemoryAdapter) Recall(ctx context.Context, query string, limit int) ([]session.MemoryEntry, error) {
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	if a == nil || a.store == nil {
		return nil, ErrInvalidInput
	}
	eng := a.engine
	if eng == nil {
		eng = NewRecallEngine(a.store)
	}
	resp, err := eng.Search(ctx, SearchRequest{
		Query:        query,
		Limit:        limit,
		BudgetTokens: DefaultTokenBudget,
	})
	if err != nil {
		return nil, err
	}
	out := make([]session.MemoryEntry, 0, len(resp.Hits))
	for _, hit := range resp.Hits {
		out = append(out, session.MemoryEntry{
			Key:       hit.KeyOrTopic,
			Value:     hit.Text,
			Weight:    hit.Weight,
			Tags:      cloneStringSlice(hit.Tags),
			UpdatedAt: hit.UpdatedAt,
		})
	}
	return out, nil
}

func (a *SessionMemoryAdapter) Decay(ctx context.Context, factor float64, minWeight float64) (int, error) {
	if err := ctx.Err(); err != nil {
		return 0, err
	}
	if a == nil || a.store == nil {
		return 0, ErrInvalidInput
	}
	if math.IsNaN(factor) || math.IsInf(factor, 0) || factor <= 0 || factor > 1 ||
		math.IsNaN(minWeight) || math.IsInf(minWeight, 0) || minWeight < 0 {
		return 0, session.ErrInvalidDecayParam
	}
	removed, err := a.store.Decay(ctx, factor, minWeight)
	if errors.Is(err, ErrInvalidDecayParam) {
		return 0, session.ErrInvalidDecayParam
	}
	return removed, err
}
