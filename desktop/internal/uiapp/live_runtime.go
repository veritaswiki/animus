package uiapp

import (
	"context"
	"fmt"
	"log/slog"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/veritaswiki/animus/desktop/internal/daemon"
	"github.com/veritaswiki/animus/desktop/internal/i18n"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

const liveTurnTimeout = 30 * time.Minute

// hasActiveTurn reports whether any session currently has an in-flight turn or active reasoning stream.
func (s *Studio) hasActiveTurn() bool {
	if s.streaming {
		return true
	}
	for _, sess := range s.sessions {
		if sess.Status == "running" {
			return true
		}
		for _, it := range sess.Items {
			if it.Kind == TimelineMarkdown && !it.IsUser && !it.IsSystem && !it.Done {
				return true
			}
			if it.Thinking != nil && it.Thinking.Active {
				return true
			}
		}
	}
	return false
}

// activeTurnItem returns the most recent unfinished assistant TimelineItem in sess, if any.
func (s *Studio) activeTurnItem(sess *SessionRecord) *TimelineItem {
	if sess == nil {
		return nil
	}
	for i := len(sess.Items) - 1; i >= 0; i-- {
		it := sess.Items[i]
		if it.Kind == TimelineMarkdown && !it.IsUser && !it.IsSystem && !it.Done {
			return it
		}
	}
	return nil
}

// sessionActiveElapsed returns the live elapsed duration and phase label for a session if running.
func (s *Studio) sessionActiveElapsed(sess *SessionRecord, loc i18n.Locale) (time.Duration, string, Tone, bool) {
	if sess == nil {
		return 0, "", ToneAccent, false
	}
	if it := s.activeTurnItem(sess); it != nil {
		elapsed := time.Duration(0)
		if !it.StartedAt.IsZero() {
			elapsed = time.Since(it.StartedAt)
		}
		phase := strings.TrimSpace(it.PhaseLabel)
		tone := ToneAccent
		if sess.Status == "awaiting_approval" || s.hasPendingApprovalForSession(sess) {
			tone = ToneWarning
			if phase == "" {
				phase = i18n.T(loc, "canvas.phase_approval")
			}
		} else if phase == "" {
			phase = i18n.T(loc, "topbar.streaming")
		}
		return elapsed, phase, tone, true
	}
	if sess == s.activeSession() && s.streaming {
		return 0, i18n.T(loc, "topbar.streaming"), ToneAccent, true
	}
	return 0, "", ToneAccent, false
}

// isRemoteMeshTargetSelected returns true ONLY when the user explicitly selected a non-local Mesh host.
func (s *Studio) isRemoteMeshTargetSelected() bool {
	if s.selectedMeshHostID == "" || strings.EqualFold(s.selectedMeshHostID, "local") {
		return false
	}
	if s.meshLocalHostID == "" {
		return false
	}
	return s.selectedMeshHostID != s.meshLocalHostID
}

// sanitizeForLiveDaemon purges offline showcase fixtures the first time Studio connects to a real daemon
// so live mode never displays synthetic Workspace Bootstrap, dag-release-01, sparkline, 148k tokens, or evo-stop-001.
func (s *Studio) sanitizeForLiveDaemon() {
	if s.liveSanitized {
		return
	}
	s.liveSanitized = true
	loc := s.activeLocale()

	// 1. Remove offline fake proposal evo-stop-001; live approvals come strictly from GET /api/v1/approvals & SSE.
	keptProposals := make([]protocol.EvolutionProposal, 0, len(s.proposals))
	for _, p := range s.proposals {
		if p.ProposalID == "evo-stop-001" {
			s.cardState.SetApprovalVerdict(p.ProposalID, "")
			continue
		}
		keptProposals = append(keptProposals, p)
	}
	s.proposals = keptProposals
	s.selectedProposal = 0

	// 2. Remove offline showcase self-improve runs.
	if len(s.selfImproveRuns) == 1 && s.selfImproveRuns[0].RunID == "selfpr-001" {
		s.selfImproveRuns = nil
		s.selectedSelfPrIdx = 0
	}

	// 3. Replace offline fake sess-welcome showcase with a clean empty session (Welcome Stage, Plain mode, zero meter).
	if len(s.sessions) == 1 && s.sessions[0].ID == "sess-welcome" {
		clean := newCleanLiveSession(loc, s.meshLocalHostID, s.selectedMeshProvider)
		s.sessions = []*SessionRecord{clean}
		s.activeSessIdx = 0
	}
}

func newCleanLiveSession(loc i18n.Locale, hostLabel string, provider protocol.AcpProviderKind) *SessionRecord {
	id := fmt.Sprintf("local-%d", time.Now().UnixNano())
	sess := newSessionRecord(id, i18n.T(loc, "rail.session_default"), protocol.GenUiModePlain)
	sess.HostLabel = hostLabel
	sess.Provider = provider
	sess.Synced = false
	sess.Items = nil
	sess.Meter = protocol.ContextMeter{
		SessionID:           id,
		ContextWindowTokens: 1_000_000,
	}
	return sess
}

// hydrateConnectedSessions purges offline showcase fixtures and hydrates real daemon sessions from GET /api/v1/sessions.
func (s *Studio) hydrateConnectedSessions(ctx context.Context) {
	s.RunOnUI(func() {
		s.sanitizeForLiveDaemon()
	})

	reqCtx, cancel := context.WithTimeout(ctx, 5*time.Second)
	defer cancel()
	list, err := s.client.ListSessions(reqCtx)
	if err != nil {
		return
	}

	s.RunOnUI(func() {
		loc := s.activeLocale()
		// Preserve current active turn if the user already started sending a message while connecting.
		if s.hasActiveTurn() {
			return
		}
		var withHistory []*SessionRecord
		var firstEmpty *SessionRecord
		for _, si := range list {
			if si.SessionID == "" {
				continue
			}
			rec := sessionRecordFromDaemon(si, loc, s.meshLocalHostID)
			if len(rec.Items) > 0 {
				withHistory = append(withHistory, rec)
			} else if firstEmpty == nil {
				firstEmpty = rec
			}
		}

		switch {
		case len(withHistory) > 0:
			s.sessions = withHistory
			s.activeSessIdx = 0
		case firstEmpty != nil:
			firstEmpty.Title = i18n.T(loc, "rail.session_default")
			firstEmpty.AutoTitled = false
			s.sessions = []*SessionRecord{firstEmpty}
			s.activeSessIdx = 0
		default:
			if len(s.sessions) == 0 || (len(s.sessions) == 1 && s.sessions[0].ID == "sess-welcome") {
				s.sessions = []*SessionRecord{newCleanLiveSession(loc, s.meshLocalHostID, s.selectedMeshProvider)}
				s.activeSessIdx = 0
			}
		}
	})
}

func sessionRecordFromDaemon(si daemon.SessionInfo, loc i18n.Locale, defaultHost string) *SessionRecord {
	mode := si.GenUiMode
	if mode == "" {
		mode = protocol.GenUiModePlain
	}
	title := strings.TrimSpace(si.Title)
	autoTitled := title != ""
	items := make([]*TimelineItem, 0, len(si.Messages))
	for idx, m := range si.Messages {
		isUser := strings.EqualFold(m.Role, "user")
		isSys := strings.EqualFold(m.Role, "system")
		author := "Animus"
		if isUser {
			author = "You"
		} else if isSys {
			author = i18n.T(loc, "canvas.author_system")
		} else if si.Provider != "" {
			author = si.Provider.DisplayLabel()
		}
		ts := formatShortTime(m.Timestamp)
		items = append(items, &TimelineItem{
			ID:          fmt.Sprintf("hist-%s-%d", si.SessionID, idx),
			Kind:        TimelineMarkdown,
			TurnID:      fmt.Sprintf("%s:turn-%d", si.SessionID, m.Turn),
			Author:      author,
			IsUser:      isUser,
			IsSystem:    isSys,
			Timestamp:   ts,
			Markdown:    m.Text,
			Done:        true,
			ArtifactRef: m.ArtifactRef,
		})
		if !autoTitled && isUser && strings.TrimSpace(m.Text) != "" {
			title = autoTitleFromPrompt(m.Text)
			autoTitled = true
		}
	}
	if title == "" {
		shortID := si.SessionID
		if len(shortID) > 12 {
			shortID = shortID[:12]
		}
		title = i18n.T(loc, "rail.session_default")
		if len(items) > 0 {
			title = shortID
		}
	}
	meter := protocol.ContextMeter{
		SessionID:           si.SessionID,
		Turn:                si.Turn,
		ContextWindowTokens: 1_000_000,
	}
	if si.Meter != nil {
		meter = *si.Meter
		if meter.ContextWindowTokens == 0 {
			meter.ContextWindowTokens = 1_000_000
		}
	}
	updatedAt := formatShortTime(si.UpdatedAt)
	if updatedAt == "" {
		updatedAt = time.Now().Format("15:04")
	}
	status := "idle"
	if len(items) > 0 {
		status = "completed"
	}
	return &SessionRecord{
		Key:        si.SessionID,
		ID:         si.SessionID,
		Synced:     true,
		Title:      title,
		AutoTitled: autoTitled,
		HostLabel:  defaultHost,
		Provider:   si.Provider,
		Cwd:        si.Cwd,
		Branch:     "main",
		UpdatedAt:  updatedAt,
		Status:     status,
		GenUiMode:  mode,
		Meter:      meter,
		Items:      items,
	}
}

func formatShortTime(raw string) string {
	raw = strings.TrimSpace(raw)
	if raw == "" {
		return ""
	}
	for _, layout := range []string{time.RFC3339Nano, time.RFC3339} {
		if parsed, err := time.Parse(layout, raw); err == nil {
			return parsed.Local().Format("15:04")
		}
	}
	if len(raw) >= 5 {
		return raw[:5]
	}
	return raw
}

// autoTitleFromPrompt creates a crisp <=28-rune session title from the user's first prompt.
func autoTitleFromPrompt(prompt string) string {
	fields := strings.Fields(strings.TrimSpace(prompt))
	clean := strings.Join(fields, " ")
	if clean == "" {
		return ""
	}
	if utf8.RuneCountInString(clean) <= 28 {
		return clean
	}
	runes := []rune(clean)
	return string(runes[:28]) + "…"
}

func (s *Studio) maybeAutoTitleSession(sess *SessionRecord, prompt string) {
	if sess == nil || sess.AutoTitled {
		return
	}
	if title := autoTitleFromPrompt(prompt); title != "" {
		sess.Title = title
		sess.AutoTitled = true
	}
}

// sendLocalPromptTurn executes a live local daemon session turn with 0ms UI feedback,
// automatic backend session creation sync, 30-minute timeout, live 200ms stopwatch, and fallback reply sync.
func (s *Studio) sendLocalPromptTurn(sess *SessionRecord, text string) {
	loc := s.activeLocale()
	nowLabel := time.Now().Format("15:04")
	provider := s.selectedMeshProvider
	if provider == "" {
		provider = sess.Provider
	}
	if provider == "" {
		provider = protocol.AcpProviderAntigravity
	}
	sess.Provider = provider

	author := provider.DisplayLabel()
	if author == "" {
		author = i18n.T(loc, "canvas.author_assistant")
	}

	assistantItem := &TimelineItem{
		ID:          fmt.Sprintf("asst-%d", time.Now().UnixNano()),
		Kind:        TimelineMarkdown,
		Author:      author,
		Timestamp:   nowLabel,
		Done:        false,
		StartedAt:   time.Now(),
		PhaseLabel:  i18n.T(loc, "canvas.phase_connecting", author),
		RetryPrompt: text,
	}
	sess.Items = append(sess.Items, assistantItem)
	s.streaming = true
	sess.Status = "running"

	sessID := sess.ID
	synced := sess.Synced
	mode := sess.GenUiMode
	cwd := sess.Cwd
	if cwd == "" && s.workspaceChanges != nil {
		cwd = s.workspaceChanges.Cwd
	}

	s.ensureLiveTicker()

	turnCtx, turnCancel := context.WithTimeout(s.appCtx, liveTurnTimeout)
	turnGen := s.setActiveTurnCancel(sessID, turnCancel)

	s.asyncWg.Add(1)
	go func() {
		defer s.asyncWg.Done()
		defer func() {
			turnCancel()
			s.clearActiveTurnCancel(turnGen)
		}()

		// Step 1: Synchronize unsynced local session with daemon so SSE events land on exact sess.ID.
		if !synced {
			created, cErr := s.client.CreateSessionWithOptions(turnCtx, mode, provider, cwd)
			if cErr == nil && created != nil && created.SessionID != "" {
				sessID = created.SessionID
				s.setActiveTurnSessionID(turnGen, sessID)
				s.RunOnUI(func() {
					sess.ID = created.SessionID
					sess.Meter.SessionID = created.SessionID
					sess.Synced = true
					if created.Cwd != "" {
						sess.Cwd = created.Cwd
					}
				})
			} else if cErr != nil && !isHTTPNotFound(cErr) {
				if turnCtx.Err() == context.Canceled {
					return
				}
				s.RunOnUI(func() {
					s.finishTurnWithError(sess, assistantItem, cErr.Error())
				})
				return
			}
		}

		// Step 2: Move phase from Connecting -> Waiting if SSE hasn't already advanced it.
		s.RunOnUI(func() {
			if !assistantItem.Done && strings.TrimSpace(assistantItem.Markdown) == "" &&
				assistantItem.Thinking == nil && len(assistantItem.ToolGroups) == 0 &&
				sess.Status != "awaiting_approval" {
				assistantItem.PhaseLabel = i18n.T(s.activeLocale(), "canvas.phase_waiting", author)
			}
		})

		// Step 3: Submit prompt over long-timeout transport.
		resp, err := s.client.SendPromptWithOptions(turnCtx, sessID, text, mode, provider)
		if turnCtx.Err() == context.Canceled {
			return
		}

		s.RunOnUI(func() {
			if err != nil {
				s.finishTurnWithError(sess, assistantItem, err.Error())
				return
			}
			if resp != nil {
				if strings.TrimSpace(assistantItem.Markdown) == "" {
					if fallback := resp.AssistantReply(); fallback != "" {
						assistantItem.Markdown = fallback
					}
				}
				if resp.Session != nil && resp.Session.Meter != nil {
					sess.Meter = *resp.Session.Meter
				}
			}
			assistantItem.Done = true
			assistantItem.EndedAt = time.Now()
			assistantItem.PhaseLabel = ""
			if assistantItem.Thinking != nil && assistantItem.Thinking.Active {
				assistantItem.Thinking.Active = false
				if assistantItem.Thinking.DurationMs == 0 {
					assistantItem.Thinking.DurationMs = uint64(time.Since(assistantItem.StartedAt).Milliseconds())
				}
			}
			sess.Status = "completed"
			sess.UpdatedAt = time.Now().Format("15:04")
			s.streaming = false
			s.maybeStopLiveTicker()
		})

		s.refreshWorkspaceChangesAsync(s.appCtx)
	}()
}

func (s *Studio) finishTurnWithError(sess *SessionRecord, item *TimelineItem, errMsg string) {
	item.Done = true
	item.EndedAt = time.Now()
	item.PhaseLabel = ""
	item.ErrorMessage = errMsg
	if item.Thinking != nil && item.Thinking.Active {
		item.Thinking.Active = false
	}
	sess.Status = "error"
	s.streaming = false
	s.setNotice(ToneDanger, i18n.T(s.activeLocale(), "notice.prompt_failed", errMsg))
	s.maybeStopLiveTicker()
}

// stopActiveTurn cancels the in-flight HTTP turn immediately, updates UI state, and invokes backend /cancel.
func (s *Studio) stopActiveTurn() {
	sess := s.activeSession()
	sessID := sess.ID

	s.turnMu.Lock()
	cancel := s.turnCancel
	if s.activeTurnSessionID != "" {
		sessID = s.activeTurnSessionID
	}
	s.turnCancel = nil
	s.activeTurnSessionID = ""
	s.turnMu.Unlock()

	if cancel != nil {
		cancel()
	}

	if item := s.activeTurnItem(sess); item != nil {
		item.Done = true
		item.Interrupted = true
		item.EndedAt = time.Now()
		item.PhaseLabel = ""
		if item.Thinking != nil && item.Thinking.Active {
			item.Thinking.Active = false
			if item.Thinking.DurationMs == 0 && !item.StartedAt.IsZero() {
				item.Thinking.DurationMs = uint64(time.Since(item.StartedAt).Milliseconds())
			}
		}
	} else {
		s.finishStreamingItem(sess)
	}
	s.streaming = false
	if sess.Status == "running" || sess.Status == "awaiting_approval" {
		sess.Status = "completed"
	}
	s.setNotice(ToneWarning, i18n.T(s.activeLocale(), "notice.stream_interrupted"))
	s.maybeStopLiveTicker()

	if s.client.Mode() == daemon.ModeOffline || strings.TrimSpace(sessID) == "" {
		return
	}

	remote := s.isRemoteMeshTargetSelected()
	hostID := s.selectedMeshHostID
	provider := s.selectedMeshProvider
	agentID := s.selectedMeshAgentID

	s.runAsync(5*time.Second, func(ctx context.Context) {
		if remote && hostID != "" {
			ctrlReq := &daemon.MeshSessionControlRequest{
				TargetProvider: protocol.Ptr(provider),
			}
			if agentID != "" {
				ctrlReq.TargetAgentID = protocol.Ptr(agentID)
			}
			if _, err := s.client.ControlMeshSession(ctx, hostID, sessID, protocol.MeshActionInterrupt, ctrlReq); err != nil {
				slog.Warn("remote mesh interrupt failed", "host", hostID, "session", sessID, "err", err)
			}
			return
		}
		if err := s.client.CancelSession(ctx, sessID); err != nil {
			slog.Warn("cancel session failed", "session", sessID, "err", err)
		}
	})
}

func (s *Studio) setActiveTurnCancel(sessionID string, cancel context.CancelFunc) uint64 {
	s.turnMu.Lock()
	prev := s.turnCancel
	s.turnGen++
	gen := s.turnGen
	s.turnCancel = cancel
	s.activeTurnSessionID = sessionID
	s.turnMu.Unlock()
	if prev != nil {
		prev()
	}
	return gen
}

func (s *Studio) setActiveTurnSessionID(gen uint64, sessionID string) {
	s.turnMu.Lock()
	if s.turnGen == gen {
		s.activeTurnSessionID = sessionID
	}
	s.turnMu.Unlock()
}

func (s *Studio) clearActiveTurnCancel(gen uint64) {
	s.turnMu.Lock()
	if s.turnGen == gen {
		s.turnCancel = nil
		s.activeTurnSessionID = ""
	}
	s.turnMu.Unlock()
}

func (s *Studio) cancelActiveTurnRequest() {
	s.turnMu.Lock()
	cancel := s.turnCancel
	s.turnCancel = nil
	s.activeTurnSessionID = ""
	s.turnMu.Unlock()
	if cancel != nil {
		cancel()
	}
}

// ensureLiveTicker starts a single bounded 200ms UI repaint ticker (plus 2s approval polling)
// strictly while at least one turn is active; shuts down immediately when idle or closed.
func (s *Studio) ensureLiveTicker() {
	if s.closed.Load() {
		return
	}
	s.tickerMu.Lock()
	if s.tickerCancel != nil {
		s.tickerMu.Unlock()
		return
	}
	tickCtx, cancel := context.WithCancel(s.appCtx)
	s.tickerCancel = cancel
	s.tickerMu.Unlock()

	s.asyncWg.Add(1)
	go func() {
		defer s.asyncWg.Done()
		defer func() {
			s.tickerMu.Lock()
			if s.tickerCancel != nil {
				s.tickerCancel = nil
			}
			s.tickerMu.Unlock()
			cancel()
		}()

		ticker := time.NewTicker(200 * time.Millisecond)
		defer ticker.Stop()
		ticks := 0
		for {
			select {
			case <-tickCtx.Done():
				return
			case <-ticker.C:
				ticks++
				stillActive := false
				if !s.RunOnUISync(tickCtx, func() {
					s.tickSeq++
					stillActive = s.hasActiveTurn()
				}) {
					return
				}
				if !stillActive {
					return
				}
				if ticks%10 == 0 && s.client.Mode() != daemon.ModeOffline {
					s.syncPendingApprovals(tickCtx)
				}
			}
		}
	}()
}

func (s *Studio) maybeStopLiveTicker() {
	if !s.hasActiveTurn() {
		s.stopLiveTicker()
	}
}

func (s *Studio) stopLiveTicker() {
	s.tickerMu.Lock()
	cancel := s.tickerCancel
	s.tickerCancel = nil
	s.tickerMu.Unlock()
	if cancel != nil {
		cancel()
	}
}
