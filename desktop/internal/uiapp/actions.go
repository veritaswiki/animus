package uiapp

import (
	"context"
	"encoding/json"
	"fmt"
	"log/slog"
	"strings"
	"time"

	"github.com/egoist/mygo"
	mygoupdater "github.com/egoist/mygo/plugins/updater"

	"github.com/veritaswiki/animus/desktop/internal/daemon"
	"github.com/veritaswiki/animus/desktop/internal/i18n"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
	"github.com/veritaswiki/animus/desktop/internal/updater"
)

func (s *Studio) setActiveGenUiMode(mode protocol.GenUiMode) {
	loc := s.activeLocale()
	sess := s.activeSession()
	sess.GenUiMode = mode
	s.setNotice(ToneInfo, i18n.T(loc, "notice.mode_switched", localizedGenUiMode(loc, mode)))
	if s.client.Mode() != daemon.ModeOffline {
		sessID := sess.ID
		s.runAsync(4*time.Second, func(ctx context.Context) {
			if err := s.client.SetGenUiMode(ctx, sessID, mode); err != nil {
				slog.Warn("set genui mode failed", "session", sessID, "err", err)
				s.RunOnUI(func() {
					s.setNotice(ToneWarning, i18n.T(s.activeLocale(), "notice.mode_sync_failed", err.Error()))
				})
			}
		})
	}
}

func (s *Studio) createNewSession() {
	loc := s.activeLocale()
	id := nextSessionSeqID("sess", len(s.sessions))
	mode := s.activeSession().GenUiMode
	if s.client.Mode() != daemon.ModeOffline {
		mode = protocol.GenUiModePlain
	}
	sess := newSessionRecord(id, i18n.T(loc, "rail.session_default"), mode)
	sess.HostLabel = s.selectedMeshHostID
	sess.Provider = s.selectedMeshProvider
	sess.Items = nil
	s.sessions = append([]*SessionRecord{sess}, s.sessions...)
	s.activeSessIdx = 0
	s.setNotice(ToneInfo, i18n.T(loc, "notice.session_created", id))

	if s.client.Mode() != daemon.ModeOffline {
		provider := s.selectedMeshProvider
		cwd := ""
		if s.workspaceChanges != nil {
			cwd = s.workspaceChanges.Cwd
		}
		s.runAsync(5*time.Second, func(ctx context.Context) {
			if created, err := s.client.CreateSessionWithOptions(ctx, mode, provider, cwd); err == nil && created != nil && created.SessionID != "" {
				s.RunOnUI(func() {
					// Preserve immutable sess.Key while updating daemon-assigned sess.ID.
					sess.ID = created.SessionID
					sess.Meter.SessionID = created.SessionID
					sess.Synced = true
					if created.Cwd != "" {
						sess.Cwd = created.Cwd
					}
					s.setNotice(ToneSuccess, i18n.T(s.activeLocale(), "notice.session_synced", created.SessionID))
				})
			}
		})
	}
}

func (s *Studio) sendUserMessage(text string) {
	text = strings.TrimSpace(text)
	if text == "" {
		return
	}
	sess := s.activeSession()
	nowLabel := time.Now().Format("15:04")
	sess.Items = append(sess.Items, &TimelineItem{
		ID:        fmt.Sprintf("user-%d", time.Now().UnixNano()),
		Kind:      TimelineMarkdown,
		Author:    "You",
		IsUser:    true,
		Timestamp: nowLabel,
		Markdown:  text,
		Done:      true,
	})
	s.maybeAutoTitleSession(sess, text)
	sess.UpdatedAt = nowLabel
	sess.Status = "running"
	sess.Meter.Turn++

	if s.client.Mode() == daemon.ModeOffline {
		sess.Meter.InputTokens += uint64(len(text)*4 + 320)
		if s.meshTargetLocked {
			s.dispatchMeshPrompt(s.selectedMeshAction, text)
			return
		}
		sess.Items = append(sess.Items, buildOfflineEchoItem(s.spec, sess.GenUiMode, text, nowLabel))
		sess.Status = "completed"
		return
	}

	// Route via remote Mesh ONLY when a non-local Mesh host is explicitly targeted (or explicit Steer verb).
	if s.isRemoteMeshTargetSelected() || s.selectedMeshAction == protocol.MeshActionSteer {
		action := s.selectedMeshAction
		if action == "" {
			action = protocol.MeshActionPrompt
		}
		s.selectedMeshAction = protocol.MeshActionPrompt
		s.dispatchMeshPrompt(action, text)
		return
	}

	s.sendLocalPromptTurn(sess, text)
}

