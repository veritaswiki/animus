package session

import (
	"context"
	"errors"
	"sort"
	"strings"
	"sync"
	"time"
)

var (
	ErrInvalidMemoryKey  = errors.New("invalid memory key")
	ErrInvalidDecayParam = errors.New("invalid decay parameter")
	ErrInvalidSecretKey  = errors.New("invalid secret key")
	ErrSecretNotFound    = errors.New("secret not found")
)

type MemoryEntry struct {
	Key       string    `json:"key"`
	Value     string    `json:"value"`
	Weight    float64   `json:"weight"`
	Tags      []string  `json:"tags,omitempty"`
	UpdatedAt time.Time `json:"updated_at"`
}

type MemoryStore interface {
	Recall(ctx context.Context, query string, limit int) ([]MemoryEntry, error)
	Record(ctx context.Context, entry MemoryEntry) error
	Decay(ctx context.Context, factor float64, minWeight float64) (int, error)
}

type InMemoryMemoryStore struct {
	mu      sync.RWMutex
	entries map[string]MemoryEntry
}

func NewInMemoryMemoryStore() *InMemoryMemoryStore {
	return &InMemoryMemoryStore{
		entries: make(map[string]MemoryEntry),
	}
}

func (m *InMemoryMemoryStore) Record(ctx context.Context, entry MemoryEntry) error {
	if err := ctx.Err(); err != nil {
		return err
	}
	key := strings.TrimSpace(entry.Key)
	if key == "" {
		return ErrInvalidMemoryKey
	}
	weight := entry.Weight
	if weight <= 0 {
		weight = 1.0
	}
	updatedAt := entry.UpdatedAt
	if updatedAt.IsZero() {
		updatedAt = time.Now().UTC()
	}

	m.mu.Lock()
	defer m.mu.Unlock()

	m.entries[key] = MemoryEntry{
		Key:       key,
		Value:     entry.Value,
		Weight:    weight,
		Tags:      cloneStringSlice(entry.Tags),
		UpdatedAt: updatedAt,
	}
	return nil
}

func (m *InMemoryMemoryStore) Recall(ctx context.Context, query string, limit int) ([]MemoryEntry, error) {
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	needle := strings.ToLower(strings.TrimSpace(query))

	m.mu.RLock()
	defer m.mu.RUnlock()

	matched := make([]MemoryEntry, 0, len(m.entries))
	for _, entry := range m.entries {
		if matchesMemoryQuery(entry, needle) {
			matched = append(matched, MemoryEntry{
				Key:       entry.Key,
				Value:     entry.Value,
				Weight:    entry.Weight,
				Tags:      cloneStringSlice(entry.Tags),
				UpdatedAt: entry.UpdatedAt,
			})
		}
	}

	sort.Slice(matched, func(i, j int) bool {
		if matched[i].Weight != matched[j].Weight {
			return matched[i].Weight > matched[j].Weight
		}
		return matched[i].Key < matched[j].Key
	})

	if limit > 0 && len(matched) > limit {
		matched = matched[:limit]
	}
	return matched, nil
}

func (m *InMemoryMemoryStore) Decay(ctx context.Context, factor float64, minWeight float64) (int, error) {
	if err := ctx.Err(); err != nil {
		return 0, err
	}
	if factor <= 0 || factor > 1.0 || minWeight < 0 {
		return 0, ErrInvalidDecayParam
	}

	m.mu.Lock()
	defer m.mu.Unlock()

	pruned := 0
	for k, entry := range m.entries {
		entry.Weight *= factor
		if entry.Weight < minWeight {
			delete(m.entries, k)
			pruned++
			continue
		}
		m.entries[k] = entry
	}
	return pruned, nil
}

func matchesMemoryQuery(entry MemoryEntry, needle string) bool {
	if needle == "" {
		return true
	}
	if strings.Contains(strings.ToLower(entry.Key), needle) {
		return true
	}
	if strings.Contains(strings.ToLower(entry.Value), needle) {
		return true
	}
	for _, tag := range entry.Tags {
		if strings.Contains(strings.ToLower(tag), needle) {
			return true
		}
	}
	return false
}

func cloneStringSlice(in []string) []string {
	if in == nil {
		return nil
	}
	out := make([]string, len(in))
	copy(out, in)
	return out
}

type SecretProvider interface {
	Get(ctx context.Context, key string) ([]byte, error)
	Set(ctx context.Context, key string, value []byte) error
	Delete(ctx context.Context, key string) error
}

type InMemorySecretProvider struct {
	mu      sync.RWMutex
	secrets map[string][]byte
}

func NewInMemorySecretProvider() *InMemorySecretProvider {
	return &InMemorySecretProvider{
		secrets: make(map[string][]byte),
	}
}

func (p *InMemorySecretProvider) Get(ctx context.Context, key string) ([]byte, error) {
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	cleanKey := strings.TrimSpace(key)
	if cleanKey == "" {
		return nil, ErrInvalidSecretKey
	}

	p.mu.RLock()
	defer p.mu.RUnlock()

	val, ok := p.secrets[cleanKey]
	if !ok {
		return nil, ErrSecretNotFound
	}
	out := make([]byte, len(val))
	copy(out, val)
	return out, nil
}

func (p *InMemorySecretProvider) Set(ctx context.Context, key string, value []byte) error {
	if err := ctx.Err(); err != nil {
		return err
	}
	cleanKey := strings.TrimSpace(key)
	if cleanKey == "" {
		return ErrInvalidSecretKey
	}

	buf := make([]byte, len(value))
	copy(buf, value)

	p.mu.Lock()
	defer p.mu.Unlock()

	if prev, ok := p.secrets[cleanKey]; ok {
		clear(prev)
	}
	p.secrets[cleanKey] = buf
	return nil
}

func (p *InMemorySecretProvider) Delete(ctx context.Context, key string) error {
	if err := ctx.Err(); err != nil {
		return err
	}
	cleanKey := strings.TrimSpace(key)
	if cleanKey == "" {
		return ErrInvalidSecretKey
	}

	p.mu.Lock()
	defer p.mu.Unlock()

	if prev, ok := p.secrets[cleanKey]; ok {
		clear(prev)
		delete(p.secrets, cleanKey)
	}
	return nil
}

func (p *InMemorySecretProvider) ZeroizeAll() {
	p.mu.Lock()
	defer p.mu.Unlock()

	for k, prev := range p.secrets {
		clear(prev)
		delete(p.secrets, k)
	}
	clear(p.secrets)
}
