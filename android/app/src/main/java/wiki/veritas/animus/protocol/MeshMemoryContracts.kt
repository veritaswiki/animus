package wiki.veritas.animus.protocol

import java.security.MessageDigest
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonElement

const val DEFAULT_AI_MEMORY_FRAME_MAX_BYTES: Int = 3072

@Serializable
enum class AcpProviderKind(val wireName: String) {
    @SerialName("antigravity")
    Antigravity("antigravity"),

    @SerialName("claude-code")
    ClaudeCode("claude-code"),

    @SerialName("codex")
    Codex("codex"),

    @SerialName("pi")
    Pi("pi"),

    @SerialName("opencode")
    OpenCode("opencode"),

    @SerialName("custom")
    Custom("custom"),
}

@Serializable
data class AcpProviderCapabilities(
    val streaming: Boolean = false,
    val mcpHttp: Boolean = false,
    val jsonSchemaOutput: Boolean = false,
    val interactiveSteer: Boolean = false,
    val forkSession: Boolean = false,
    val forbidCustomAgentFlag: Boolean = false,
)

@Serializable
enum class MeshAgentStatus {
    @SerialName("ready")
    Ready,

    @SerialName("busy")
    Busy,

    @SerialName("offline")
    Offline,

    @SerialName("degraded")
    Degraded,
}

@Serializable
data class MeshAgentDescriptor(
    val agentId: String,
    val hostId: String,
    val provider: AcpProviderKind,
    val displayName: String,
    val version: String,
    val available: Boolean,
    val status: MeshAgentStatus,
    val activeSessions: Int = 0,
    val capabilities: AcpProviderCapabilities = AcpProviderCapabilities(),
    val tags: List<String> = emptyList(),
)

@Serializable
enum class MeshTransportKind {
    @SerialName("local")
    Local,

    @SerialName("relay_ws")
    RelayWs,

    @SerialName("direct_a2a")
    DirectA2a,
}

@Serializable
data class MeshHostSummary(
    val hostId: String,
    val hostname: String,
    val os: String,
    val arch: String,
    val channel: AnimusChannel,
    val version: String,
    val online: Boolean,
    val transport: MeshTransportKind,
    val endpointUrl: String? = null,
    val lastSeenAt: String,
    val agents: List<MeshAgentDescriptor> = emptyList(),
    val activeSessionCount: Int = 0,
)

@Serializable
data class MeshHostsResponse(
    val localHostId: String,
    val hosts: List<MeshHostSummary> = emptyList(),
    val totalAgents: Int,
    val onlineHosts: Int,
)

@Serializable
data class MeshAgentsResponse(
    val hostId: String,
    val agents: List<MeshAgentDescriptor> = emptyList(),
)

@Serializable
enum class MeshControlAction {
    @SerialName("prompt")
    Prompt,

    @SerialName("steer")
    Steer,

    @SerialName("interrupt")
    Interrupt,

    @SerialName("fork")
    Fork,

    @SerialName("attach")
    Attach,

    @SerialName("cancel")
    Cancel,
}

@Serializable
data class MeshDispatchRequest(
    val targetHostId: String,
    val targetProvider: AcpProviderKind = AcpProviderKind.Antigravity,
    val targetAgentId: String? = null,
    val sessionId: String? = null,
    val action: MeshControlAction = MeshControlAction.Prompt,
    val prompt: String? = null,
    val cwd: String? = null,
    val metadata: Map<String, JsonElement> = emptyMap(),
)

@Serializable
enum class MeshDispatchStatus {
    @SerialName("accepted")
    Accepted,

    @SerialName("running")
    Running,

    @SerialName("completed")
    Completed,

    @SerialName("failed")
    Failed,

    @SerialName("rejected")
    Rejected,
}

@Serializable
data class MeshDispatchResponse(
    val dispatchId: String,
    val hostId: String,
    val agentId: String,
    val provider: AcpProviderKind,
    val sessionId: String,
    val taskId: String? = null,
    val status: MeshDispatchStatus,
    val reply: String? = null,
    val genuiCards: List<GenUiCard> = emptyList(),
    val error: String? = null,
    val latencyMs: Long = 0,
)

@Serializable
data class MeshSessionControlRequest(
    val targetProvider: AcpProviderKind? = null,
    val targetAgentId: String? = null,
    val prompt: String? = null,
    val cwd: String? = null,
    val metadata: Map<String, JsonElement> = emptyMap(),
)

