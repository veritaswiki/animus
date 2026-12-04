package wiki.veritas.animus.data

import wiki.veritas.animus.BuildConfig
import wiki.veritas.animus.protocol.AcpProviderCapabilities
import wiki.veritas.animus.protocol.AcpProviderKind
import wiki.veritas.animus.protocol.ActionButton
import wiki.veritas.animus.protocol.ActionStyle
import wiki.veritas.animus.protocol.AiMemoryFrame
import wiki.veritas.animus.protocol.AnimusChannel
import wiki.veritas.animus.protocol.ApprovalLane
import wiki.veritas.animus.protocol.AttentionFrameSlot
import wiki.veritas.animus.protocol.AttributionVerdict
import wiki.veritas.animus.protocol.CardBlock
import wiki.veritas.animus.protocol.CardSchema
import wiki.veritas.animus.protocol.CausalMemoryEdge
import wiki.veritas.animus.protocol.ContextMeter
import wiki.veritas.animus.protocol.DefectSeverity
import wiki.veritas.animus.protocol.DefectSource
import wiki.veritas.animus.protocol.EvolutionProposal
import wiki.veritas.animus.protocol.GeneComponent
import wiki.veritas.animus.protocol.KpiItem
import wiki.veritas.animus.protocol.KpiTone
import wiki.veritas.animus.protocol.LocusCapabilityMask
import wiki.veritas.animus.protocol.LocusRole
import wiki.veritas.animus.protocol.MemoryGraphResponse
import wiki.veritas.animus.protocol.MemorySlotKind
import wiki.veritas.animus.protocol.MeshAgentDescriptor
import wiki.veritas.animus.protocol.MeshAgentStatus
import wiki.veritas.animus.protocol.MeshHostSummary
import wiki.veritas.animus.protocol.MeshHostsResponse
import wiki.veritas.animus.protocol.MeshTransportKind
import wiki.veritas.animus.protocol.MitosisStage
import wiki.veritas.animus.protocol.MitosisStepRecord
import wiki.veritas.animus.protocol.MitosisUpgradeRun
import wiki.veritas.animus.protocol.NOEMA_CIPHER_PROTOCOL
import wiki.veritas.animus.protocol.NoemaLocusDescriptor
import wiki.veritas.animus.protocol.NoemaTopologyResponse
import wiki.veritas.animus.protocol.SelfCritiqueDefect
import wiki.veritas.animus.protocol.SelfPrRun
import wiki.veritas.animus.protocol.SelfPrStage
import wiki.veritas.animus.protocol.Severity
import wiki.veritas.animus.protocol.SkillIndexEntry
import wiki.veritas.animus.protocol.SovereigntyLease
import wiki.veritas.animus.protocol.ThinkingSummary
import wiki.veritas.animus.protocol.ToolActivityGroup
import wiki.veritas.animus.protocol.ToolActivityStep
import wiki.veritas.animus.protocol.VerificationLayerKind
import wiki.veritas.animus.protocol.VerificationLayerResult
import wiki.veritas.animus.viewmodel.ChatMessageRole
import wiki.veritas.animus.viewmodel.ChatTurnItem

object DemoFixtures {
    const val DEMO_PREFIX_HASH: String =
        "5dee2b16fd597f367895b6cf1c61ba4273907ef5b911eaa744a08af465c42555"

    private val currentChannel: AnimusChannel =
        if (BuildConfig.ANIMUS_CHANNEL == "dev") AnimusChannel.Dev else AnimusChannel.Stable

