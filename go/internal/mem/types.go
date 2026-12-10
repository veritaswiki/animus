package mem

import (
	"errors"
	"slices"
	"strings"
	"time"
)

type TrustTier string

const (
	TrustE0 TrustTier = "E0"
	TrustE1 TrustTier = "E1"
	TrustE2 TrustTier = "E2"
	TrustE3 TrustTier = "E3"
)

func (t TrustTier) Valid() bool {
	switch t {
	case TrustE0, TrustE1, TrustE2, TrustE3:
		return true
	default:
		return false
	}
}

type EntryStatus string

const (
	StatusActive      EntryStatus = "active"
	StatusSuperseded  EntryStatus = "superseded"
	StatusTombstone   EntryStatus = "tombstone"
	StatusQuarantined EntryStatus = "quarantined"
)

type RecordKind string

const (
	KindState RecordKind = "state"
	KindFact  RecordKind = "fact"
)

const (
	DefaultBlobThreshold = 2048
	DefaultMaxFileBytes  = 16 << 20
	DefaultMaxBlobBytes  = 4 << 20
	DefaultTokenBudget   = 3000
	BlobRefPrefix        = "@blob:"
	currentSchemaVersion = 1
)

var (
	ErrNotFound            = errors.New("mem: record not found")
	ErrInvalidInput        = errors.New("mem: invalid input")
	ErrSymlinkRejected     = errors.New("mem: symlink rejected")
	ErrNotDirectory        = errors.New("mem: path is not a directory")
	ErrNotRegularFile      = errors.New("mem: path is not a regular file")
	ErrInsecurePermissions = errors.New("mem: insecure file or directory permissions")
	ErrTOCTOUDetected      = errors.New("mem: file identity changed between lstat and open")
	ErrFileTooLarge        = errors.New("mem: file exceeds maximum allowed size")
	ErrInvalidBlobRef      = errors.New("mem: invalid blob reference")
	ErrInvalidDecayParam   = errors.New("mem: invalid decay parameters")
)

type StoreOptions struct {
	BlobThreshold int
	MaxFileBytes  int64
	MaxBlobBytes  int64
}

type StateInput struct {
	Key       string            `json:"key"`
	Value     string            `json:"value"`
	Tier      TrustTier         `json:"tier,omitempty"`
	SessionID string            `json:"session_id,omitempty"`
	Entities  []string          `json:"entities,omitempty"`
	Aliases   []string          `json:"aliases,omitempty"`
	Tags      []string          `json:"tags,omitempty"`
	Weight    float64           `json:"weight,omitempty"`
	Metadata  map[string]string `json:"metadata,omitempty"`
	Timestamp time.Time         `json:"timestamp,omitempty"`
}

type StateEntry struct {
	ID           string            `json:"id"`
	Key          string            `json:"key"`
	Value        string            `json:"value"`
	Tier         TrustTier         `json:"tier"`
	Status       EntryStatus       `json:"status"`
	SessionID    string            `json:"session_id,omitempty"`
	Entities     []string          `json:"entities,omitempty"`
	Aliases      []string          `json:"aliases,omitempty"`
	Tags         []string          `json:"tags,omitempty"`
	Weight       float64           `json:"weight"`
	Version      int               `json:"version"`
	SupersedesID string            `json:"supersedes_id,omitempty"`
	SupersededBy string            `json:"superseded_by,omitempty"`
	BlobRef      string            `json:"blob_ref,omitempty"`
	Redacted     []string          `json:"redacted,omitempty"`
	CreatedAt    time.Time         `json:"created_at"`
	UpdatedAt    time.Time         `json:"updated_at"`
	Metadata     map[string]string `json:"metadata,omitempty"`
}

type FactInput struct {
	Topic     string            `json:"topic,omitempty"`
	Content   string            `json:"content"`
	Tier      TrustTier         `json:"tier,omitempty"`
	SessionID string            `json:"session_id,omitempty"`
	Entities  []string          `json:"entities,omitempty"`
	Aliases   []string          `json:"aliases,omitempty"`
	Tags      []string          `json:"tags,omitempty"`
	Weight    float64           `json:"weight,omitempty"`
	Metadata  map[string]string `json:"metadata,omitempty"`
	Timestamp time.Time         `json:"timestamp,omitempty"`
}

