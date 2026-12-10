package mem

import (
	"context"
	"math"
	"sort"
	"strings"
	"time"
)

type RecallConfig struct {
	DefaultBudgetTokens int
	RRFK                float64
	BM25K1              float64
	BM25B               float64
	Scorer              SemanticScorer
	Distiller           AsyncDistiller
}

type RecallEngine struct {
	store *Store
	cfg   RecallConfig
}

func NewRecallEngine(store *Store, cfg ...RecallConfig) *RecallEngine {
	c := RecallConfig{DefaultBudgetTokens: DefaultTokenBudget, RRFK: 60.0, BM25K1: 1.2, BM25B: 0.75}
	if len(cfg) > 0 {
		in := cfg[0]
		if in.DefaultBudgetTokens > 0 {
			c.DefaultBudgetTokens = in.DefaultBudgetTokens
		}
		if !math.IsNaN(in.RRFK) && !math.IsInf(in.RRFK, 0) && in.RRFK > 0 {
			c.RRFK = in.RRFK
		}
		if !math.IsNaN(in.BM25K1) && !math.IsInf(in.BM25K1, 0) && in.BM25K1 > 0 {
			c.BM25K1 = in.BM25K1
		}
		if !math.IsNaN(in.BM25B) && !math.IsInf(in.BM25B, 0) && in.BM25B > 0 && in.BM25B <= 1 {
			c.BM25B = in.BM25B
		}
		c.Scorer, c.Distiller = in.Scorer, in.Distiller
	}
	return &RecallEngine{store: store, cfg: c}
}

type SearchRequest struct {
	Query              string     `json:"query"`
	Limit              int        `json:"limit,omitempty"`
	BudgetTokens       int        `json:"budget_tokens,omitempty"`
	SessionID          string     `json:"session_id,omitempty"`
	Kind               RecordKind `json:"kind,omitempty"`
	Entities           []string   `json:"entities,omitempty"`
	Since              time.Time  `json:"since,omitempty"`
	Until              time.Time  `json:"until,omitempty"`
	SortBy             string     `json:"sort_by,omitempty"`
	IncludeQuarantined bool       `json:"include_quarantined,omitempty"`
}

type RecallHit struct {
	ID            string     `json:"id"`
	Kind          RecordKind `json:"kind"`
	KeyOrTopic    string     `json:"key_or_topic"`
	Text          string     `json:"text"`
	Tier          TrustTier  `json:"tier"`
	SessionID     string     `json:"session_id,omitempty"`
	Entities      []string   `json:"entities,omitempty"`
	Aliases       []string   `json:"aliases,omitempty"`
	Tags          []string   `json:"tags,omitempty"`
	Score         float64    `json:"score"`
	LexicalScore  float64    `json:"lexical_score"`
	SemanticScore float64    `json:"semantic_score"`
	Weight        float64    `json:"weight"`
	Tokens        int        `json:"tokens"`
	CreatedAt     time.Time  `json:"created_at"`
	UpdatedAt     time.Time  `json:"updated_at"`
}

type SearchResponse struct {
	Query         string      `json:"query"`
	ExpandedTerms []string    `json:"expanded_terms,omitempty"`
	Hits          []RecallHit `json:"hits"`
	TotalMatched  int         `json:"total_matched"`
	UsedTokens    int         `json:"used_tokens"`
	BudgetTokens  int         `json:"budget_tokens"`
	Truncated     bool        `json:"truncated"`
}

type TOCRequest struct {
	SessionID          string `json:"session_id,omitempty"`
	IncludeQuarantined bool   `json:"include_quarantined,omitempty"`
}

type TOCStateSummary struct {
	ID        string    `json:"id"`
	Key       string    `json:"key"`
	Tier      TrustTier `json:"tier"`
	Version   int       `json:"version"`
	SessionID string    `json:"session_id,omitempty"`
	UpdatedAt time.Time `json:"updated_at"`
}

type TOCSessionSummary struct {
	SessionID   string    `json:"session_id"`
	StateCount  int       `json:"state_count"`
	FactCount   int       `json:"fact_count"`
	LastUpdated time.Time `json:"last_updated"`
}

