package uiapp

import (
	"context"
	"encoding/json"
	"fmt"
	"log/slog"
	"strings"
	"time"

	"github.com/egoist/mygo"
	"github.com/egoist/mygo/plugins/terminal"
	mygoupdater "github.com/egoist/mygo/plugins/updater"

	"github.com/veritaswiki/animus/desktop/internal/channel"
	"github.com/veritaswiki/animus/desktop/internal/daemon"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
	"github.com/veritaswiki/animus/desktop/internal/updater"
)

func (s *Studio) setActiveGenUiMode(mode protocol.GenUiMode) {
	sess := s.activeSession()
	sess.GenUiMode = mode
	s.setNotice(ToneInfo, "GenUiMode switched to "+string(mode))
	if s.client.Mode() != daemon.ModeOffline {
		sessID := sess.ID
		s.runAsync(4*time.Second, func(ctx context.Context) {
			if err := s.client.SetGenUiMode(ctx, sessID, mode); err != nil {
				slog.Warn("set genui mode failed", "session", sessID, "err", err)
				s.RunOnUI(func() {
					s.setNotice(ToneWarning, "GenUiMode sync failed: "+err.Error())
				})
			}
		})
	}
}

func (s *Studio) createNewSession() {
	id := nextSessionSeqID("sess", len(s.sessions))
	mode := s.activeSession().GenUiMode
	sess := newSessionRecord(id, fmt.Sprintf("Session #%d", len(s.sessions)+1), mode)
	sess.Items = []*TimelineItem{
		{
			ID:        "init-" + id,
			Kind:      TimelineMarkdown,
			Author:    "Animus",
			Timestamp: time.Now().Format("15:04"),
			Markdown:  fmt.Sprintf("Started fresh session `%s` in **%s** mode.", id, mode.DisplayLabel()),
			Done:      true,
		},
	}
	s.sessions = append([]*SessionRecord{sess}, s.sessions...)
	s.activeSessIdx = 0
	s.setNotice(ToneInfo, "Created "+id)

	if s.client.Mode() != daemon.ModeOffline {
		s.runAsync(5*time.Second, func(ctx context.Context) {
			if created, err := s.client.CreateSession(ctx, mode); err == nil && created != nil && created.SessionID != "" {
				s.RunOnUI(func() {
					// Preserve immutable sess.Key while updating daemon-assigned sess.ID.
					sess.ID = created.SessionID
					sess.Meter.SessionID = created.SessionID
					s.setNotice(ToneSuccess, "Synced session "+created.SessionID)
				})
			}
		})
	}
}

func (s *Studio) sendUserMessage(text string) {
	sess := s.activeSession()
	nowLabel := time.Now().Format("15:04")
	sess.Items = append(sess.Items, &TimelineItem{
		ID:        fmt.Sprintf("user-%d", time.Now().UnixNano()),
		Kind:      TimelineMarkdown,
		Author:    "You",
		Timestamp: nowLabel,
		Markdown:  text,
		Done:      true,
	})
	sess.Meter.Turn++
	sess.Meter.InputTokens += uint64(len(text)*4 + 320)

	if s.client.Mode() == daemon.ModeOffline {
		sess.Items = append(sess.Items, buildOfflineEchoItem(s.spec, sess.GenUiMode, text, nowLabel))
		return
	}

	s.streaming = true
	sessID := sess.ID
	mode := sess.GenUiMode
	s.runAsync(30*time.Second, func(ctx context.Context) {
		if err := s.client.SendPrompt(ctx, sessID, text, mode); err != nil {
			s.RunOnUI(func() {
				s.streaming = false
				s.setNotice(ToneDanger, "Prompt send failed: "+err.Error())
			})
		}
	})
}

