package swarm

import (
	"errors"
	"strings"
	"sync"
)

type SwarmState string

const (
	StateQueued           SwarmState = "queued"
	StateParentRunning    SwarmState = "parent_running"
	StateAwaitingChildren SwarmState = "awaiting_children"
	StateSynthesizing     SwarmState = "synthesizing"
	StateVerifying        SwarmState = "verifying"
	StateDone             SwarmState = "done"
	StateFailed           SwarmState = "failed"
	StateCancelled        SwarmState = "cancelled"
)

func (s SwarmState) IsTerminal() bool {
	return s == StateDone || s == StateFailed || s == StateCancelled
}

type SwarmSnapshot struct {
	ID                string
	State             SwarmState
	ActiveChildCount  int
	VerifyTokenActive bool
}

type SwarmRun struct {
	mu                sync.Mutex
	ID                string
	State             SwarmState
	ActiveChildren    map[string]struct{}
	VerifyTokenActive bool
}

func NewSwarmRun(id string) *SwarmRun {
	return &SwarmRun{
		ID:                strings.TrimSpace(id),
		State:             StateQueued,
		ActiveChildren:    make(map[string]struct{}),
		VerifyTokenActive: true,
	}
}

func (r *SwarmRun) StartParent() error {
	r.mu.Lock()
	defer r.mu.Unlock()
	if r.State != StateQueued {
		return errors.New("parent can only start from queued state")
	}
	r.State = StateParentRunning
	r.VerifyTokenActive = true
	return nil
}

func (r *SwarmRun) SpawnChild(childID string) error {
	id := strings.TrimSpace(childID)
	if id == "" {
		return errors.New("childID must not be empty")
	}
	r.mu.Lock()
	defer r.mu.Unlock()
	if r.State.IsTerminal() {
		return errors.New("cannot spawn child in terminal state")
	}
	r.ActiveChildren[id] = struct{}{}
	r.VerifyTokenActive = true
	return nil
}

func (r *SwarmRun) CompleteChild(childID string) error {
	id := strings.TrimSpace(childID)
	r.mu.Lock()
	defer r.mu.Unlock()
	if _, ok := r.ActiveChildren[id]; !ok {
		return errors.New("unknown active child: " + id)
	}
	delete(r.ActiveChildren, id)
	return nil
}

func (r *SwarmRun) OnParentIdle() SwarmState {
	r.mu.Lock()
	defer r.mu.Unlock()
	if len(r.ActiveChildren) > 0 {
		r.State = StateAwaitingChildren
		r.VerifyTokenActive = true
		return r.State
	}
	if r.State == StateParentRunning || r.State == StateAwaitingChildren {
		r.State = StateSynthesizing
	}
	return r.State
}

func (r *SwarmRun) BeginSynthesizing() error {
	r.mu.Lock()
	defer r.mu.Unlock()
	if len(r.ActiveChildren) > 0 {
		r.State = StateAwaitingChildren
		r.VerifyTokenActive = true
		return errors.New("cannot synthesize while active children remain")
	}
	if r.State != StateAwaitingChildren && r.State != StateParentRunning {
		return errors.New("invalid transition to synthesizing from " + string(r.State))
	}
	r.State = StateSynthesizing
	return nil
}

func (r *SwarmRun) BeginVerifying() error {
	r.mu.Lock()
	defer r.mu.Unlock()
	if len(r.ActiveChildren) > 0 {
		r.State = StateAwaitingChildren
		r.VerifyTokenActive = true
		return errors.New("cannot verify while active children remain")
	}
	if r.State != StateSynthesizing {
		return errors.New("invalid transition to verifying from " + string(r.State))
	}
	r.State = StateVerifying
	return nil
}

func (r *SwarmRun) TryComplete() error {
	r.mu.Lock()
	defer r.mu.Unlock()
	if len(r.ActiveChildren) > 0 {
		r.VerifyTokenActive = true
		return errors.New("cannot complete swarm run while active children remain")
	}
	if r.State != StateVerifying {
		return errors.New("swarm run must pass through verifying before done")
	}
	r.State = StateDone
	r.VerifyTokenActive = false
	return nil
}

func (r *SwarmRun) RevokeVerifyToken() error {
	r.mu.Lock()
	defer r.mu.Unlock()
	if len(r.ActiveChildren) > 0 {
		r.VerifyTokenActive = true
		return errors.New("cannot revoke verify token while active children remain")
	}
	r.VerifyTokenActive = false
	return nil
}

func (r *SwarmRun) Fail() error {
	r.mu.Lock()
	defer r.mu.Unlock()
	if r.State.IsTerminal() {
		return errors.New("swarm run already terminal")
	}
	r.State = StateFailed
	if len(r.ActiveChildren) == 0 {
		r.VerifyTokenActive = false
	}
	return nil
}

func (r *SwarmRun) Cancel() error {
	r.mu.Lock()
	defer r.mu.Unlock()
	if r.State.IsTerminal() {
		return errors.New("swarm run already terminal")
	}
	r.State = StateCancelled
	if len(r.ActiveChildren) == 0 {
		r.VerifyTokenActive = false
	}
	return nil
}

func (r *SwarmRun) Snapshot() SwarmSnapshot {
	r.mu.Lock()
	defer r.mu.Unlock()
	return SwarmSnapshot{
		ID:                r.ID,
		State:             r.State,
		ActiveChildCount:  len(r.ActiveChildren),
		VerifyTokenActive: r.VerifyTokenActive,
	}
}
