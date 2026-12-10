package mem

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"time"
)

type Store struct {
	mu            sync.RWMutex
	baseDir       string
	blobsDir      string
	storePath     string
	blobThreshold int
	maxFileBytes  int64
	maxBlobBytes  int64
	nextSeq       uint64
	states        []StateEntry
	facts         []FactEntry
}

func checkCtx(ctx context.Context) error {
	if ctx == nil {
		return nil
	}
	return ctx.Err()
}

func normalizeTierWeightTime(tier TrustTier, weight float64, ts time.Time) (TrustTier, float64, time.Time, error) {
	if tier == "" {
		tier = TrustE1
	}
	if !tier.Valid() {
		return "", 0, time.Time{}, ErrInvalidInput
	}
	if weight <= 0 {
		weight = 1.0
	}
	now := ts.UTC()
	if ts.IsZero() {
		now = time.Now().UTC()
	}
	return tier, weight, now, nil
}

func OpenStore(baseDir string, opts ...StoreOptions) (*Store, error) {
	if strings.TrimSpace(baseDir) == "" {
		return nil, ErrInvalidInput
	}
	cleanBase := filepath.Clean(baseDir)
	if err := ensureSecureDir(cleanBase); err != nil {
		return nil, err
	}
	blobsDir := filepath.Join(cleanBase, "blobs")
	if err := ensureSecureDir(blobsDir); err != nil {
		return nil, err
	}
	s := &Store{
		baseDir:       cleanBase,
		blobsDir:      blobsDir,
		storePath:     filepath.Join(cleanBase, "store.json"),
		blobThreshold: DefaultBlobThreshold,
		maxFileBytes:  DefaultMaxFileBytes,
		maxBlobBytes:  DefaultMaxBlobBytes,
	}
	if len(opts) > 0 {
		if opts[0].BlobThreshold > 0 {
			s.blobThreshold = opts[0].BlobThreshold
		}
		if opts[0].MaxFileBytes > 0 {
			s.maxFileBytes = opts[0].MaxFileBytes
		}
		if opts[0].MaxBlobBytes > 0 {
			s.maxBlobBytes = opts[0].MaxBlobBytes
		}
	}
	if _, err := os.Lstat(s.storePath); err == nil {
		raw, err := readFileBounded(s.storePath, s.maxFileBytes)
		if err != nil {
			return nil, err
		}
		var snap storeSnapshot
		if err := json.Unmarshal(raw, &snap); err != nil {
			return nil, err
		}
		s.nextSeq = max(snap.NextSeq, uint64(len(snap.States)+len(snap.Facts)))
		s.states = snap.States
		s.facts = snap.Facts
	} else if !os.IsNotExist(err) {
		return nil, err
	}
	return s, nil
}

func (s *Store) BaseDir() string {
	return s.baseDir
}

func (s *Store) nextIDLocked(prefix, seed string) string {
	s.nextSeq++
	sum := sha256.Sum256([]byte(fmt.Sprintf("%s:%d:%s", prefix, s.nextSeq, seed)))
	return fmt.Sprintf("%s-%d-%s", prefix, s.nextSeq, hex.EncodeToString(sum[:4]))
}

func (s *Store) persistLocked() error {
	data, err := json.MarshalIndent(storeSnapshot{
		SchemaVersion: currentSchemaVersion,
		NextSeq:       s.nextSeq,
		States:        s.states,
		Facts:         s.facts,
	}, "", "  ")
	if err != nil {
		return err
	}
	return writeFileAtomic(s.baseDir, s.storePath, append(data, '\n'))
}

func (s *Store) maybeOffloadLocked(text string) (string, string, error) {
	if len(text) < s.blobThreshold {
		return text, "", nil
	}
	ref, err := writeBlob(s.blobsDir, []byte(text))
	if err != nil {
		return "", "", err
	}
	return ref, ref, nil
}

func (s *Store) hydrateStateLocked(st StateEntry) (StateEntry, error) {
	out := cloneStateEntry(st)
	if out.BlobRef != "" {
		val, err := readBlob(s.blobsDir, out.BlobRef, s.maxBlobBytes, s.maxBlobBytes)
		if err != nil {
			return StateEntry{}, err
		}
		out.Value = val
	}
	val, vf := redactText(out.Value)
	meta, mf := redactMetadata(out.Metadata)
	out.Value, out.Metadata = val, meta
	out.Redacted = mergeUniqueStrings(out.Redacted, mergeUniqueStrings(vf, mf))
	return out, nil
}