type FactEntry struct {
	ID        string            `json:"id"`
	Topic     string            `json:"topic,omitempty"`
	Content   string            `json:"content"`
	Tier      TrustTier         `json:"tier"`
	Status    EntryStatus       `json:"status"`
	SessionID string            `json:"session_id,omitempty"`
	Entities  []string          `json:"entities,omitempty"`
	Aliases   []string          `json:"aliases,omitempty"`
	Tags      []string          `json:"tags,omitempty"`
	Weight    float64           `json:"weight"`
	BlobRef   string            `json:"blob_ref,omitempty"`
	Redacted  []string          `json:"redacted,omitempty"`
	CreatedAt time.Time         `json:"created_at"`
	UpdatedAt time.Time         `json:"updated_at"`
	Metadata  map[string]string `json:"metadata,omitempty"`
}

type RecordView struct {
	Kind  RecordKind  `json:"kind"`
	State *StateEntry `json:"state,omitempty"`
	Fact  *FactEntry  `json:"fact,omitempty"`
}

type CompactStats struct {
	RemovedStates  int `json:"removed_states"`
	RemovedFacts   int `json:"removed_facts"`
	RemovedBlobs   int `json:"removed_blobs"`
	RetainedStates int `json:"retained_states"`
	RetainedFacts  int `json:"retained_facts"`
	RetainedBlobs  int `json:"retained_blobs"`
}

type StoreStats struct {
	ActiveStates      int `json:"active_states"`
	SupersededStates  int `json:"superseded_states"`
	TombstoneStates   int `json:"tombstone_states"`
	QuarantinedStates int `json:"quarantined_states"`
	ActiveFacts       int `json:"active_facts"`
	QuarantinedFacts  int `json:"quarantined_facts"`
	BlobCount         int `json:"blob_count"`
}

type storeSnapshot struct {
	SchemaVersion int          `json:"schema_version"`
	NextSeq       uint64       `json:"next_seq"`
	States        []StateEntry `json:"states"`
	Facts         []FactEntry  `json:"facts"`
}

func cloneStringSlice(in []string) []string {
	if len(in) == 0 {
		return nil
	}
	out := make([]string, len(in))
	copy(out, in)
	return out
}

func cloneStringMap(in map[string]string) map[string]string {
	if len(in) == 0 {
		return nil
	}
	out := make(map[string]string, len(in))
	for k, v := range in {
		out[k] = v
	}
	return out
}

func normalizeStrings(in []string) []string {
	if len(in) == 0 {
		return nil
	}
	seen := make(map[string]struct{}, len(in))
	out := make([]string, 0, len(in))
	for _, s := range in {
		trimmed := strings.TrimSpace(s)
		if trimmed == "" {
			continue
		}
		if _, ok := seen[trimmed]; ok {
			continue
		}
		seen[trimmed] = struct{}{}
		out = append(out, trimmed)
	}
	if len(out) == 0 {
		return nil
	}
	return out
}

func mergeUniqueStrings(a, b []string) []string {
	if len(a) == 0 && len(b) == 0 {
		return nil
	}
	seen := make(map[string]struct{}, len(a)+len(b))
	out := make([]string, 0, len(a)+len(b))
	for _, item := range a {
		if item == "" {
			continue
		}
		if _, ok := seen[item]; ok {
			continue
		}
		seen[item] = struct{}{}
		out = append(out, item)
	}
	for _, item := range b {
		if item == "" {
			continue
		}
		if _, ok := seen[item]; ok {
			continue
		}
		seen[item] = struct{}{}
		out = append(out, item)
	}
	if len(out) == 0 {
		return nil
	}
	slices.Sort(out)
	return out
}

func cloneStateEntry(in StateEntry) StateEntry {
	out := in
	out.Entities = cloneStringSlice(in.Entities)
	out.Aliases = cloneStringSlice(in.Aliases)
	out.Tags = cloneStringSlice(in.Tags)
	out.Redacted = cloneStringSlice(in.Redacted)
	out.Metadata = cloneStringMap(in.Metadata)
	return out
}

func cloneFactEntry(in FactEntry) FactEntry {
	out := in
	out.Entities = cloneStringSlice(in.Entities)
	out.Aliases = cloneStringSlice(in.Aliases)
	out.Tags = cloneStringSlice(in.Tags)
	out.Redacted = cloneStringSlice(in.Redacted)
	out.Metadata = cloneStringMap(in.Metadata)
	return out
}
