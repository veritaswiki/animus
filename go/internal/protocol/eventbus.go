package protocol

import (
	"encoding/json"
	"sync"
	"time"
)

const defaultEventBusBuffer = 64

type EventBus struct {
	mu          sync.RWMutex
	bufferSize  int
	nextID      uint64
	subscribers map[uint64]chan DaemonStreamEvent
	closed      bool
}

func NewEventBus(bufferSize int) *EventBus {
	if bufferSize <= 0 {
		bufferSize = defaultEventBusBuffer
	}
	return &EventBus{
		bufferSize:  bufferSize,
		subscribers: make(map[uint64]chan DaemonStreamEvent),
	}
}

func (b *EventBus) Subscribe() (uint64, <-chan DaemonStreamEvent) {
	b.mu.Lock()
	defer b.mu.Unlock()
	if b.closed {
		ch := make(chan DaemonStreamEvent)
		close(ch)
		return 0, ch
	}
	b.nextID++
	id := b.nextID
	ch := make(chan DaemonStreamEvent, b.bufferSize)
	b.subscribers[id] = ch
	return id, ch
}

func (b *EventBus) Unsubscribe(id uint64) {
	b.mu.Lock()
	defer b.mu.Unlock()
	if ch, ok := b.subscribers[id]; ok {
		delete(b.subscribers, id)
		close(ch)
	}
}

func (b *EventBus) Publish(ev DaemonStreamEvent) (int, int) {
	b.mu.RLock()
	defer b.mu.RUnlock()
	if b.closed {
		return 0, 0
	}
	delivered := 0
	dropped := 0
	for _, ch := range b.subscribers {
		select {
		case ch <- ev:
			delivered++
		default:
			dropped++
		}
	}
	return delivered, dropped
}

func (b *EventBus) SubscriberCount() int {
	b.mu.RLock()
	defer b.mu.RUnlock()
	return len(b.subscribers)
}

func (b *EventBus) Close() {
	b.mu.Lock()
	defer b.mu.Unlock()
	if b.closed {
		return
	}
	b.closed = true
	for id, ch := range b.subscribers {
		delete(b.subscribers, id)
		close(ch)
	}
}

type ProjectionSnapshot struct {
	Channel          Channel             `json:"channel"`
	HarnessID        string              `json:"harnessId"`
	Version          string              `json:"version"`
	UptimeSecs       uint64              `json:"uptimeSecs"`
	ActiveSessions   int                 `json:"activeSessions"`
	ActiveTasks      int                 `json:"activeTasks"`
	PendingApprovals int                 `json:"pendingApprovals"`
	RelayConnected   bool                `json:"relayConnected"`
	RelayEpoch       uint64              `json:"relayEpoch"`
	RecentEvents     []DaemonStreamEvent `json:"recentEvents"`
	GeneratedAt      string              `json:"generatedAt"`
}

func BuildProjectionSnapshot(health HealthResponse, recent []DaemonStreamEvent, now time.Time) ProjectionSnapshot {
	copied := make([]DaemonStreamEvent, len(recent))
	copy(copied, recent)
	return ProjectionSnapshot{
		Channel:          health.Channel,
		HarnessID:        health.HarnessID,
		Version:          health.Version,
		UptimeSecs:       health.UptimeSecs,
		ActiveSessions:   health.ActiveSessions,
		ActiveTasks:      health.ActiveTasks,
		PendingApprovals: health.PendingApprovals,
		RelayConnected:   health.RelayConnected,
		RelayEpoch:       health.RelayEpoch,
		RecentEvents:     copied,
		GeneratedAt:      now.UTC().Format(time.RFC3339),
	}
}

func (s ProjectionSnapshot) ToJSON() ([]byte, error) {
	return json.Marshal(s)
}