func (s *Studio) submitApproval(proposalID, actionID, decision, diffSHA string) {
	verdict := ""
	switch decision {
	case "approve":
		verdict = "approved"
	case "reject":
		verdict = "rejected"
	default:
		s.setNotice(ToneDanger, "Invalid approval decision: "+decision)
		return
	}

	prevVerdict := s.cardState.ApprovalVerdict(proposalID)
	s.cardState.SetApprovalVerdict(proposalID, verdict)
	s.setNotice(ToneInfo, fmt.Sprintf("Proposal %s %s", proposalID, verdict))

	if s.client.Mode() == daemon.ModeOffline {
		return
	}

	cachedChallenge, hasChallenge := s.approvalChallenges[proposalID]
	meta, hasMeta := s.cardState.ApprovalMeta(proposalID)
	var proposalTitle string
	for _, prop := range s.proposals {
		if prop.ProposalID == proposalID {
			proposalTitle = prop.Title
			if diffSHA == "" && prop.UnifiedDiff != "" {
				diffSHA = protocol.SHA256Hex([]byte(prop.UnifiedDiff))
			}
			break
		}
	}

	s.runAsync(8*time.Second, func(ctx context.Context) {
		approvalID := proposalID
		resolvedSHA := diffSHA
		nonce := ""

		if hasMeta {
			if meta.ApprovalID != "" {
				approvalID = meta.ApprovalID
			}
			if meta.DiffSHA256 != "" {
				resolvedSHA = meta.DiffSHA256
			}
			if meta.Nonce != "" {
				nonce = meta.Nonce
			}
		}
		if hasChallenge {
			approvalID = cachedChallenge.ApprovalID
			resolvedSHA = cachedChallenge.DiffSHA256
			nonce = cachedChallenge.Nonce
		}

		if nonce == "" || resolvedSHA == "" || !strings.HasPrefix(approvalID, "apr-") {
			if records, lErr := s.client.ListApprovals(ctx); lErr == nil {
				s.RunOnUI(func() {
					s.ingestApprovalRecords(records)
				})
				if ch, ok := matchPendingApprovalChallenge(records, proposalID, resolvedSHA, proposalTitle); ok {
					approvalID = ch.ApprovalID
					resolvedSHA = ch.DiffSHA256
					nonce = ch.Nonce
				}
			}
		}

		if resolvedSHA == "" {
			s.RunOnUI(func() {
				s.cardState.SetApprovalVerdict(proposalID, prevVerdict)
				s.setNotice(ToneDanger, "Approval aborted: missing authoritative full-diff sha256 from daemon")
			})
			return
		}

		resp, err := s.client.SubmitApproval(ctx, daemon.ApprovalRequest{
			ApprovalID: approvalID,
			Decision:   decision,
			DiffSHA256: resolvedSHA,
			Nonce:      nonce,
			Approver:   "desktop-operator",
		})
		s.RunOnUI(func() {
			if err != nil {
				s.cardState.SetApprovalVerdict(proposalID, prevVerdict)
				s.setNotice(ToneDanger, "Approval error: "+err.Error())
			} else if resp != nil {
				id := approvalID
				if resp.Challenge != nil && resp.Challenge.ApprovalID != "" {
					id = resp.Challenge.ApprovalID
				}
				s.setNotice(ToneSuccess, fmt.Sprintf("Daemon recorded %s -> %s", id, resp.Status))
			}
		})
	})
}

func matchPendingApprovalChallenge(records []daemon.ApprovalResponse, proposalID, diffSHA, title string) (protocol.ApprovalChallenge, bool) {
	for _, rec := range records {
		if rec.Challenge == nil || (rec.Status != "" && rec.Status != "pending") {
			continue
		}
		ch := *rec.Challenge
		if ch.ApprovalID == proposalID || ch.TaskID == proposalID {
			return ch, true
		}
		if diffSHA != "" && strings.EqualFold(ch.DiffSHA256, diffSHA) {
			return ch, true
		}
		if title != "" && ch.Summary == title {
			return ch, true
		}
	}
	return protocol.ApprovalChallenge{}, false
}

func (s *Studio) handleCardAction(btn protocol.ActionButton) {
	switch btn.ID {
	case "reconnect-daemon":
		s.StartBackgroundConnect()
	case "trigger-rollover":
		s.triggerContextRollover()
	case "inspect-fleet":
		s.showInspector = true
		s.inspectorTab = 2
	default:
		s.setNotice(ToneInfo, "Triggered action: "+btn.Label)
	}
}

func (s *Studio) handleWidgetAction(artifactID string, payload []byte) {
	payloadCopy := append([]byte(nil), payload...)
	s.RunOnUI(func() {
		s.setNotice(ToneInfo, fmt.Sprintf("Widget %s action (%d bytes)", artifactID, len(payloadCopy)))
	})
	if s.client.Mode() != daemon.ModeOffline {
		s.runAsync(6*time.Second, func(ctx context.Context) {
			if _, err := s.client.SubmitWidgetAction(ctx, artifactID, "", json.RawMessage(payloadCopy)); err != nil {
				slog.Warn("submit widget action failed", "artifact_id", artifactID, "err", err)
			}
		})
	}
}

func (s *Studio) triggerContextRollover() {
	oldID := s.activeSession().ID
	if s.client.Mode() == daemon.ModeOffline {
		s.ApplyStreamEvent(buildOfflineRolloverEvent(oldID, len(s.sessions)))
		return
	}
	s.runAsync(10*time.Second, func(ctx context.Context) {
		res, err := s.client.TriggerRollover(ctx, oldID)
		s.RunOnUI(func() {
			if err != nil {
				s.setNotice(ToneDanger, "Rollover failed: "+err.Error())
				return
			}
			if res != nil {
				s.ApplyStreamEvent(protocol.DaemonStreamEvent{
					Event:          protocol.EventSessionRollover,
					OldSessionID:   res.OldSessionID,
					NewSessionID:   res.NewSessionID,
					HandoffSummary: res.HandoffSummary,
				})
			}
		})
	})
}