@Serializable
enum class MemorySlotKind(val wireName: String) {
    @SerialName("identity_invariant")
    IdentityInvariant("identity_invariant"),

    @SerialName("active_goal")
    ActiveGoal("active_goal"),

    @SerialName("causal_rule")
    CausalRule("causal_rule"),

    @SerialName("skill_pointer")
    SkillPointer("skill_pointer"),

    @SerialName("recent_outcome")
    RecentOutcome("recent_outcome"),

    @SerialName("federated_recall")
    FederatedRecall("federated_recall"),
}

@Serializable
data class AttentionFrameSlot(
    val slotId: String,
    val kind: MemorySlotKind,
    val priority: Int,
    val utilityScore: Double,
    val byteLen: Int,
    val stablePrefix: Boolean,
    val content: String,
    val sourceRef: String? = null,
)

@Serializable
data class AiMemoryFrame(
    val frameId: String,
    val compiledAt: String,
    val maxBytes: Int = DEFAULT_AI_MEMORY_FRAME_MAX_BYTES,
    val usedBytes: Int,
    val prefixHash: String,
    val slots: List<AttentionFrameSlot> = emptyList(),
    val evictedCount: Int = 0,
) {
    /**
     * Enforces Animus attention invariants:
     * 1. `usedBytes <= maxBytes` and cumulative slot bytes `<= maxBytes`.
     * 2. All `stablePrefix == true` slots strictly precede any `stablePrefix == false` slots.
     */
    fun validateBudget(): Boolean {
        if (usedBytes < 0 || maxBytes < 0 || usedBytes > maxBytes) return false
        var cumulative = 0L
        var seenDynamic = false
        for (slot in slots) {
            if (slot.byteLen < 0) return false
            cumulative += slot.byteLen.toLong()
            if (cumulative > maxBytes.toLong()) return false
            if (slot.stablePrefix) {
                if (seenDynamic) return false
            } else {
                seenDynamic = true
            }
        }
        return true
    }

    fun computeStablePrefixHash(): String {
        val sb = StringBuilder()
        slots.filter { it.stablePrefix }.forEach { slot ->
            sb.append(slot.slotId).append('\u0000')
            sb.append(slot.kind.wireName).append('\u0000')
            sb.append(slot.content).append('\n')
        }
        val digest = MessageDigest.getInstance("SHA-256")
            .digest(sb.toString().toByteArray(Charsets.UTF_8))
        return digest.joinToString(separator = "") { "%02x".format(it) }
    }
}

@Serializable
data class CausalMemoryEdge(
    val edgeId: String,
    val symptom: String,
    val rootCause: String,
    val invariant: String,
    val verification: String,
    val blastRadius: String,
    val utilityScore: Double,
    val surpriseWeight: Double,
    val preventedFailures: Int = 0,
    val hitCount: Int = 0,
    val createdAt: String,
    val lastUsedAt: String,
    val attributionVerdict: AttributionVerdict,
    val promotedToFederated: Boolean = false,
) {
    fun isEligibleForFederatedPromotion(): Boolean =
        attributionVerdict == AttributionVerdict.Attributed
}

@Serializable
data class SkillIndexEntry(
    val skillId: String,
    val name: String,
    val l0Summary: String,
    val triggers: List<String> = emptyList(),
    val l1Outline: String? = null,
    val l2Uri: String? = null,
    val tierLoaded: Int = 0,
    val usageCount: Int = 0,
)

@Serializable
data class MemoryGraphResponse(
    val edges: List<CausalMemoryEdge> = emptyList(),
    val skills: List<SkillIndexEntry> = emptyList(),
    val totalEdges: Int,
    val federatedEdges: Int,
    val avgUtility: Double,
)

@Serializable
data class MemoryDecayRequest(
    val halfLifeDays: Double = 14.0,
    val pruneThreshold: Double = 0.15,
    val dryRun: Boolean = false,
)

@Serializable
data class MemoryDecayReport(
    val evaluatedEdges: Int,
    val decayedEdges: Int,
    val prunedEdges: Int,
    val preservedInvariants: Int,
    val avgUtilityBefore: Double,
    val avgUtilityAfter: Double,
    val dryRun: Boolean,
)

