package uiapp

import (
	"context"
	"fmt"
	"strings"
	"time"

	"github.com/veritaswiki/animus/desktop/internal/daemon"
	"github.com/veritaswiki/animus/desktop/internal/i18n"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

func (s *Studio) refreshMeshTopology() {
	loc := s.activeLocale()
	if s.client.Mode() == daemon.ModeOffline {
		s.setNotice(ToneInfo, i18n.T(loc, "notice.mesh_offline", len(s.meshHosts)))
		return
	}
	s.runAsync(8*time.Second, func(ctx context.Context) {
		resp, err := s.client.ListMeshHosts(ctx)
		s.RunOnUI(func() {
			loc := s.activeLocale()
			if err != nil {
				s.setNotice(ToneWarning, i18n.T(loc, "notice.mesh_sync_failed", err.Error()))
				return
			}
			s.meshConnected = true
			s.applyMeshHostsResponse(resp)
			s.setNotice(ToneSuccess, i18n.T(loc, "notice.mesh_synced", resp.OnlineHosts, resp.TotalAgents))
		})
	})
}

func (s *Studio) selectAndExpandMeshHost(hostID string) {
	wasExpanded := s.expandedMeshHostID == hostID
	s.selectMeshHost(hostID)
	if wasExpanded && s.selectedMeshHostID == hostID {
		s.expandedMeshHostID = hostID
	}
	if s.client.Mode() != daemon.ModeOffline {
		s.refreshHostAgents(hostID)
	}
}

func (s *Studio) refreshHostAgents(hostID string) {
	if s.client.Mode() == daemon.ModeOffline || strings.TrimSpace(hostID) == "" {
		return
	}
	s.runAsync(6*time.Second, func(ctx context.Context) {
		resp, err := s.client.ListHostAgents(ctx, hostID)
		if err != nil || resp == nil {
			return
		}
		s.RunOnUI(func() {
			s.applyHostAgentsResponse(resp)
		})
	})
}

func (s *Studio) setMeshComposerVerb(action protocol.MeshControlAction) {
	if action != protocol.MeshActionPrompt && action != protocol.MeshActionSteer {
		return
	}
	s.selectedMeshAction = action
	s.meshTargetLocked = true
	s.setNotice(ToneInfo, i18n.T(s.activeLocale(), "notice.composer_mode_set", string(action), s.selectedMeshHostID, string(s.selectedMeshProvider)))
}

func (s *Studio) dispatchMeshPrompt(action protocol.MeshControlAction, text string) {
	if action == "" {
		action = protocol.MeshActionPrompt
	}
	hostID := s.selectedMeshHostID
	if hostID == "" {
		hostID = "local-host"
	}
	provider := s.selectedMeshProvider
	if provider == "" {
		provider = protocol.AcpProviderAntigravity
	}
	agentID := s.selectedMeshAgentID
	sess := s.activeSession()
	sessID := sess.ID
	mode := sess.GenUiMode

	if s.client.Mode() == daemon.ModeOffline {
		resp := buildOfflineMeshDispatchResponse(hostID, agentID, provider, sessID, action, text)
		s.applyMeshDispatchResponse(action, resp)
		return
	}

	loc := s.activeLocale()
	author := fmt.Sprintf("%s · %s", hostID, provider.DisplayLabel())
	assistantItem := &TimelineItem{
		ID:          fmt.Sprintf("mesh-asst-%d", time.Now().UnixNano()),
		Kind:        TimelineMarkdown,
		Author:      author,
		Timestamp:   time.Now().Format("15:04"),
		Done:        false,
		StartedAt:   time.Now(),
		PhaseLabel:  i18n.T(loc, "canvas.phase_connecting", provider.DisplayLabel()),
		RetryPrompt: text,
	}
	sess.Items = append(sess.Items, assistantItem)
	s.streaming = true
	sess.Status = "running"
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

		var (
			resp *daemon.MeshDispatchResponse
			err  error
		)
		if action == protocol.MeshActionSteer && sessID != "" {
			ctrlReq := &daemon.MeshSessionControlRequest{
				TargetProvider: protocol.Ptr(provider),
				Prompt:         protocol.Ptr(text),
			}
			if agentID != "" {
				ctrlReq.TargetAgentID = protocol.Ptr(agentID)
			}
			resp, err = s.client.ControlMeshSession(turnCtx, hostID, sessID, action, ctrlReq)
		} else {
			req := daemon.MeshDispatchRequest{
				TargetHostID:   hostID,
				TargetProvider: provider,
				Action:         action,
				Prompt:         protocol.Ptr(text),
			}
			if agentID != "" {
				req.TargetAgentID = protocol.Ptr(agentID)
			}
			if sessID != "" {
				req.SessionID = protocol.Ptr(sessID)
			}
			resp, err = s.client.DispatchMesh(turnCtx, req)
		}
		if turnCtx.Err() == context.Canceled {
			return
		}

		// Single-machine backwards-compatibility fallback when speaking to pre-v0.2.0 daemon.
		if err != nil && isHTTPNotFound(err) {
			pResp, fallbackErr := s.client.SendPromptWithOptions(turnCtx, sessID, text, mode, provider)
			if turnCtx.Err() == context.Canceled {
				return
			}
			s.RunOnUI(func() {
				loc := s.activeLocale()
				if fallbackErr != nil {
					s.finishTurnWithError(sess, assistantItem, fallbackErr.Error())
				} else {
					if pResp != nil && strings.TrimSpace(assistantItem.Markdown) == "" {
						assistantItem.Markdown = pResp.AssistantReply()
					}
					assistantItem.Done = true
					assistantItem.EndedAt = time.Now()
					assistantItem.PhaseLabel = ""
					sess.Status = "completed"
					s.streaming = false
					s.maybeStopLiveTicker()
					s.setNotice(ToneInfo, i18n.T(loc, "notice.mesh_fallback"))
				}
			})
			return
		}

		s.RunOnUI(func() {
			if err != nil {
				s.finishTurnWithError(sess, assistantItem, err.Error())
				return
			}
			s.applyMeshDispatchResponse(action, resp)
		})
	}()
}

