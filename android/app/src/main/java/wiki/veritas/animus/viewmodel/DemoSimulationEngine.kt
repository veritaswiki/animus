package wiki.veritas.animus.viewmodel

import java.time.Instant
import java.time.ZoneOffset
import java.time.format.DateTimeFormatter
import wiki.veritas.animus.data.DemoFixtures
import wiki.veritas.animus.protocol.CardBlock
import wiki.veritas.animus.protocol.CardSchema
import wiki.veritas.animus.protocol.KpiItem
import wiki.veritas.animus.protocol.KpiTone
import wiki.veritas.animus.protocol.LocusCapabilityMask
import wiki.veritas.animus.protocol.LocusRole
import wiki.veritas.animus.protocol.MemoryDecayReport
import wiki.veritas.animus.protocol.MeshControlAction
import wiki.veritas.animus.protocol.MitosisStage
import wiki.veritas.animus.protocol.MitosisStepRecord
import wiki.veritas.animus.protocol.MitosisUpgradeRun
import wiki.veritas.animus.protocol.NoemaLocusDescriptor
import wiki.veritas.animus.protocol.NoemaTopologyResponse
import wiki.veritas.animus.protocol.SelfPrStage
import wiki.veritas.animus.protocol.Severity
import wiki.veritas.animus.protocol.SovereigntyLease
import wiki.veritas.animus.protocol.ThinkingSummary
import wiki.veritas.animus.protocol.ToolActivityGroup
import wiki.veritas.animus.protocol.ToolActivityStep

internal object DemoSimulationEngine {
    private val shortTimeFmt = DateTimeFormatter.ofPattern("HH:mm").withZone(ZoneOffset.UTC)

    fun nowShortTime(): String = shortTimeFmt.format(Instant.now())
    fun nowIso(): String = Instant.now().toString()

    fun initialDemoState(): AnimusUiState = AnimusUiState(
        chatTurns = DemoFixtures.initialChatTurns(),
        meshHosts = DemoFixtures.meshHosts(),
        topology = DemoFixtures.topology(),
        contextMeter = DemoFixtures.contextMeter(),
        memoryFrame = DemoFixtures.memoryFrame(),
        memoryGraph = DemoFixtures.memoryGraph(),
        pendingApprovals = DemoFixtures.pendingApprovals(),
        selfPrRuns = DemoFixtures.selfPrRuns(),
    )

    fun buildDemoReply(
        state: AnimusUiState,
        turnId: String,
        prompt: String,
        hostId: String,
        agentDisplay: String,
        action: MeshControlAction,
    ): AnimusUiState {
        val epoch = state.topology?.currentFencingEpoch ?: 9L
        val reply = ChatTurnItem(
            turnId = turnId,
            role = ChatMessageRole.Assistant,
            text = "Executed [${action.name.lowercase()}] on $hostId ($agentDisplay) for: \"$prompt\".",
            timestamp = nowShortTime(),
            hostId = hostId,
            agentName = agentDisplay,
            thinkingSummary = ThinkingSummary(
                sessionId = "sess-demo-001",
                turnId = turnId,
                summary = "Routed ${action.name.lowercase()} across $hostId with stable KV prefix preserved.",
                durationMs = 310,
                fullTextLen = 196,
            ),
            thinkingDetail = "1. Validated host $hostId online & agent $agentDisplay ready.\n" +
                "2. Bound request to active Fencing Epoch $epoch.\n" +
                "3. Returned structured Tier 1 summary card.",
            toolGroups = listOf(
                ToolActivityGroup(
                    sessionId = "sess-demo-001",
                    turnId = turnId,
                    groupId = "grp-$turnId",
                    status = "completed",
                    semanticLabel = "Dispatched 1 ${action.name.lowercase()} call",
                    completedCount = 1,
                    totalCount = 1,
                    durationMs = 142,
                    steps = listOf(
                        ToolActivityStep(
                            stepId = "step-$turnId-1",
                            category = "mesh",
                            title = "${action.name} on $agentDisplay",
                            target = hostId,
                            status = "completed",
                            exitCode = 0,
                            durationMs = 142,
                        ),
                    ),
                ),
            ),
            genUiCard = CardSchema(
                schemaVersion = "1.0",
                title = "Dispatch Complete",
                subtitle = "$hostId · $agentDisplay",
                blocks = listOf(
                    CardBlock.Summary(
                        headline = "${action.name} acknowledged",
                        body = "Processed cleanly in Demo Showcase mode with zero dropped packets.",
                        severity = Severity.Success,
                        badges = listOf(action.name.lowercase(), hostId),
                    ),
                    CardBlock.KpiRow(
                        items = listOf(
                            KpiItem(label = "Latency", value = "142 ms", tone = KpiTone.Positive),
                            KpiItem(label = "Epoch", value = "$epoch", tone = KpiTone.Neutral),
                        ),
                    ),
                ),
            ),
        )
        val nextMeter = state.contextMeter?.let {
            it.copy(
                turn = it.turn + 1,
                inputTokens = it.inputTokens + 1_200,
                cacheReadTokens = it.cacheReadTokens + 1_080,
            )
        }
        return state.copy(
            chatTurns = state.chatTurns + reply,
            contextMeter = nextMeter,
            isSending = false,
        )
    }

