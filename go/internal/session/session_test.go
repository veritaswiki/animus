package session

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"sync"
	"testing"
	"time"
)

func TestStoreAtomicSaveReloadAndRestartRecovery(t *testing.T) {
	dir := filepath.Join(t.TempDir(), "sessions")
	store, err := NewStore(dir)
	if err != nil {
		t.Fatalf("NewStore failed: %v", err)
	}

	dirInfo, err := os.Lstat(dir)
	if err != nil {
		t.Fatalf("Lstat baseDir failed: %v", err)
	}
	if dirInfo.Mode().Perm() != 0o700 {
		t.Fatalf("expected dir mode 0700, got %o", dirInfo.Mode().Perm())
	}

	prefix := "system:v1:frozen-static-prefix"
	s1, err := NewSessionState("sess-01", prefix)
	if err != nil {
		t.Fatalf("NewSessionState failed: %v", err)
	}
	if err := AppendTurn(s1, "user", "hello", prefix, map[string]string{"src": "cli"}); err != nil {
		t.Fatalf("AppendTurn failed: %v", err)
	}
	s1.UpdatedAt = time.Now().UTC().Add(-2 * time.Second)
	if err := store.Save(s1); err != nil {
		t.Fatalf("Save s1 failed: %v", err)
	}

	s2, err := NewSessionState("sess-02", prefix)
	if err != nil {
		t.Fatalf("NewSessionState s2 failed: %v", err)
	}
	if err := AppendTurn(s2, "user", "second", prefix, nil); err != nil {
		t.Fatalf("AppendTurn s2 failed: %v", err)
	}
	if err := store.Save(s2); err != nil {
		t.Fatalf("Save s2 failed: %v", err)
	}

	fileInfo, err := os.Lstat(filepath.Join(dir, "sess-01.json"))
	if err != nil {
		t.Fatalf("Lstat session file failed: %v", err)
	}
	if fileInfo.Mode().Perm() != 0o600 {
		t.Fatalf("expected file mode 0600, got %o", fileInfo.Mode().Perm())
	}

	restarted, err := NewStore(dir)
	if err != nil {
		t.Fatalf("NewStore after restart failed: %v", err)
	}
	loaded, err := restarted.Load("sess-01")
	if err != nil {
		t.Fatalf("Load after restart failed: %v", err)
	}
	if loaded.ID != "sess-01" || len(loaded.Turns) != 1 || loaded.Turns[0].Content != "hello" {
		t.Fatalf("unexpected loaded state: %+v", loaded)
	}
	if loaded.StaticPrefixHash != ComputeStaticPrefixHash(prefix) {
		t.Fatalf("static prefix hash mismatch: got %s", loaded.StaticPrefixHash)
	}

	list, err := restarted.List()
	if err != nil {
		t.Fatalf("List failed: %v", err)
	}
	if len(list) != 2 || list[0].ID != "sess-02" || list[1].ID != "sess-01" {
		t.Fatalf("unexpected list ordering: %+v", list)
	}

	latest, err := restarted.Latest()
	if err != nil {
		t.Fatalf("Latest failed: %v", err)
	}
	if latest.ID != "sess-02" {
		t.Fatalf("expected latest sess-02, got %s", latest.ID)
	}
}

func TestStoreSymlinkRejection(t *testing.T) {
	root := t.TempDir()
	realDir := filepath.Join(root, "real")
	if err := os.MkdirAll(realDir, 0o700); err != nil {
		t.Fatalf("MkdirAll failed: %v", err)
	}
	linkDir := filepath.Join(root, "link-dir")
	if err := os.Symlink(realDir, linkDir); err != nil {
		t.Fatalf("Symlink dir failed: %v", err)
	}

	if _, err := NewStore(linkDir); !errors.Is(err, ErrSymlinkRejected) {
		t.Fatalf("expected ErrSymlinkRejected for symlinked dir, got %v", err)
	}

	store, err := NewStore(realDir)
	if err != nil {
		t.Fatalf("NewStore failed: %v", err)
	}
	outsideFile := filepath.Join(root, "outside.json")
	if err := os.WriteFile(outsideFile, []byte(`{"id":"evil","static_prefix_hash":"abc"}`), 0o600); err != nil {
		t.Fatalf("WriteFile failed: %v", err)
	}
	linkFile := filepath.Join(realDir, "evil.json")
	if err := os.Symlink(outsideFile, linkFile); err != nil {
		t.Fatalf("Symlink file failed: %v", err)
	}

	if _, err := store.Load("evil"); !errors.Is(err, ErrSymlinkRejected) {
		t.Fatalf("expected ErrSymlinkRejected on Load, got %v", err)
	}
	evilState, err := NewSessionState("evil", "prefix")
	if err != nil {
		t.Fatalf("NewSessionState failed: %v", err)
	}
	if err := store.Save(evilState); !errors.Is(err, ErrSymlinkRejected) {
		t.Fatalf("expected ErrSymlinkRejected on Save, got %v", err)
	}
}