func (s *Studio) submitApproval(proposalID, actionID, decision, diffSHA string) {
	loc := s.activeLocale()
	verdict := ""
	switch decision {
	case "approve":
		verdict = "approved"
	case "reject":
		verdict = "rejected"
	default:
		s.setNotice(ToneDanger, i18n.T(loc, "notice.approval_invalid", decision))
		return
	}

	prevVerdict := s.cardState.ApprovalVerdict(proposalID)
	s.cardState.SetApprovalVerdict(proposalID, verdict)
	s.setNotice(ToneInfo, i18n.T(loc, "notice.approval_recorded", proposalID, verdict))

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
				s.setNotice(ToneDanger, i18n.T(s.activeLocale(), "notice.approval_missing_digest"))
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
				s.setNotice(ToneDanger, i18n.T(s.activeLocale(), "notice.approval_error", err.Error()))
			} else if resp != nil {
				id := approvalID
				if resp.Challenge != nil && resp.Challenge.ApprovalID != "" {
					id = resp.Challenge.ApprovalID
				}
				s.setNotice(ToneSuccess, i18n.T(s.activeLocale(), "notice.approval_synced", id, resp.Status))
				if sess := s.activeSession(); sess != nil && sess.Status == "awaiting_approval" && !s.hasPendingApprovalForSession(sess) {
					if s.hasActiveTurn() {
						sess.Status = "running"
						if active := s.activeTurnItem(sess); active != nil {
							active.PhaseLabel = i18n.T(s.activeLocale(), "canvas.phase_generating")
						}
					} else {
						sess.Status = "completed"
					}
				}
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
	case "inspect-field", "inspect-fleet":
		s.showInspector = true
		s.previewArtifactItemID = ""
		s.inspectorTab = InspectorTabField
	default:
		s.setNotice(ToneInfo, i18n.T(s.activeLocale(), "notice.action_triggered", btn.Label))
	}
}

func (s *Studio) handleWidgetAction(artifactID string, payload []byte) {
	payloadCopy := append([]byte(nil), payload...)
	s.RunOnUI(func() {
		s.setNotice(ToneInfo, i18n.T(s.activeLocale(), "notice.widget_action", artifactID))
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
				s.setNotice(ToneDanger, i18n.T(s.activeLocale(), "notice.rollover_failed", err.Error()))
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
	loc := s.activeLocale()
	s.selectedTarget = tgt.ID
	s.cancelSSE()
	switch tgt.Mode {
	case daemon.ModeUDS:
		s.StartBackgroundConnect()
	case daemon.ModeHTTP:
		s.client.UseHTTP(tgt.Address, daemon.ModeHTTP, "")
		s.reconnecting = false
		s.connBanner = i18n.T(loc, "notice.transport_switched", tgt.Address)
		s.setNotice(ToneInfo, i18n.T(loc, "notice.transport_switched", tgt.Address))
		s.startSSELoop(false)
	case daemon.ModeRelay:
		s.relayURL = tgt.Address
		s.connectRelay()
	}
}

func (s *Studio) connectRelay() {
	loc := s.activeLocale()
	s.cancelSSE()
	relayURL := strings.TrimSpace(s.relayURL)
	if relayURL == "" {
		relayURL = s.spec.DefaultRelayOrigin
	}
	s.client.UseHTTP(relayURL, daemon.ModeRelay, s.relayToken)
	s.reconnecting = false
	s.selectedTarget = "relay-app"
	s.connBanner = i18n.T(loc, "notice.relay_set", relayURL)
	s.setNotice(ToneInfo, i18n.T(loc, "notice.relay_set", relayURL))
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
			loc := s.activeLocale()
			if err != nil {
				s.setRetryNotice(ToneDanger, i18n.T(loc, "notice.agent_card_failed", err.Error()), i18n.T(loc, "common.retry"), s.fetchActiveAgentCard)
				return
			}
			s.activeAgentCard = card
			s.setNotice(ToneSuccess, i18n.T(loc, "notice.agent_card_loaded", card.Name))
		})
	})
}

func (s *Studio) dispatchA2ATask() {
	loc := s.activeLocale()
	prompt := strings.TrimSpace(s.a2aPrompt)
	if prompt == "" {
		s.setNotice(ToneWarning, i18n.T(loc, "notice.task_prompt_empty"))
		return
	}
	target := s.a2aTarget
	s.a2aPrompt = ""

	mode := s.client.Mode()
	if mode == daemon.ModeOffline {
		tk := buildOfflineA2ATask(target, len(s.a2aTasks))
		s.a2aTasks = append(s.a2aTasks, tk)
		s.setNotice(ToneInfo, i18n.T(loc, "notice.task_queued_offline", tk.ID, target))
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
	}
	s.runAsync(15*time.Second, func(ctx context.Context) {
		tk, err := s.client.SendA2AMessage(ctx, endpoint, targetParam, prompt, []string{protocol.ExtGenUIV1, protocol.ExtGuardedApproval})
		s.RunOnUI(func() {
			loc := s.activeLocale()
			if err != nil {
				s.setNotice(ToneDanger, i18n.T(loc, "notice.task_dispatch_failed", err.Error()))
				return
			}
			s.a2aTasks = append(s.a2aTasks, tk)
			s.setNotice(ToneSuccess, i18n.T(loc, "notice.task_dispatched", tk.ID, localizedTaskState(loc, tk.Status.State)))
		})
	})
}

func (s *Studio) checkUpdates() {
	loc := s.activeLocale()
	if !mygo.Updater.Enabled() {
		s.setNotice(ToneInfo, i18n.T(loc, "notice.updates_dev_hint", string(s.spec.Channel), s.spec.UpdateTagPrefix))
		return
	}
	mygoupdater.CheckForUpdates()
	s.setNotice(ToneInfo, i18n.T(loc, "notice.updates_checking"))
}

func (s *Studio) refreshRollbackStatus() {
	s.rollback = updater.InspectRollbackStatus(s.spec)
	s.setNotice(ToneInfo, i18n.T(s.activeLocale(), "notice.rollback_refreshed"))
}

func (s *Studio) toggleTerminal() {
	s.termStatus = s.term.toggle(s.spec, s.activeLocale())
}
