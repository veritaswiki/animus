package wiki.veritas.animus

import java.io.File
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNotNull
import kotlin.test.assertTrue
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import org.junit.Test
import wiki.veritas.animus.protocol.AiMemoryFrame
import wiki.veritas.animus.protocol.AnimusChannel
import wiki.veritas.animus.protocol.AnimusJson
import wiki.veritas.animus.protocol.ApprovalDecideRequest
import wiki.veritas.animus.protocol.CausalMemoryEdge
import wiki.veritas.animus.protocol.DaemonStreamEvent
import wiki.veritas.animus.protocol.HealthResponse
import wiki.veritas.animus.protocol.HotReloadReport
import wiki.veritas.animus.protocol.LocusLineageCert
import wiki.veritas.animus.protocol.LocusPromoteResponse
import wiki.veritas.animus.protocol.LocusRetireResponse
import wiki.veritas.animus.protocol.LocusRole
import wiki.veritas.animus.protocol.LocusSpawnRequest
import wiki.veritas.animus.protocol.LocusSpawnResponse
import wiki.veritas.animus.protocol.MemoryDecayReport
import wiki.veritas.animus.protocol.MemoryGraphResponse
import wiki.veritas.animus.protocol.MeshAgentsResponse
import wiki.veritas.animus.protocol.MeshDispatchRequest
import wiki.veritas.animus.protocol.MeshDispatchResponse
import wiki.veritas.animus.protocol.MeshHostSummary
import wiki.veritas.animus.protocol.MeshHostsResponse
import wiki.veritas.animus.protocol.MitosisStage
import wiki.veritas.animus.protocol.MitosisUpgradeRun
import wiki.veritas.animus.protocol.NOEMA_CIPHER_PROTOCOL
import wiki.veritas.animus.protocol.NoemaEnvelopeAck
import wiki.veritas.animus.protocol.NoemaHandshakeAck
import wiki.veritas.animus.protocol.NoemaHandshakeInit
import wiki.veritas.animus.protocol.NoemaSealedEnvelope
import wiki.veritas.animus.protocol.NoemaTopologyResponse
import wiki.veritas.animus.protocol.OpsStatusResponse
import wiki.veritas.animus.protocol.RolloverResponse
import wiki.veritas.animus.protocol.SelfImproveResponse
import wiki.veritas.animus.protocol.SelfPrRun
import wiki.veritas.animus.protocol.SovereigntyLease
import wiki.veritas.animus.protocol.ThinkingDisplayMode
import wiki.veritas.animus.protocol.UiLanguage
import wiki.veritas.animus.protocol.UiPreferences
import wiki.veritas.animus.protocol.UiThemeMode
import wiki.veritas.animus.protocol.WidgetActionResponse

class GoldenContractsTest {

    private fun loadGolden(filename: String): JsonObject {
        val candidates = listOf(
            File("../../contracts/golden/$filename"),
            File("../contracts/golden/$filename"),
            File("contracts/golden/$filename"),
        )
        val file = candidates.firstOrNull { it.isFile }
            ?: error("Could not locate contracts/golden/$filename from cwd=${File(".").absolutePath}")
        return AnimusJson.parseToJsonElement(file.readText(Charsets.UTF_8)).jsonObject
    }

    @Test
    fun daemonApiGoldenFixtureRoundtripsAllEventsAndPreferences() {
        val doc = loadGolden("daemon-api.json")

        val health = AnimusJson.decodeFromJsonElement<HealthResponse>(doc.getValue("healthResponse"))
        assertEquals("ok", health.status)
        assertEquals(AnimusChannel.Dev, health.channel)

        val ops = AnimusJson.decodeFromJsonElement<OpsStatusResponse>(doc.getValue("opsStatusResponse"))
        assertEquals("animus-daemon-dev", ops.daemonBinaryName)

        val rollover = AnimusJson.decodeFromJsonElement<RolloverResponse>(doc.getValue("rolloverResponse"))
        assertEquals("sess-golden-002", rollover.newSessionId)

        val widgetRes = AnimusJson.decodeFromJsonElement<WidgetActionResponse>(doc.getValue("widgetActionResponse"))
        assertTrue(widgetRes.accepted)

        val decideReq = AnimusJson.decodeFromJsonElement<ApprovalDecideRequest>(doc.getValue("approvalDecideRequest"))
        assertEquals("approve", decideReq.decision)
        assertNotNull(decideReq.attestation)

        val prefs = AnimusJson.decodeFromJsonElement<UiPreferences>(doc.getValue("uiPreferences"))
        assertEquals(UiLanguage.ZhCn, prefs.language)
        assertEquals(UiThemeMode.Dark, prefs.theme)
        assertEquals(ThinkingDisplayMode.AutoCollapse, prefs.thinkingDisplay)
        assertTrue(prefs.inspectorVisible)

        val thinkingDelta = AnimusJson.decodeFromJsonElement<DaemonStreamEvent>(doc.getValue("thinkingDelta"))
        assertTrue(thinkingDelta is DaemonStreamEvent.ThinkingDelta)
        assertEquals(180L, thinkingDelta.elapsedMs)

        val thinkingSummary = AnimusJson.decodeFromJsonElement<DaemonStreamEvent>(doc.getValue("thinkingSummary"))
        assertTrue(thinkingSummary is DaemonStreamEvent.ThinkingSummary)
        assertEquals(920L, thinkingSummary.durationMs)

        val toolGroup = AnimusJson.decodeFromJsonElement<DaemonStreamEvent>(doc.getValue("toolActivityGroup"))
        assertTrue(toolGroup is DaemonStreamEvent.ToolActivityGroup)
        assertEquals(2, toolGroup.steps.size)
        assertEquals(0, toolGroup.steps[1].exitCode)

        val streamEvents = doc.getValue("streamEvents").jsonArray.map {
            AnimusJson.decodeFromJsonElement<DaemonStreamEvent>(it)
        }
        assertEquals(12, streamEvents.size)
        val genUiCardEvent = streamEvents.filterIsInstance<DaemonStreamEvent.GenUiCardEvent>().single()
        assertEquals(7, genUiCardEvent.card.blocks.size)
    }

