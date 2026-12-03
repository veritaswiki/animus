package uiapp

import (
	"fmt"
	"strings"
	"time"

	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

func (s *Studio) seedV02ShowcaseFixtures(now time.Time) {
	ts := now.Format(time.RFC3339)
	localHostID := "local-" + string(s.spec.Channel)
	remoteHostID := "worker-01"

	s.meshLocalHostID = localHostID
	s.meshHosts = []protocol.MeshHostSummary{
		{
			HostID:             localHostID,
			Hostname:           "workstation.example.com",
			OS:                 "darwin",
			Arch:               "arm64",
			Channel:            s.spec.Channel,
			Version:            s.version,
			Online:             true,
			Transport:          protocol.MeshTransportLocal,
			LastSeenAt:         ts,
			ActiveSessionCount: 2,
			Agents: []protocol.MeshAgentDescriptor{
				{
					AgentID:        localHostID + ":antigravity",
					HostID:         localHostID,
					Provider:       protocol.AcpProviderAntigravity,
					DisplayName:    "Antigravity ACP",
					Version:        s.version,
					Available:      true,
					Status:         protocol.MeshAgentReady,
					ActiveSessions: 1,
					Capabilities:   protocol.AcpProviderAntigravity.DefaultCapabilities(),
					Tags:           []string{"primary", "genui"},
				},
				{
					AgentID:        localHostID + ":claude-code",
					HostID:         localHostID,
					Provider:       protocol.AcpProviderClaudeCode,
					DisplayName:    "Claude Code ACP",
					Version:        "1.0.0",
					Available:      true,
					Status:         protocol.MeshAgentReady,
					ActiveSessions: 1,
					Capabilities:   protocol.AcpProviderClaudeCode.DefaultCapabilities(),
					Tags:           []string{"review"},
				},
				{
					AgentID:        localHostID + ":codex",
					HostID:         localHostID,
					Provider:       protocol.AcpProviderCodex,
					DisplayName:    "Codex ACP",
					Version:        "1.0.0",
					Available:      true,
					Status:         protocol.MeshAgentBusy,
					ActiveSessions: 0,
					Capabilities:   protocol.AcpProviderCodex.DefaultCapabilities(),
					Tags:           []string{"patch"},
				},
			},
		},
		{
			HostID:             remoteHostID,
			Hostname:           "worker-01.example.com",
			OS:                 "linux",
			Arch:               "x86_64",
			Channel:            s.spec.Channel,
			Version:            s.version,
			Online:             true,
			Transport:          protocol.MeshTransportRelayWS,
			EndpointURL:        protocol.Ptr("https://relay.example.com/a2a/worker-01"),
			LastSeenAt:         ts,
			ActiveSessionCount: 1,
			Agents: []protocol.MeshAgentDescriptor{
				{
					AgentID:        remoteHostID + ":antigravity",
					HostID:         remoteHostID,
					Provider:       protocol.AcpProviderAntigravity,
					DisplayName:    "Antigravity ACP",
					Version:        s.version,
					Available:      true,
					Status:         protocol.MeshAgentReady,
					ActiveSessions: 1,
					Capabilities:   protocol.AcpProviderAntigravity.DefaultCapabilities(),
					Tags:           []string{"remote"},
				},
				{
					AgentID:        remoteHostID + ":pi",
					HostID:         remoteHostID,
					Provider:       protocol.AcpProviderPi,
					DisplayName:    "Pi ACP",
					Version:        "0.5.0",
					Available:      true,
					Status:         protocol.MeshAgentReady,
					ActiveSessions: 0,
					Capabilities:   protocol.AcpProviderPi.DefaultCapabilities(),
					Tags:           []string{"fast"},
				},
				{
					AgentID:        remoteHostID + ":opencode",
					HostID:         remoteHostID,
					Provider:       protocol.AcpProviderOpenCode,
					DisplayName:    "OpenCode ACP",
					Version:        "0.9.0",
					Available:      true,
					Status:         protocol.MeshAgentReady,
					ActiveSessions: 0,
					Capabilities:   protocol.AcpProviderOpenCode.DefaultCapabilities(),
					Tags:           []string{"refactor"},
				},
				{
					AgentID:        remoteHostID + ":custom",
					HostID:         remoteHostID,
					Provider:       protocol.AcpProviderCustom,
					DisplayName:    "Custom ACP",
					Version:        "0.1.0",
					Available:      true,
					Status:         protocol.MeshAgentDegraded,
					ActiveSessions: 0,
					Capabilities:   protocol.AcpProviderCustom.DefaultCapabilities(),
					Tags:           []string{"custom"},
				},
			},
		},
	}
	s.expandedMeshHostID = localHostID
	s.selectedMeshHostID = localHostID
	s.selectedMeshAgentID = localHostID + ":antigravity"
	s.selectedMeshProvider = protocol.AcpProviderAntigravity

	idText := "Keep dev/stable channels physically isolated."
	ruleText := "Always verify Ed25519 attestation before consuming single-use nonce."
	goalText := "Operate multi-host ACP Mesh with zero KV-cache prefix drift."
	frame := protocol.AiMemoryFrame{
		FrameID:      "frame-local-001",
		CompiledAt:   ts,
		MaxBytes:     protocol.DefaultAiMemoryFrameMaxBytes,
		UsedBytes:    len(idText) + len(ruleText) + len(goalText),
		EvictedCount: 2,
		Slots: []protocol.AttentionFrameSlot{
			{
				SlotID:       "slot-id-001",
				Kind:         protocol.MemorySlotIdentityInvariant,
				Priority:     100,
				UtilityScore: 1.0,
				ByteLen:      len(idText),
				StablePrefix: true,
				Content:      idText,
				SourceRef:    protocol.Ptr("gene://c1/identity"),
			},
			{
				SlotID:       "slot-rule-001",
				Kind:         protocol.MemorySlotCausalRule,
				Priority:     92,
				UtilityScore: 0.94,
				ByteLen:      len(ruleText),
				StablePrefix: true,
				Content:      ruleText,
				SourceRef:    protocol.Ptr("memory://edge/edge-001"),
			},
			{
				SlotID:       "slot-goal-001",
				Kind:         protocol.MemorySlotActiveGoal,
				Priority:     78,
				UtilityScore: 0.88,
				ByteLen:      len(goalText),
				StablePrefix: false,
				Content:      goalText,
				SourceRef:    protocol.Ptr("session://sess-welcome"),
			},
		},
	}
	frame.PrefixHash = frame.ComputeStablePrefixHash()
	s.memoryFrame = &frame

	s.memoryGraph = &protocol.MemoryGraphResponse{
		TotalEdges:     3,
		FederatedEdges: 2,
		AvgUtility:     0.91,
		Edges: []protocol.CausalMemoryEdge{
			{
				EdgeID:              "edge-001",
				Symptom:             "Replay approval failed after partial write",
				RootCause:           "Nonce consumed before Ed25519 verification",
				Invariant:           "Verify Ed25519 signature before consuming single-use nonce",
				Verification:        "cargo test -p animus-daemon approval_verify_before_consume",
				BlastRadius:         "crates/animus-daemon/src/approvals.rs",
				UtilityScore:        0.94,
				SurpriseWeight:      0.82,
				PreventedFailures:   4,
				HitCount:            11,
				CreatedAt:           ts,
				LastUsedAt:          ts,
				AttributionVerdict:  protocol.VerdictAttributed,
				PromotedToFederated: true,
			},
			{
				EdgeID:              "edge-002",
				Symptom:             "KV-cache miss spike on dynamic goal injection",
				RootCause:           "Volatile slot emitted ahead of stable prefix invariants",
				Invariant:           "Sort all stablePrefix=true slots strictly before dynamic slots",
				Verification:        "go test ./internal/protocol -run TestGoldenV02",
				BlastRadius:         "crates/animus-core/src/ai_memory.rs",
				UtilityScore:        0.91,
				SurpriseWeight:      0.76,
				PreventedFailures:   3,
				HitCount:            8,
				CreatedAt:           ts,
				LastUsedAt:          ts,
				AttributionVerdict:  protocol.VerdictAttributed,
				PromotedToFederated: true,
			},
			{
				EdgeID:              "edge-003",
				Symptom:             "Antigravity quota trap from custom agent CLI flag",
				RootCause:           "Custom agent flag forwarded to Antigravity provider",
				Invariant:           "Enforce forbidCustomAgentFlag=true for Antigravity ACP",
				Verification:        "scripts/arch-check.sh",
				BlastRadius:         "crates/animus-acp/src/config.rs",
				UtilityScore:        0.88,
				SurpriseWeight:      0.80,
				PreventedFailures:   5,
				HitCount:            9,
				CreatedAt:           ts,
				LastUsedAt:          ts,
				AttributionVerdict:  protocol.VerdictAttributed,
				PromotedToFederated: false,
			},
		},
		Skills: []protocol.SkillIndexEntry{
			{
				SkillID:    "skill-001",
				Name:       "golden-contract-sync",
				L0Summary:  "Verify cross-language Golden Contract fixtures",
				Triggers:   []string{"golden", "openapi"},
				L1Outline:  protocol.Ptr("1. Edit protocol 2. Verify golden JSON 3. Run gates"),
				L2URI:      protocol.Ptr("https://example.com/skills/golden-contract-sync.md"),
				TierLoaded: 1,
				UsageCount: 6,
			},
		},
	}

	diffHash := protocol.SHA256Hex([]byte("selfpr-showcase-diff-v02"))
	s.selfImproveRuns = []protocol.SelfPrRun{
		{
			RunID:               "selfpr-001",
			CreatedAt:           ts,
			UpdatedAt:           ts,
			Stage:               protocol.SelfPrStageAwaitingApproval,
			DryRun:              false,
			Provider:            protocol.AcpProviderAntigravity,
			WorktreeBranch:      protocol.Ptr("self-improve/defect-001"),
			DiffSHA256:          protocol.Ptr(diffHash),
			AttributionVerdict:  protocol.VerdictAttributed,
			PRURL:               protocol.Ptr("https://git.example.com/animus/animus/pull/42"),
			PRNumber:            protocol.Ptr(uint64(42)),
			KillDate:            protocol.Ptr(now.Add(21 * 24 * time.Hour).Format(time.RFC3339)),
			RevertRateBefore:    0.11,
			RevertRateAfter:     protocol.Ptr(0.02),
			ApprovalChallengeID: protocol.Ptr("apr-selfpr-001"),
			Summary:             "All 4 verification layers passed; ready for Guarded HITL approval",
			Defect: protocol.SelfCritiqueDefect{
				DefectID:         "defect-001",
				Source:           protocol.DefectSourceArchGateViolation,
				Severity:         protocol.DefectSeverityP1,
				Title:            "Enforce KV-cache stable prefix ordering in frame compiler",
				Description:      "Dynamic active goal slot appeared before causal invariant slot",
				FileHint:         protocol.Ptr("crates/animus-core/src/ai_memory.rs"),
				LineHint:         protocol.Ptr(uint32(128)),
				EvidenceHash:     protocol.SHA256Hex([]byte("defect-001-evidence")),
				DefinitionOfDone: "AiMemoryFrame::validate_budget() passes on all compiled frames",
				RecurrenceCount:  2,
				Score:            0.92,
			},
			VerificationLayers: []protocol.VerificationLayerResult{
				{Layer: protocol.LayerPrivacyScan, Passed: true, DurationMs: 95, Summary: "0 violations"},
				{Layer: protocol.LayerArchCheck, Passed: true, DurationMs: 410, Summary: "8/8 arch gates passed"},
				{Layer: protocol.LayerUnitAndContractTests, Passed: true, DurationMs: 2850, Summary: "All contract tests green"},
				{Layer: protocol.LayerShadowReplay, Passed: true, DurationMs: 1740, Summary: "Attribution: attributed"},
			},
		},
	}
}

func buildOfflineMeshDispatchResponse(hostID, agentID string, provider protocol.AcpProviderKind, sessID string, action protocol.MeshControlAction, prompt string) *protocol.MeshDispatchResponse {
	if agentID == "" {
		agentID = hostID + ":" + string(provider)
	}
	sev := protocol.SeverityInfo
	return &protocol.MeshDispatchResponse{
		DispatchID: fmt.Sprintf("disp-local-%d", time.Now().UnixNano()),
		HostID:     hostID,
		AgentID:    agentID,
		Provider:   provider,
		SessionID:  sessID,
		Status:     protocol.MeshDispatchCompleted,
		Reply:      protocol.Ptr(fmt.Sprintf("Offline Mesh `%s` dispatched to **%s** (`%s`): %q", action, hostID, provider, prompt)),
		LatencyMs:  18,
		GenUiCards: []protocol.CardSchema{
			{
				SchemaVersion: "1.0",
				Title:         protocol.Ptr(fmt.Sprintf("Mesh %s · %s", strings.ToUpper(string(action)), provider.DisplayLabel())),
				Subtitle:      protocol.Ptr(fmt.Sprintf("%s · %s", hostID, sessID)),
				Blocks: []protocol.CardBlock{
					{
						Type:     protocol.BlockTypeSummary,
						Headline: fmt.Sprintf("Targeted %s on %s", provider.DisplayLabel(), hostID),
						Body:     fmt.Sprintf("Action %q queued in offline preview. Start animus-daemon to execute across the live Agent Mesh.", action),
						Severity: &sev,
						Badges:   []string{hostID, string(provider), string(action)},
					},
				},
			},
		},
	}
}

func buildOfflineMeshControlResponse(hostID, agentID string, provider protocol.AcpProviderKind, sessID string, action protocol.MeshControlAction, sessionCount int) *protocol.MeshDispatchResponse {
	if agentID == "" {
		agentID = hostID + ":" + string(provider)
	}
	outSess := sessID
	if action == protocol.MeshActionFork {
		outSess = fmt.Sprintf("sess-fork-%d", sessionCount+1)
	}
	sev := protocol.SeveritySuccess
	if action == protocol.MeshActionInterrupt {
		sev = protocol.SeverityWarning
	}
	return &protocol.MeshDispatchResponse{
		DispatchID: fmt.Sprintf("ctrl-local-%d", time.Now().UnixNano()),
		HostID:     hostID,
		AgentID:    agentID,
		Provider:   provider,
		SessionID:  outSess,
		Status:     protocol.MeshDispatchCompleted,
		LatencyMs:  12,
		GenUiCards: []protocol.CardSchema{
			{
				SchemaVersion: "1.0",
				Title:         protocol.Ptr(fmt.Sprintf("Mesh Session %s", strings.ToUpper(string(action)))),
				Subtitle:      protocol.Ptr(fmt.Sprintf("%s · %s · %s", hostID, provider, outSess)),
				Blocks: []protocol.CardBlock{
					{
						Type:     protocol.BlockTypeSummary,
						Headline: fmt.Sprintf("Session %s executed (%s)", action, outSess),
						Body:     fmt.Sprintf("Interactive control verb `%s` completed for %s on %s.", action, provider.DisplayLabel(), hostID),
						Severity: &sev,
						Badges:   []string{hostID, string(provider), string(action)},
					},
				},
			},
		},
	}
}

func buildOfflineSelfPrDryRun(seq int, provider protocol.AcpProviderKind) protocol.SelfPrRun {
	now := time.Now().UTC()
	ts := now.Format(time.RFC3339)
	id := fmt.Sprintf("selfpr-dry-%03d", seq)
	return protocol.SelfPrRun{
		RunID:              id,
		CreatedAt:          ts,
		UpdatedAt:          ts,
		Stage:              protocol.SelfPrStageDryRunComplete,
		DryRun:             true,
		Provider:           provider,
		WorktreeBranch:     protocol.Ptr("self-improve/" + id),
		DiffSHA256:         protocol.Ptr(protocol.SHA256Hex([]byte(id))),
		AttributionVerdict: protocol.VerdictAttributed,
		KillDate:           protocol.Ptr(now.Add(14 * 24 * time.Hour).Format(time.RFC3339)),
		RevertRateBefore:   0.09,
		RevertRateAfter:    protocol.Ptr(0.03),
		Summary:            "Dry-run self-critique passed all 4 verification layers (no branch pushed)",
		Defect: protocol.SelfCritiqueDefect{
			DefectID:         fmt.Sprintf("defect-dry-%03d", seq),
			Source:           protocol.DefectSourceTranscriptFailure,
			Severity:         protocol.DefectSeverityP2,
			Title:            "Compact retry backoff jitter on Mesh relay reconnect",
			Description:      "Simulated dry-run diagnosis from offline showcase telemetry",
			FileHint:         protocol.Ptr("desktop/internal/uiapp/stream.go"),
			LineHint:         protocol.Ptr(uint32(84)),
			EvidenceHash:     protocol.SHA256Hex([]byte("evidence-" + id)),
			DefinitionOfDone: "Reconnect jitter stays strictly bounded within backoff ceiling",
			RecurrenceCount:  1,
			Score:            0.84,
		},
		VerificationLayers: []protocol.VerificationLayerResult{
			{Layer: protocol.LayerPrivacyScan, Passed: true, DurationMs: 80, Summary: "0 violations"},
			{Layer: protocol.LayerArchCheck, Passed: true, DurationMs: 390, Summary: "8/8 arch gates passed"},
			{Layer: protocol.LayerUnitAndContractTests, Passed: true, DurationMs: 2100, Summary: "Unit & golden suites green"},
			{Layer: protocol.LayerShadowReplay, Passed: true, DurationMs: 1200, Summary: "Attribution: attributed"},
		},
	}
}
