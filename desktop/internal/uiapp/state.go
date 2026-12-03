package uiapp

import (
	"fmt"
	"strings"

	"github.com/veritaswiki/animus/desktop/internal/daemon"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
	"github.com/veritaswiki/animus/desktop/internal/widget"
)

// TimelineItemKind discriminates items rendered in the center conversation & GenUI canvas.
type TimelineItemKind int

const (
	TimelineMarkdown TimelineItemKind = iota
	TimelineCard
	TimelineWidget
)

// TimelineItem represents one entry inside the center chat & Generative UI list.
type TimelineItem struct {
	ID          string
	Kind        TimelineItemKind
	Author      string
	Timestamp   string
	Markdown    string
	Done        bool
	ArtifactRef *protocol.UiArtifactRef
	Card        *protocol.CardSchema
	WidgetEntry *widget.Entry
}

// SessionRecord is the single authoritative owner for one conversation session,
// including its stable UI key, GenUiMode, timeline items, and per-session ContextMeter.
type SessionRecord struct {
	Key       string // Immutable UI key (prevents MyGo key jumps when remote daemon assigns session_id)
	ID        string
	Title     string
	GenUiMode protocol.GenUiMode
	Meter     protocol.ContextMeter
	Items     []*TimelineItem
}

// StateSnapshot provides a concurrency-safe read-only summary of Studio state.
type StateSnapshot struct {
	ConnMode        daemon.TransportMode
	Reconnecting    bool
	SelectedTarget  string
	ActiveSessionID string
	StatusMessage   string
	NoticeLevel     Tone
	Streaming       bool
	Closed          bool
}

// ConnectionMode returns the single canonical transport mode owned by daemon.Client.
func (s *Studio) ConnectionMode() daemon.TransportMode {
	return s.client.Mode()
}

// Snapshot captures a thread-safe point-in-time summary of Studio state.
func (s *Studio) Snapshot() StateSnapshot {
	mode := s.client.Mode()
	closed := s.closed.Load()
	if s.win.Load() == nil {
		s.headlessMu.Lock()
		defer s.headlessMu.Unlock()
	}
	snap := StateSnapshot{
		ConnMode:       mode,
		Reconnecting:   s.reconnecting,
		SelectedTarget: s.selectedTarget,
		Streaming:      s.streaming,
		Closed:         closed,
	}
	if len(s.sessions) > 0 && s.activeSessIdx >= 0 && s.activeSessIdx < len(s.sessions) {
		snap.ActiveSessionID = s.sessions[s.activeSessIdx].ID
	}
	if s.notice != nil {
		snap.StatusMessage = s.notice.Message
		snap.NoticeLevel = s.notice.Level
	}
	return snap
}

func (s *Studio) activeSession() *SessionRecord {
	if len(s.sessions) == 0 {
		s.sessions = []*SessionRecord{newSessionRecord("sess-1", "New Session", protocol.GenUiModeStrict)}
		s.activeSessIdx = 0
	}
	if s.activeSessIdx < 0 || s.activeSessIdx >= len(s.sessions) {
		s.activeSessIdx = 0
	}
	return s.sessions[s.activeSessIdx]
}

// activeMeter returns the authoritative ContextMeter for the currently selected session.
func (s *Studio) activeMeter() *protocol.ContextMeter {
	return &s.activeSession().Meter
}

func newSessionRecord(id, title string, mode protocol.GenUiMode) *SessionRecord {
	if mode == "" {
		mode = protocol.GenUiModeStrict
	}
	return &SessionRecord{
		Key:       id,
		ID:        id,
		Title:     title,
		GenUiMode: mode,
		Meter: protocol.ContextMeter{
			SessionID:           id,
			ContextWindowTokens: 1_000_000,
		},
	}
}

func (s *Studio) findSessionByID(id string) *SessionRecord {
	for _, sess := range s.sessions {
		if sess.ID == id {
			return sess
		}
	}
	return nil
}

