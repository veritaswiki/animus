package flywheel

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"sync"
	"time"
)

type TaskState string

const (
	StateQueued           TaskState = "Queued"
	StateAdmitted         TaskState = "Admitted"
	StateDispatched       TaskState = "Dispatched"
	StateRunning          TaskState = "Running"
	StateHarvested        TaskState = "Harvested"
	StateVerified         TaskState = "Verified"
	StateAwaitingApproval TaskState = "AwaitingApproval"
	StateMerged           TaskState = "Merged"
	StateRejected         TaskState = "Rejected"
	StateCircuitBroken    TaskState = "CircuitBroken"
)

type StateClass string

const (
	ClassControlPlane StateClass = "CONTROL_PLANE"
	ClassExecutor     StateClass = "EXECUTOR"
	ClassVerifier     StateClass = "VERIFIER"
	ClassApprover     StateClass = "APPROVER"
)

const eventLogFileMode os.FileMode = 0o600

var (
	ErrEmptyLogPath      = errors.New("event log path is empty")
	ErrSymlinkNotAllowed = errors.New("event log path must not be a symlink")
	ErrInvalidEvent      = errors.New("invalid flywheel event")
	ErrCorruptEventLog   = errors.New("corrupt event log entry")
)

type Event struct {
	Seq           uint64            `json:"seq"`
	TaskID        string            `json:"taskId"`
	Repo          string            `json:"repo,omitempty"`
	Type          string            `json:"type"`
	Owner         string            `json:"owner"`
	StateClass    StateClass        `json:"stateClass"`
	FromState     TaskState         `json:"fromState,omitempty"`
	ToState       TaskState         `json:"toState"`
	WriteDomains  []string          `json:"writeDomains,omitempty"`
	ReceiptDigest string            `json:"receiptDigest,omitempty"`
	Reason        string            `json:"reason,omitempty"`
	Payload       map[string]string `json:"payload,omitempty"`
	TimestampUTC  string            `json:"timestampUtc"`
}

type EventLog struct {
	mu      sync.Mutex
	path    string
	file    *os.File
	lastSeq uint64
}

func OpenEventLog(path string) (*EventLog, error) {
	if path == "" {
		return nil, ErrEmptyLogPath
	}
	cleanPath := filepath.Clean(path)
	if err := os.MkdirAll(filepath.Dir(cleanPath), 0o700); err != nil {
		return nil, fmt.Errorf("create event log directory: %w", err)
	}
	if err := rejectSymlink(cleanPath); err != nil {
		return nil, err
	}
	events, validOffset, totalSize, err := readEventsWithOffset(cleanPath)
	if err != nil {
		return nil, err
	}
	if totalSize > 0 && validOffset < totalSize {
		if err := os.Truncate(cleanPath, validOffset); err != nil {
			return nil, fmt.Errorf("truncate torn trailing line: %w", err)
		}
	}
	f, err := os.OpenFile(cleanPath, os.O_CREATE|os.O_APPEND|os.O_WRONLY, eventLogFileMode)
	if err != nil {
		return nil, fmt.Errorf("open event log: %w", err)
	}
	if err := os.Chmod(cleanPath, eventLogFileMode); err != nil {
		_ = f.Close()
		return nil, fmt.Errorf("chmod event log: %w", err)
	}
	var lastSeq uint64
	if len(events) > 0 {
		lastSeq = events[len(events)-1].Seq
	}
	return &EventLog{
		path:    cleanPath,
		file:    f,
		lastSeq: lastSeq,
	}, nil
}

func (l *EventLog) Append(ev Event) (Event, error) {
	l.mu.Lock()
	defer l.mu.Unlock()

	if l.file == nil {
		return Event{}, errors.New("event log is closed")
	}
	if ev.TaskID == "" || ev.Type == "" || ev.ToState == "" {
		return Event{}, ErrInvalidEvent
	}
	if err := rejectSymlink(l.path); err != nil {
		return Event{}, err
	}
	ev.Seq = l.lastSeq + 1
	if ev.TimestampUTC == "" {
		ev.TimestampUTC = time.Now().UTC().Format(time.RFC3339Nano)
	}
	raw, err := json.Marshal(ev)
	if err != nil {
		return Event{}, fmt.Errorf("marshal event: %w", err)
	}
	raw = append(raw, '\n')
	if _, err := l.file.Write(raw); err != nil {
		return Event{}, fmt.Errorf("write event: %w", err)
	}
	if err := l.file.Sync(); err != nil {
		return Event{}, fmt.Errorf("sync event log: %w", err)
	}
	l.lastSeq = ev.Seq
	return ev, nil
}

func (l *EventLog) ReadAll() ([]Event, error) {
	l.mu.Lock()
	defer l.mu.Unlock()

	if err := rejectSymlink(l.path); err != nil {
		return nil, err
	}
	events, _, _, err := readEventsWithOffset(l.path)
	if err != nil {
		return nil, err
	}
	return events, nil
}

func (l *EventLog) Path() string {
	return l.path
}

func (l *EventLog) LastSeq() uint64 {
	l.mu.Lock()
	defer l.mu.Unlock()
	return l.lastSeq
}

func (l *EventLog) Close() error {
	l.mu.Lock()
	defer l.mu.Unlock()
	if l.file == nil {
		return nil
	}
	err := l.file.Close()
	l.file = nil
	return err
}

func rejectSymlink(path string) error {
	info, err := os.Lstat(path)
	if err != nil {
		if os.IsNotExist(err) {
			return nil
		}
		return fmt.Errorf("stat event log: %w", err)
	}
	if info.Mode()&os.ModeSymlink != 0 {
		return ErrSymlinkNotAllowed
	}
	if info.IsDir() {
		return errors.New("event log path is a directory")
	}
	return nil
}

func readEventsWithOffset(path string) ([]Event, int64, int64, error) {
	data, err := os.ReadFile(path)
	if err != nil {
		if os.IsNotExist(err) {
			return nil, 0, 0, nil
		}
		return nil, 0, 0, fmt.Errorf("read event log: %w", err)
	}
	totalSize := int64(len(data))
	if totalSize == 0 {
		return nil, 0, 0, nil
	}
	var (
		events      []Event
		offset      int64
		validOffset int64
	)
	for offset < totalSize {
		rem := data[offset:]
		nlIdx := bytes.IndexByte(rem, '\n')
		var line []byte
		var nextOffset int64
		hasNewline := nlIdx >= 0
		if hasNewline {
			line = rem[:nlIdx]
			nextOffset = offset + int64(nlIdx) + 1
		} else {
			line = rem
			nextOffset = totalSize
		}
		trimmed := bytes.TrimSpace(line)
		if len(trimmed) == 0 {
			offset = nextOffset
			if hasNewline {
				validOffset = nextOffset
			}
			continue
		}
		var ev Event
		if err := json.Unmarshal(trimmed, &ev); err != nil {
			if !hasRemainingNonEmpty(data[nextOffset:]) {
				return events, validOffset, totalSize, nil
			}
			return nil, validOffset, totalSize, fmt.Errorf("%w: %v", ErrCorruptEventLog, err)
		}
		if ev.Seq == 0 || ev.TaskID == "" || ev.ToState == "" {
			if !hasRemainingNonEmpty(data[nextOffset:]) {
				return events, validOffset, totalSize, nil
			}
			return nil, validOffset, totalSize, ErrCorruptEventLog
		}
		events = append(events, ev)
		offset = nextOffset
		validOffset = nextOffset
	}
	return events, validOffset, totalSize, nil
}

func hasRemainingNonEmpty(rest []byte) bool {
	return len(bytes.TrimSpace(rest)) > 0
}
