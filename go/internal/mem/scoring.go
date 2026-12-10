package mem

import (
	"context"
	"math"
	"sort"
	"strings"
	"time"
	"unicode"
)

func (e *RecallEngine) collectDocs(ctx context.Context, req SearchRequest) ([]RecallDocument, error) {
	entityFilter := make(map[string]struct{}, len(req.Entities))
	for _, ent := range req.Entities {
		if norm := normalizeTerm(ent); norm != "" {
			entityFilter[norm] = struct{}{}
		}
	}
	docs := make([]RecallDocument, 0)
	if req.Kind == "" || req.Kind == KindState {
		states, err := e.store.ListStates(ctx, false, req.IncludeQuarantined)
		if err != nil {
			return nil, err
		}
		for _, st := range states {
			doc := RecallDocument{
				ID: st.ID, Kind: KindState, KeyOrTopic: st.Key, Text: st.Value, Tier: st.Tier,
				SessionID: st.SessionID, Entities: cloneStringSlice(st.Entities),
				Aliases: cloneStringSlice(st.Aliases), Tags: cloneStringSlice(st.Tags),
				Weight: st.Weight, CreatedAt: st.CreatedAt, UpdatedAt: st.UpdatedAt,
			}
			if matchesDocFilter(doc, req, entityFilter) {
				docs = append(docs, doc)
			}
		}
	}
	if req.Kind == "" || req.Kind == KindFact {
		facts, err := e.store.ListFacts(ctx, req.IncludeQuarantined)
		if err != nil {
			return nil, err
		}
		for _, fc := range facts {
			doc := RecallDocument{
				ID: fc.ID, Kind: KindFact, KeyOrTopic: fc.Topic, Text: fc.Content, Tier: fc.Tier,
				SessionID: fc.SessionID, Entities: cloneStringSlice(fc.Entities),
				Aliases: cloneStringSlice(fc.Aliases), Tags: cloneStringSlice(fc.Tags),
				Weight: fc.Weight, CreatedAt: fc.CreatedAt, UpdatedAt: fc.UpdatedAt,
			}
			if matchesDocFilter(doc, req, entityFilter) {
				docs = append(docs, doc)
			}
		}
	}
	return docs, nil
}

func matchesDocFilter(doc RecallDocument, req SearchRequest, entityFilter map[string]struct{}) bool {
	if !matchesTimeAndSession(doc.SessionID, doc.UpdatedAt, req.SessionID, req.Since, req.Until) {
		return false
	}
	if len(entityFilter) == 0 {
		return true
	}
	for _, ent := range doc.Entities {
		if _, ok := entityFilter[normalizeTerm(ent)]; ok {
			return true
		}
	}
	for _, al := range doc.Aliases {
		if _, ok := entityFilter[normalizeTerm(al)]; ok {
			return true
		}
	}
	return false
}

func hasEntityOrAlias(entities, aliases []string, target string) bool {
	for _, ent := range entities {
		if normalizeTerm(ent) == target {
			return true
		}
	}
	for _, al := range aliases {
		if normalizeTerm(al) == target {
			return true
		}
	}
	return false
}

func matchesTimeAndSession(sessionID string, updatedAt time.Time, filterSession string, since, until time.Time) bool {
	if filterSession != "" && sessionID != filterSession {
		return false
	}
	if !since.IsZero() && updatedAt.Before(since) {
		return false
	}
	if !until.IsZero() && updatedAt.After(until) {
		return false
	}
	return true
}