type TOCResponse struct {
	Stats       StoreStats          `json:"stats"`
	TotalStates int                 `json:"total_states"`
	TotalFacts  int                 `json:"total_facts"`
	States      []TOCStateSummary   `json:"states"`
	Sessions    []TOCSessionSummary `json:"sessions"`
	Topics      []string            `json:"topics,omitempty"`
	Entities    []string            `json:"entities,omitempty"`
}

type TimelineRequest struct {
	SessionID          string     `json:"session_id,omitempty"`
	Entity             string     `json:"entity,omitempty"`
	Kind               RecordKind `json:"kind,omitempty"`
	Since              time.Time  `json:"since,omitempty"`
	Until              time.Time  `json:"until,omitempty"`
	Limit              int        `json:"limit,omitempty"`
	Ascending          bool       `json:"ascending,omitempty"`
	IncludeHistory     bool       `json:"include_history,omitempty"`
	IncludeQuarantined bool       `json:"include_quarantined,omitempty"`
}

type TimelineItem struct {
	ID         string      `json:"id"`
	Kind       RecordKind  `json:"kind"`
	Status     EntryStatus `json:"status"`
	KeyOrTopic string      `json:"key_or_topic"`
	Text       string      `json:"text"`
	Tier       TrustTier   `json:"tier"`
	SessionID  string      `json:"session_id,omitempty"`
	Entities   []string    `json:"entities,omitempty"`
	Weight     float64     `json:"weight"`
	CreatedAt  time.Time   `json:"created_at"`
	UpdatedAt  time.Time   `json:"updated_at"`
}

type TimelineResponse struct {
	Items     []TimelineItem `json:"items"`
	Total     int            `json:"total"`
	Truncated bool           `json:"truncated"`
}

func (e *RecallEngine) Search(ctx context.Context, req SearchRequest) (SearchResponse, error) {
	if err := checkCtx(ctx); err != nil {
		return SearchResponse{}, err
	}
	if e == nil || e.store == nil {
		return SearchResponse{}, ErrInvalidInput
	}
	budget := req.BudgetTokens
	if budget <= 0 {
		budget = e.cfg.DefaultBudgetTokens
	}
	docs, err := e.collectDocs(ctx, req)
	if err != nil {
		return SearchResponse{}, err
	}
	resp := SearchResponse{Query: req.Query, Hits: make([]RecallHit, 0), BudgetTokens: budget}
	if len(docs) == 0 {
		return resp, nil
	}

	var hits []RecallHit
	trimmedQuery := strings.TrimSpace(req.Query)
	if trimmedQuery == "" {
		hits = make([]RecallHit, 0, len(docs))
		for _, doc := range docs {
			hits = append(hits, docToHit(doc, doc.Weight, 0, 0))
		}
	} else {
		queryTokens := tokenize(trimmedQuery)
		expandedTerms, searchTerms := expandQueryTerms(trimmedQuery, queryTokens, docs)
		resp.ExpandedTerms = expandedTerms
		lexScores := computeBM25(docs, searchTerms, e.cfg.BM25K1, e.cfg.BM25B)
		hits, err = e.scoreHits(ctx, req.Query, docs, lexScores)
		if err != nil {
			return SearchResponse{}, err
		}
	}

	sortRecallHits(hits, req.SortBy)
	resp.TotalMatched = len(hits)
	selected := make([]RecallHit, 0, len(hits))
	usedTokens := 0
	for _, hit := range hits {
		if (req.Limit > 0 && len(selected) >= req.Limit) || usedTokens+hit.Tokens > budget {
			resp.Truncated = true
			break
		}
		selected = append(selected, hit)
		usedTokens += hit.Tokens
	}
	resp.Hits, resp.UsedTokens = selected, usedTokens
	return resp, nil
}