    fun initialChatTurns(): List<ChatTurnItem> = listOf(
        ChatTurnItem(
            turnId = "turn-demo-1",
            role = ChatMessageRole.User,
            text = "Audit the cross-host fleet health, polycentric field epoch, and memory budget.",
            timestamp = "12:01",
            hostId = "brain-01",
            agentName = "Antigravity ACP",
        ),
        ChatTurnItem(
            turnId = "turn-demo-2",
            role = ChatMessageRole.Assistant,
            text = "All 2 Mesh hosts and 5 ACP engines are synchronized. Animus Field sovereignty is stable at Fencing Epoch 9 with zero dropped requests during the latest Living Mitosis upgrade.",
            timestamp = "12:01",
            hostId = "brain-01",
            agentName = "Antigravity ACP",
            thinkingSummary = ThinkingSummary(
                sessionId = "sess-demo-001",
                turnId = "turn-demo-2",
                summary = "Verified 5 ACP providers across 2 hosts, Fencing Epoch 9 lease parity, and 142 B / 3072 B memory frame invariants.",
                durationMs = 640,
                fullTextLen = 412,
            ),
            thinkingDetail = "1. Queried GET /api/v1/mesh/hosts across cloud-brain and macbook-air.\n" +
                "2. Checked Animus polycentric topology: Prime locus-prime-01 holds valid epoch 9 lease; Shadow standby verified cognitivePrefixHash.\n" +
                "3. Confirmed AI Memory Frame uses 142 / 3072 B with all stablePrefix slots strictly ordered first for 88% KV cache hit rate.",
            toolGroups = listOf(
                ToolActivityGroup(
                    sessionId = "sess-demo-001",
                    turnId = "turn-demo-2",
                    groupId = "grp-demo-01",
                    status = "completed",
                    semanticLabel = "Checked 2 hosts, verified 1 field topology & memory frame",
                    completedCount = 3,
                    totalCount = 3,
                    durationMs = 480,
                    steps = listOf(
                        ToolActivityStep(
                            stepId = "st-1",
                            category = "mesh",
                            title = "Inspect Mesh hosts & ACP pool",
                            target = "brain-01, laptop-02",
                            status = "completed",
                            exitCode = 0,
                            durationMs = 110,
                        ),
                        ToolActivityStep(
                            stepId = "st-2",
                            category = "read",
                            title = "Verify Fencing Epoch & NSRP ratchet",
                            target = "field-animus-01",
                            status = "completed",
                            exitCode = 0,
                            durationMs = 145,
                        ),
                        ToolActivityStep(
                            stepId = "st-3",
                            category = "test",
                            title = "Validate 3 KB memory budget & prefix order",
                            target = "frame-demo-001",
                            status = "completed",
                            exitCode = 0,
                            diffSummary = "142/3072 B",
                            durationMs = 225,
                        ),
                    ),
                ),
            ),
            genUiCard = CardSchema(
                schemaVersion = "1.0",
                title = "Animus Fleet & Field Snapshot",
                subtitle = "Always-On Tier 1 Native Card",
                blocks = listOf(
                    CardBlock.Summary(
                        headline = "Sovereignty Healthy · Zero-Downtime Ready",
                        body = "Relay-blind E2EE active across 3 concurrent loci with 1 guarded approval awaiting your review.",
                        severity = Severity.Success,
                        badges = listOf(BuildConfig.ANIMUS_CHANNEL, "epoch-9", "e2ee"),
                    ),
                    CardBlock.KpiRow(
                        items = listOf(
                            KpiItem(label = "ACP Engines", value = "5/5", delta = "2 hosts", tone = KpiTone.Positive),
                            KpiItem(label = "KV Cache", value = "88%", delta = "+4%", tone = KpiTone.Positive),
                            KpiItem(label = "Handover", value = "18 ms", delta = "0 drop", tone = KpiTone.Neutral),
                        ),
                    ),
                    CardBlock.CompareTable(
                        columns = listOf("Locus", "Role", "Host"),
                        rows = listOf(
                            listOf("locus-prime-01", "prime", "brain-01"),
                            listOf("locus-shadow-01", "standby", "laptop-02"),
                            listOf("locus-fork-01", "fork", "brain-01"),
                        ),
                        highlightColumn = 1,
                        caption = "Polycentric sovereignty topology",
                    ),
                    CardBlock.ActionBar(
                        actions = listOf(
                            ActionButton(
                                id = "field:mitosis",
                                label = "Run Living Mitosis",
                                style = ActionStyle.Primary,
                            ),
                            ActionButton(
                                id = "context:hot_reload",
                                label = "Hot Reload Genes",
                                style = ActionStyle.Secondary,
                            ),
                        ),
                    ),
                ),
            ),
        ),
    )

