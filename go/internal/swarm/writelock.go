package swarm

import (
	"errors"
	"path"
	"sort"
	"strings"
	"sync"
)

type WriteLockTable struct {
	mu    sync.Mutex
	locks map[string][]string
}

func NewWriteLockTable() *WriteLockTable {
	return &WriteLockTable{
		locks: make(map[string][]string),
	}
}

func NormalizePrefix(raw string) (string, error) {
	trimmed := strings.TrimSpace(raw)
	if trimmed == "" {
		return "", errors.New("write domain prefix must not be empty")
	}
	slashed := strings.ReplaceAll(trimmed, "\\", "/")
	cleaned := path.Clean(slashed)
	cleaned = strings.TrimPrefix(cleaned, "./")
	cleaned = strings.TrimSuffix(cleaned, "/")
	if cleaned == "" || cleaned == "." || cleaned == ".." || strings.HasPrefix(cleaned, "../") || strings.HasPrefix(cleaned, "/") {
		return "", errors.New("write domain prefix must be a relative workspace path")
	}
	return cleaned, nil
}

func PrefixesOverlap(a, b string) bool {
	if a == b {
		return true
	}
	return strings.HasPrefix(b, a+"/") || strings.HasPrefix(a, b+"/")
}

func (t *WriteLockTable) Acquire(ownerID string, prefixes []string) error {
	owner := strings.TrimSpace(ownerID)
	if owner == "" {
		return errors.New("ownerID must not be empty")
	}
	if len(prefixes) == 0 {
		return errors.New("at least one write domain prefix is required")
	}

	normalized := make([]string, 0, len(prefixes))
	for _, raw := range prefixes {
		norm, err := NormalizePrefix(raw)
		if err != nil {
			return err
		}
		for _, prev := range normalized {
			if PrefixesOverlap(prev, norm) {
				return errors.New("overlapping write domain prefixes within request: " + prev + " and " + norm)
			}
		}
		normalized = append(normalized, norm)
	}

	t.mu.Lock()
	defer t.mu.Unlock()

	for existingOwner, held := range t.locks {
		if existingOwner == owner {
			continue
		}
		for _, h := range held {
			for _, req := range normalized {
				if PrefixesOverlap(h, req) {
					return errors.New("write domain conflict between " + owner + " (" + req + ") and " + existingOwner + " (" + h + ")")
				}
			}
		}
	}

	sort.Strings(normalized)
	t.locks[owner] = normalized
	return nil
}

func (t *WriteLockTable) Release(ownerID string) {
	t.mu.Lock()
	defer t.mu.Unlock()
	delete(t.locks, strings.TrimSpace(ownerID))
}

func (t *WriteLockTable) LocksFor(ownerID string) []string {
	t.mu.Lock()
	defer t.mu.Unlock()
	held := t.locks[strings.TrimSpace(ownerID)]
	out := make([]string, len(held))
	copy(out, held)
	return out
}

func (t *WriteLockTable) Snapshot() map[string][]string {
	t.mu.Lock()
	defer t.mu.Unlock()
	out := make(map[string][]string, len(t.locks))
	for owner, held := range t.locks {
		cp := make([]string, len(held))
		copy(cp, held)
		out[owner] = cp
	}
	return out
}
