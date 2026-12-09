package session

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"sync"
	"time"
)

var (
	ErrInvalidSessionID        = errors.New("invalid session id")
	ErrSessionNotFound         = errors.New("session not found")
	ErrSessionExists           = errors.New("session already exists")
	ErrSymlinkRejected         = errors.New("symlink rejected")
	ErrNotDirectory            = errors.New("path is not a directory")
	ErrNotRegularFile          = errors.New("path is not a regular file")
	ErrInsecurePermissions     = errors.New("insecure permissions")
	ErrTOCTOUDetected          = errors.New("file identity changed during access")
	ErrMissingStaticPrefixHash = errors.New("missing static prefix hash")
	ErrStaticPrefixMutated     = errors.New("frozen static prefix hash mutated")
)

const (
	dirModePerm     os.FileMode = 0o700
	fileModePerm    os.FileMode = 0o600
	forbiddenPerm   os.FileMode = 0o077
	sessionFileExt              = ".json"
	maxSessionIDLen             = 128
)

type TurnRecord struct {
	Index            int               `json:"index"`
	Role             string            `json:"role"`
	Content          string            `json:"content"`
	Timestamp        time.Time         `json:"timestamp"`
	StaticPrefixHash string            `json:"static_prefix_hash"`
	Metadata         map[string]string `json:"metadata,omitempty"`
}

type SessionState struct {
	ID               string            `json:"id"`
	ParentID         string            `json:"parent_id,omitempty"`
	CreatedAt        time.Time         `json:"created_at"`
	UpdatedAt        time.Time         `json:"updated_at"`
	StaticPrefixHash string            `json:"static_prefix_hash"`
	Metadata         map[string]string `json:"metadata,omitempty"`
	Turns            []TurnRecord      `json:"turns"`
}

func ComputeStaticPrefixHash(prefix string) string {
	sum := sha256.Sum256([]byte(prefix))
	return hex.EncodeToString(sum[:])
}

func NewSessionState(id, staticPrefix string) (*SessionState, error) {
	if err := validateSessionID(id); err != nil {
		return nil, err
	}
	now := time.Now().UTC()
	return &SessionState{
		ID:               id,
		CreatedAt:        now,
		UpdatedAt:        now,
		StaticPrefixHash: ComputeStaticPrefixHash(staticPrefix),
		Turns:            make([]TurnRecord, 0),
	}, nil
}

func VerifyStaticPrefix(state *SessionState, staticPrefix string) error {
	if state == nil || state.StaticPrefixHash == "" {
		return ErrMissingStaticPrefixHash
	}
	if state.StaticPrefixHash != ComputeStaticPrefixHash(staticPrefix) {
		return ErrStaticPrefixMutated
	}
	return nil
}

func AppendTurn(state *SessionState, role, content, staticPrefix string, meta map[string]string) error {
	if err := VerifyStaticPrefix(state, staticPrefix); err != nil {
		return err
	}
	now := time.Now().UTC()
	turn := TurnRecord{
		Index:            len(state.Turns),
		Role:             role,
		Content:          content,
		Timestamp:        now,
		StaticPrefixHash: state.StaticPrefixHash,
		Metadata:         cloneStringMap(meta),
	}
	state.Turns = append(state.Turns, turn)
	state.UpdatedAt = now
	return nil
}

type Store struct {
	mu      sync.RWMutex
	baseDir string
}

func NewStore(baseDir string) (*Store, error) {
	if strings.TrimSpace(baseDir) == "" {
		return nil, fmt.Errorf("%w: empty base directory", ErrNotDirectory)
	}
	cleanDir := filepath.Clean(baseDir)
	info, err := os.Lstat(cleanDir)
	if err != nil {
		if !errors.Is(err, os.ErrNotExist) {
			return nil, err
		}
		if mkErr := os.MkdirAll(cleanDir, dirModePerm); mkErr != nil {
			return nil, mkErr
		}
		if chErr := os.Chmod(cleanDir, dirModePerm); chErr != nil {
			return nil, chErr
		}
		if err := validateDir(cleanDir); err != nil {
			return nil, err
		}
		return &Store{baseDir: cleanDir}, nil
	}
	if err := checkDirInfo(info); err != nil {
		return nil, err
	}
	return &Store{baseDir: cleanDir}, nil
}

func (s *Store) BaseDir() string {
	return s.baseDir
}

func (s *Store) Save(state *SessionState) error {
	if state == nil {
		return ErrInvalidSessionID
	}
	if err := validateState(state); err != nil {
		return err
	}

	s.mu.Lock()
	defer s.mu.Unlock()
	return s.saveLocked(state)
}