func (s *Studio) selectFleetTarget(tgt daemon.Target) {
	s.selectedTarget = tgt.ID
	s.cancelSSE()
	switch tgt.Mode {
	case daemon.ModeUDS:
		s.StartBackgroundConnect()
	case daemon.ModeHTTP:
		s.client.UseHTTP(tgt.Address, daemon.ModeHTTP, "")
		s.reconnecting = false
		s.connBanner = "Targeting local HTTP+SSE " + tgt.Address
		s.setNotice(ToneInfo, "Switched to "+tgt.Address)
		s.startSSELoop(false)
	case daemon.ModeRelay:
		s.relayURL = tgt.Address
		s.showInspector = true
		s.inspectorTab = 2
		s.connectRelay()
	}
}

func (s *Studio) connectRelay() {
	s.cancelSSE()
	relayURL := strings.TrimSpace(s.relayURL)
	if relayURL == "" {
		relayURL = s.spec.DefaultRelayOrigin
	}
	s.client.UseHTTP(relayURL, daemon.ModeRelay, s.relayToken)
	s.reconnecting = false
	s.selectedTarget = "relay-app"
	s.connBanner = "Connected to A2A Relay " + relayURL
	s.setNotice(ToneInfo, "Relay target set: "+relayURL)
	s.fetchActiveAgentCard()
}

func (s *Studio) fetchActiveAgentCard() {
	endpoint := strings.TrimSpace(s.relayURL)
	if s.client.Mode() != daemon.ModeRelay {
		endpoint = ""
	}
	s.runAsync(6*time.Second, func(ctx context.Context) {
		card, err := s.client.FetchAgentCard(ctx, endpoint)
		s.RunOnUI(func() {
			if err != nil {
				s.setRetryNotice(ToneDanger, "AgentCard fetch failed: "+err.Error(), "Retry", s.fetchActiveAgentCard)
				return
			}
			s.activeAgentCard = card
			s.setNotice(ToneSuccess, "Loaded AgentCard: "+card.Name)
		})
	})
}

func (s *Studio) dispatchA2ATask() {
	prompt := strings.TrimSpace(s.a2aPrompt)
	if prompt == "" {
		s.setNotice(ToneWarning, "Enter a task prompt before dispatching A2A")
		return
	}
	target := s.a2aTarget
	s.a2aPrompt = ""

	mode := s.client.Mode()
	if mode == daemon.ModeOffline {
		tk := buildOfflineA2ATask(target, len(s.a2aTasks))
		s.a2aTasks = append(s.a2aTasks, tk)
		s.setNotice(ToneInfo, fmt.Sprintf("Queued offline A2A task %s -> %s", tk.ID, target))
		return
	}

	endpoint := ""
	targetParam := ""
	switch mode {
	case daemon.ModeRelay:
		endpoint = s.relayURL
		targetParam = target
	case daemon.ModeHTTP:
		endpoint = "http://" + s.spec.HTTPBindAddr
	case daemon.ModeUDS:
		// Keep endpoint empty so SendA2AMessage dials the UDS base URL + "/a2a".
	}
	s.runAsync(15*time.Second, func(ctx context.Context) {
		tk, err := s.client.SendA2AMessage(ctx, endpoint, targetParam, prompt, []string{protocol.ExtGenUIV1, protocol.ExtGuardedApproval})
		s.RunOnUI(func() {
			if err != nil {
				s.setNotice(ToneDanger, "A2A dispatch failed: "+err.Error())
				return
			}
			s.a2aTasks = append(s.a2aTasks, tk)
			s.setNotice(ToneSuccess, fmt.Sprintf("A2A task %s -> %s", tk.ID, tk.Status.State))
		})
	})
}

func (s *Studio) checkUpdates() {
	if !mygo.Updater.Enabled() {
		s.setNotice(ToneInfo, fmt.Sprintf("Updater channel=%s prefix=%s (enabled in signed builds)", s.spec.Channel, s.spec.UpdateTagPrefix))
		return
	}
	mygoupdater.CheckForUpdates()
	s.setNotice(ToneInfo, "Checking updates for "+s.spec.UpdateTagPrefix+"*")
}

func (s *Studio) refreshRollbackStatus() {
	s.rollback = updater.InspectRollbackStatus(s.spec)
	s.setNotice(ToneInfo, "Refreshed rollback status")
}

func (s *Studio) toggleTerminal() {
	if s.term != nil {
		_ = s.term.Close()
		s.term = nil
		s.termStatus = "Terminal closed."
		return
	}
	if err := terminal.Load(); err != nil {
		s.termStatus = "Ghostty VT unavailable in this environment: " + err.Error()
		return
	}
	term, err := terminal.New(terminal.Options{
		Env: []string{
			channel.EnvChannel + "=" + string(s.spec.Channel),
			channel.EnvProfileDir + "=" + s.spec.ProfileDir,
		},
	})
	if err != nil {
		s.termStatus = "Terminal spawn failed: " + err.Error()
		return
	}
	s.term = term
	s.termStatus = fmt.Sprintf("Ghostty VT active (%s channel env injected)", s.spec.Channel)
}