func expandQueryTerms(rawQuery string, queryTokens []string, docs []RecallDocument) ([]string, []string) {
	adj := make(map[string]map[string]struct{})
	tokenToNodes := make(map[string][]string)
	registered := make(map[string]struct{})
	addNode := func(node string) {
		if _, ok := registered[node]; ok {
			return
		}
		registered[node] = struct{}{}
		toks := tokenize(node)
		for _, tok := range toks {
			if len(tok) >= 2 || len(toks) == 1 {
				tokenToNodes[tok] = append(tokenToNodes[tok], node)
			}
		}
	}
	for _, doc := range docs {
		group := make([]string, 0, len(doc.Entities)+len(doc.Aliases))
		for _, ent := range doc.Entities {
			if norm := normalizeTerm(ent); norm != "" {
				group = append(group, norm)
				addNode(norm)
			}
		}
		for _, al := range doc.Aliases {
			if norm := normalizeTerm(al); norm != "" {
				group = append(group, norm)
				addNode(norm)
			}
		}
		if len(group) < 2 {
			continue
		}
		hub := group[0]
		if adj[hub] == nil {
			adj[hub] = make(map[string]struct{})
		}
		for _, member := range group[1:] {
			if member == hub {
				continue
			}
			if adj[member] == nil {
				adj[member] = make(map[string]struct{})
			}
			adj[hub][member] = struct{}{}
			adj[member][hub] = struct{}{}
		}
	}
	origSet := make(map[string]struct{}, len(queryTokens))
	queue, visited := make([]string, 0), make(map[string]struct{})
	enqueue := func(node string) {
		if _, ok := visited[node]; !ok {
			visited[node] = struct{}{}
			queue = append(queue, node)
		}
	}
	if lowerQuery := normalizeTerm(rawQuery); lowerQuery != "" {
		if _, ok := registered[lowerQuery]; ok {
			enqueue(lowerQuery)
		}
	}
	for _, qt := range queryTokens {
		origSet[qt] = struct{}{}
		for _, node := range tokenToNodes[qt] {
			enqueue(node)
		}
	}
	for len(queue) > 0 {
		curr := queue[0]
		queue = queue[1:]
		for next := range adj[curr] {
			enqueue(next)
		}
	}
	expandedSet := make(map[string]struct{})
	searchSet := make(map[string]struct{}, len(queryTokens))
	for _, qt := range queryTokens {
		searchSet[qt] = struct{}{}
	}
	for node := range visited {
		for _, tok := range tokenize(node) {
			searchSet[tok] = struct{}{}
			if _, isOrig := origSet[tok]; !isOrig {
				expandedSet[tok] = struct{}{}
			}
		}
	}
	return sortedKeys(expandedSet), sortedKeys(searchSet)
}

func computeBM25(docs []RecallDocument, terms []string, k1, b float64) map[string]float64 {
	scores := make(map[string]float64, len(docs))
	if len(docs) == 0 || len(terms) == 0 {
		return scores
	}
	docTermFreqs := make([]map[string]int, len(docs))
	docLens := make([]int, len(docs))
	df := make(map[string]int)
	totalLen := 0
	for i, doc := range docs {
		toks := tokenizeDoc(doc)
		docLens[i] = len(toks)
		totalLen += len(toks)
		tf := make(map[string]int, len(toks))
		for _, tok := range toks {
			tf[tok]++
		}
		docTermFreqs[i] = tf
		for tok := range tf {
			df[tok]++
		}
	}
	avgLen := max(1.0, float64(totalLen)/float64(len(docs)))
	n := float64(len(docs))
	for i, doc := range docs {
		tf, dl, score := docTermFreqs[i], float64(docLens[i]), 0.0
		for _, term := range terms {
			freq := float64(tf[term])
			if freq <= 0 {
				continue
			}
			docFreq := float64(df[term])
			idf := math.Log(1.0 + (n-docFreq+0.5)/(docFreq+0.5))
			score += idf * (freq * (k1 + 1.0)) / (freq + k1*(1.0-b+b*(dl/avgLen)))
		}
		if score > 0 {
			scores[doc.ID] = score
		}
	}
	return scores
}