func (s *Store) hydrateFactLocked(fc FactEntry) (FactEntry, error) {
	out := cloneFactEntry(fc)
	if out.BlobRef != "" {
		content, err := readBlob(s.blobsDir, out.BlobRef, s.maxBlobBytes, s.maxBlobBytes)
		if err != nil {
			return FactEntry{}, err
		}
		out.Content = content
	}
	topic, tf := redactText(out.Topic)
	content, cf := redactText(out.Content)
	meta, mf := redactMetadata(out.Metadata)
	out.Topic, out.Content, out.Metadata = topic, content, meta
	out.Redacted = mergeUniqueStrings(out.Redacted, mergeUniqueStrings(mergeUniqueStrings(tf, cf), mf))
	return out, nil
}

func (s *Store) findActiveStateLocked(key string) int {
	for i := len(s.states) - 1; i >= 0; i-- {
		if s.states[i].Key == key && s.states[i].Status == StatusActive {
			return i
		}
	}
	return -1
}

func (s *Store) PutState(ctx context.Context, in StateInput) (*StateEntry, error) {
	if err := checkCtx(ctx); err != nil {
		return nil, err
	}
	key := strings.TrimSpace(in.Key)
	if key == "" {
		return nil, ErrInvalidInput
	}
	tier, weight, now, err := normalizeTierWeightTime(in.Tier, in.Weight, in.Timestamp)
	if err != nil {
		return nil, err
	}
	redactedVal, vf := redactText(in.Value)
	redactedMeta, mf := redactMetadata(in.Metadata)

	s.mu.Lock()
	defer s.mu.Unlock()

	persistedVal, blobRef, err := s.maybeOffloadLocked(redactedVal)
	if err != nil {
		return nil, err
	}
	origSeq := s.nextSeq
	id := s.nextIDLocked("st", key)
	entry := StateEntry{
		ID: id, Key: key, Value: persistedVal, Tier: tier,
		SessionID: strings.TrimSpace(in.SessionID),
		Entities:  normalizeStrings(in.Entities), Aliases: normalizeStrings(in.Aliases), Tags: normalizeStrings(in.Tags),
		Weight: weight, Version: 1, BlobRef: blobRef, Redacted: mergeUniqueStrings(vf, mf),
		CreatedAt: now, UpdatedAt: now, Metadata: redactedMeta,
	}

	oldIdx := -1
	var oldBackup StateEntry
	if tier == TrustE0 {
		entry.Status = StatusQuarantined
	} else {
		if oldIdx = s.findActiveStateLocked(key); oldIdx >= 0 {
			oldBackup = s.states[oldIdx]
			entry.Version = oldBackup.Version + 1
			entry.SupersedesID = oldBackup.ID
			s.states[oldIdx].Status = StatusSuperseded
			s.states[oldIdx].SupersededBy = id
			s.states[oldIdx].UpdatedAt = now
		}
		entry.Status = StatusActive
	}
	s.states = append(s.states, entry)
	if err := s.persistLocked(); err != nil {
		s.states = s.states[:len(s.states)-1]
		if oldIdx >= 0 {
			s.states[oldIdx] = oldBackup
		}
		s.nextSeq = origSeq
		return nil, err
	}
	out := cloneStateEntry(entry)
	out.Value = redactedVal
	return &out, nil
}