func (s *Store) saveLocked(state *SessionState) error {
	if err := validateDir(s.baseDir); err != nil {
		return err
	}
	targetPath := s.sessionPath(state.ID)

	if _, err := os.Lstat(targetPath); err == nil {
		existing, loadErr := s.loadFileLocked(targetPath)
		if loadErr != nil {
			return loadErr
		}
		if existing.StaticPrefixHash != state.StaticPrefixHash {
			return ErrStaticPrefixMutated
		}
	} else if !errors.Is(err, os.ErrNotExist) {
		return err
	}

	snapshot := cloneSessionState(state)
	now := time.Now().UTC()
	if snapshot.CreatedAt.IsZero() {
		snapshot.CreatedAt = now
	}
	if snapshot.UpdatedAt.IsZero() {
		snapshot.UpdatedAt = now
	}

	payload, err := json.MarshalIndent(snapshot, "", "  ")
	if err != nil {
		return err
	}
	payload = append(payload, '\n')

	tmpFile, err := os.CreateTemp(s.baseDir, ".session-*.tmp")
	if err != nil {
		return err
	}
	tmpPath := tmpFile.Name()
	cleanup := true
	defer func() {
		if cleanup {
			_ = os.Remove(tmpPath)
		}
	}()

	if err := tmpFile.Chmod(fileModePerm); err != nil {
		_ = tmpFile.Close()
		return err
	}
	if _, err := tmpFile.Write(payload); err != nil {
		_ = tmpFile.Close()
		return err
	}
	if err := tmpFile.Sync(); err != nil {
		_ = tmpFile.Close()
		return err
	}
	if err := tmpFile.Close(); err != nil {
		return err
	}

	if err := validateDir(s.baseDir); err != nil {
		return err
	}
	if info, err := os.Lstat(targetPath); err == nil {
		if err := checkFileInfo(info); err != nil {
			return err
		}
	} else if !errors.Is(err, os.ErrNotExist) {
		return err
	}

	if err := os.Rename(tmpPath, targetPath); err != nil {
		return err
	}
	cleanup = false

	return syncDir(s.baseDir)
}

func (s *Store) Load(id string) (*SessionState, error) {
	if err := validateSessionID(id); err != nil {
		return nil, err
	}
	s.mu.RLock()
	defer s.mu.RUnlock()
	if err := validateDir(s.baseDir); err != nil {
		return nil, err
	}
	targetPath := s.sessionPath(id)
	return s.loadFileLocked(targetPath)
}

func (s *Store) loadFileLocked(targetPath string) (*SessionState, error) {
	lstatInfo, err := os.Lstat(targetPath)
	if err != nil {
		if errors.Is(err, os.ErrNotExist) {
			return nil, ErrSessionNotFound
		}
		return nil, err
	}
	if err := checkFileInfo(lstatInfo); err != nil {
		return nil, err
	}

	f, err := os.Open(targetPath)
	if err != nil {
		return nil, err
	}
	defer func() {
		_ = f.Close()
	}()

	fdInfo, err := f.Stat()
	if err != nil {
		return nil, err
	}
	if !os.SameFile(lstatInfo, fdInfo) {
		return nil, ErrTOCTOUDetected
	}
	if err := checkFileInfo(fdInfo); err != nil {
		return nil, err
	}

	raw, err := io.ReadAll(f)
	if err != nil {
		return nil, err
	}

	var state SessionState
	if err := json.Unmarshal(raw, &state); err != nil {
		return nil, err
	}
	if err := validateState(&state); err != nil {
		return nil, err
	}
	return &state, nil
}

func (s *Store) List() ([]*SessionState, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()

	if err := validateDir(s.baseDir); err != nil {
		return nil, err
	}
	entries, err := os.ReadDir(s.baseDir)
	if err != nil {
		return nil, err
	}

	sessions := make([]*SessionState, 0, len(entries))
	for _, entry := range entries {
		name := entry.Name()
		if strings.HasPrefix(name, ".") || !strings.HasSuffix(name, sessionFileExt) {
			continue
		}
		fullPath := filepath.Join(s.baseDir, name)
		state, loadErr := s.loadFileLocked(fullPath)
		if loadErr != nil {
			return nil, loadErr
		}
		sessions = append(sessions, state)
	}

	sort.Slice(sessions, func(i, j int) bool {
		if !sessions[i].UpdatedAt.Equal(sessions[j].UpdatedAt) {
			return sessions[i].UpdatedAt.After(sessions[j].UpdatedAt)
		}
		return sessions[i].ID < sessions[j].ID
	})

	return sessions, nil
}