    fun spawnLoci(
        current: NoemaTopologyResponse,
        count: Int,
        startSeq: Int,
    ): Pair<NoemaTopologyResponse, String> {
        val now = nowIso()
        val spawned = (0 until count).map { offset ->
            val id = "locus-fork-${(startSeq + offset).toString().padStart(2, '0')}"
            NoemaLocusDescriptor(
                locusId = id,
                fieldRootId = current.fieldRootId,
                entityName = current.entityName,
                hostId = if (offset % 2 == 0) "brain-01" else "laptop-02",
                role = LocusRole.Fork,
                fencingEpoch = current.currentFencingEpoch,
                lineageDepth = 1,
                parentLocusId = current.primeLocusId,
                ed25519PublicKeyB64 = "F8t5-ytBIPKx7GXkGY1uCLKOgT_rAeSkAIObheGAgM4",
                x25519PublicKeyB64 = "IZ5NgA2paNKl_LAJx4T0dGxxOO257khEtznoMLBc9CQ",
                version = "0.3.0",
                cognitivePrefixHash = DemoFixtures.DEMO_PREFIX_HASH,
                ratchetStep = 1,
                activeSessions = 0,
                healthy = true,
                capabilities = LocusCapabilityMask(
                    canReadMemory = true,
                    canMutateCode = true,
                    canPromotePrime = true,
                ),
                spawnedAt = now,
                lastHeartbeatAt = now,
            )
        }
        val updatedLoci = current.loci + spawned
        val activeCount = updatedLoci.count { it.role.isActive() }
        val updated = current.copy(
            loci = updatedLoci,
            totalParallelLoci = activeCount,
            maxLineageDepth = maxOf(current.maxLineageDepth, 1),
        )
        return updated to "+$count parallel loci spawned ($activeCount active)"
    }

    fun promoteLocus(
        current: NoemaTopologyResponse,
        locusId: String,
    ): Pair<NoemaTopologyResponse, String> {
        val nextEpoch = current.currentFencingEpoch + 1
        val now = nowIso()
        val updatedLoci = current.loci.map { locus ->
            when (locus.locusId) {
                locusId -> locus.copy(
                    role = LocusRole.Prime,
                    fencingEpoch = nextEpoch,
                    ratchetStep = locus.ratchetStep + 1,
                    capabilities = LocusCapabilityMask.sovereignFull(),
                    lastHeartbeatAt = now,
                )
                current.primeLocusId -> locus.copy(
                    role = LocusRole.Standby,
                    fencingEpoch = nextEpoch,
                    lastHeartbeatAt = now,
                )
                else -> locus.copy(fencingEpoch = nextEpoch)
            }
        }
        val lease = SovereigntyLease(
            leaseId = "lease-epoch-$nextEpoch",
            fieldRootId = current.fieldRootId,
            holderLocusId = locusId,
            previousPrimeId = current.primeLocusId,
            fencingEpoch = nextEpoch,
            issuedAt = now,
            expiresAt = now,
            reason = "Operator promoted $locusId to Prime sovereignty",
            signatureB64 = "e4FoPKZg6a3cFmfajGgfVS9aDC95BV1qEptddtDXc1H7UAGYgSHvH0JZtSbXA14SSMue0ez0L7TMJ9qva6HBDg",
        )
        val updated = current.copy(
            currentFencingEpoch = nextEpoch,
            primeLocusId = locusId,
            activeLease = lease,
            loci = updatedLoci,
        )
        return updated to "Promoted $locusId → Prime (Epoch $nextEpoch)"
    }

    fun retireLocus(
        current: NoemaTopologyResponse,
        locusId: String,
    ): Pair<NoemaTopologyResponse, String> {
        val updatedLoci = current.loci.map { locus ->
            if (locus.locusId == locusId) locus.copy(role = LocusRole.Retired, activeSessions = 0)
            else locus
        }
        val activeCount = updatedLoci.count { it.role.isActive() }
        return current.copy(loci = updatedLoci, totalParallelLoci = activeCount) to
            "Retired $locusId ($activeCount active)"
    }

