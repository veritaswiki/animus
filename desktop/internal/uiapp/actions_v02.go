package uiapp

import (
	"context"
	"fmt"
	"strings"
	"time"

	"github.com/veritaswiki/animus/desktop/internal/daemon"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

func (s *Studio) refreshMeshTopology() {
	if s.client.Mode() == daemon.ModeOffline {
		s.setNotice(ToneInfo, fmt.Sprintf("Offline Mesh showcase: %d hosts active", len(s.meshHosts)))
		return
	}
	s.runAsync(8*time.Second, func(ctx context.Context) {
		resp, err := s.client.ListMeshHosts(ctx)
		s.RunOnUI(func() {
			if err != nil {
				s.setNotice(ToneWarning, "Mesh host discovery failed: "+err.Error())
				return
			}
			s.meshConnected = true
			s.applyMeshHostsResponse(resp)
			s.setNotice(ToneSuccess, fmt.Sprintf("Mesh synced: %d online hosts · %d agents", resp.OnlineHosts, resp.TotalAgents))
		})
	})
}

func (s *Studio) selectAndExpandMeshHost(hostID string) {
	wasExpanded := s.expandedMeshHostID == hostID
	s.selectMeshHost(hostID)
	if wasExpanded && s.selectedMeshHostID == hostID {
		// Keep expanded when switching targets; allow refreshing agents on re-click.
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
	s.setNotice(ToneInfo, fmt.Sprintf("Composer mode set to %s on %s/%s", action, s.selectedMeshHostID, s.selectedMeshProvider))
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

	s.streaming = true
	s.runAsync(30*time.Second, func(ctx context.Context) {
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
			resp, err = s.client.ControlMeshSession(ctx, hostID, sessID, action, ctrlReq)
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
			resp, err = s.client.DispatchMesh(ctx, req)
		}

		// Single-machine backwards-compatibility fallback when speaking to pre-v0.2.0 daemon.
		if err != nil && isHTTPNotFound(err) {
			fallbackErr := s.client.SendPrompt(ctx, sessID, text, mode)
			s.RunOnUI(func() {
				if fallbackErr != nil {
					s.streaming = false
					s.setNotice(ToneDanger, "Prompt send failed: "+fallbackErr.Error())
				} else {
					s.setNotice(ToneInfo, "Fell back to local single-machine session prompt")
				}
			})
			return
		}

		s.RunOnUI(func() {
			if err != nil {
				s.streaming = false
				s.setNotice(ToneDanger, fmt.Sprintf("Mesh %s failed: %s", action, err.Error()))
				return
			}
			s.applyMeshDispatchResponse(action, resp)
		})
	})
}

func (s *Studio) controlActiveMeshSession(action protocol.MeshControlAction) {
	if !action.Valid() {
		return
	}
	// If user clicks Steer or Prompt with text in draft, dispatch immediately; otherwise switch composer verb.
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
		s.streaming = false
		s.finishStreamingItem(s.activeSession())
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
				s.setNotice(ToneDanger, fmt.Sprintf("Mesh %s failed: %s", action, err.Error()))
				return
			}
			s.applyMeshDispatchResponse(action, resp)
		})
	})
}