func (s *Studio) findOrCreateSession(id string, mode protocol.GenUiMode) *SessionRecord {
	for i, sess := range s.sessions {
		if sess.ID == id {
			s.activeSessIdx = i
			if mode != "" {
				sess.GenUiMode = mode
			}
			return sess
		}
	}
	if mode == "" {
		mode = protocol.GenUiModeStrict
	}
	sess := newSessionRecord(id, "Session "+id, mode)
	s.sessions = append([]*SessionRecord{sess}, s.sessions...)
	s.activeSessIdx = 0
	return sess
}

func (s *Studio) finishStreamingItem(sess *SessionRecord) {
	if len(sess.Items) == 0 {
		return
	}
	last := sess.Items[len(sess.Items)-1]
	if last.Kind == TimelineMarkdown && !last.Done {
		last.Done = true
	}
}

func (s *Studio) syncSelectedTargetForMode(mode daemon.TransportMode) {
	switch mode {
	case daemon.ModeUDS:
		s.selectedTarget = "local-uds"
	case daemon.ModeHTTP:
		s.selectedTarget = "local-http"
	case daemon.ModeRelay:
		s.selectedTarget = "relay-app"
	}
}

func (s *Studio) setNotice(level Tone, msg string) {
	s.notice = &statusNotice{Level: level, Message: msg}
}

func (s *Studio) setRetryNotice(level Tone, msg, retryLabel string, onRetry func()) {
	s.notice = &statusNotice{
		Level:      level,
		Message:    msg,
		RetryLabel: retryLabel,
		OnRetry:    onRetry,
	}
}

func (s *Studio) clearNotice() {
	s.notice = nil
}

func (s *Studio) statusMessage() string {
	if s.notice == nil {
		return ""
	}
	return s.notice.Message
}

func (s *Studio) ingestApprovalRecords(records []daemon.ApprovalResponse) {
	for _, rec := range records {
		if rec.Challenge == nil {
			continue
		}
		ch := *rec.Challenge
		s.approvalChallenges[ch.ApprovalID] = ch
		if ch.TaskID != "" {
			s.approvalChallenges[ch.TaskID] = ch
		}
		meta := ApprovalMeta{
			ApprovalID: ch.ApprovalID,
			DiffSHA256: ch.DiffSHA256,
			Nonce:      ch.Nonce,
		}
		s.cardState.SetApprovalMeta(ch.ApprovalID, meta)
		if ch.TaskID != "" {
			s.cardState.SetApprovalMeta(ch.TaskID, meta)
		}
		for _, prop := range s.proposals {
			propSHA := protocol.SHA256Hex([]byte(prop.UnifiedDiff))
			if strings.EqualFold(propSHA, ch.DiffSHA256) || prop.ProposalID == ch.ApprovalID || prop.ProposalID == ch.TaskID || prop.Title == ch.Summary {
				s.approvalChallenges[prop.ProposalID] = ch
				s.cardState.SetApprovalMeta(prop.ProposalID, ApprovalMeta{
					ApprovalID: ch.ApprovalID,
					DiffSHA256: ch.DiffSHA256,
					Nonce:      ch.Nonce,
					FullDiff:   prop.UnifiedDiff,
				})
			}
		}
	}
}

func (s *Studio) aggregateRevertRate() float64 {
	if len(s.proposals) == 0 {
		return 0
	}
	var sum float64
	for _, p := range s.proposals {
		sum += p.RevertRate
	}
	return sum / float64(len(s.proposals))
}

func genUiModeToIndex(mode protocol.GenUiMode) int {
	switch mode {
	case protocol.GenUiModeCompact:
		return 1
	case protocol.GenUiModePlain:
		return 2
	default:
		return 0
	}
}

func indexToGenUiMode(idx int) protocol.GenUiMode {
	switch idx {
	case 1:
		return protocol.GenUiModeCompact
	case 2:
		return protocol.GenUiModePlain
	default:
		return protocol.GenUiModeStrict
	}
}

func shortDigest(sha string) string {
	if len(sha) > 12 {
		return sha[:12]
	}
	if sha == "" {
		return "pending-challenge"
	}
	return sha
}

func nextSessionSeqID(prefix string, count int) string {
	return fmt.Sprintf("%s-%d", prefix, count+1)
}
