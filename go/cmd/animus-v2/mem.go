package main

import (
	"context"
	"errors"
	"fmt"
	"io"
	"strings"

	"github.com/veritaswiki/animus/go/internal/mem"
)

func runMem(args []string, stdout, stderr io.Writer) int {
	if len(args) == 0 {
		return writeErr(stderr, errors.New("usage: animus-v2 mem <state|fact|toc|search|timeline|get|compact> [flags]"))
	}
	switch args[0] {
	case "state":
		return runMemState(args[1:], stdout, stderr)
	case "fact":
		return runMemFact(args[1:], stdout, stderr)
	case "toc":
		return runMemTOC(args[1:], stdout, stderr)
	case "search":
		return runMemSearch(args[1:], stdout, stderr)
	case "timeline":
		return runMemTimeline(args[1:], stdout, stderr)
	case "get":
		return runMemGet(args[1:], stdout, stderr)
	case "compact":
		return runMemCompact(args[1:], stdout, stderr)
	default:
		return writeErr(stderr, fmt.Errorf("unknown mem subcommand %q", args[0]))
	}
}

func emitMemJSON(stdout, stderr io.Writer, v any) int {
	if err := writeJSON(stdout, v); err != nil {
		return writeErr(stderr, err)
	}
	return 0
}

func openMemStore(dir string) (*mem.Store, error) {
	trimmed := strings.TrimSpace(dir)
	if trimmed == "" {
		return nil, errors.New("--dir is required")
	}
	return mem.OpenStore(trimmed)
}

func parseMemTier(raw string) (mem.TrustTier, error) {
	switch strings.ToUpper(strings.TrimSpace(raw)) {
	case "", "E1":
		return mem.TrustE1, nil
	case "E0":
		return mem.TrustE0, nil
	case "E2":
		return mem.TrustE2, nil
	case "E3":
		return mem.TrustE3, nil
	default:
		return "", fmt.Errorf("invalid --tier %q (expected E0|E1|E2|E3)", raw)
	}
}

func parseMemKind(raw string) (mem.RecordKind, error) {
	switch strings.ToLower(strings.TrimSpace(raw)) {
	case "":
		return "", nil
	case "state":
		return mem.KindState, nil
	case "fact":
		return mem.KindFact, nil
	default:
		return "", fmt.Errorf("invalid --kind %q (expected state|fact)", raw)
	}
}

func validateMemSort(raw string) (string, error) {
	s := strings.ToLower(strings.TrimSpace(raw))
	switch s {
	case "", "relevance":
		return "relevance", nil
	case "time_desc", "time_asc":
		return s, nil
	default:
		return "", fmt.Errorf("invalid --sort %q (expected relevance|time_desc|time_asc)", raw)
	}
}

func countTrueFlags(flags ...bool) int {
	n := 0
	for _, f := range flags {
		if f {
			n++
		}
	}
	return n
}

func runMemState(args []string, stdout, stderr io.Writer) int {
	fs := newFlagSet("mem state", stderr)
	dir := fs.String("dir", "", "memory store directory")
	doSet := fs.Bool("set", false, "set singleton state")
	doGet := fs.Bool("get", false, "get active singleton state")
	doDelete := fs.Bool("delete", false, "delete state")
	doPromote := fs.Bool("promote", false, "promote quarantined state")
	doList := fs.Bool("list", false, "list states")
	key := fs.String("key", "", "state key")
	value := fs.String("value", "", "state value")
	id := fs.String("id", "", "state entry ID")
	tier := fs.String("tier", "E1", "trust tier (E0|E1|E2|E3)")
	sessionID := fs.String("session", "", "session ID")
	entities := fs.String("entities", "", "comma-separated entities")
	aliases := fs.String("aliases", "", "comma-separated aliases")
	tags := fs.String("tags", "", "comma-separated tags")
	weight := fs.Float64("weight", 1.0, "entry weight")
	history := fs.Bool("history", false, "include superseded and tombstoned history")
	includeQuarantined := fs.Bool("include-quarantined", false, "include E0 quarantined entries")

	if err := parseFlags(fs, args); err != nil {
		return writeErr(stderr, err)
	}
	if countTrueFlags(*doSet, *doGet, *doDelete, *doPromote, *doList) != 1 {
		return writeErr(stderr, errors.New("mem state requires exactly one of --set, --get, --delete, --promote, or --list"))
	}
	store, err := openMemStore(*dir)
	if err != nil {
		return writeErr(stderr, err)
	}
	ctx := context.Background()

	switch {
	case *doSet:
		if strings.TrimSpace(*key) == "" {
			return writeErr(stderr, errors.New("--key is required with --set"))
		}
		parsedTier, err := parseMemTier(*tier)
		if err != nil {
			return writeErr(stderr, err)
		}
		entry, err := store.PutState(ctx, mem.StateInput{
			Key:       *key,
			Value:     *value,
			Tier:      parsedTier,
			SessionID: *sessionID,
			Entities:  parseCSV(*entities),
			Aliases:   parseCSV(*aliases),
			Tags:      parseCSV(*tags),
			Weight:    *weight,
		})
		if err != nil {
			return writeErr(stderr, err)
		}
		return emitMemJSON(stdout, stderr, entry)
	case *doGet:
		if strings.TrimSpace(*key) == "" {
			return writeErr(stderr, errors.New("--key is required with --get"))
		}
		entry, err := store.GetState(ctx, *key)
		if err != nil {
			return writeErr(stderr, err)
		}
		return emitMemJSON(stdout, stderr, entry)
	case *doDelete:
		if strings.TrimSpace(*key) == "" {
			return writeErr(stderr, errors.New("--key is required with --delete"))
		}
		entry, err := store.DeleteState(ctx, *key, *sessionID)
		if err != nil {
			return writeErr(stderr, err)
		}
		return emitMemJSON(stdout, stderr, entry)
	case *doPromote:
		if strings.TrimSpace(*id) == "" {
			return writeErr(stderr, errors.New("--id is required with --promote"))
		}
		parsedTier, err := parseMemTier(*tier)
		if err != nil {
			return writeErr(stderr, err)
		}
		entry, err := store.PromoteState(ctx, *id, parsedTier)
		if err != nil {
			return writeErr(stderr, err)
		}
		return emitMemJSON(stdout, stderr, entry)
	default:
		entries, err := store.ListStates(ctx, *history, *includeQuarantined)
		if err != nil {
			return writeErr(stderr, err)
		}
		return emitMemJSON(stdout, stderr, map[string]any{
			"states": entries,
			"count":  len(entries),
		})
	}
}

