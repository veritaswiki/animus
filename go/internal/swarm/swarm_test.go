package swarm

import (
	"bytes"
	"fmt"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
)

func validEnvelope() MacroGoalEnvelope {
	return MacroGoalEnvelope{
		ID:   "goal-001",
		What: "Implement isolated swarm control kernel",
		Why:  "Prevent early-stop drift and write-domain collisions across parallel workers",
		AxiomPack: []AxiomItem{
			{
				ID:    "AX-01",
				Title: "Zero external dependencies",
				Rule:  "Use Go standard library only",
			},
		},
		Guardrails: []string{
			"Stay within go/internal/swarm/**",
			"Keep every production file under 500 SLOC",
		},
		DisjointWriteDomains: []string{
			"go/internal/swarm",
			"go/internal/monitor",
		},
		ExecutableDoD: []string{
			"go test -race ./internal/swarm/...",
		},
		BackendSupportsSwarm: true,
		EstimatedFiles:       8,
		PublicRepo:           true,
	}
}

func TestValidateEnvelopePositiveAndNegative(t *testing.T) {
	if err := ValidateEnvelope(validEnvelope()); err != nil {
		t.Fatalf("expected valid envelope to pass, got %v", err)
	}

	t.Run("missing What Why DoD", func(t *testing.T) {
		env := validEnvelope()
		env.What = "   "
		env.Why = ""
		env.ExecutableDoD = nil
		err := ValidateEnvelope(env)
		if err == nil || err.Code != 422 {
			t.Fatalf("expected HTTP 422, got %v", err)
		}
		if len(err.Violations) < 3 {
			t.Fatalf("expected at least 3 violations, got %v", err.Violations)
		}
	})

	t.Run("micromanagement step script rejected", func(t *testing.T) {
		env := validEnvelope()
		env.Guardrails = []string{
			"Step 1: open file A and edit line 5",
			"Step 2: run formatter",
			"Step 3: commit changes",
		}
		err := ValidateEnvelope(env)
		if err == nil || err.Code != 422 {
			t.Fatalf("expected HTTP 422 for micromanagement script, got %v", err)
		}
	})

	t.Run("unmotivated micro-split rejected", func(t *testing.T) {
		env := validEnvelope()
		env.BackendSupportsSwarm = true
		env.EstimatedFiles = 2
		env.DisjointWriteDomains = nil
		err := ValidateEnvelope(env)
		if err == nil || err.Code != 422 {
			t.Fatalf("expected HTTP 422 for micro-split, got %v", err)
		}
	})

	t.Run("unreachable local absolute paths rejected", func(t *testing.T) {
		unixLocal := strings.Join([]string{"", "home", "devuser", "workspace", "repo"}, "/")
		env := validEnvelope()
		env.What = "Edit file at " + unixLocal
		err := ValidateEnvelope(env)
		if err == nil || err.Code != 422 {
			t.Fatalf("expected HTTP 422 for unix local path, got %v", err)
		}

		winLocal := strings.Join([]string{"C:", "Users", "devuser", "repo"}, "\\")
		envWin := validEnvelope()
		envWin.Why = "Synced from " + winLocal
		errWin := ValidateEnvelope(envWin)
		if errWin == nil || errWin.Code != 422 {
			t.Fatalf("expected HTTP 422 for windows local path, got %v", errWin)
		}
	})

	t.Run("bare private jargon rejected unless defined in private axiom pack", func(t *testing.T) {
		env := validEnvelope()
		env.PublicRepo = false
		env.What = "Follow internal::gate-v9 and T-43 discipline"
		err := ValidateEnvelope(env)
		if err == nil || err.Code != 422 {
			t.Fatalf("expected HTTP 422 for undefined private jargon, got %v", err)
		}

		env.AxiomPack = append(env.AxiomPack, AxiomItem{
			ID:    "AX-PRIV",
			Title: "internal::gate-v9 and T-43",
			Rule:  "Defines internal::gate-v9 and T-43 requirements",
		})
		if err := ValidateEnvelope(env); err != nil {
			t.Fatalf("expected defined jargon in private repo to pass, got %v", err)
		}

		env.PublicRepo = true
		if err := ValidateEnvelope(env); err == nil || err.Code != 422 {
			t.Fatalf("expected HTTP 422 for private jargon in public repo, got %v", err)
		}
	})

	t.Run("overlapping DisjointWriteDomains rejected", func(t *testing.T) {
		env := validEnvelope()
		env.DisjointWriteDomains = []string{"go/internal", "go/internal/swarm"}
		err := ValidateEnvelope(env)
		if err == nil || err.Code != 422 {
			t.Fatalf("expected HTTP 422 for overlapping write domains, got %v", err)
		}
	})
}