    fun meshHosts(): MeshHostsResponse = MeshHostsResponse(
        localHostId = "brain-01",
        onlineHosts = 2,
        totalAgents = 5,
        hosts = listOf(
            MeshHostSummary(
                hostId = "brain-01",
                hostname = "cloud-brain.example.com",
                os = "linux",
                arch = "x86_64",
                channel = currentChannel,
                version = BuildConfig.VERSION_NAME.substringBefore("-"),
                online = true,
                transport = MeshTransportKind.RelayWs,
                endpointUrl = "https://relay.example.com/a2a/brain-01",
                lastSeenAt = "2026-06-01T12:01:05Z",
                activeSessionCount = 3,
                agents = listOf(
                    MeshAgentDescriptor(
                        agentId = "brain-01:antigravity",
                        hostId = "brain-01",
                        provider = AcpProviderKind.Antigravity,
                        displayName = "Antigravity ACP",
                        version = "0.3.0",
                        available = true,
                        status = MeshAgentStatus.Ready,
                        activeSessions = 2,
                        capabilities = AcpProviderCapabilities(
                            streaming = true,
                            mcpHttp = true,
                            jsonSchemaOutput = true,
                            interactiveSteer = true,
                            forkSession = true,
                            forbidCustomAgentFlag = true,
                        ),
                        tags = listOf("primary", "genui"),
                    ),
                    MeshAgentDescriptor(
                        agentId = "brain-01:claude-code",
                        hostId = "brain-01",
                        provider = AcpProviderKind.ClaudeCode,
                        displayName = "Claude Code",
                        version = "1.0.0",
                        available = true,
                        status = MeshAgentStatus.Busy,
                        activeSessions = 1,
                        capabilities = AcpProviderCapabilities(
                            streaming = true,
                            mcpHttp = true,
                            jsonSchemaOutput = true,
                            interactiveSteer = true,
                            forkSession = true,
                        ),
                        tags = listOf("review"),
                    ),
                    MeshAgentDescriptor(
                        agentId = "brain-01:codex",
                        hostId = "brain-01",
                        provider = AcpProviderKind.Codex,
                        displayName = "Codex ACP",
                        version = "1.0.0",
                        available = true,
                        status = MeshAgentStatus.Ready,
                        activeSessions = 0,
                        capabilities = AcpProviderCapabilities(
                            streaming = true,
                            mcpHttp = true,
                            jsonSchemaOutput = true,
                            interactiveSteer = true,
                        ),
                        tags = listOf("patch"),
                    ),
                ),
            ),
            MeshHostSummary(
                hostId = "laptop-02",
                hostname = "macbook-air.example.com",
                os = "darwin",
                arch = "arm64",
                channel = currentChannel,
                version = BuildConfig.VERSION_NAME.substringBefore("-"),
                online = true,
                transport = MeshTransportKind.DirectA2a,
                endpointUrl = "https://relay.example.com/a2a/laptop-02",
                lastSeenAt = "2026-06-01T12:01:04Z",
                activeSessionCount = 1,
                agents = listOf(
                    MeshAgentDescriptor(
                        agentId = "laptop-02:pi",
                        hostId = "laptop-02",
                        provider = AcpProviderKind.Pi,
                        displayName = "Pi Agent",
                        version = "0.9.0",
                        available = true,
                        status = MeshAgentStatus.Ready,
                        activeSessions = 1,
                        capabilities = AcpProviderCapabilities(
                            streaming = true,
                            jsonSchemaOutput = true,
                            interactiveSteer = true,
                            forkSession = true,
                        ),
                        tags = listOf("local"),
                    ),
                    MeshAgentDescriptor(
                        agentId = "laptop-02:opencode",
                        hostId = "laptop-02",
                        provider = AcpProviderKind.OpenCode,
                        displayName = "OpenCode ACP",
                        version = "1.2.0",
                        available = true,
                        status = MeshAgentStatus.Ready,
                        activeSessions = 0,
                        capabilities = AcpProviderCapabilities(
                            streaming = true,
                            mcpHttp = true,
                            jsonSchemaOutput = true,
                            interactiveSteer = true,
                            forkSession = true,
                        ),
                        tags = listOf("sandbox"),
                    ),
                ),
            ),
        ),
    )