@Serializable
enum class DefectSource {
    @SerialName("transcript_failure")
    TranscriptFailure,

    @SerialName("revert_telemetry")
    RevertTelemetry,

    @SerialName("impossible_log")
    ImpossibleLog,

    @SerialName("arch_gate_violation")
    ArchGateViolation,

    @SerialName("latency_regression")
    LatencyRegression,

    @SerialName("manual_audit")
    ManualAudit,
}

@Serializable
enum class DefectSeverity {
    @SerialName("p0")
    P0,

    @SerialName("p1")
    P1,

    @SerialName("p2")
    P2,

    @SerialName("p3")
    P3,
}

@Serializable
data class SelfCritiqueDefect(
    val defectId: String,
    val source: DefectSource,
    val severity: DefectSeverity,
    val title: String,
    val description: String,
    val fileHint: String? = null,
    val lineHint: Int? = null,
    val evidenceHash: String,
    val definitionOfDone: String,
    val recurrenceCount: Int = 0,
    val score: Double,
)

@Serializable
enum class VerificationLayerKind {
    @SerialName("privacy_scan")
    PrivacyScan,

    @SerialName("arch_check")
    ArchCheck,

    @SerialName("unit_and_contract_tests")
    UnitAndContractTests,

    @SerialName("shadow_replay")
    ShadowReplay,
}

@Serializable
data class VerificationLayerResult(
    val layer: VerificationLayerKind,
    val passed: Boolean,
    val durationMs: Long,
    val summary: String,
)

@Serializable
enum class SelfPrStage {
    @SerialName("diagnosing")
    Diagnosing,

    @SerialName("worktree_created")
    WorktreeCreated,

    @SerialName("patching")
    Patching,

    @SerialName("verifying")
    Verifying,

    @SerialName("pr_opened")
    PrOpened,

    @SerialName("awaiting_approval")
    AwaitingApproval,

    @SerialName("hot_reloaded")
    HotReloaded,

    @SerialName("auto_reverted")
    AutoReverted,

    @SerialName("rejected")
    Rejected,

    @SerialName("dry_run_complete")
    DryRunComplete,
}

@Serializable
data class SelfImproveRequest(
    val dryRun: Boolean = true,
    val autoOpenPr: Boolean = false,
    val provider: AcpProviderKind = AcpProviderKind.Antigravity,
    val maxDefects: Int = 3,
    val targetDefectId: String? = null,
)

@Serializable
data class SelfPrRun(
    val runId: String,
    val createdAt: String,
    val updatedAt: String,
    val stage: SelfPrStage,
    val dryRun: Boolean,
    val provider: AcpProviderKind,
    val defect: SelfCritiqueDefect,
    val worktreeBranch: String? = null,
    val diffSha256: String? = null,
    val attributionVerdict: AttributionVerdict,
    val verificationLayers: List<VerificationLayerResult> = emptyList(),
    val prUrl: String? = null,
    val prNumber: Long? = null,
    val killDate: String? = null,
    val revertRateBefore: Double,
    val revertRateAfter: Double? = null,
    val approvalChallengeId: String? = null,
    val summary: String,
) {
    fun allGatesPassed(): Boolean {
        if (attributionVerdict != AttributionVerdict.Attributed) return false
        if (verificationLayers.any { !it.passed }) return false
        return VerificationLayerKind.entries.all { req ->
            verificationLayers.any { it.layer == req && it.passed }
        }
    }
}

@Serializable
data class SelfImproveResponse(
    val runs: List<SelfPrRun> = emptyList(),
    val diagnosedDefects: Int,
    val dryRun: Boolean,
)

@Serializable
data class HotReloadRequest(
    val reason: String? = null,
    val reloadConfig: Boolean = true,
    val reloadHarness: Boolean = true,
    val reloadMemory: Boolean = true,
)

@Serializable
data class HotReloadReport(
    val reloadId: String,
    val reloadedAt: String,
    val generation: Long,
    val reloadedComponents: List<String> = emptyList(),
    val activeGeneCount: Int,
    val activeRuleCount: Int,
    val agentCardRebuilt: Boolean,
    val warnings: List<String> = emptyList(),
)

@Serializable
data class PendingApprovalsResponse(
    val approvals: List<EvolutionProposal> = emptyList(),
)