func (s *Store) Latest() (*SessionState, error) {
	sessions, err := s.List()
	if err != nil {
		return nil, err
	}
	if len(sessions) == 0 {
		return nil, ErrSessionNotFound
	}
	return sessions[0], nil
}

func (s *Store) Fork(sourceID, newID string) (*SessionState, error) {
	if err := validateSessionID(sourceID); err != nil {
		return nil, err
	}
	if err := validateSessionID(newID); err != nil {
		return nil, err
	}

	s.mu.Lock()
	defer s.mu.Unlock()

	if err := validateDir(s.baseDir); err != nil {
		return nil, err
	}

	source, err := s.loadFileLocked(s.sessionPath(sourceID))
	if err != nil {
		return nil, err
	}

	newPath := s.sessionPath(newID)
	if _, err := os.Lstat(newPath); err == nil {
		return nil, ErrSessionExists
	} else if !errors.Is(err, os.ErrNotExist) {
		return nil, err
	}

	now := time.Now().UTC()
	forked := cloneSessionState(source)
	forked.ID = newID
	forked.ParentID = source.ID
	forked.CreatedAt = now
	forked.UpdatedAt = now

	if err := s.saveLocked(forked); err != nil {
		return nil, err
	}
	return forked, nil
}

func (s *Store) sessionPath(id string) string {
	return filepath.Join(s.baseDir, id+sessionFileExt)
}

func validateSessionID(id string) error {
	if id == "" || len(id) > maxSessionIDLen {
		return ErrInvalidSessionID
	}
	if id == "." || id == ".." || strings.Contains(id, "..") {
		return ErrInvalidSessionID
	}
	for i := 0; i < len(id); i++ {
		c := id[i]
		valid := (c >= 'a' && c <= 'z') ||
			(c >= 'A' && c <= 'Z') ||
			(c >= '0' && c <= '9') ||
			c == '-' || c == '_' || c == '.'
		if !valid {
			return ErrInvalidSessionID
		}
	}
	return nil
}

func validateState(state *SessionState) error {
	if err := validateSessionID(state.ID); err != nil {
		return err
	}
	if strings.TrimSpace(state.StaticPrefixHash) == "" {
		return ErrMissingStaticPrefixHash
	}
	for _, turn := range state.Turns {
		if turn.StaticPrefixHash != "" && turn.StaticPrefixHash != state.StaticPrefixHash {
			return ErrStaticPrefixMutated
		}
	}
	return nil
}

func validateDir(path string) error {
	info, err := os.Lstat(path)
	if err != nil {
		return err
	}
	return checkDirInfo(info)
}

func checkDirInfo(info os.FileInfo) error {
	if info.Mode()&os.ModeSymlink != 0 {
		return ErrSymlinkRejected
	}
	if !info.IsDir() {
		return ErrNotDirectory
	}
	if info.Mode().Perm()&forbiddenPerm != 0 {
		return ErrInsecurePermissions
	}
	return nil
}

func checkFileInfo(info os.FileInfo) error {
	if info.Mode()&os.ModeSymlink != 0 {
		return ErrSymlinkRejected
	}
	if !info.Mode().IsRegular() {
		return ErrNotRegularFile
	}
	if info.Mode().Perm()&forbiddenPerm != 0 {
		return ErrInsecurePermissions
	}
	return nil
}

func syncDir(path string) error {
	d, err := os.Open(path)
	if err != nil {
		return err
	}
	syncErr := d.Sync()
	closeErr := d.Close()
	if syncErr != nil {
		return syncErr
	}
	return closeErr
}

func cloneStringMap(in map[string]string) map[string]string {
	if in == nil {
		return nil
	}
	out := make(map[string]string, len(in))
	for k, v := range in {
		out[k] = v
	}
	return out
}

func cloneSessionState(in *SessionState) *SessionState {
	out := &SessionState{
		ID:               in.ID,
		ParentID:         in.ParentID,
		CreatedAt:        in.CreatedAt,
		UpdatedAt:        in.UpdatedAt,
		StaticPrefixHash: in.StaticPrefixHash,
		Metadata:         cloneStringMap(in.Metadata),
		Turns:            make([]TurnRecord, len(in.Turns)),
	}
	for i, turn := range in.Turns {
		out.Turns[i] = TurnRecord{
			Index:            turn.Index,
			Role:             turn.Role,
			Content:          turn.Content,
			Timestamp:        turn.Timestamp,
			StaticPrefixHash: turn.StaticPrefixHash,
			Metadata:         cloneStringMap(turn.Metadata),
		}
	}
	return out
}