    fun topology(): NoemaTopologyResponse = NoemaTopologyResponse(
        entityName = "Animus",
        fieldRootId = "field-animus-01",
        protocol = NOEMA_CIPHER_PROTOCOL,
        currentFencingEpoch = 9,
        primeLocusId = "locus-prime-01",
        totalParallelLoci = 3,
        maxLineageDepth = 1,
        activeLease = SovereigntyLease(
            leaseId = "lease-epoch-09",
            fieldRootId = "field-animus-01",
            holderLocusId = "locus-prime-01",
            previousPrimeId = "locus-shadow-01",
            fencingEpoch = 9,
            issuedAt = "2026-06-01T12:01:05Z",
            expiresAt = "2026-06-01T12:31:05Z",
            reason = "Primary reclaimed sovereignty after encrypted delta sync",
            signatureB64 = "e4FoPKZg6a3cFmfajGgfVS9aDC95BV1qEptddtDXc1H7UAGYgSHvH0JZtSbXA14SSMue0ez0L7TMJ9qva6HBDg",
        ),
        loci = listOf(
            NoemaLocusDescriptor(
                locusId = "locus-prime-01",
                fieldRootId = "field-animus-01",
                entityName = "Animus",
                hostId = "brain-01",
                role = LocusRole.Prime,
                fencingEpoch = 9,
                lineageDepth = 0,
                ed25519PublicKeyB64 = "0EqyMnQrtKs6E2i9RhXk5tAiSrcaAWuvhSCjMsl3hzc",
                x25519PublicKeyB64 = "_y7kVgHsG2cxDHeQQEWFrmlzMe7hwfjPJBlzHB__Pms",
                bindAddr = "127.0.0.1:17420",
                version = "0.3.0",
                cognitivePrefixHash = DEMO_PREFIX_HASH,
                ratchetStep = 4,
                activeSessions = 3,
                healthy = true,
                capabilities = LocusCapabilityMask.sovereignFull(),
                spawnedAt = "2026-06-01T12:00:00Z",
                lastHeartbeatAt = "2026-06-01T12:01:05Z",
            ),
            NoemaLocusDescriptor(
                locusId = "locus-shadow-01",
                fieldRootId = "field-animus-01",
                entityName = "Animus",
                hostId = "laptop-02",
                role = LocusRole.Standby,
                fencingEpoch = 9,
                lineageDepth = 1,
                parentLocusId = "locus-prime-01",
                ed25519PublicKeyB64 = "oJql9HpnWYAv-VX43C0qFKXJnSO-l_hkEn_5ODRVpPA",
                x25519PublicKeyB64 = "OKtmS9hvd9fma92a4HkpE6lP2LM6EmACfktGwfSITGc",
                bindAddr = "127.0.0.1:17431",
                version = "0.3.0",
                cognitivePrefixHash = DEMO_PREFIX_HASH,
                ratchetStep = 4,
                activeSessions = 0,
                healthy = true,
                capabilities = LocusCapabilityMask.shadowStandby(),
                spawnedAt = "2026-06-01T12:00:05Z",
                lastHeartbeatAt = "2026-06-01T12:01:05Z",
            ),
            NoemaLocusDescriptor(
                locusId = "locus-fork-01",
                fieldRootId = "field-animus-01",
                entityName = "Animus",
                hostId = "brain-01",
                role = LocusRole.Fork,
                fencingEpoch = 9,
                lineageDepth = 1,
                parentLocusId = "locus-prime-01",
                ed25519PublicKeyB64 = "F8t5-ytBIPKx7GXkGY1uCLKOgT_rAeSkAIObheGAgM4",
                x25519PublicKeyB64 = "IZ5NgA2paNKl_LAJx4T0dGxxOO257khEtznoMLBc9CQ",
                version = "0.3.0",
                cognitivePrefixHash = DEMO_PREFIX_HASH,
                ratchetStep = 2,
                activeSessions = 1,
                healthy = true,
                capabilities = LocusCapabilityMask(
                    canReadMemory = true,
                    canMutateCode = true,
                ),
                spawnedAt = "2026-06-01T12:00:10Z",
                lastHeartbeatAt = "2026-06-01T12:01:05Z",
            ),
        ),
        mitosisRuns = listOf(
            MitosisUpgradeRun(
                runId = "mitosis-demo-001",
                fieldRootId = "field-animus-01",
                stage = MitosisStage.PrimaryReclaimed,
                primaryLocusId = "locus-prime-01",
                shadowLocusId = "locus-shadow-01",
                activeSovereignLocusId = "locus-prime-01",
                startEpoch = 7,
                currentEpoch = 9,
                checkpointEnvelopeId = "env-ckpt-001",
                deltaEnvelopeId = "env-delta-002",
                droppedRequests = 0,
                handoverLatencyMs = 18,
                rolledBack = false,
                startedAt = "2026-06-01T12:01:00Z",
                updatedAt = "2026-06-01T12:01:05Z",
                summary = "Zero-downtime upgrade completed across epochs 7 → 8 → 9",
                steps = listOf(
                    MitosisStepRecord(
                        stage = MitosisStage.CheckpointStreaming,
                        timestamp = "12:01:01",
                        detail = "Streamed encrypted NSRP checkpoint to standby shadow",
                        fencingEpoch = 7,
                        durationMs = 9,
                    ),
                    MitosisStepRecord(
                        stage = MitosisStage.ShadowActingPrime,
                        timestamp = "12:01:02",
                        detail = "Issued SovereigntyLease epoch=8 to locus-shadow-01",
                        fencingEpoch = 8,
                        durationMs = 6,
                    ),
                    MitosisStepRecord(
                        stage = MitosisStage.PrimaryReclaimed,
                        timestamp = "12:01:05",
                        detail = "Primary reclaimed sovereignty at epoch=9 (0 dropped)",
                        fencingEpoch = 9,
                        durationMs = 3,
                    ),
                ),
            ),
        ),
    )

