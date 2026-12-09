package flywheel

import (
	"errors"
	"fmt"
	"sort"
	"sync"

	"github.com/veritaswiki/animus/go/internal/kguard"
	"github.com/veritaswiki/animus/go/internal/swarm"
)

var (
	ErrInvalidTransition = errors.New("invalid task state transition")
	ErrUnauthorizedOwner = errors.New("unauthorized state class owner")
	ErrTaskAlreadyExists = errors.New("task already exists")
	ErrTaskNotFound      = errors.New("task not found")
	ErrApprovalDenied    = errors.New("task approval denied")
)

type TaskRecord struct {
	TaskID        string    `json:"taskId"`
	Repo          string    `json:"repo"`
	State         TaskState `json:"state"`
	Owner         string    `json:"owner"`
	WriteDomains  []string  `json:"writeDomains,omitempty"`
	LastSeq       uint64    `json:"lastSeq"`
	Reason        string    `json:"reason,omitempty"`
	ReceiptDigest string    `json:"receiptDigest,omitempty"`
	ApprovedBy    string    `json:"approvedBy,omitempty"`
	HistoryCount  int       `json:"historyCount"`
}

type FlywheelState struct {
	Tasks      map[string]*TaskRecord `json:"tasks"`
	LastSeq    uint64                 `json:"lastSeq"`
	EventCount int                    `json:"eventCount"`
}

func NewFlywheelState() *FlywheelState {
	return &FlywheelState{
		Tasks: make(map[string]*TaskRecord),
	}
}

func IsTerminalState(s TaskState) bool {
	switch s {
	case StateMerged, StateRejected, StateCircuitBroken:
		return true
	default:
		return false
	}
}

func IsValidTransition(from, to TaskState) bool {
	switch from {
	case "":
		return to == StateQueued
	case StateQueued:
		return to == StateAdmitted || to == StateRejected
	case StateAdmitted:
		return to == StateDispatched || to == StateRejected || to == StateCircuitBroken
	case StateDispatched:
		return to == StateRunning || to == StateRejected || to == StateCircuitBroken
	case StateRunning:
		return to == StateHarvested || to == StateRejected || to == StateCircuitBroken
	case StateHarvested:
		return to == StateVerified || to == StateRejected || to == StateCircuitBroken
	case StateVerified:
		return to == StateAwaitingApproval || to == StateMerged || to == StateRejected || to == StateCircuitBroken
	case StateAwaitingApproval:
		return to == StateMerged || to == StateRejected || to == StateCircuitBroken
	default:
		return false
	}
}

func Reduce(state *FlywheelState, ev Event) error {
	if state == nil {
		return errors.New("flywheel state is nil")
	}
	if ev.TaskID == "" || ev.ToState == "" {
		return ErrInvalidEvent
	}
	if state.Tasks == nil {
		state.Tasks = make(map[string]*TaskRecord)
	}
	if ev.Seq > 0 && ev.Seq <= state.LastSeq {
		return fmt.Errorf("%w: non-monotonic seq %d <= %d", ErrInvalidEvent, ev.Seq, state.LastSeq)
	}
	rec, exists := state.Tasks[ev.TaskID]
	var cur TaskState
	if exists {
		cur = rec.State
	}
	if ev.FromState != "" && ev.FromState != cur {
		return fmt.Errorf("%w: expected fromState %q, current is %q", ErrInvalidTransition, ev.FromState, cur)
	}
	if !IsValidTransition(cur, ev.ToState) {
		return fmt.Errorf("%w: %q -> %q", ErrInvalidTransition, cur, ev.ToState)
	}
	if !exists {
		rec = &TaskRecord{TaskID: ev.TaskID}
		state.Tasks[ev.TaskID] = rec
	}
	rec.State = ev.ToState
	if ev.Repo != "" {
		rec.Repo = ev.Repo
	}
	if ev.Owner != "" {
		rec.Owner = ev.Owner
	}
	if len(ev.WriteDomains) > 0 {
		rec.WriteDomains = cloneStrings(ev.WriteDomains)
	}
	if ev.Reason != "" {
		rec.Reason = ev.Reason
	}
	if ev.ReceiptDigest != "" {
		rec.ReceiptDigest = ev.ReceiptDigest
	}
	if ev.StateClass == ClassApprover && ev.ToState == StateMerged && ev.Owner != "" {
		rec.ApprovedBy = ev.Owner
	}
	if ev.Seq > 0 {
		rec.LastSeq = ev.Seq
		state.LastSeq = ev.Seq
	}
	rec.HistoryCount++
	state.EventCount++
	return nil
}

type ControlPlane struct {
	log    *EventLog
	state  *FlywheelState
	locks  map[string]*swarm.WriteLockTable
	owners map[StateClass]string
	gate   *kguard.AxiomReachabilityGate
	mu     sync.Mutex
}