func (s *Studio) controlActiveMeshSession(action protocol.MeshControlAction) {
	if !action.Valid() {
		return
	}
	if action == protocol.MeshActionPrompt || action == protocol.MeshActionSteer {
		draft := strings.TrimSpace(s.draft)
		if draft != "" {
			s.draft = ""
			s.selectedMeshAction = action
			s.meshTargetLocked = true
			s.sendUserMessage(draft)
			return
		}
		s.setMeshComposerVerb(action)
		return
	}

	hostID := s.selectedMeshHostID
	if hostID == "" {
		hostID = "local-host"
	}
	provider := s.selectedMeshProvider
	if provider == "" {
		provider = protocol.AcpProviderAntigravity
	}
	agentID := s.selectedMeshAgentID
	sessID := s.activeSession().ID
	s.meshTargetLocked = true

	if action == protocol.MeshActionInterrupt {
		s.cancelActiveTurnRequest()
		s.streaming = false
		s.finishStreamingItem(s.activeSession())
		s.maybeStopLiveTicker()
	}

	if s.client.Mode() == daemon.ModeOffline {
		resp := buildOfflineMeshControlResponse(hostID, agentID, provider, sessID, action, len(s.sessions))
		s.applyMeshDispatchResponse(action, resp)
		return
	}

	ctrlReq := &daemon.MeshSessionControlRequest{
		TargetProvider: protocol.Ptr(provider),
	}
	if agentID != "" {
		ctrlReq.TargetAgentID = protocol.Ptr(agentID)
	}
	s.runAsync(15*time.Second, func(ctx context.Context) {
		resp, err := s.client.ControlMeshSession(ctx, hostID, sessID, action, ctrlReq)
		s.RunOnUI(func() {
			if err != nil {
				s.setNotice(ToneDanger, i18n.T(s.activeLocale(), "notice.mesh_failed", string(action), err.Error()))
				return
			}
			s.applyMeshDispatchResponse(action, resp)
		})
	})
}

