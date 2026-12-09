package monitor

import (
	"errors"
	"sort"
	"strings"
	"sync"
	"time"
)

type PRRecord struct {
	TaskID    string
	PRNumber  int
	Branch    string
	Title     string
	HeadSHA   string
	Revision  int
	State     string
	UpdatedAt time.Time
}

type PRConverger struct {
	mu      sync.Mutex
	nextNum int
	byTask  map[string]*PRRecord
	nowFn   func() time.Time
}

func NewPRConverger() *PRConverger {
	return &PRConverger{
		nextNum: 1,
		byTask:  make(map[string]*PRRecord),
		nowFn:   time.Now,
	}
}

func SanitizeTaskID(taskID string) string {
	lower := strings.ToLower(strings.TrimSpace(taskID))
	var b strings.Builder
	b.Grow(len(lower))
	lastDash := false
	for _, r := range lower {
		if (r >= 'a' && r <= 'z') || (r >= '0' && r <= '9') {
			b.WriteRune(r)
			lastDash = false
		} else if !lastDash && b.Len() > 0 {
			b.WriteByte('-')
			lastDash = true
		}
	}
	out := strings.Trim(b.String(), "-")
	if out == "" {
		return "unknown"
	}
	return out
}

func BranchForTask(taskID string) string {
	return "animus/task-" + SanitizeTaskID(taskID)
}

func (c *PRConverger) Harvest(taskID, title, headSHA string) (PRRecord, bool, error) {
	tid := strings.TrimSpace(taskID)
	if tid == "" {
		return PRRecord{}, false, errors.New("taskID must not be empty")
	}
	sha := strings.TrimSpace(headSHA)
	if sha == "" {
		return PRRecord{}, false, errors.New("headSHA must not be empty")
	}

	c.mu.Lock()
	defer c.mu.Unlock()
	now := c.nowFn()
	if existing, ok := c.byTask[tid]; ok && existing.State == "open" {
		if strings.TrimSpace(title) != "" {
			existing.Title = strings.TrimSpace(title)
		}
		existing.HeadSHA = sha
		existing.Revision++
		existing.UpdatedAt = now
		return *existing, false, nil
	}

	rec := &PRRecord{
		TaskID:    tid,
		PRNumber:  c.nextNum,
		Branch:    BranchForTask(tid),
		Title:     strings.TrimSpace(title),
		HeadSHA:   sha,
		Revision:  1,
		State:     "open",
		UpdatedAt: now,
	}
	c.nextNum++
	c.byTask[tid] = rec
	return *rec, true, nil
}

func (c *PRConverger) GetByTask(taskID string) (PRRecord, bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	rec, ok := c.byTask[strings.TrimSpace(taskID)]
	if !ok {
		return PRRecord{}, false
	}
	return *rec, true
}

func (c *PRConverger) OpenPRs() []PRRecord {
	c.mu.Lock()
	defer c.mu.Unlock()
	var out []PRRecord
	for _, rec := range c.byTask {
		if rec.State == "open" {
			out = append(out, *rec)
		}
	}
	sort.Slice(out, func(i, j int) bool {
		return out[i].PRNumber < out[j].PRNumber
	})
	return out
}