func runMemFact(args []string, stdout, stderr io.Writer) int {
	fs := newFlagSet("mem fact", stderr)
	dir := fs.String("dir", "", "memory store directory")
	doAdd := fs.Bool("add", false, "append a fact")
	doDelete := fs.Bool("delete", false, "delete a fact by ID")
	doList := fs.Bool("list", false, "list facts")
	id := fs.String("id", "", "fact ID")
	topic := fs.String("topic", "", "fact topic")
	content := fs.String("content", "", "fact content")
	tier := fs.String("tier", "E1", "trust tier (E0|E1|E2|E3)")
	sessionID := fs.String("session", "", "session ID")
	entities := fs.String("entities", "", "comma-separated entities")
	aliases := fs.String("aliases", "", "comma-separated aliases")
	tags := fs.String("tags", "", "comma-separated tags")
	weight := fs.Float64("weight", 1.0, "entry weight")
	includeQuarantined := fs.Bool("include-quarantined", false, "include E0 quarantined entries")

	if err := parseFlags(fs, args); err != nil {
		return writeErr(stderr, err)
	}
	if countTrueFlags(*doAdd, *doDelete, *doList) != 1 {
		return writeErr(stderr, errors.New("mem fact requires exactly one of --add, --delete, or --list"))
	}
	store, err := openMemStore(*dir)
	if err != nil {
		return writeErr(stderr, err)
	}
	ctx := context.Background()

	switch {
	case *doAdd:
		if strings.TrimSpace(*content) == "" {
			return writeErr(stderr, errors.New("--content is required with --add"))
		}
		parsedTier, err := parseMemTier(*tier)
		if err != nil {
			return writeErr(stderr, err)
		}
		entry, err := store.AppendFact(ctx, mem.FactInput{
			Topic:     *topic,
			Content:   *content,
			Tier:      parsedTier,
			SessionID: *sessionID,
			Entities:  parseCSV(*entities),
			Aliases:   parseCSV(*aliases),
			Tags:      parseCSV(*tags),
			Weight:    *weight,
		})
		if err != nil {
			return writeErr(stderr, err)
		}
		return emitMemJSON(stdout, stderr, entry)
	case *doDelete:
		if strings.TrimSpace(*id) == "" {
			return writeErr(stderr, errors.New("--id is required with --delete"))
		}
		if err := store.DeleteFact(ctx, *id); err != nil {
			return writeErr(stderr, err)
		}
		return emitMemJSON(stdout, stderr, map[string]any{
			"deleted": true,
			"id":      *id,
		})
	default:
		entries, err := store.ListFacts(ctx, *includeQuarantined)
		if err != nil {
			return writeErr(stderr, err)
		}
		return emitMemJSON(stdout, stderr, map[string]any{
			"facts": entries,
			"count": len(entries),
		})
	}
}

func runMemTOC(args []string, stdout, stderr io.Writer) int {
	fs := newFlagSet("mem toc", stderr)
	dir := fs.String("dir", "", "memory store directory")
	includeQuarantined := fs.Bool("include-quarantined", false, "include E0 quarantined entries")

	if err := parseFlags(fs, args); err != nil {
		return writeErr(stderr, err)
	}
	store, err := openMemStore(*dir)
	if err != nil {
		return writeErr(stderr, err)
	}
	engine := mem.NewRecallEngine(store)
	resp, err := engine.TOC(context.Background(), mem.TOCRequest{
		IncludeQuarantined: *includeQuarantined,
	})
	if err != nil {
		return writeErr(stderr, err)
	}
	return emitMemJSON(stdout, stderr, resp)
}