func (s *Studio) refreshMemoryState() {
	loc := s.activeLocale()
	if s.client.Mode() == daemon.ModeOffline {
		s.setNotice(ToneInfo, i18n.T(loc, "notice.memory_offline"))
		return
	}
	s.runAsync(8*time.Second, func(ctx context.Context) {
		frame, fErr := s.client.GetMemoryFrame(ctx, 0, "")
		graph, gErr := s.client.GetMemoryGraph(ctx)
		s.RunOnUI(func() {
			loc := s.activeLocale()
			if fErr == nil && frame != nil {
				s.memoryFrame = frame
			}
			if gErr == nil && graph != nil {
				s.memoryGraph = graph
			}
			if fErr != nil && gErr != nil {
				s.setNotice(ToneWarning, i18n.T(loc, "notice.memory_refresh_failed", fErr.Error()))
				return
			}
			s.setNotice(ToneSuccess, i18n.T(loc, "notice.memory_refreshed"))
		})
	})
}

func (s *Studio) triggerMemoryDecay(dryRun bool) {
	req := protocol.DefaultMemoryDecayRequest(dryRun)
	if s.client.Mode() == daemon.ModeOffline {
		edges := 0
		avg := 0.72
		if s.memoryGraph != nil {
			edges = len(s.memoryGraph.Edges)
			avg = s.memoryGraph.AvgUtility
		}
		report := &protocol.MemoryDecayReport{
			EvaluatedEdges:      max(edges, 12),
			DecayedEdges:        max(edges-1, 8),
			PrunedEdges:         2,
			PreservedInvariants: max(edges, 3),
			AvgUtilityBefore:    avg,
			AvgUtilityAfter:     min(avg+0.05, 0.99),
			DryRun:              dryRun,
		}
		s.lastDecayReport = report
		s.setNotice(ToneSuccess, i18n.T(s.activeLocale(), "notice.decay_complete",
			report.EvaluatedEdges, report.PrunedEdges, report.PreservedInvariants))
		return
	}

	s.runAsync(10*time.Second, func(ctx context.Context) {
		report, err := s.client.TriggerMemoryDecay(ctx, req)
		s.RunOnUI(func() {
			loc := s.activeLocale()
			if err != nil {
				s.setNotice(ToneDanger, i18n.T(loc, "notice.decay_failed", err.Error()))
				return
			}
			s.lastDecayReport = report
			s.setNotice(ToneSuccess, i18n.T(loc, "notice.decay_complete",
				report.EvaluatedEdges, report.PrunedEdges, report.PreservedInvariants))
		})
		if err == nil && !dryRun {
			s.refreshMemoryState()
		}
	})
}

func (s *Studio) refreshSelfImproveRuns() {
	loc := s.activeLocale()
	if s.client.Mode() == daemon.ModeOffline {
		s.setNotice(ToneInfo, i18n.T(loc, "notice.selfpr_offline", len(s.selfImproveRuns)))
		return
	}
	s.runAsync(8*time.Second, func(ctx context.Context) {
		resp, err := s.client.ListSelfImproveRuns(ctx)
		s.RunOnUI(func() {
			loc := s.activeLocale()
			if err != nil {
				s.setNotice(ToneWarning, i18n.T(loc, "notice.selfpr_list_failed", err.Error()))
				return
			}
			if resp != nil {
				s.selfImproveRuns = resp.Runs
				s.setNotice(ToneSuccess, i18n.T(loc, "notice.selfpr_synced", len(resp.Runs)))
			}
		})
	})
}