func TestCompileAxiomPackByteStableAndSanitized(t *testing.T) {
	fakeSecret := "sk-" + strings.Repeat("A", 24)
	fakePath := strings.Join([]string{"", "Users", "sample", "work"}, "/")
	itemsA := []AxiomItem{
		{
			ID:       "AX-02",
			Title:    "Public rule",
			Rule:     "Never leak " + fakeSecret + " or " + fakePath,
			Bindings: []string{"z.go", "a.go"},
		},
		{
			ID:      "AX-01",
			Title:   "Private ops note",
			Rule:    "Use internal::secret-bus",
			Private: true,
		},
	}
	itemsB := []AxiomItem{itemsA[1], itemsA[0]}

	pack1, err := CompileAxiomPack(itemsA, true)
	if err != nil {
		t.Fatalf("CompileAxiomPack failed: %v", err)
	}
	pack2, err := CompileAxiomPack(itemsB, true)
	if err != nil {
		t.Fatalf("CompileAxiomPack failed on reordered input: %v", err)
	}

	if !bytes.Equal(pack1.Bytes, pack2.Bytes) {
		t.Fatalf("compiled axiom packs are not byte-identical")
	}
	if pack1.SHA256 != pack2.SHA256 {
		t.Fatalf("compiled axiom pack digests mismatch: %s vs %s", pack1.SHA256, pack2.SHA256)
	}
	if len(pack1.Bytes) > MaxAxiomPackBytes {
		t.Fatalf("pack exceeded %d bytes: %d", MaxAxiomPackBytes, len(pack1.Bytes))
	}
	if pack1.RedactedCount < 3 {
		t.Fatalf("expected >= 3 redactions, got %d", pack1.RedactedCount)
	}
	if bytes.Contains(pack1.Bytes, []byte(fakeSecret)) || bytes.Contains(pack1.Bytes, []byte("secret-bus")) {
		t.Fatalf("public axiom pack leaked sensitive content: %s", string(pack1.Bytes))
	}

	oversized := []AxiomItem{
		{
			ID:    "AX-BIG",
			Title: "Too large",
			Rule:  strings.Repeat("x", MaxAxiomPackBytes+64),
		},
	}
	if _, err := CompileAxiomPack(oversized, false); err == nil {
		t.Fatalf("expected error when axiom pack exceeds 4096 bytes")
	}
}

func TestVerifyAdherenceBinaryVerdict(t *testing.T) {
	pack, err := CompileAxiomPack([]AxiomItem{
		{ID: "AX-01", Title: "No unsafe", Rule: "Forbid unsafe imports"},
		{ID: "AX-02", Title: "SLOC cap", Rule: "Stay under 500 SLOC"},
	}, true)
	if err != nil {
		t.Fatalf("CompileAxiomPack failed: %v", err)
	}

	passProof := AdherenceProof{
		PackSHA256: pack.SHA256,
		Receipts: []AxiomReceipt{
			{AxiomID: "AX-01", Anchor: "go/internal/swarm/liveness.go:12", Command: "go test ./...", ExitCode: 0},
			{AxiomID: "AX-02", Anchor: "go/internal/swarm/axioms.go:45", Command: "wc -l", ExitCode: 0},
		},
	}
	vPass := VerifyAdherence(pack, passProof)
	if vPass.Status != VerdictPass || len(vPass.Reasons) != 0 {
		t.Fatalf("expected PASS, got %+v", vPass)
	}

	failCases := []struct {
		name  string
		proof AdherenceProof
	}{
		{
			name: "missing receipt",
			proof: AdherenceProof{
				PackSHA256: pack.SHA256,
				Receipts: []AxiomReceipt{
					{AxiomID: "AX-01", Anchor: "go/internal/swarm/liveness.go:12", Command: "go test", ExitCode: 0},
				},
			},
		},
		{
			name: "non-zero exit code",
			proof: AdherenceProof{
				PackSHA256: pack.SHA256,
				Receipts: []AxiomReceipt{
					{AxiomID: "AX-01", Anchor: "go/internal/swarm/liveness.go:12", Command: "go test", ExitCode: 1},
					{AxiomID: "AX-02", Anchor: "go/internal/swarm/axioms.go:45", Command: "wc -l", ExitCode: 0},
				},
			},
		},
		{
			name: "invalid anchor line",
			proof: AdherenceProof{
				PackSHA256: pack.SHA256,
				Receipts: []AxiomReceipt{
					{AxiomID: "AX-01", Anchor: "go/internal/swarm/liveness.go:0", Command: "go test", ExitCode: 0},
					{AxiomID: "AX-02", Anchor: "go/internal/swarm/axioms.go:45", Command: "wc -l", ExitCode: 0},
				},
			},
		},
		{
			name: "digest mismatch",
			proof: AdherenceProof{
				PackSHA256: "deadbeef",
				Receipts:   passProof.Receipts,
			},
		},
	}

	for _, tc := range failCases {
		t.Run(tc.name, func(t *testing.T) {
			v := VerifyAdherence(pack, tc.proof)
			if v.Status != VerdictFail || len(v.Reasons) == 0 {
				t.Fatalf("expected FAIL for %s, got %+v", tc.name, v)
			}
		})
	}
}

