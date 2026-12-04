package uiapp

import (
	"context"
	"fmt"
	"log/slog"
	"strings"
	"time"

	"github.com/veritaswiki/animus/desktop/internal/daemon"
	"github.com/veritaswiki/animus/desktop/internal/i18n"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

// StartBackgroundConnect probes the channel-isolated daemon (0600 UDS -> localhost HTTP)
// and begins streaming SSE events into the GPU UI with exponential backoff reconnect.
func (s *Studio) StartBackgroundConnect() {
	s.startSSELoop(true)
}

func (s *Studio) startSSELoop(autoDiscover bool) {
	if s.closed.Load() {
		return
	}
	s.cancelSSE()

	sseCtx, cancel := context.WithCancel(s.appCtx)
	s.sseMu.Lock()
	s.sseCancel = cancel
	s.sseMu.Unlock()

	baseBackoff := s.sseBackoffBase
	if baseBackoff <= 0 {
		baseBackoff = 1 * time.Second
	}
	maxBackoff := s.sseBackoffMax
	if maxBackoff < baseBackoff {
		maxBackoff = 30 * time.Second
	}

	s.asyncWg.Add(1)
	go func() {
		defer s.asyncWg.Done()
		backoff := baseBackoff
		connectedOnce := false

		for {
			if sseCtx.Err() != nil {
				return
			}

			probeCtx, probeCancel := context.WithTimeout(sseCtx, 3*time.Second)
			var (
				mode   daemon.TransportMode
				health *daemon.HealthResponse
				err    error
			)
			if autoDiscover {
				mode, health, err = s.client.AutoDiscover(probeCtx)
			} else {
				health, err = s.client.Health(probeCtx)
				if err == nil {
					mode = s.client.Mode()
				}
			}
			probeCancel()

			if sseCtx.Err() != nil {
				return
			}

			if err != nil || mode == daemon.ModeOffline {
				s.RunOnUI(func() {
					loc := s.activeLocale()
					if connectedOnce {
						s.reconnecting = true
						s.connBanner = i18n.T(loc, "notice.conn_disconnected_retry", backoff.Round(time.Millisecond))
					} else {
						s.reconnecting = false
						s.connBanner = i18n.T(loc, "notice.conn_unreachable", string(s.spec.Channel))
					}
				})
				if !connectedOnce && autoDiscover {
					return
				}
				if !sleepContext(sseCtx, backoff) {
					return
				}
				backoff = min(backoff*2, maxBackoff)
				continue
			}

			connectedOnce = true
			backoff = baseBackoff
			s.RunOnUI(func() {
				loc := s.activeLocale()
				s.reconnecting = false
				s.syncSelectedTargetForMode(mode)
				ver := ""
				if health != nil {
					ver = health.Version
				}
				s.connBanner = i18n.T(loc, "notice.conn_connected", strings.ToUpper(string(mode)), string(s.spec.Channel), ver)
			})

			s.syncConnectedDaemonMetadata(sseCtx)

			subErr := s.client.SubscribeEvents(sseCtx, func(ev protocol.DaemonStreamEvent) {
				s.RunOnUI(func() {
					s.ApplyStreamEvent(ev)
				})
			})
			if sseCtx.Err() != nil {
				return
			}

			slog.Warn("daemon SSE stream disconnected; scheduling reconnect", "err", subErr, "backoff", backoff)
			if autoDiscover {
				s.client.SetOffline()
			}
			s.RunOnUI(func() {
				loc := s.activeLocale()
				s.reconnecting = true
				s.streaming = false
				msg := i18n.T(loc, "notice.conn_stream_lost", backoff.Round(time.Millisecond))
				s.connBanner = msg
				s.setRetryNotice(ToneWarning, msg, i18n.T(loc, "notice.reconnect_now"), s.StartBackgroundConnect)
			})
			if !sleepContext(sseCtx, backoff) {
				return
			}
			backoff = min(backoff*2, maxBackoff)
		}
	}()
}

func (s *Studio) syncConnectedDaemonMetadata(ctx context.Context) {
	if prefs, err := s.client.GetPreferences(ctx); err == nil && prefs != nil {
		s.RunOnUI(func() {
			s.applyPreferencesState(*prefs)
		})
	}
	if hosts, err := s.client.ListMeshHosts(ctx); err == nil && hosts != nil {
		s.RunOnUI(func() {
			s.meshConnected = true
			s.applyMeshHostsResponse(hosts)
		})
	}
	// Purge offline showcase fixtures and hydrate real daemon sessions before syncing approvals.
	s.hydrateConnectedSessions(ctx)
	s.syncPendingApprovals(ctx)

	if card, err := s.client.FetchAgentCard(ctx, ""); err == nil && card != nil {
		s.RunOnUI(func() {
			s.activeAgentCard = card
		})
	}
	if ops, err := s.client.OpsStatus(ctx); err == nil && ops != nil {
		s.RunOnUI(func() {
			s.opsStatus = ops
		})
	}
	if frame, err := s.client.GetMemoryFrame(ctx, 0, ""); err == nil && frame != nil {
		s.RunOnUI(func() {
			s.memoryFrame = frame
		})
	}
	if graph, err := s.client.GetMemoryGraph(ctx); err == nil && graph != nil {
		s.RunOnUI(func() {
			s.memoryGraph = graph
		})
	}
	if runs, err := s.client.ListSelfImproveRuns(ctx); err == nil && runs != nil {
		s.RunOnUI(func() {
			s.selfImproveRuns = runs.Runs
		})
	}
	if topo, err := s.client.GetNoemaTopology(ctx); err == nil && topo != nil {
		s.RunOnUI(func() {
			s.noemaLive = true
			s.applyNoemaTopology(topo)
		})
	}
	s.refreshWorkspaceChangesAsync(ctx)
}

func (s *Studio) syncPendingApprovals(ctx context.Context) {
	reqCtx, cancel := context.WithTimeout(ctx, 4*time.Second)
	defer cancel()
	records, err := s.client.ListApprovals(reqCtx)
	if err != nil {
		return
	}
	s.RunOnUI(func() {
		s.ingestApprovalRecords(records)
	})
}

func sleepContext(ctx context.Context, d time.Duration) bool {
	timer := time.NewTimer(d)
	defer timer.Stop()
	select {
	case <-ctx.Done():
		return false
	case <-timer.C:
		return true
	}
}

func (s *Studio) ensureActiveAssistantTurn(sess *SessionRecord, turnID string, turn uint32, nowLabel string) *TimelineItem {
	if turnID == "" && turn > 0 {
		turnID = fmt.Sprintf("%s:turn-%d", sess.ID, turn)
	}
	// Approval tool-group events carry synthetic ":approval" turn IDs — attach them onto the active turn.
	if strings.HasSuffix(turnID, ":approval") {
		if active := s.activeTurnItem(sess); active != nil {
			return active
		}
	}
	if turnID != "" {
		for i := len(sess.Items) - 1; i >= 0; i-- {
			it := sess.Items[i]
			if it.Kind == TimelineMarkdown && !it.IsUser && !it.IsSystem && it.TurnID == turnID {
				return it
			}
		}
	}
	if len(sess.Items) > 0 {
		last := sess.Items[len(sess.Items)-1]
		if last.Kind == TimelineMarkdown && !last.IsUser && !last.IsSystem && !last.Done {
			if last.TurnID == "" && turnID != "" && !strings.HasSuffix(turnID, ":approval") {
				last.TurnID = turnID
			}
			return last
		}
	}
	id := fmt.Sprintf("turn-%d-%d", turn, len(sess.Items))
	if turnID != "" {
		id = "turn-" + turnID + "-" + fmt.Sprintf("%d", len(sess.Items))
	}
	item := &TimelineItem{
		ID:        id,
		Kind:      TimelineMarkdown,
		TurnID:    turnID,
		Author:    "Animus",
		Timestamp: nowLabel,
		Done:      false,
		StartedAt: time.Now(),
	}
	sess.Items = append(sess.Items, item)
	return item
}

func upsertToolGroup(item *TimelineItem, incoming ToolActivityGroupState) {
	for i := range item.ToolGroups {
		if item.ToolGroups[i].GroupID == incoming.GroupID {
			prevOverride := item.ToolGroups[i].UserOverride
			cp := incoming
			cp.UserOverride = prevOverride
			item.ToolGroups[i] = &cp
			return
		}
	}
	cp := incoming
	item.ToolGroups = append(item.ToolGroups, &cp)
}

// ApplyStreamEvent reduces one decoded protocol.DaemonStreamEvent into Studio state.
// Must be called on the UI thread (or inside win.Update / unit tests).
func (s *Studio) ApplyStreamEvent(ev protocol.DaemonStreamEvent) {
	sess := s.activeSession()
	if ev.SessionID != "" {
		if found := s.findSessionByID(ev.SessionID); found != nil {
			sess = found
		}
	}
	loc := s.activeLocale()
	nowLabel := time.Now().Format("15:04")

	switch ev.Event {
	case protocol.EventSessionStarted:
		if ev.SessionID != "" {
			sess = s.findOrCreateSession(ev.SessionID, ev.GenUiMode)
		}
		sess.UpdatedAt = nowLabel
		s.setNotice(ToneInfo, i18n.T(loc, "notice.session_started", ev.SessionID))

	case protocol.EventThinkingDelta:
		s.streaming = true
		sess.Status = "running"
		sess.UpdatedAt = nowLabel
		item := s.ensureActiveAssistantTurn(sess, ev.TurnID, ev.Turn, nowLabel)
		if item.Thinking == nil {
			item.Thinking = &ThinkingBlock{TurnID: ev.TurnID}
		}
		item.Thinking.Active = true
		item.Thinking.FullText += ev.Delta
		item.Thinking.FullTextLen = len(item.Thinking.FullText)
		if ev.PhaseLabel != nil && strings.TrimSpace(*ev.PhaseLabel) != "" {
			item.Thinking.PhaseLabel = strings.TrimSpace(*ev.PhaseLabel)
			item.PhaseLabel = item.Thinking.PhaseLabel
		} else {
			item.PhaseLabel = i18n.T(loc, "canvas.phase_thinking")
		}
		if ev.ElapsedMs != nil {
			item.Thinking.ElapsedMs = *ev.ElapsedMs
		}
		s.ensureLiveTicker()

	case protocol.EventThinkingSummary:
		sess.UpdatedAt = nowLabel
		item := s.ensureActiveAssistantTurn(sess, ev.TurnID, ev.Turn, nowLabel)
		if item.Thinking == nil {
			item.Thinking = &ThinkingBlock{TurnID: ev.TurnID}
		}
		item.Thinking.Active = false
		if ev.Summary != nil {
			item.Thinking.Summary = strings.TrimSpace(*ev.Summary)
		}
		if ev.DurationMs != nil {
			item.Thinking.DurationMs = *ev.DurationMs
			item.Thinking.ElapsedMs = *ev.DurationMs
		}
		if ev.FullTextLen != nil {
			item.Thinking.FullTextLen = *ev.FullTextLen
		}
		if s.prefs.ThinkingDisplay == protocol.ThinkingDisplayAutoCollapse {
			item.Thinking.UserOverride = nil
		}

	case protocol.EventToolActivityGroup:
		sess.UpdatedAt = nowLabel
		item := s.ensureActiveAssistantTurn(sess, ev.TurnID, ev.Turn, nowLabel)
		grpID := ev.GroupID
		if grpID == "" {
			grpID = fmt.Sprintf("grp-%s-%d", item.TurnID, len(item.ToolGroups)+1)
		}
		completed := uint32(0)
		if ev.CompletedCount != nil {
			completed = *ev.CompletedCount
		}
		total := uint32(len(ev.Steps))
		if ev.TotalCount != nil {
			total = *ev.TotalCount
		}
		dur := uint64(0)
		if ev.DurationMs != nil {
			dur = *ev.DurationMs
		}
		grp := ToolActivityGroupState{
			GroupID:        grpID,
			TurnID:         ev.TurnID,
			Status:         ev.Status,
			SemanticLabel:  ev.SemanticLabel,
			CompletedCount: completed,
			TotalCount:     total,
			DurationMs:     dur,
			Steps:          append([]protocol.ToolActivityStep(nil), ev.Steps...),
		}
		upsertToolGroup(item, grp)
		if grp.Status == "awaiting_approval" {
			sess.Status = "awaiting_approval"
			item.PhaseLabel = i18n.T(loc, "canvas.phase_approval")
			if s.client.Mode() != daemon.ModeOffline {
				s.runAsync(4*time.Second, s.syncPendingApprovals)
			}
			s.ensureLiveTicker()
		} else if grp.Status == "failed" {
			sess.Status = "error"
		} else if grp.Status == "running" {
			sess.Status = "running"
			if len(grp.Steps) > 0 {
				item.PhaseLabel = i18n.T(loc, "canvas.phase_tool", grp.Steps[len(grp.Steps)-1].Title)
			}
			s.ensureLiveTicker()
		}

	case protocol.EventToolCallStarted:
		// Route legacy tool_call_started cleanly into a structured ToolActivityGroup (no notice spam).
		sess.UpdatedAt = nowLabel
		item := s.ensureActiveAssistantTurn(sess, ev.TurnID, ev.Turn, nowLabel)
		grpID := fmt.Sprintf("tools-turn-%d", ev.Turn)
		var grp *ToolActivityGroupState
		for _, existing := range item.ToolGroups {
			if existing.GroupID == grpID {
				grp = existing
				break
			}
		}
		if grp == nil {
			grp = &ToolActivityGroupState{GroupID: grpID, TurnID: item.TurnID, Status: "running"}
			item.ToolGroups = append(item.ToolGroups, grp)
		}
		stepID := ev.ToolCallID
		if stepID == "" {
			stepID = fmt.Sprintf("step-%d", len(grp.Steps)+1)
		}
		title := ev.ToolName
		if title == "" {
			title = stepID
		}
		grp.Steps = append(grp.Steps, protocol.ToolActivityStep{
			StepID:   stepID,
			Category: inferToolCategory(ev.ToolName),
			Title:    title,
			Status:   "running",
		})
		grp.TotalCount = uint32(len(grp.Steps))
		grp.Status = "running"
		item.PhaseLabel = i18n.T(loc, "canvas.phase_tool", title)
		s.ensureLiveTicker()

	case protocol.EventToolCallCompleted:
		sess.UpdatedAt = nowLabel
		item := s.ensureActiveAssistantTurn(sess, ev.TurnID, ev.Turn, nowLabel)
		grpID := fmt.Sprintf("tools-turn-%d", ev.Turn)
		var grp *ToolActivityGroupState
		for _, existing := range item.ToolGroups {
			if existing.GroupID == grpID {
				grp = existing
				break
			}
		}
		if grp == nil {
			grp = &ToolActivityGroupState{GroupID: grpID, TurnID: item.TurnID}
			item.ToolGroups = append(item.ToolGroups, grp)
		}
		stepStatus := "completed"
		if !ev.OK {
			stepStatus = "failed"
		}
		matched := false
		for i := range grp.Steps {
			if grp.Steps[i].StepID == ev.ToolCallID {
				grp.Steps[i].Status = stepStatus
				if ev.Summary != nil && *ev.Summary != "" {
					grp.Steps[i].Title = *ev.Summary
				}
				matched = true
				break
			}
		}
		if !matched {
			title := ev.ToolCallID
			if ev.Summary != nil && *ev.Summary != "" {
				title = *ev.Summary
			}
			grp.Steps = append(grp.Steps, protocol.ToolActivityStep{
				StepID:   ev.ToolCallID,
				Category: "exec",
				Title:    title,
				Status:   stepStatus,
			})
		}
		var doneCount uint32
		anyFailed := false
		for _, st := range grp.Steps {
			if st.Status == "completed" || st.Status == "failed" {
				doneCount++
			}
			if st.Status == "failed" {
				anyFailed = true
			}
		}
		grp.CompletedCount = doneCount
		grp.TotalCount = uint32(len(grp.Steps))
		if anyFailed {
			grp.Status = "failed"
		} else if doneCount >= grp.TotalCount {
			grp.Status = "completed"
		}

	case protocol.EventTextDelta:
		s.streaming = true
		sess.Status = "running"
		sess.UpdatedAt = nowLabel
		item := s.ensureActiveAssistantTurn(sess, ev.TurnID, ev.Turn, nowLabel)
		if item.Thinking != nil && item.Thinking.Active {
			item.Thinking.Active = false
			if item.Thinking.DurationMs == 0 {
				item.Thinking.DurationMs = item.Thinking.ElapsedMs
			}
		}
		item.PhaseLabel = i18n.T(loc, "canvas.phase_generating")
		item.Markdown += ev.Delta
		s.ensureLiveTicker()

	case protocol.EventGenUiCard:
		s.finishStreamingItem(sess)
		s.streaming = false
		sess.UpdatedAt = nowLabel
		if ev.Card != nil {
			id := fmt.Sprintf("card-%d-%d", ev.Turn, len(sess.Items))
			if ev.ArtifactRef != nil && ev.ArtifactRef.UiArtifactID != "" {
				id = ev.ArtifactRef.UiArtifactID
			}
			sess.Items = append(sess.Items, &TimelineItem{
				ID:          id,
				Kind:        TimelineCard,
				Author:      "Animus",
				Timestamp:   nowLabel,
				ArtifactRef: ev.ArtifactRef,
				Card:        ev.Card,
				Done:        true,
			})
		}

	case protocol.EventGenUiWidget:
		s.finishStreamingItem(sess)
		s.streaming = false
		sess.UpdatedAt = nowLabel
		if ev.Widget != nil {
			artID := fmt.Sprintf("w-%d-%d", ev.Turn, len(sess.Items))
			if ev.ArtifactRef != nil && ev.ArtifactRef.UiArtifactID != "" {
				artID = ev.ArtifactRef.UiArtifactID
			}
			entry, err := s.widgetHost.Spawn(artID, *ev.Widget, s.handleWidgetAction)
			if err != nil {
				s.setNotice(ToneDanger, i18n.T(loc, "notice.widget_blocked", err.Error()))
				return
			}
			sess.Items = append(sess.Items, &TimelineItem{
				ID:          artID,
				Kind:        TimelineWidget,
				Author:      "Animus",
				Timestamp:   nowLabel,
				ArtifactRef: ev.ArtifactRef,
				WidgetEntry: entry,
				Done:        true,
			})
		}

	case protocol.EventContextMeterUpdated:
		if ev.Meter != nil {
			target := sess
			if ev.Meter.SessionID != "" {
				if found := s.findSessionByID(ev.Meter.SessionID); found != nil {
					target = found
				}
			}
			target.Meter = *ev.Meter
		}

	case protocol.EventApprovalRequested:
		if ev.Proposal != nil {
			prop := *ev.Proposal
			s.proposals = append([]protocol.EvolutionProposal{prop}, s.proposals...)
			s.selectedProposal = 0
			sess.Status = "awaiting_approval"
			if active := s.activeTurnItem(sess); active != nil {
				active.PhaseLabel = i18n.T(loc, "canvas.phase_approval")
			}
			s.cardState.SetApprovalMeta(prop.ProposalID, ApprovalMeta{
				ApprovalID: prop.ProposalID,
				FullDiff:   prop.UnifiedDiff,
			})
			s.setNotice(ToneWarning, i18n.T(loc, "notice.approval_requested", prop.Title))
			if s.client.Mode() != daemon.ModeOffline {
				s.runAsync(4*time.Second, s.syncPendingApprovals)
			}
		}

	case protocol.EventUnitReworkIssued:
		if ev.Ticket != nil {
			lvl := ToneWarning
			if ev.Ticket.IsCircuitBroken() {
				lvl = ToneDanger
			}
			s.setNotice(lvl, i18n.T(loc, "notice.rework_issued",
				ev.Ticket.UnitID, ev.Ticket.FailedGate, ev.Ticket.Round, protocol.MaxUnitReworkRounds, ev.Ticket.FixInstruction))
		}

	case protocol.EventDagNodeUpdated:
		updated := false
		for _, item := range sess.Items {
			if item.Kind != TimelineCard || item.Card == nil {
				continue
			}
			for bi := range item.Card.Blocks {
				blk := &item.Card.Blocks[bi]
				if blk.Type != protocol.BlockTypeDagStatus || (ev.DagID != "" && blk.DagID != ev.DagID) {
					continue
				}
				for ni := range blk.Nodes {
					if blk.Nodes[ni].NodeID == ev.NodeID {
						blk.Nodes[ni].State = ev.State
						updated = true
					}
				}
			}
		}
		if updated || ev.NodeID != "" {
			s.setNotice(ToneInfo, i18n.T(loc, "notice.dag_updated", ev.DagID, ev.NodeID, string(ev.State)))
		}

	case protocol.EventSessionRollover:
		s.finishStreamingItem(sess)
		prevWindow := sess.Meter.ContextWindowTokens
		if prevWindow == 0 {
			prevWindow = 1_000_000
		}
		newSess := s.findOrCreateSession(ev.NewSessionID, sess.GenUiMode)
		newSess.Status = "idle"
		newSess.Items = append(newSess.Items, &TimelineItem{
			ID:        "handoff-" + ev.NewSessionID,
			Kind:      TimelineMarkdown,
			Author:    i18n.T(loc, "canvas.author_system"),
			IsSystem:  true,
			Timestamp: nowLabel,
			Markdown:  fmt.Sprintf("**%s** (`%s` → `%s`)\n\n%s", i18n.T(loc, "cmdk.rollover"), ev.OldSessionID, ev.NewSessionID, ev.HandoffSummary),
			Done:      true,
		})
		newSess.Meter = protocol.ContextMeter{
			SessionID:           ev.NewSessionID,
			Turn:                0,
			ContextWindowTokens: prevWindow,
			RolloverRecommended: false,
		}
		s.setNotice(ToneSuccess, i18n.T(loc, "notice.rollover_done", ev.NewSessionID))

	case protocol.EventError:
		s.streaming = false
		sess.Status = "error"
		s.setNotice(ToneDanger, i18n.T(loc, "notice.daemon_error", ev.Code, ev.Message))
	}
}

func inferToolCategory(name string) string {
	lower := strings.ToLower(name)
	switch {
	case strings.Contains(lower, "read") || strings.Contains(lower, "cat") || strings.Contains(lower, "view"):
		return "read"
	case strings.Contains(lower, "edit") || strings.Contains(lower, "write") || strings.Contains(lower, "patch"):
		return "edit"
	case strings.Contains(lower, "test") || strings.Contains(lower, "check") || strings.Contains(lower, "vet"):
		return "test"
	case strings.Contains(lower, "search") || strings.Contains(lower, "grep") || strings.Contains(lower, "find"):
		return "search"
	case strings.Contains(lower, "mesh") || strings.Contains(lower, "a2a") || strings.Contains(lower, "noema"):
		return "mesh"
	default:
		return "exec"
	}
}