func (e *RecallEngine) scoreHits(ctx context.Context, query string, docs []RecallDocument, lexScores map[string]float64) ([]RecallHit, error) {
	if e.cfg.Scorer == nil {
		hits := make([]RecallHit, 0, len(docs))
		for _, doc := range docs {
			if ls := lexScores[doc.ID]; ls > 0 {
				hits = append(hits, docToHit(doc, ls, ls, 0))
			}
		}
		return hits, nil
	}
	scored, err := e.cfg.Scorer.Score(ctx, query, docs)
	if err != nil {
		return nil, err
	}
	semScores := make(map[string]float64, len(scored))
	for _, s := range scored {
		if prev, ok := semScores[s.ID]; !ok || s.Score > prev {
			semScores[s.ID] = s.Score
		}
	}
	lexRanks := buildRankMap(docs, lexScores)
	semRanks := buildRankMap(docs, semScores)
	hits := make([]RecallHit, 0, len(docs))
	for _, doc := range docs {
		ls, ss := lexScores[doc.ID], semScores[doc.ID]
		if ls <= 0 && ss <= 0 {
			continue
		}
		rrf := 0.0
		if ls > 0 {
			rrf += 1.0 / (e.cfg.RRFK + float64(lexRanks[doc.ID]))
		}
		if ss > 0 {
			rrf += 1.0 / (e.cfg.RRFK + float64(semRanks[doc.ID]))
		}
		hits = append(hits, docToHit(doc, rrf, ls, ss))
	}
	return hits, nil
}

func (e *RecallEngine) TOC(ctx context.Context, req TOCRequest) (TOCResponse, error) {
	if err := checkCtx(ctx); err != nil {
		return TOCResponse{}, err
	}
	if e == nil || e.store == nil {
		return TOCResponse{}, ErrInvalidInput
	}
	states, err := e.store.ListStates(ctx, false, req.IncludeQuarantined)
	if err != nil {
		return TOCResponse{}, err
	}
	facts, err := e.store.ListFacts(ctx, req.IncludeQuarantined)
	if err != nil {
		return TOCResponse{}, err
	}
	stateSummaries := make([]TOCStateSummary, 0, len(states))
	sessionMap := make(map[string]*TOCSessionSummary)
	topicSet, entitySet := make(map[string]struct{}), make(map[string]struct{})
	for _, st := range states {
		if req.SessionID != "" && st.SessionID != req.SessionID {
			continue
		}
		stateSummaries = append(stateSummaries, TOCStateSummary{
			ID: st.ID, Key: st.Key, Tier: st.Tier, Version: st.Version, SessionID: st.SessionID, UpdatedAt: st.UpdatedAt,
		})
		for _, ent := range st.Entities {
			entitySet[ent] = struct{}{}
		}
		if st.SessionID != "" {
			sess := getOrInitSession(sessionMap, st.SessionID)
			sess.StateCount++
			if st.UpdatedAt.After(sess.LastUpdated) {
				sess.LastUpdated = st.UpdatedAt
			}
		}
	}
	totalFacts := 0
	for _, fc := range facts {
		if req.SessionID != "" && fc.SessionID != req.SessionID {
			continue
		}
		totalFacts++
		if fc.Topic != "" {
			topicSet[fc.Topic] = struct{}{}
		}
		for _, ent := range fc.Entities {
			entitySet[ent] = struct{}{}
		}
		if fc.SessionID != "" {
			sess := getOrInitSession(sessionMap, fc.SessionID)
			sess.FactCount++
			if fc.UpdatedAt.After(sess.LastUpdated) {
				sess.LastUpdated = fc.UpdatedAt
			}
		}
	}
	sort.Slice(stateSummaries, func(i, j int) bool {
		if !stateSummaries[i].UpdatedAt.Equal(stateSummaries[j].UpdatedAt) {
			return stateSummaries[i].UpdatedAt.After(stateSummaries[j].UpdatedAt)
		}
		return stateSummaries[i].ID < stateSummaries[j].ID
	})
	sessions := make([]TOCSessionSummary, 0, len(sessionMap))
	for _, s := range sessionMap {
		sessions = append(sessions, *s)
	}
	sort.Slice(sessions, func(i, j int) bool {
		if !sessions[i].LastUpdated.Equal(sessions[j].LastUpdated) {
			return sessions[i].LastUpdated.After(sessions[j].LastUpdated)
		}
		return sessions[i].SessionID < sessions[j].SessionID
	})
	return TOCResponse{
		Stats: e.store.Stats(), TotalStates: len(stateSummaries), TotalFacts: totalFacts,
		States: stateSummaries, Sessions: sessions, Topics: sortedKeys(topicSet), Entities: sortedKeys(entitySet),
	}, nil
}