    @Test
    fun v02MeshMemoryEvolveGoldenContractsAndInvariants() {
        val doc = loadGolden("v02-mesh-memory-evolve.json")

        val hostSummary = AnimusJson.decodeFromJsonElement<MeshHostSummary>(doc.getValue("meshHostSummary"))
        assertTrue(hostSummary.online)
        assertEquals(2, hostSummary.agents.size)

        val hostsRes = AnimusJson.decodeFromJsonElement<MeshHostsResponse>(doc.getValue("meshHostsResponse"))
        assertEquals(1, hostsRes.onlineHosts)
        assertEquals(2, hostsRes.totalAgents)

        val agentsRes = AnimusJson.decodeFromJsonElement<MeshAgentsResponse>(doc.getValue("meshAgentsResponse"))
        assertEquals("host-01", agentsRes.hostId)

        val dispatchReq = AnimusJson.decodeFromJsonElement<MeshDispatchRequest>(doc.getValue("meshDispatchRequest"))
        assertEquals("host-01", dispatchReq.targetHostId)

        val dispatchRes = AnimusJson.decodeFromJsonElement<MeshDispatchResponse>(doc.getValue("meshDispatchResponse"))
        assertEquals(1, dispatchRes.genuiCards.size)

        val validFrame = AnimusJson.decodeFromJsonElement<AiMemoryFrame>(doc.getValue("aiMemoryFrame"))
        assertTrue(validFrame.validateBudget(), "Golden AiMemoryFrame must pass validateBudget()")
        assertEquals(validFrame.prefixHash, validFrame.computeStablePrefixHash())

        val invalidFrames = doc.getValue("aiMemoryFrameInvalidCases").jsonArray.map {
            AnimusJson.decodeFromJsonElement<AiMemoryFrame>(it)
        }
        assertEquals(2, invalidFrames.size)
        invalidFrames.forEach { badFrame ->
            assertFalse(
                badFrame.validateBudget(),
                "Invalid frame '${badFrame.frameId}' must fail validateBudget()",
            )
        }

        val causalEdge = AnimusJson.decodeFromJsonElement<CausalMemoryEdge>(doc.getValue("causalMemoryEdge"))
        assertTrue(causalEdge.isEligibleForFederatedPromotion())

        val graphRes = AnimusJson.decodeFromJsonElement<MemoryGraphResponse>(doc.getValue("memoryGraphResponse"))
        assertEquals(1, graphRes.totalEdges)
        assertEquals(1, graphRes.skills.size)

        val decayReport = AnimusJson.decodeFromJsonElement<MemoryDecayReport>(doc.getValue("memoryDecayReport"))
        assertEquals(6, decayReport.preservedInvariants)

        val selfPrValid = AnimusJson.decodeFromJsonElement<SelfPrRun>(doc.getValue("selfPrRun"))
        assertTrue(selfPrValid.allGatesPassed(), "Valid golden SelfPrRun must pass allGatesPassed()")

        val invalidRuns = doc.getValue("selfPrRunInvalidCases").jsonArray.map {
            AnimusJson.decodeFromJsonElement<SelfPrRun>(it)
        }
        assertEquals(3, invalidRuns.size)
        invalidRuns.forEach { badRun ->
            assertFalse(
                badRun.allGatesPassed(),
                "Invalid SelfPrRun '${badRun.runId}' must fail allGatesPassed()",
            )
        }

        val selfImproveRes = AnimusJson.decodeFromJsonElement<SelfImproveResponse>(doc.getValue("selfImproveResponse"))
        assertEquals(1, selfImproveRes.diagnosedDefects)

        val reloadReport = AnimusJson.decodeFromJsonElement<HotReloadReport>(doc.getValue("hotReloadReport"))
        assertEquals(7L, reloadReport.generation)
    }