    fun contextMeter(): ContextMeter = ContextMeter(
        sessionId = "sess-demo-001",
        turn = 6,
        inputTokens = 124_000,
        outputTokens = 4_800,
        cacheReadTokens = 109_120,
        contextWindowTokens = 1_000_000,
        rolloverRecommended = false,
    )

    fun memoryFrame(): AiMemoryFrame {
        val slots = listOf(
            AttentionFrameSlot(
                slotId = "slot-id-001",
                kind = MemorySlotKind.IdentityInvariant,
                priority = 100,
                utilityScore = 1.0,
                byteLen = 45,
                stablePrefix = true,
                content = "Keep dev/stable channels physically isolated.",
                sourceRef = "gene://c1/identity",
            ),
            AttentionFrameSlot(
                slotId = "slot-rule-001",
                kind = MemorySlotKind.CausalRule,
                priority = 90,
                utilityScore = 0.94,
                byteLen = 51,
                stablePrefix = true,
                content = "Always verify Ed25519 attestation before nonce use.",
                sourceRef = "memory://edge/edge-demo-001",
            ),
            AttentionFrameSlot(
                slotId = "slot-goal-001",
                kind = MemorySlotKind.ActiveGoal,
                priority = 75,
                utilityScore = 0.88,
                byteLen = 46,
                stablePrefix = false,
                content = "Verify cross-client parity across 4 platforms.",
                sourceRef = "session://sess-demo-001",
            ),
        )
        val base = AiMemoryFrame(
            frameId = "frame-demo-001",
            compiledAt = "2026-06-01T12:00:00Z",
            maxBytes = 3072,
            usedBytes = 142,
            prefixHash = "",
            slots = slots,
            evictedCount = 2,
        )
        return base.copy(prefixHash = base.computeStablePrefixHash())
    }

    fun memoryGraph(): MemoryGraphResponse = MemoryGraphResponse(
        totalEdges = 2,
        federatedEdges = 1,
        avgUtility = 0.91,
        edges = listOf(
            CausalMemoryEdge(
                edgeId = "edge-demo-001",
                symptom = "Replay approval failed after partial write",
                rootCause = "Nonce consumed prior to Ed25519 signature verification",
                invariant = "Verify Ed25519 signature before consuming single-use nonce",
                verification = "cargo test -p animus-daemon approval_verify_before_consume",
                blastRadius = "crates/animus-daemon/src/approvals.rs",
                utilityScore = 0.94,
                surpriseWeight = 0.82,
                preventedFailures = 4,
                hitCount = 11,
                createdAt = "2026-05-20T08:00:00Z",
                lastUsedAt = "2026-06-01T11:30:00Z",
                attributionVerdict = AttributionVerdict.Attributed,
                promotedToFederated = true,
            ),
            CausalMemoryEdge(
                edgeId = "edge-demo-002",
                symptom = "KV cache hit ratio dipped after frame recompile",
                rootCause = "Dynamic goal slot sorted ahead of stable causal rule",
                invariant = "Order all stablePrefix=true slots strictly before dynamic slots",
                verification = "AiMemoryFrame.validateBudget()",
                blastRadius = "crates/animus-core/src/ai_memory.rs",
                utilityScore = 0.88,
                surpriseWeight = 0.76,
                preventedFailures = 2,
                hitCount = 7,
                createdAt = "2026-05-28T09:15:00Z",
                lastUsedAt = "2026-06-01T11:55:00Z",
                attributionVerdict = AttributionVerdict.Attributed,
                promotedToFederated = false,
            ),
        ),
        skills = listOf(
            SkillIndexEntry(
                skillId = "skill-demo-001",
                name = "golden-contract-sync",
                l0Summary = "Verify cross-language Golden Contract fixtures across Rust, Go, Web, Android",
                triggers = listOf("golden", "contracts"),
                l1Outline = "1. Sync DTOs 2. Run invariant tests 3. Pass arch-check",
                l2Uri = "https://example.com/skills/golden-contract-sync.md",
                tierLoaded = 1,
                usageCount = 6,
            ),
        ),
    )