func TestStorePermissionRejection(t *testing.T) {
	root := t.TempDir()
	looseDir := filepath.Join(root, "loose-dir")
	if err := os.MkdirAll(looseDir, 0o755); err != nil {
		t.Fatalf("MkdirAll failed: %v", err)
	}
	if err := os.Chmod(looseDir, 0o755); err != nil {
		t.Fatalf("Chmod failed: %v", err)
	}
	if _, err := NewStore(looseDir); !errors.Is(err, ErrInsecurePermissions) {
		t.Fatalf("expected ErrInsecurePermissions for 0755 dir, got %v", err)
	}

	strictDir := filepath.Join(root, "strict-dir")
	store, err := NewStore(strictDir)
	if err != nil {
		t.Fatalf("NewStore failed: %v", err)
	}
	s, err := NewSessionState("perm-test", "prefix")
	if err != nil {
		t.Fatalf("NewSessionState failed: %v", err)
	}
	if err := store.Save(s); err != nil {
		t.Fatalf("Save failed: %v", err)
	}

	sessionPath := filepath.Join(strictDir, "perm-test.json")
	if err := os.Chmod(sessionPath, 0o644); err != nil {
		t.Fatalf("Chmod file failed: %v", err)
	}
	if _, err := store.Load("perm-test"); !errors.Is(err, ErrInsecurePermissions) {
		t.Fatalf("expected ErrInsecurePermissions for 0644 file, got %v", err)
	}
}

func TestA2StaticPrefixImmutabilityAndFork(t *testing.T) {
	store, err := NewStore(filepath.Join(t.TempDir(), "sessions"))
	if err != nil {
		t.Fatalf("NewStore failed: %v", err)
	}

	prefix := "frozen-system-prompt-v1"
	s, err := NewSessionState("main-sess", prefix)
	if err != nil {
		t.Fatalf("NewSessionState failed: %v", err)
	}
	if err := AppendTurn(s, "user", "turn-1", prefix, nil); err != nil {
		t.Fatalf("AppendTurn failed: %v", err)
	}
	if err := store.Save(s); err != nil {
		t.Fatalf("Save failed: %v", err)
	}

	if err := AppendTurn(s, "user", "turn-2", "mutated-prefix", nil); !errors.Is(err, ErrStaticPrefixMutated) {
		t.Fatalf("expected ErrStaticPrefixMutated on AppendTurn, got %v", err)
	}

	tampered := *s
	tampered.StaticPrefixHash = ComputeStaticPrefixHash("mutated-prefix")
	if err := store.Save(&tampered); !errors.Is(err, ErrStaticPrefixMutated) {
		t.Fatalf("expected ErrStaticPrefixMutated on Save, got %v", err)
	}

	forked, err := store.Fork("main-sess", "fork-sess")
	if err != nil {
		t.Fatalf("Fork failed: %v", err)
	}
	if forked.ID != "fork-sess" || forked.ParentID != "main-sess" {
		t.Fatalf("unexpected fork ids: %+v", forked)
	}
	if forked.StaticPrefixHash != s.StaticPrefixHash {
		t.Fatalf("fork did not preserve frozen static prefix hash")
	}
	if err := AppendTurn(forked, "assistant", "fork-reply", prefix, nil); err != nil {
		t.Fatalf("AppendTurn on fork failed: %v", err)
	}
	if err := store.Save(forked); err != nil {
		t.Fatalf("Save fork failed: %v", err)
	}

	origReloaded, err := store.Load("main-sess")
	if err != nil {
		t.Fatalf("Load main-sess failed: %v", err)
	}
	if len(origReloaded.Turns) != 1 {
		t.Fatalf("expected original session to keep 1 turn, got %d", len(origReloaded.Turns))
	}

	if _, err := store.Fork("main-sess", "fork-sess"); !errors.Is(err, ErrSessionExists) {
		t.Fatalf("expected ErrSessionExists on duplicate fork, got %v", err)
	}
}