func (s *Store) DeleteState(ctx context.Context, key, sessionID string) (*StateEntry, error) {
	if err := checkCtx(ctx); err != nil {
		return nil, err
	}
	key = strings.TrimSpace(key)
	if key == "" {
		return nil, ErrInvalidInput
	}
	s.mu.Lock()
	defer s.mu.Unlock()

	oldIdx := s.findActiveStateLocked(key)
	if oldIdx < 0 {
		return nil, ErrNotFound
	}
	now, origSeq, oldBackup := time.Now().UTC(), s.nextSeq, s.states[oldIdx]
	id := s.nextIDLocked("st", key)
	tombstone := StateEntry{
		ID: id, Key: key, Tier: oldBackup.Tier, Status: StatusTombstone,
		SessionID: strings.TrimSpace(sessionID), Version: oldBackup.Version + 1,
		SupersedesID: oldBackup.ID, CreatedAt: now, UpdatedAt: now,
	}
	s.states[oldIdx].Status = StatusSuperseded
	s.states[oldIdx].SupersededBy = id
	s.states[oldIdx].UpdatedAt = now
	s.states = append(s.states, tombstone)
	if err := s.persistLocked(); err != nil {
		s.states = s.states[:len(s.states)-1]
		s.states[oldIdx] = oldBackup
		s.nextSeq = origSeq
		return nil, err
	}
	out := cloneStateEntry(tombstone)
	return &out, nil
}

func (s *Store) PromoteState(ctx context.Context, id string, targetTier TrustTier) (*StateEntry, error) {
	if err := checkCtx(ctx); err != nil {
		return nil, err
	}
	id = strings.TrimSpace(id)
	if id == "" || !targetTier.Valid() || targetTier == TrustE0 {
		return nil, ErrInvalidInput
	}
	s.mu.Lock()
	defer s.mu.Unlock()

	targetIdx := -1
	for i := range s.states {
		if s.states[i].ID == id {
			targetIdx = i
			break
		}
	}
	if targetIdx < 0 {
		return nil, ErrNotFound
	}
	if s.states[targetIdx].Status != StatusQuarantined || s.states[targetIdx].Tier != TrustE0 {
		return nil, ErrInvalidInput
	}
	now, targetBackup := time.Now().UTC(), s.states[targetIdx]
	activeIdx := s.findActiveStateLocked(targetBackup.Key)
	var activeBackup StateEntry
	if activeIdx >= 0 {
		activeBackup = s.states[activeIdx]
		s.states[activeIdx].Status = StatusSuperseded
		s.states[activeIdx].SupersededBy = targetBackup.ID
		s.states[activeIdx].UpdatedAt = now
		s.states[targetIdx].Version = activeBackup.Version + 1
		s.states[targetIdx].SupersedesID = activeBackup.ID
	} else if s.states[targetIdx].Version < 1 {
		s.states[targetIdx].Version = 1
	}
	s.states[targetIdx].Tier = targetTier
	s.states[targetIdx].Status = StatusActive
	s.states[targetIdx].UpdatedAt = now
	if err := s.persistLocked(); err != nil {
		s.states[targetIdx] = targetBackup
		if activeIdx >= 0 {
			s.states[activeIdx] = activeBackup
		}
		return nil, err
	}
	hydrated, err := s.hydrateStateLocked(s.states[targetIdx])
	if err != nil {
		return nil, err
	}
	return &hydrated, nil
}

func (s *Store) GetState(ctx context.Context, key string) (*StateEntry, error) {
	if err := checkCtx(ctx); err != nil {
		return nil, err
	}
	key = strings.TrimSpace(key)
	if key == "" {
		return nil, ErrInvalidInput
	}
	s.mu.RLock()
	defer s.mu.RUnlock()
	idx := s.findActiveStateLocked(key)
	if idx < 0 {
		return nil, ErrNotFound
	}
	hydrated, err := s.hydrateStateLocked(s.states[idx])
	if err != nil {
		return nil, err
	}
	return &hydrated, nil
}

