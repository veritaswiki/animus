package uiapp

import (
	"context"
	"fmt"
	"log/slog"
	"strings"
	"time"

	"github.com/veritaswiki/animus/desktop/internal/daemon"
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
					if connectedOnce {
						s.reconnecting = true
						s.connBanner = fmt.Sprintf("Daemon disconnected — retrying in %s...", backoff.Round(time.Millisecond))
					} else {
						s.reconnecting = false
						s.connBanner = fmt.Sprintf("Local %s daemon not reachable at %s — offline showcase active.", s.spec.Channel, s.spec.UDSSocketPath)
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
				s.reconnecting = false
				s.syncSelectedTargetForMode(mode)
				ver := ""
				if health != nil {
					ver = health.Version
				}
				s.connBanner = fmt.Sprintf("Connected via %s (%s %s)", strings.ToUpper(string(mode)), s.spec.Channel, ver)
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
				s.reconnecting = true
				s.streaming = false
				s.connBanner = fmt.Sprintf("Daemon stream lost — reconnecting in %s...", backoff.Round(time.Millisecond))
				s.setRetryNotice(ToneWarning, fmt.Sprintf("SSE stream lost; reconnecting in %s", backoff.Round(time.Millisecond)), "Reconnect Now", s.StartBackgroundConnect)
			})
			if !sleepContext(sseCtx, backoff) {
				return
			}
			backoff = min(backoff*2, maxBackoff)
		}
	}()
}

func (s *Studio) syncConnectedDaemonMetadata(ctx context.Context) {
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
	if hosts, err := s.client.ListMeshHosts(ctx); err == nil && hosts != nil {
		s.RunOnUI(func() {
			s.meshConnected = true
			s.applyMeshHostsResponse(hosts)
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
	s.syncPendingApprovals(ctx)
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

// ApplyStreamEvent reduces one decoded protocol.DaemonStreamEvent into Studio state.
// Must be called on the UI thread (or inside win.Update / unit tests).
func (s *Studio) ApplyStreamEvent(ev protocol.DaemonStreamEvent) {
	sess := s.activeSession()
	nowLabel := time.Now().Format("15:04")

	switch ev.Event {
	case protocol.EventSessionStarted:
		if ev.SessionID != "" {
			sess = s.findOrCreateSession(ev.SessionID, ev.GenUiMode)
		}
		s.setNotice(ToneInfo, fmt.Sprintf("Session %s started (%s)", ev.SessionID, ev.GenUiMode))

	case protocol.EventTextDelta:
		s.streaming = true
		if len(sess.Items) > 0 {
			last := sess.Items[len(sess.Items)-1]
			if last.Kind == TimelineMarkdown && !last.Done && last.Author == "Animus" {
				last.Markdown += ev.Delta
				return
			}
		}
		sess.Items = append(sess.Items, &TimelineItem{
			ID:        fmt.Sprintf("stream-%d-%d", ev.Turn, len(sess.Items)),
			Kind:      TimelineMarkdown,
			Author:    "Animus",
			Timestamp: nowLabel,
			Markdown:  ev.Delta,
			Done:      false,
		})

	case protocol.EventToolCallStarted:
		s.setNotice(ToneInfo, fmt.Sprintf("Running tool %s...", ev.ToolName))

	case protocol.EventToolCallCompleted:
		s.setNotice(ToneInfo, fmt.Sprintf("Tool %s completed (ok=%t)", ev.ToolCallID, ev.OK))

	case protocol.EventGenUiCard:
		s.finishStreamingItem(sess)
		s.streaming = false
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
		if ev.Widget != nil {
			artID := fmt.Sprintf("w-%d-%d", ev.Turn, len(sess.Items))
			if ev.ArtifactRef != nil && ev.ArtifactRef.UiArtifactID != "" {
				artID = ev.ArtifactRef.UiArtifactID
			}
			entry, err := s.widgetHost.Spawn(artID, *ev.Widget, s.handleWidgetAction)
			if err != nil {
				s.setNotice(ToneDanger, "Blocked unsafe Tier 2 widget: "+err.Error())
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
			s.cardState.SetApprovalMeta(prop.ProposalID, ApprovalMeta{
				ApprovalID: prop.ProposalID,
				FullDiff:   prop.UnifiedDiff,
			})
			s.setNotice(ToneWarning, fmt.Sprintf("Guarded approval requested: %s", prop.Title))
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
			s.setNotice(lvl, fmt.Sprintf("Unit rework [%s] gate=%s round=%d/%d: %s",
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
			s.setNotice(ToneInfo, fmt.Sprintf("DAG %s node %s -> %s", ev.DagID, ev.NodeID, ev.State))
		}

	case protocol.EventSessionRollover:
		s.finishStreamingItem(sess)
		prevWindow := sess.Meter.ContextWindowTokens
		if prevWindow == 0 {
			prevWindow = 1_000_000
		}
		newSess := s.findOrCreateSession(ev.NewSessionID, sess.GenUiMode)
		newSess.Items = append(newSess.Items, &TimelineItem{
			ID:        "handoff-" + ev.NewSessionID,
			Kind:      TimelineMarkdown,
			Author:    "System",
			Timestamp: nowLabel,
			Markdown:  fmt.Sprintf("**Context Rollover Complete** (`%s` -> `%s`)\n\n%s", ev.OldSessionID, ev.NewSessionID, ev.HandoffSummary),
			Done:      true,
		})
		newSess.Meter = protocol.ContextMeter{
			SessionID:           ev.NewSessionID,
			Turn:                0,
			ContextWindowTokens: prevWindow,
			RolloverRecommended: false,
		}
		s.setNotice(ToneSuccess, "Rolled over to fresh session "+ev.NewSessionID)

	case protocol.EventError:
		s.streaming = false
		s.setNotice(ToneDanger, fmt.Sprintf("Daemon error [%s]: %s", ev.Code, ev.Message))
	}
}