func TestMemoryStoreAndSecretProviderSPI(t *testing.T) {
	ctx := context.Background()
	mem := NewInMemoryMemoryStore()

	if err := mem.Record(ctx, MemoryEntry{Key: "b-key", Value: "alpha", Weight: 0.8, Tags: []string{"arch"}}); err != nil {
		t.Fatalf("Record b-key failed: %v", err)
	}
	if err := mem.Record(ctx, MemoryEntry{Key: "a-key", Value: "alpha", Weight: 0.8, Tags: []string{"arch"}}); err != nil {
		t.Fatalf("Record a-key failed: %v", err)
	}
	if err := mem.Record(ctx, MemoryEntry{Key: "c-key", Value: "alpha", Weight: 0.2, Tags: []string{"low"}}); err != nil {
		t.Fatalf("Record c-key failed: %v", err)
	}

	recalled, err := mem.Recall(ctx, "alpha", 2)
	if err != nil {
		t.Fatalf("Recall failed: %v", err)
	}
	if len(recalled) != 2 || recalled[0].Key != "a-key" || recalled[1].Key != "b-key" {
		t.Fatalf("expected deterministic ordering [a-key, b-key], got %+v", recalled)
	}

	pruned, err := mem.Decay(ctx, 0.5, 0.25)
	if err != nil {
		t.Fatalf("Decay failed: %v", err)
	}
	if pruned != 1 {
		t.Fatalf("expected 1 pruned entry, got %d", pruned)
	}

	sec := NewInMemorySecretProvider()
	original := []byte("super-secret-token")
	if err := sec.Set(ctx, "api_key", original); err != nil {
		t.Fatalf("Set secret failed: %v", err)
	}
	got, err := sec.Get(ctx, "api_key")
	if err != nil {
		t.Fatalf("Get secret failed: %v", err)
	}
	if !bytes.Equal(got, original) {
		t.Fatalf("secret mismatch")
	}
	clear(got)
	gotAgain, err := sec.Get(ctx, "api_key")
	if err != nil {
		t.Fatalf("Get secret second time failed: %v", err)
	}
	if !bytes.Equal(gotAgain, original) {
		t.Fatalf("clearing caller buffer mutated stored secret")
	}
	if err := sec.Delete(ctx, "api_key"); err != nil {
		t.Fatalf("Delete secret failed: %v", err)
	}
	if _, err := sec.Get(ctx, "api_key"); !errors.Is(err, ErrSecretNotFound) {
		t.Fatalf("expected ErrSecretNotFound after delete, got %v", err)
	}
}

func TestStoreConcurrentAccessRace(t *testing.T) {
	store, err := NewStore(filepath.Join(t.TempDir(), "sessions"))
	if err != nil {
		t.Fatalf("NewStore failed: %v", err)
	}

	prefix := "race-prefix"
	seed, err := NewSessionState("seed", prefix)
	if err != nil {
		t.Fatalf("NewSessionState failed: %v", err)
	}
	if err := store.Save(seed); err != nil {
		t.Fatalf("Save seed failed: %v", err)
	}

	const workers = 12
	var wg sync.WaitGroup
	errCh := make(chan error, workers*3)

	for i := 0; i < workers; i++ {
		wg.Add(1)
		go func(idx int) {
			defer wg.Done()
			id := fmt.Sprintf("worker-%02d", idx)
			s, err := NewSessionState(id, prefix)
			if err != nil {
				errCh <- err
				return
			}
			if err := AppendTurn(s, "user", fmt.Sprintf("msg-%d", idx), prefix, nil); err != nil {
				errCh <- err
				return
			}
			if err := store.Save(s); err != nil {
				errCh <- err
				return
			}
			if _, err := store.Load(id); err != nil {
				errCh <- err
				return
			}
			if _, err := store.List(); err != nil {
				errCh <- err
				return
			}
		}(i)
	}

	wg.Wait()
	close(errCh)
	for err := range errCh {
		t.Fatalf("concurrent error: %v", err)
	}
}