    @Test
    fun v03NoemaFieldCipherGoldenContractsAndSecurityInvariants() {
        val doc = loadGolden("v03-noema-field-cipher.json")

        val topology = AnimusJson.decodeFromJsonElement<NoemaTopologyResponse>(doc.getValue("noemaTopologyResponse"))
        assertEquals(NOEMA_CIPHER_PROTOCOL, topology.protocol)
        assertEquals(9L, topology.currentFencingEpoch)
        assertEquals(3, topology.loci.size)

        val spawnReq = AnimusJson.decodeFromJsonElement<LocusSpawnRequest>(doc.getValue("locusSpawnRequest"))
        assertTrue(spawnReq.validate().isSuccess)
        assertEquals(16, spawnReq.count)

        val spawnRes = AnimusJson.decodeFromJsonElement<LocusSpawnResponse>(doc.getValue("locusSpawnResponse"))
        assertEquals(3, spawnRes.totalActiveLoci)

        val promoteRes = AnimusJson.decodeFromJsonElement<LocusPromoteResponse>(doc.getValue("locusPromoteResponse"))
        assertEquals(LocusRole.Prime, promoteRes.newPrime.role)

        val retireRes = AnimusJson.decodeFromJsonElement<LocusRetireResponse>(doc.getValue("locusRetireResponse"))
        assertEquals(LocusRole.Retired, retireRes.retired.role)

        val leases = doc.getValue("sovereigntyLeases").jsonObject
        val shadowLease = AnimusJson.decodeFromJsonElement<SovereigntyLease>(leases.getValue("shadowActing"))
        val primaryLease = AnimusJson.decodeFromJsonElement<SovereigntyLease>(leases.getValue("primaryReclaimed"))
        assertTrue(primaryLease.supersedes(shadowLease))
        assertFalse(shadowLease.supersedes(primaryLease))

        val certChain = doc.getValue("lineageCertChain").jsonArray.map {
            AnimusJson.decodeFromJsonElement<LocusLineageCert>(it)
        }
        assertEquals(3, certChain.size)
        assertTrue(certChain[1].validateDelegationFrom(certChain[0]).isSuccess)
        assertTrue(certChain[2].validateDelegationFrom(certChain[0]).isSuccess)

        val escalatedCert = AnimusJson.decodeFromJsonElement<LocusLineageCert>(
            doc.getValue("invalidLineageEscalationCert"),
        )
        assertTrue(
            escalatedCert.validateDelegationFrom(certChain[1]).isFailure,
            "Capability escalation cert must be rejected",
        )

        val handshakeInit = AnimusJson.decodeFromJsonElement<NoemaHandshakeInit>(doc.getValue("handshakeInit"))
        assertTrue(handshakeInit.validateHeader().isSuccess)

        val handshakeAck = AnimusJson.decodeFromJsonElement<NoemaHandshakeAck>(doc.getValue("handshakeAck"))
        assertTrue(handshakeAck.validateHeader().isSuccess)

        val validEnvelope = AnimusJson.decodeFromJsonElement<NoemaSealedEnvelope>(doc.getValue("sealedEnvelope"))
        assertTrue(
            validEnvelope.validateEnvelopeHeader().isSuccess,
            "Valid sealedEnvelope must pass validateEnvelopeHeader()",
        )

        val invalidEnvelopes = doc.getValue("invalidSealedEnvelopes").jsonArray.map {
            AnimusJson.decodeFromJsonElement<NoemaSealedEnvelope>(it)
        }
        assertEquals(3, invalidEnvelopes.size)
        invalidEnvelopes.forEach { badEnv ->
            assertTrue(
                badEnv.validateEnvelopeHeader().isFailure,
                "Invalid envelope '${badEnv.envelopeId}' must fail validateEnvelopeHeader()",
            )
        }

        val envelopeAck = AnimusJson.decodeFromJsonElement<NoemaEnvelopeAck>(doc.getValue("envelopeAck"))
        assertTrue(envelopeAck.accepted && envelopeAck.relayBlind)

        val mitosisRun = AnimusJson.decodeFromJsonElement<MitosisUpgradeRun>(doc.getValue("mitosisUpgradeRun"))
        assertEquals(MitosisStage.PrimaryReclaimed, mitosisRun.stage)
        assertTrue(mitosisRun.isZeroDowntime())

        val rollbackRun = AnimusJson.decodeFromJsonElement<MitosisUpgradeRun>(doc.getValue("mitosisRollbackRun"))
        assertEquals(MitosisStage.RolledBackToShadow, rollbackRun.stage)
        assertTrue(rollbackRun.rolledBack)
        assertTrue(rollbackRun.isZeroDowntime())

        val invalidMitosisRuns = doc.getValue("invalidMitosisRuns").jsonArray.map {
            AnimusJson.decodeFromJsonElement<MitosisUpgradeRun>(it)
        }
        assertEquals(2, invalidMitosisRuns.size)
        invalidMitosisRuns.forEach { badRun ->
            assertFalse(
                badRun.isZeroDowntime(),
                "Invalid mitosis run '${badRun.runId}' must fail isZeroDowntime()",
            )
        }
    }
}