func (e *RecallEngine) Timeline(ctx context.Context, req TimelineRequest) (TimelineResponse, error) {
	if err := checkCtx(ctx); err != nil {
		return TimelineResponse{}, err
	}
	if e == nil || e.store == nil {
		return TimelineResponse{}, ErrInvalidInput
	}
	normEnt := normalizeTerm(req.Entity)
	items := make([]TimelineItem, 0)
	if req.Kind == "" || req.Kind == KindState {
		states, err := e.store.ListStates(ctx, req.IncludeHistory, req.IncludeQuarantined)
		if err != nil {
			return TimelineResponse{}, err
		}
		for _, st := range states {
			if !matchesTimeAndSession(st.SessionID, st.UpdatedAt, req.SessionID, req.Since, req.Until) ||
				(normEnt != "" && !hasEntityOrAlias(st.Entities, st.Aliases, normEnt)) {
				continue
			}
			items = append(items, TimelineItem{
				ID: st.ID, Kind: KindState, Status: st.Status, KeyOrTopic: st.Key, Text: st.Value,
				Tier: st.Tier, SessionID: st.SessionID, Entities: cloneStringSlice(st.Entities),
				Weight: st.Weight, CreatedAt: st.CreatedAt, UpdatedAt: st.UpdatedAt,
			})
		}
	}
	if req.Kind == "" || req.Kind == KindFact {
		facts, err := e.store.ListFacts(ctx, req.IncludeQuarantined)
		if err != nil {
			return TimelineResponse{}, err
		}
		for _, fc := range facts {
			if !matchesTimeAndSession(fc.SessionID, fc.UpdatedAt, req.SessionID, req.Since, req.Until) ||
				(normEnt != "" && !hasEntityOrAlias(fc.Entities, fc.Aliases, normEnt)) {
				continue
			}
			items = append(items, TimelineItem{
				ID: fc.ID, Kind: KindFact, Status: fc.Status, KeyOrTopic: fc.Topic, Text: fc.Content,
				Tier: fc.Tier, SessionID: fc.SessionID, Entities: cloneStringSlice(fc.Entities),
				Weight: fc.Weight, CreatedAt: fc.CreatedAt, UpdatedAt: fc.UpdatedAt,
			})
		}
	}
	sort.Slice(items, func(i, j int) bool {
		if !items[i].UpdatedAt.Equal(items[j].UpdatedAt) {
			if req.Ascending {
				return items[i].UpdatedAt.Before(items[j].UpdatedAt)
			}
			return items[i].UpdatedAt.After(items[j].UpdatedAt)
		}
		return items[i].ID < items[j].ID
	})
	total, truncated := len(items), false
	if req.Limit > 0 && len(items) > req.Limit {
		items, truncated = items[:req.Limit], true
	}
	return TimelineResponse{Items: items, Total: total, Truncated: truncated}, nil
}

func (e *RecallEngine) Get(ctx context.Context, id string, includeQuarantined bool) (*RecordView, error) {
	if err := checkCtx(ctx); err != nil {
		return nil, err
	}
	if e == nil || e.store == nil {
		return nil, ErrInvalidInput
	}
	return e.store.GetByID(ctx, id, includeQuarantined)
}

func (e *RecallEngine) DistillAndRecord(ctx context.Context, input DistillInput) (DistillSummary, error) {
	if err := checkCtx(ctx); err != nil {
		return DistillSummary{}, err
	}
	if e == nil || e.store == nil || e.cfg.Distiller == nil {
		return DistillSummary{}, ErrInvalidInput
	}
	res, err := e.cfg.Distiller.Distill(ctx, input)
	if err != nil {
		return DistillSummary{}, err
	}
	var summary DistillSummary
	for _, st := range res.States {
		if st.SessionID == "" && input.SessionID != "" {
			st.SessionID = input.SessionID
		}
		if _, err := e.store.PutState(ctx, st); err != nil {
			return summary, err
		}
		summary.StatesWritten++
	}
	for _, fc := range res.Facts {
		if fc.SessionID == "" && input.SessionID != "" {
			fc.SessionID = input.SessionID
		}
		if _, err := e.store.AppendFact(ctx, fc); err != nil {
			return summary, err
		}
		summary.FactsWritten++
	}
	return summary, nil
}