    fun pendingApprovals(): List<EvolutionProposal> = listOf(
        EvolutionProposal(
            proposalId = "prop-demo-001",
            component = GeneComponent.C8,
            title = "Enforce Stop hook GenUI card gate",
            rationale = "Ensure every final answer includes a deterministic structured summary card.",
            targetPath = "hooks/stop.toml",
            unifiedDiff = "-enforce = false\n+enforce = true",
            lane = ApprovalLane.Guarded,
            verdict = AttributionVerdict.Attributed,
            experimental = true,
            quantifiedGoal = "0 missed GenUI turns across 50 sessions",
            killDate = "2026-06-22",
            revertRate = 0.02,
            parentCasHash = "59d93e1d14938f9ea271be2478a26ad533f0f34b393af50c13b5d91ac7dd39a9",
            candidateCasHash = "2b5aa4aaeeafbd68b98ecb3ce7ba486c592c507f7d29adafc48338f7f3138be8",
            createdAt = "2026-06-01T12:00:00Z",
        ),
    )

    fun selfPrRuns(): List<SelfPrRun> = listOf(
        SelfPrRun(
            runId = "selfpr-demo-001",
            createdAt = "2026-06-01T12:00:00Z",
            updatedAt = "2026-06-01T12:04:30Z",
            stage = SelfPrStage.AwaitingApproval,
            dryRun = false,
            provider = AcpProviderKind.Antigravity,
            defect = SelfCritiqueDefect(
                defectId = "defect-demo-001",
                source = DefectSource.ArchGateViolation,
                severity = DefectSeverity.P1,
                title = "Enforce KV-cache stable prefix ordering in frame compiler",
                description = "Dynamic active goal slot appeared before causal invariant slot",
                fileHint = "crates/animus-core/src/ai_memory.rs",
                lineHint = 128,
                evidenceHash = "ffa58a6489f54ecb750ed593939e0d63ca2e4778d76e4030ae039f323d50325a",
                definitionOfDone = "AiMemoryFrame.validateBudget() passes on all compiled frames",
                recurrenceCount = 2,
                score = 0.92,
            ),
            worktreeBranch = "self-improve/defect-demo-001",
            diffSha256 = "9d8b0063a73eb71c04f4883dd7958abbefe0f521a5d8e9fcb385e0a659ad3ae5",
            attributionVerdict = AttributionVerdict.Attributed,
            verificationLayers = listOf(
                VerificationLayerResult(
                    layer = VerificationLayerKind.PrivacyScan,
                    passed = true,
                    durationMs = 95,
                    summary = "0 violations across workspace",
                ),
                VerificationLayerResult(
                    layer = VerificationLayerKind.ArchCheck,
                    passed = true,
                    durationMs = 410,
                    summary = "11/11 architecture gates passed",
                ),
                VerificationLayerResult(
                    layer = VerificationLayerKind.UnitAndContractTests,
                    passed = true,
                    durationMs = 2850,
                    summary = "Cross-language golden tests green",
                ),
                VerificationLayerResult(
                    layer = VerificationLayerKind.ShadowReplay,
                    passed = true,
                    durationMs = 1740,
                    summary = "Causal attribution: attributed",
                ),
            ),
            prNumber = 42,
            prUrl = "https://git.example.com/animus/animus/pull/42",
            killDate = "2026-06-22",
            revertRateBefore = 0.11,
            revertRateAfter = 0.02,
            approvalChallengeId = "apr-selfpr-demo-001",
            summary = "All 4 verification layers passed; ready for Guarded approval",
        ),
    )
}