func TestSwarmLivenessAntiEarlyStop(t *testing.T) {
	run := NewSwarmRun("run-1")
	if err := run.StartParent(); err != nil {
		t.Fatalf("StartParent failed: %v", err)
	}
	if err := run.SpawnChild("child-a"); err != nil {
		t.Fatalf("SpawnChild failed: %v", err)
	}
	if err := run.SpawnChild("child-b"); err != nil {
		t.Fatalf("SpawnChild failed: %v", err)
	}

	state := run.OnParentIdle()
	if state != StateAwaitingChildren || state.IsTerminal() {
		t.Fatalf("expected StateAwaitingChildren (non-terminal), got %s", state)
	}
	if err := run.TryComplete(); err == nil {
		t.Fatalf("expected TryComplete to fail while active children > 0")
	}
	if err := run.RevokeVerifyToken(); err == nil {
		t.Fatalf("expected RevokeVerifyToken to fail while active children > 0")
	}
	snap := run.Snapshot()
	if !snap.VerifyTokenActive || snap.State != StateAwaitingChildren || snap.ActiveChildCount != 2 {
		t.Fatalf("unexpected snapshot while children active: %+v", snap)
	}

	var wg sync.WaitGroup
	for _, cid := range []string{"child-a", "child-b"} {
		wg.Add(1)
		go func(id string) {
			defer wg.Done()
			if err := run.CompleteChild(id); err != nil {
				t.Errorf("CompleteChild(%s) failed: %v", id, err)
			}
		}(cid)
	}
	wg.Wait()

	if err := run.BeginSynthesizing(); err != nil {
		t.Fatalf("BeginSynthesizing failed: %v", err)
	}
	if err := run.BeginVerifying(); err != nil {
		t.Fatalf("BeginVerifying failed: %v", err)
	}
	if err := run.TryComplete(); err != nil {
		t.Fatalf("TryComplete failed after all children finished: %v", err)
	}
	finalSnap := run.Snapshot()
	if finalSnap.State != StateDone || finalSnap.VerifyTokenActive {
		t.Fatalf("expected StateDone with VerifyTokenActive=false, got %+v", finalSnap)
	}
}

func TestWriteLockTableDisjointAndConcurrent(t *testing.T) {
	tbl := NewWriteLockTable()
	if err := tbl.Acquire("worker-1", []string{"go/internal/swarm/"}); err != nil {
		t.Fatalf("worker-1 Acquire failed: %v", err)
	}

	overlapCases := [][]string{
		{"go/internal/swarm"},
		{"go/internal/swarm/liveness.go"},
		{"go/internal"},
		{"./go/internal/swarm/sub"},
	}
	for _, prefixes := range overlapCases {
		if err := tbl.Acquire("worker-2", prefixes); err == nil {
			t.Fatalf("expected overlap rejection for %v", prefixes)
		}
	}

	if err := tbl.Acquire("worker-2", []string{"go/internal/swarm2", "go/internal/monitor"}); err != nil {
		t.Fatalf("expected non-overlapping sibling prefixes to succeed, got %v", err)
	}

	tbl.Release("worker-1")
	tbl.Release("worker-2")

	var winners int64
	var wg sync.WaitGroup
	for i := 0; i < 16; i++ {
		wg.Add(1)
		go func(idx int) {
			defer wg.Done()
			owner := fmt.Sprintf("racer-%d", idx)
			if err := tbl.Acquire(owner, []string{"go/internal/swarm"}); err == nil {
				atomic.AddInt64(&winners, 1)
			}
		}(i)
	}
	wg.Wait()

	if winners != 1 {
		t.Fatalf("expected exactly 1 concurrent winner for contested prefix, got %d", winners)
	}
}