func NewControlPlane(logPath string, gate *kguard.AxiomReachabilityGate) (*ControlPlane, error) {
	evLog, err := OpenEventLog(logPath)
	if err != nil {
		return nil, err
	}
	cp := &ControlPlane{
		log:    evLog,
		state:  NewFlywheelState(),
		locks:  make(map[string]*swarm.WriteLockTable),
		owners: make(map[StateClass]string),
		gate:   gate,
	}
	replayed, err := cp.replayLocked()
	if err != nil {
		_ = evLog.Close()
		return nil, err
	}
	cp.state = replayed
	if err := cp.reconstructLocksLocked(); err != nil {
		_ = evLog.Close()
		return nil, err
	}
	return cp, nil
}

func (cp *ControlPlane) SetStateClassOwner(class StateClass, owner string) {
	cp.mu.Lock()
	defer cp.mu.Unlock()
	cp.owners[class] = owner
}

func (cp *ControlPlane) AdmitTask(taskID, repo, owner string, writeDomains []string) (TaskRecord, error) {
	cp.mu.Lock()
	defer cp.mu.Unlock()

	if taskID == "" || repo == "" {
		return TaskRecord{}, ErrInvalidEvent
	}
	if err := cp.checkOwnerLocked(ClassControlPlane, owner); err != nil {
		return TaskRecord{}, err
	}
	if _, exists := cp.state.Tasks[taskID]; exists {
		return TaskRecord{}, fmt.Errorf("%w: %s", ErrTaskAlreadyExists, taskID)
	}
	domains := cloneStrings(writeDomains)
	if len(domains) > 0 {
		table := cp.lockTableForRepoLocked(repo)
		if err := table.Acquire(taskID, domains); err != nil {
			return TaskRecord{}, fmt.Errorf("%s: %w", kguard.DenyWriteDomainOverlap, err)
		}
	}
	queuedEv := Event{
		TaskID:       taskID,
		Repo:         repo,
		Type:         "task.queued",
		Owner:        owner,
		StateClass:   ClassControlPlane,
		ToState:      StateQueued,
		WriteDomains: domains,
	}
	persistedQueued, err := cp.log.Append(queuedEv)
	if err != nil {
		cp.releaseLocksLocked(repo, taskID)
		return TaskRecord{}, err
	}
	if err := Reduce(cp.state, persistedQueued); err != nil {
		cp.releaseLocksLocked(repo, taskID)
		return TaskRecord{}, err
	}
	admittedEv := Event{
		TaskID:       taskID,
		Repo:         repo,
		Type:         "task.admitted",
		Owner:        owner,
		StateClass:   ClassControlPlane,
		FromState:    StateQueued,
		ToState:      StateAdmitted,
		WriteDomains: domains,
	}
	persistedAdmitted, err := cp.log.Append(admittedEv)
	if err != nil {
		cp.releaseLocksLocked(repo, taskID)
		return TaskRecord{}, err
	}
	if err := Reduce(cp.state, persistedAdmitted); err != nil {
		cp.releaseLocksLocked(repo, taskID)
		return TaskRecord{}, err
	}
	return cloneTaskRecord(cp.state.Tasks[taskID]), nil
}

func (cp *ControlPlane) Transition(ev Event) (TaskRecord, error) {
	cp.mu.Lock()
	defer cp.mu.Unlock()
	return cp.transitionLocked(ev)
}

func (cp *ControlPlane) ApproveTask(taskID, approver string, req kguard.PolicyEvaluationRequest) (TaskRecord, error) {
	cp.mu.Lock()
	defer cp.mu.Unlock()

	if err := cp.checkOwnerLocked(ClassApprover, approver); err != nil {
		return TaskRecord{}, err
	}
	rec, exists := cp.state.Tasks[taskID]
	if !exists {
		return TaskRecord{}, fmt.Errorf("%w: %s", ErrTaskNotFound, taskID)
	}
	if rec.State != StateAwaitingApproval && rec.State != StateVerified {
		return TaskRecord{}, fmt.Errorf("%w: cannot approve from %s", ErrInvalidTransition, rec.State)
	}
	if cp.gate == nil {
		return TaskRecord{}, fmt.Errorf("%w: %s: gate unavailable", ErrApprovalDenied, kguard.DenyMissingReceipt)
	}
	if req.Repo == "" {
		req.Repo = rec.Repo
	}
	verdict := cp.gate.Evaluate(req)
	if !verdict.IsAllow() {
		return TaskRecord{}, fmt.Errorf("%w: %s: %s", ErrApprovalDenied, verdict.Code, verdict.Reason)
	}
	digest := ""
	if req.Receipt != nil {
		digest = req.Receipt.CanonicalDigestHex
	}
	ev := Event{
		TaskID:        taskID,
		Repo:          rec.Repo,
		Type:          "task.approved",
		Owner:         approver,
		StateClass:    ClassApprover,
		FromState:     rec.State,
		ToState:       StateMerged,
		ReceiptDigest: digest,
		Reason:        verdict.Reason,
	}
	return cp.transitionLocked(ev)
}