func (s *Studio) triggerSelfImprove(dryRun bool) {
	req := protocol.DefaultSelfImproveRequest()
	req.DryRun = dryRun
	req.AutoOpenPR = false
	if s.selectedMeshProvider != "" {
		req.Provider = s.selectedMeshProvider
	}

	if s.client.Mode() == daemon.ModeOffline {
		run := buildOfflineSelfPrDryRun(len(s.selfImproveRuns)+1, req.Provider)
		s.selfImproveRuns = append([]protocol.SelfPrRun{run}, s.selfImproveRuns...)
		s.selectedSelfPrIdx = 0
		s.setNotice(ToneSuccess, i18n.T(s.activeLocale(), "notice.selfpr_dryrun_done", run.RunID))
		return
	}

	s.runAsync(30*time.Second, func(ctx context.Context) {
		resp, err := s.client.TriggerSelfImprove(ctx, req)
		s.RunOnUI(func() {
			loc := s.activeLocale()
			if err != nil {
				s.setNotice(ToneDanger, i18n.T(loc, "notice.selfpr_failed", err.Error()))
				return
			}
			if resp != nil {
				if len(resp.Runs) > 0 {
					s.selfImproveRuns = append(resp.Runs, s.selfImproveRuns...)
					s.selectedSelfPrIdx = 0
				}
				s.setNotice(ToneSuccess, i18n.T(loc, "notice.selfpr_finished", resp.DiagnosedDefects))
			}
		})
	})
}

func (s *Studio) triggerHotReload() {
	req := protocol.DefaultHotReloadRequest("Operator hot-reload from Desktop Studio")
	if s.client.Mode() == daemon.ModeOffline {
		gen := uint64(1)
		if s.lastHotReload != nil {
			gen = s.lastHotReload.Generation + 1
		}
		s.lastHotReload = &protocol.HotReloadReport{
			ReloadID:           fmt.Sprintf("reload-local-%d", gen),
			ReloadedAt:         time.Now().UTC().Format(time.RFC3339),
			Generation:         gen,
			ReloadedComponents: []string{"config", "harness", "memory"},
			ActiveGeneCount:    8,
			ActiveRuleCount:    12,
			AgentCardRebuilt:   true,
			Warnings:           []string{},
		}
		s.setNotice(ToneSuccess, i18n.T(s.activeLocale(), "notice.hotreload_done",
			gen, s.lastHotReload.ActiveGeneCount, s.lastHotReload.ActiveRuleCount))
		return
	}

	s.runAsync(10*time.Second, func(ctx context.Context) {
		report, err := s.client.TriggerHotReload(ctx, req)
		s.RunOnUI(func() {
			loc := s.activeLocale()
			if err != nil {
				s.setNotice(ToneDanger, i18n.T(loc, "notice.hotreload_failed", err.Error()))
				return
			}
			s.lastHotReload = report
			s.setNotice(ToneSuccess, i18n.T(loc, "notice.hotreload_done",
				report.Generation, report.ActiveGeneCount, report.ActiveRuleCount))
		})
	})
}

func (s *Studio) decideSelfPrRun(run protocol.SelfPrRun, decision string) {
	if decision == "approve" && !run.AllGatesPassed() {
		s.setNotice(ToneDanger, i18n.T(s.activeLocale(), "notice.selfpr_blocked", run.RunID))
		return
	}
	verdict := "approved"
	if decision == "reject" {
		verdict = "rejected"
	}
	s.selfPrVerdicts[run.RunID] = verdict
	for i := range s.selfImproveRuns {
		if s.selfImproveRuns[i].RunID == run.RunID {
			if decision == "approve" {
				s.selfImproveRuns[i].Stage = protocol.SelfPrStageHotReloaded
			} else {
				s.selfImproveRuns[i].Stage = protocol.SelfPrStageRejected
			}
			break
		}
	}

	approvalID := run.RunID
	if run.ApprovalChallengeID != nil && strings.TrimSpace(*run.ApprovalChallengeID) != "" {
		approvalID = strings.TrimSpace(*run.ApprovalChallengeID)
	}
	diffSHA := ""
	if run.DiffSHA256 != nil {
		diffSHA = strings.TrimSpace(*run.DiffSHA256)
	}
	s.submitApproval(approvalID, decision+":"+run.RunID, decision, diffSHA)
}

func isHTTPNotFound(err error) bool {
	if err == nil {
		return false
	}
	return strings.Contains(err.Error(), "HTTP 404") || strings.Contains(err.Error(), "HTTP 405")
}