func buildRankMap(docs []RecallDocument, scores map[string]float64) map[string]int {
	type pair struct {
		id        string
		score     float64
		updatedAt time.Time
	}
	ranked := make([]pair, 0, len(scores))
	for _, d := range docs {
		if sc := scores[d.ID]; sc > 0 {
			ranked = append(ranked, pair{id: d.ID, score: sc, updatedAt: d.UpdatedAt})
		}
	}
	sort.Slice(ranked, func(i, j int) bool {
		if ranked[i].score != ranked[j].score {
			return ranked[i].score > ranked[j].score
		}
		if !ranked[i].updatedAt.Equal(ranked[j].updatedAt) {
			return ranked[i].updatedAt.After(ranked[j].updatedAt)
		}
		return ranked[i].id < ranked[j].id
	})
	out := make(map[string]int, len(ranked))
	for idx, p := range ranked {
		out[p.id] = idx + 1
	}
	return out
}

func docToHit(doc RecallDocument, score, lexScore, semScore float64) RecallHit {
	return RecallHit{
		ID: doc.ID, Kind: doc.Kind, KeyOrTopic: doc.KeyOrTopic, Text: doc.Text, Tier: doc.Tier,
		SessionID: doc.SessionID, Entities: cloneStringSlice(doc.Entities),
		Aliases: cloneStringSlice(doc.Aliases), Tags: cloneStringSlice(doc.Tags),
		Score: score, LexicalScore: lexScore, SemanticScore: semScore, Weight: doc.Weight,
		Tokens: estimateTokens(doc.KeyOrTopic + " " + doc.Text), CreatedAt: doc.CreatedAt, UpdatedAt: doc.UpdatedAt,
	}
}

func sortRecallHits(hits []RecallHit, sortBy string) {
	sort.Slice(hits, func(i, j int) bool {
		switch strings.ToLower(strings.TrimSpace(sortBy)) {
		case "time_desc":
			if !hits[i].UpdatedAt.Equal(hits[j].UpdatedAt) {
				return hits[i].UpdatedAt.After(hits[j].UpdatedAt)
			}
			return hits[i].ID < hits[j].ID
		case "time_asc":
			if !hits[i].UpdatedAt.Equal(hits[j].UpdatedAt) {
				return hits[i].UpdatedAt.Before(hits[j].UpdatedAt)
			}
			return hits[i].ID < hits[j].ID
		default:
			if hits[i].Score != hits[j].Score {
				return hits[i].Score > hits[j].Score
			}
			if !hits[i].UpdatedAt.Equal(hits[j].UpdatedAt) {
				return hits[i].UpdatedAt.After(hits[j].UpdatedAt)
			}
			return hits[i].ID < hits[j].ID
		}
	})
}

func tokenizeDoc(doc RecallDocument) []string {
	var b strings.Builder
	b.WriteString(doc.KeyOrTopic)
	b.WriteByte(' ')
	b.WriteString(doc.Text)
	for _, s := range doc.Entities {
		b.WriteByte(' ')
		b.WriteString(s)
	}
	for _, s := range doc.Aliases {
		b.WriteByte(' ')
		b.WriteString(s)
	}
	for _, s := range doc.Tags {
		b.WriteByte(' ')
		b.WriteString(s)
	}
	return tokenize(b.String())
}

func tokenize(s string) []string {
	return strings.FieldsFunc(strings.ToLower(s), func(r rune) bool {
		return !unicode.IsLetter(r) && !unicode.IsDigit(r)
	})
}

func normalizeTerm(s string) string {
	return strings.ToLower(strings.TrimSpace(s))
}

func estimateTokens(s string) int {
	return max(1, (len(s)+3)/4)
}

func getOrInitSession(m map[string]*TOCSessionSummary, id string) *TOCSessionSummary {
	if existing, ok := m[id]; ok {
		return existing
	}
	created := &TOCSessionSummary{SessionID: id}
	m[id] = created
	return created
}

func sortedKeys(m map[string]struct{}) []string {
	if len(m) == 0 {
		return nil
	}
	out := make([]string, 0, len(m))
	for k := range m {
		out = append(out, k)
	}
	sort.Strings(out)
	return out
}