func (s *Studio) refreshMemoryState() {
	if s.client.Mode() == daemon.ModeOffline {
		s.setNotice(ToneInfo, "AI Memory Dashboard showing local offline snapshot")
		return
	}
	s.runAsync(8*time.Second, func(ctx context.Context) {
		frame, fErr := s.client.GetMemoryFrame(ctx, 0, "")
		graph, gErr := s.client.GetMemoryGraph(ctx)
		s.RunOnUI(func() {
			if fErr == nil && frame != nil {
				s.memoryFrame = frame
			}
			if gErr == nil && graph != nil {
				s.memoryGraph = graph
			}
			if fErr != nil && gErr != nil {
				s.setNotice(ToneWarning, "Memory refresh failed: "+fErr.Error())
				return
			}
			s.setNotice(ToneSuccess, "Refreshed AI Memory Frame & Causal Graph")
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
		s.setNotice(ToneSuccess, fmt.Sprintf("Decay dry-run complete: %d evaluated, %d pruned, %d invariants preserved",
			report.EvaluatedEdges, report.PrunedEdges, report.PreservedInvariants))
		return
	}

	s.runAsync(10*time.Second, func(ctx context.Context) {
		report, err := s.client.TriggerMemoryDecay(ctx, req)
		s.RunOnUI(func() {
			if err != nil {
				s.setNotice(ToneDanger, "Memory decay failed: "+err.Error())
				return
			}
			s.lastDecayReport = report
			modeLbl := "applied"
			if report.DryRun {
				modeLbl = "dry-run"
			}
			s.setNotice(ToneSuccess, fmt.Sprintf("Memory decay (%s): %d evaluated, %d pruned, avg %.2f -> %.2f",
				modeLbl, report.EvaluatedEdges, report.PrunedEdges, report.AvgUtilityBefore, report.AvgUtilityAfter))
		})
		if err == nil && !dryRun {
			s.refreshMemoryState()
		}
	})
}

func (s *Studio) refreshSelfImproveRuns() {
	if s.client.Mode() == daemon.ModeOffline {
		s.setNotice(ToneInfo, fmt.Sprintf("Self-PR Center showing %d local run(s)", len(s.selfImproveRuns)))
		return
	}
	s.runAsync(8*time.Second, func(ctx context.Context) {
		resp, err := s.client.ListSelfImproveRuns(ctx)
		s.RunOnUI(func() {
			if err != nil {
				s.setNotice(ToneWarning, "Self-improve list failed: "+err.Error())
				return
			}
			if resp != nil {
				s.selfImproveRuns = resp.Runs
				s.setNotice(ToneSuccess, fmt.Sprintf("Synced %d Self-PR run(s)", len(resp.Runs)))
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
		s.setNotice(ToneSuccess, fmt.Sprintf("Self-Critique dry-run %s completed (4/4 gates passed)", run.RunID))
		return
	}

	s.runAsync(30*time.Second, func(ctx context.Context) {
		resp, err := s.client.TriggerSelfImprove(ctx, req)
		s.RunOnUI(func() {
			if err != nil {
				s.setNotice(ToneDanger, "Self-Critique trigger failed: "+err.Error())
				return
			}
			if resp != nil {
				if len(resp.Runs) > 0 {
					s.selfImproveRuns = append(resp.Runs, s.selfImproveRuns...)
					s.selectedSelfPrIdx = 0
				}
				s.setNotice(ToneSuccess, fmt.Sprintf("Self-Critique finished: %d defect(s) diagnosed (%d run(s))",
					resp.DiagnosedDefects, len(resp.Runs)))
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
		s.setNotice(ToneSuccess, fmt.Sprintf("Hot Reload gen #%d complete (offline simulation)", gen))
		return
	}

	s.runAsync(10*time.Second, func(ctx context.Context) {
		report, err := s.client.TriggerHotReload(ctx, req)
		s.RunOnUI(func() {
			if err != nil {
				s.setNotice(ToneDanger, "Hot Reload failed: "+err.Error())
				return
			}
			s.lastHotReload = report
			s.setNotice(ToneSuccess, fmt.Sprintf("Hot Reload gen #%d complete (%d genes · %d rules)",
				report.Generation, report.ActiveGeneCount, report.ActiveRuleCount))
		})
	})
}

func (s *Studio) decideSelfPrRun(run protocol.SelfPrRun, decision string) {
	if decision == "approve" && !run.AllGatesPassed() {
		s.setNotice(ToneDanger, fmt.Sprintf("Guarded Approve blocked for %s: all 4 gates + attributed verdict required", run.RunID))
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