func (s *Store) AppendFact(ctx context.Context, in FactInput) (*FactEntry, error) {
	if err := checkCtx(ctx); err != nil {
		return nil, err
	}
	if strings.TrimSpace(in.Content) == "" {
		return nil, ErrInvalidInput
	}
	tier, weight, now, err := normalizeTierWeightTime(in.Tier, in.Weight, in.Timestamp)
	if err != nil {
		return nil, err
	}
	redactedTopic, tf := redactText(strings.TrimSpace(in.Topic))
	redactedContent, cf := redactText(in.Content)
	redactedMeta, mf := redactMetadata(in.Metadata)

	s.mu.Lock()
	defer s.mu.Unlock()

	persistedContent, blobRef, err := s.maybeOffloadLocked(redactedContent)
	if err != nil {
		return nil, err
	}
	origSeq := s.nextSeq
	status := StatusActive
	if tier == TrustE0 {
		status = StatusQuarantined
	}
	entry := FactEntry{
		ID: s.nextIDLocked("fc", redactedTopic), Topic: redactedTopic, Content: persistedContent,
		Tier: tier, Status: status, SessionID: strings.TrimSpace(in.SessionID),
		Entities: normalizeStrings(in.Entities), Aliases: normalizeStrings(in.Aliases), Tags: normalizeStrings(in.Tags),
		Weight: weight, BlobRef: blobRef, Redacted: mergeUniqueStrings(mergeUniqueStrings(tf, cf), mf),
		CreatedAt: now, UpdatedAt: now, Metadata: redactedMeta,
	}
	s.facts = append(s.facts, entry)
	if err := s.persistLocked(); err != nil {
		s.facts = s.facts[:len(s.facts)-1]
		s.nextSeq = origSeq
		return nil, err
	}
	out := cloneFactEntry(entry)
	out.Content = redactedContent
	return &out, nil
}

func (s *Store) DeleteFact(ctx context.Context, id string) error {
	if err := checkCtx(ctx); err != nil {
		return err
	}
	id = strings.TrimSpace(id)
	if id == "" {
		return ErrInvalidInput
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	for i := range s.facts {
		if s.facts[i].ID == id && s.facts[i].Status != StatusTombstone {
			backup := s.facts[i]
			s.facts[i].Status = StatusTombstone
			s.facts[i].UpdatedAt = time.Now().UTC()
			if err := s.persistLocked(); err != nil {
				s.facts[i] = backup
				return err
			}
			return nil
		}
	}
	return ErrNotFound
}

func (s *Store) GetByID(ctx context.Context, id string, includeQuarantined bool) (*RecordView, error) {
	if err := checkCtx(ctx); err != nil {
		return nil, err
	}
	id = strings.TrimSpace(id)
	if id == "" {
		return nil, ErrInvalidInput
	}
	s.mu.RLock()
	defer s.mu.RUnlock()
	for i := range s.states {
		if s.states[i].ID == id {
			if s.states[i].Status == StatusQuarantined && !includeQuarantined {
				return nil, ErrNotFound
			}
			h, err := s.hydrateStateLocked(s.states[i])
			if err != nil {
				return nil, err
			}
			return &RecordView{Kind: KindState, State: &h}, nil
		}
	}
	for i := range s.facts {
		if s.facts[i].ID == id {
			if s.facts[i].Status == StatusQuarantined && !includeQuarantined {
				return nil, ErrNotFound
			}
			h, err := s.hydrateFactLocked(s.facts[i])
			if err != nil {
				return nil, err
			}
			return &RecordView{Kind: KindFact, Fact: &h}, nil
		}
	}
	return nil, ErrNotFound
}

func (s *Store) ListStates(ctx context.Context, includeHistory, includeQuarantined bool) ([]StateEntry, error) {
	if err := checkCtx(ctx); err != nil {
		return nil, err
	}
	s.mu.RLock()
	defer s.mu.RUnlock()
	out := make([]StateEntry, 0, len(s.states))
	for _, st := range s.states {
		if (st.Status == StatusQuarantined && !includeQuarantined) ||
			(!includeHistory && (st.Status == StatusSuperseded || st.Status == StatusTombstone)) {
			continue
		}
		h, err := s.hydrateStateLocked(st)
		if err != nil {
			return nil, err
		}
		out = append(out, h)
	}
	return out, nil
}

func (s *Store) ListFacts(ctx context.Context, includeQuarantined bool) ([]FactEntry, error) {
	if err := checkCtx(ctx); err != nil {
		return nil, err
	}
	s.mu.RLock()
	defer s.mu.RUnlock()
	out := make([]FactEntry, 0, len(s.facts))
	for _, fc := range s.facts {
		if fc.Status == StatusTombstone || (fc.Status == StatusQuarantined && !includeQuarantined) {
			continue
		}
		h, err := s.hydrateFactLocked(fc)
		if err != nil {
			return nil, err
		}
		out = append(out, h)
	}
	return out, nil
}