func runMemSearch(args []string, stdout, stderr io.Writer) int {
	fs := newFlagSet("mem search", stderr)
	dir := fs.String("dir", "", "memory store directory")
	query := fs.String("query", "", "search query")
	limit := fs.Int("limit", 0, "maximum number of results")
	budget := fs.Int("budget", mem.DefaultTokenBudget, "token budget")
	sessionID := fs.String("session", "", "filter by session ID")
	kind := fs.String("kind", "", "filter by record kind (state|fact)")
	entities := fs.String("entities", "", "comma-separated entity filter")
	sortBy := fs.String("sort", "relevance", "sort order (relevance|time_desc|time_asc)")
	includeQuarantined := fs.Bool("include-quarantined", false, "include E0 quarantined entries")

	if err := parseFlags(fs, args); err != nil {
		return writeErr(stderr, err)
	}
	if strings.TrimSpace(*query) == "" {
		return writeErr(stderr, errors.New("--query is required"))
	}
	parsedKind, err := parseMemKind(*kind)
	if err != nil {
		return writeErr(stderr, err)
	}
	parsedSort, err := validateMemSort(*sortBy)
	if err != nil {
		return writeErr(stderr, err)
	}
	store, err := openMemStore(*dir)
	if err != nil {
		return writeErr(stderr, err)
	}
	engine := mem.NewRecallEngine(store)
	resp, err := engine.Search(context.Background(), mem.SearchRequest{
		Query:              *query,
		Limit:              *limit,
		BudgetTokens:       *budget,
		SessionID:          *sessionID,
		Kind:               parsedKind,
		Entities:           parseCSV(*entities),
		SortBy:             parsedSort,
		IncludeQuarantined: *includeQuarantined,
	})
	if err != nil {
		return writeErr(stderr, err)
	}
	return emitMemJSON(stdout, stderr, resp)
}

func runMemTimeline(args []string, stdout, stderr io.Writer) int {
	fs := newFlagSet("mem timeline", stderr)
	dir := fs.String("dir", "", "memory store directory")
	sessionID := fs.String("session", "", "filter by session ID")
	entity := fs.String("entity", "", "filter by entity")
	limit := fs.Int("limit", 0, "maximum number of timeline entries")
	asc := fs.Bool("asc", false, "sort chronologically ascending")
	includeQuarantined := fs.Bool("include-quarantined", false, "include E0 quarantined entries")

	if err := parseFlags(fs, args); err != nil {
		return writeErr(stderr, err)
	}
	store, err := openMemStore(*dir)
	if err != nil {
		return writeErr(stderr, err)
	}
	engine := mem.NewRecallEngine(store)
	resp, err := engine.Timeline(context.Background(), mem.TimelineRequest{
		SessionID:          *sessionID,
		Entity:             *entity,
		Limit:              *limit,
		Ascending:          *asc,
		IncludeQuarantined: *includeQuarantined,
	})
	if err != nil {
		return writeErr(stderr, err)
	}
	return emitMemJSON(stdout, stderr, resp)
}

func runMemGet(args []string, stdout, stderr io.Writer) int {
	fs := newFlagSet("mem get", stderr)
	dir := fs.String("dir", "", "memory store directory")
	id := fs.String("id", "", "record ID")
	includeQuarantined := fs.Bool("include-quarantined", false, "allow retrieving E0 quarantined entries")

	if err := parseFlags(fs, args); err != nil {
		return writeErr(stderr, err)
	}
	if strings.TrimSpace(*id) == "" {
		return writeErr(stderr, errors.New("--id is required"))
	}
	store, err := openMemStore(*dir)
	if err != nil {
		return writeErr(stderr, err)
	}
	engine := mem.NewRecallEngine(store)
	view, err := engine.Get(context.Background(), *id, *includeQuarantined)
	if err != nil {
		return writeErr(stderr, err)
	}
	return emitMemJSON(stdout, stderr, view)
}

func runMemCompact(args []string, stdout, stderr io.Writer) int {
	fs := newFlagSet("mem compact", stderr)
	dir := fs.String("dir", "", "memory store directory")

	if err := parseFlags(fs, args); err != nil {
		return writeErr(stderr, err)
	}
	store, err := openMemStore(*dir)
	if err != nil {
		return writeErr(stderr, err)
	}
	compactStats, err := store.Compact(context.Background())
	if err != nil {
		return writeErr(stderr, err)
	}
	return emitMemJSON(stdout, stderr, map[string]any{
		"compact": compactStats,
		"stats":   store.Stats(),
	})
}