    fun runLivingMitosis(
        current: NoemaTopologyResponse,
        runId: String,
        simulateFailure: Boolean,
    ): Pair<NoemaTopologyResponse, String> {
        val startEpoch = current.currentFencingEpoch
        val shadowId = current.loci.firstOrNull {
            it.locusId != current.primeLocusId && it.role.isActive()
        }?.locusId ?: "locus-shadow-01"
        val now = nowIso()

        val endEpoch: Long
        val stage: MitosisStage
        val activeSovereign: String
        val rolledBack: Boolean
        val summary: String
        val steps: List<MitosisStepRecord>

        if (!simulateFailure) {
            val eMid = startEpoch + 1
            endEpoch = startEpoch + 2
            stage = MitosisStage.PrimaryReclaimed
            activeSovereign = current.primeLocusId
            rolledBack = false
            summary = "Living Mitosis completed with 0 dropped requests (Epoch $startEpoch → $eMid → $endEpoch)"
            steps = listOf(
                MitosisStepRecord(MitosisStage.CheckpointStreaming, nowShortTime(), "Streamed encrypted NSRP checkpoint", startEpoch, 8),
                MitosisStepRecord(MitosisStage.ShadowActingPrime, nowShortTime(), "Shadow $shadowId assumed ActingPrime", eMid, 6),
                MitosisStepRecord(MitosisStage.PrimaryUpgrading, nowShortTime(), "Primary binary upgraded live", eMid, 190),
                MitosisStepRecord(MitosisStage.PrimaryReclaimed, nowShortTime(), "Primary reclaimed sovereignty (0 dropped)", endEpoch, 4),
            )
        } else {
            endEpoch = startEpoch + 1
            stage = MitosisStage.RolledBackToShadow
            activeSovereign = shadowId
            rolledBack = true
            summary = "Candidate failed readiness probe; shadow $shadowId retained ActingPrime (0 dropped)"
            steps = listOf(
                MitosisStepRecord(MitosisStage.ShadowActingPrime, nowShortTime(), "Shadow $shadowId serving live traffic", endEpoch, 6),
                MitosisStepRecord(MitosisStage.RolledBackToShadow, nowShortTime(), "Automatic zero-downtime failover retained shadow", endEpoch, 5),
            )
        }

        val run = MitosisUpgradeRun(
            runId = runId,
            fieldRootId = current.fieldRootId,
            stage = stage,
            primaryLocusId = current.primeLocusId,
            shadowLocusId = shadowId,
            activeSovereignLocusId = activeSovereign,
            startEpoch = startEpoch,
            currentEpoch = endEpoch,
            checkpointEnvelopeId = "env-ckpt-$runId",
            deltaEnvelopeId = if (rolledBack) null else "env-delta-$runId",
            droppedRequests = 0,
            handoverLatencyMs = if (rolledBack) 11 else 16,
            rolledBack = rolledBack,
            steps = steps,
            startedAt = now,
            updatedAt = now,
            summary = summary,
        )

        val updatedLoci = current.loci.map { locus ->
            when {
                rolledBack && locus.locusId == shadowId ->
                    locus.copy(role = LocusRole.ActingPrime, fencingEpoch = endEpoch, ratchetStep = locus.ratchetStep + 1)
                rolledBack && locus.locusId == current.primeLocusId ->
                    locus.copy(role = LocusRole.Standby, fencingEpoch = endEpoch)
                else -> locus.copy(fencingEpoch = endEpoch, ratchetStep = locus.ratchetStep + 1)
            }
        }

        val updated = current.copy(
            currentFencingEpoch = endEpoch,
            primeLocusId = activeSovereign,
            loci = updatedLoci,
            mitosisRuns = listOf(run) + current.mitosisRuns,
        )
        return updated to summary
    }

    fun applyHotReload(state: AnimusUiState): AnimusUiState {
        val nextGen = state.hotReloadGeneration + 1
        val updatedRuns = state.selfPrRuns.map { run ->
            if (run.stage == SelfPrStage.AwaitingApproval && run.allGatesPassed()) {
                run.copy(stage = SelfPrStage.HotReloaded)
            } else {
                run
            }
        }
        return state.copy(
            hotReloadGeneration = nextGen,
            selfPrRuns = updatedRuns,
            statusBanner = "Hot Reload complete (Generation #$nextGen)",
        )
    }

    fun evaluateDecay(state: AnimusUiState): AnimusUiState {
        val edges = state.memoryGraph?.edges.orEmpty()
        val avg = edges.map { it.utilityScore }.average().takeIf { !it.isNaN() } ?: 0.9
        return state.copy(
            lastDecayReport = MemoryDecayReport(
                evaluatedEdges = edges.size,
                decayedEdges = 0,
                prunedEdges = 0,
                preservedInvariants = edges.size,
                avgUtilityBefore = avg,
                avgUtilityAfter = avg,
                dryRun = true,
            ),
            statusBanner = "Decay check complete: ${edges.size} invariants preserved",
        )
    }
}