func (cp *ControlPlane) Replay() (*FlywheelState, error) {
	cp.mu.Lock()
	defer cp.mu.Unlock()
	return cp.replayLocked()
}

func (cp *ControlPlane) Status() []TaskRecord {
	cp.mu.Lock()
	defer cp.mu.Unlock()
	out := make([]TaskRecord, 0, len(cp.state.Tasks))
	for _, rec := range cp.state.Tasks {
		out = append(out, cloneTaskRecord(rec))
	}
	sort.Slice(out, func(i, j int) bool {
		return out[i].TaskID < out[j].TaskID
	})
	return out
}

func (cp *ControlPlane) GetTask(taskID string) (TaskRecord, bool) {
	cp.mu.Lock()
	defer cp.mu.Unlock()
	rec, ok := cp.state.Tasks[taskID]
	if !ok {
		return TaskRecord{}, false
	}
	return cloneTaskRecord(rec), true
}

func (cp *ControlPlane) Close() error {
	cp.mu.Lock()
	defer cp.mu.Unlock()
	return cp.log.Close()
}

func (cp *ControlPlane) transitionLocked(ev Event) (TaskRecord, error) {
	if ev.TaskID == "" || ev.ToState == "" || ev.StateClass == "" {
		return TaskRecord{}, ErrInvalidEvent
	}
	if err := cp.checkOwnerLocked(ev.StateClass, ev.Owner); err != nil {
		return TaskRecord{}, err
	}
	rec, exists := cp.state.Tasks[ev.TaskID]
	var cur TaskState
	if exists {
		cur = rec.State
	}
	if ev.FromState != "" && ev.FromState != cur {
		return TaskRecord{}, fmt.Errorf("%w: expected fromState %q, current is %q", ErrInvalidTransition, ev.FromState, cur)
	}
	if !IsValidTransition(cur, ev.ToState) {
		return TaskRecord{}, fmt.Errorf("%w: %q -> %q", ErrInvalidTransition, cur, ev.ToState)
	}
	if ev.FromState == "" {
		ev.FromState = cur
	}
	if ev.Repo == "" && exists {
		ev.Repo = rec.Repo
	}
	if ev.Type == "" {
		ev.Type = "task.transition"
	}
	persisted, err := cp.log.Append(ev)
	if err != nil {
		return TaskRecord{}, err
	}
	if err := Reduce(cp.state, persisted); err != nil {
		return TaskRecord{}, err
	}
	updated := cp.state.Tasks[ev.TaskID]
	if IsTerminalState(updated.State) {
		cp.releaseLocksLocked(updated.Repo, updated.TaskID)
	}
	return cloneTaskRecord(updated), nil
}

func (cp *ControlPlane) replayLocked() (*FlywheelState, error) {
	events, err := cp.log.ReadAll()
	if err != nil {
		return nil, err
	}
	st := NewFlywheelState()
	for _, ev := range events {
		if err := Reduce(st, ev); err != nil {
			return nil, err
		}
	}
	return st, nil
}

func (cp *ControlPlane) reconstructLocksLocked() error {
	ids := make([]string, 0, len(cp.state.Tasks))
	for id := range cp.state.Tasks {
		ids = append(ids, id)
	}
	sort.Strings(ids)
	for _, id := range ids {
		rec := cp.state.Tasks[id]
		if IsTerminalState(rec.State) || len(rec.WriteDomains) == 0 {
			continue
		}
		table := cp.lockTableForRepoLocked(rec.Repo)
		if err := table.Acquire(rec.TaskID, rec.WriteDomains); err != nil {
			return fmt.Errorf("%s: %w", kguard.DenyWriteDomainOverlap, err)
		}
	}
	return nil
}

func (cp *ControlPlane) checkOwnerLocked(class StateClass, owner string) error {
	if owner == "" {
		return fmt.Errorf("%w: empty owner for class %s", ErrUnauthorizedOwner, class)
	}
	if expected, ok := cp.owners[class]; ok && expected != "" && expected != owner {
		return fmt.Errorf("%w: class %s owned by %s, got %s", ErrUnauthorizedOwner, class, expected, owner)
	}
	return nil
}

func (cp *ControlPlane) lockTableForRepoLocked(repo string) *swarm.WriteLockTable {
	table, ok := cp.locks[repo]
	if !ok {
		table = swarm.NewWriteLockTable()
		cp.locks[repo] = table
	}
	return table
}

func (cp *ControlPlane) releaseLocksLocked(repo, taskID string) {
	if table, ok := cp.locks[repo]; ok {
		table.Release(taskID)
	}
}

func cloneStrings(src []string) []string {
	if len(src) == 0 {
		return nil
	}
	out := make([]string, len(src))
	copy(out, src)
	return out
}

func cloneTaskRecord(rec *TaskRecord) TaskRecord {
	if rec == nil {
		return TaskRecord{}
	}
	cp := *rec
	cp.WriteDomains = cloneStrings(rec.WriteDomains)
	return cp
}
