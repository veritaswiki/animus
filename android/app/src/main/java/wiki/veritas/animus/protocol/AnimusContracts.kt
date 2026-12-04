package wiki.veritas.animus.protocol

import kotlinx.serialization.ExperimentalSerializationApi
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonClassDiscriminator
import kotlinx.serialization.json.JsonElement

@OptIn(ExperimentalSerializationApi::class)
val AnimusJson: Json = Json {
    ignoreUnknownKeys = true
    encodeDefaults = true
    explicitNulls = false
    isLenient = true
}

@Serializable
enum class AnimusChannel {
    @SerialName("dev")
    Dev,

    @SerialName("stable")
    Stable,
}

@Serializable
enum class UiLanguage(val wireValue: String) {
    @SerialName("system")
    System("system"),

    @SerialName("zh-CN")
    ZhCn("zh-CN"),

    @SerialName("en")
    En("en"),
}

@Serializable
enum class ThinkingDisplayMode(val wireValue: String) {
    @SerialName("auto_collapse")
    AutoCollapse("auto_collapse"),

    @SerialName("always_hide")
    AlwaysHide("always_hide"),

    @SerialName("always_expand")
    AlwaysExpand("always_expand"),
}

@Serializable
enum class UiThemeMode(val wireValue: String) {
    @SerialName("system")
    System("system"),

    @SerialName("dark")
    Dark("dark"),

    @SerialName("light")
    Light("light"),
}

@Serializable
data class UiPreferences(
    val language: UiLanguage = UiLanguage.System,
    val thinkingDisplay: ThinkingDisplayMode = ThinkingDisplayMode.AutoCollapse,
    val theme: UiThemeMode = UiThemeMode.System,
    val inspectorVisible: Boolean = true,
    val updatedAt: String? = null,
) {
    fun applyPatch(patch: UiPreferencesPatch, timestamp: String): UiPreferences = copy(
        language = patch.language ?: language,
        thinkingDisplay = patch.thinkingDisplay ?: thinkingDisplay,
        theme = patch.theme ?: theme,
        inspectorVisible = patch.inspectorVisible ?: inspectorVisible,
        updatedAt = timestamp,
    )
}

@Serializable
data class UiPreferencesPatch(
    val language: UiLanguage? = null,
    val thinkingDisplay: ThinkingDisplayMode? = null,
    val theme: UiThemeMode? = null,
    val inspectorVisible: Boolean? = null,
)

@Serializable
data class HealthResponse(
    val status: String,
    val channel: AnimusChannel,
    val version: String,
    val harnessId: String,
    val bindAddr: String,
    val udsSocketPath: String,
    val acpPoolReady: Int,
    val activeSessions: Int,
    val activeTasks: Int,
    val pendingApprovals: Int,
    val relayConnected: Boolean,
    val relayEpoch: Long,
    val uptimeSecs: Long,
)

@Serializable
data class OpsStatusResponse(
    val channel: AnimusChannel,
    val daemonVersion: String,
    val harnessId: String,
    val bindAddr: String,
    val udsSocketPath: String,
    val systemdService: String,
    val launchdPlist: String,
    val daemonBinaryName: String,
    val acpPoolReady: Int,
    val activeSessions: Int,
    val activeTasks: Int,
    val pendingApprovals: Int,
    val relayConnected: Boolean,
    val relayEpoch: Long,
    val rollbackBackups: List<String> = emptyList(),
    val uptimeSecs: Long,
)

@Serializable
data class RolloverRequest(
    val handoffSummary: String? = null,
)

@Serializable
data class RolloverResponse(
    val oldSessionId: String,
    val newSessionId: String,
    val handoffSummary: String,
    val session: JsonElement? = null,
)

@Serializable
data class WidgetActionRequest(
    val actionId: String? = null,
    val payload: JsonElement? = null,
)

@Serializable
data class WidgetActionResponse(
    val accepted: Boolean,
    val artifactId: String,
)

@Serializable
data class HubApprovalAttestationPayload(
    val approvalId: String,
    val approverSub: String,
    val decision: String,
    val diffSha256: String,
    val expiresAt: String,
    val issuedAt: String,
    val nonce: String,
    val taskId: String,
)

@Serializable
data class HubApprovalAttestation(
    val alg: String,
    val keyId: String,
    val payload: HubApprovalAttestationPayload,
    val signature: String,
)

@Serializable
data class ApprovalDecideRequest(
    val decision: String,
    val diffSha256: String,
    val nonce: String? = null,
    val approver: String? = null,
    val reason: String? = null,
    val attestation: HubApprovalAttestation? = null,
)

@Serializable
data class ContextMeter(
    @SerialName("session_id")
    val sessionId: String,
    val turn: Int,
    @SerialName("input_tokens")
    val inputTokens: Long,
    @SerialName("output_tokens")
    val outputTokens: Long,
    @SerialName("cache_read_tokens")
    val cacheReadTokens: Long,
    @SerialName("context_window_tokens")
    val contextWindowTokens: Long,
    @SerialName("rollover_recommended")
    val rolloverRecommended: Boolean = false,
) {
    fun utilizationRatio(): Double {
        if (contextWindowTokens <= 0L) return 0.0
        return inputTokens.toDouble() / contextWindowTokens.toDouble()
    }

    fun cacheHitRatio(): Double {
        if (inputTokens <= 0L) return 0.0
        return minOf(cacheReadTokens, inputTokens).toDouble() / inputTokens.toDouble()
    }
}

@Serializable
data class EvolutionProposal(
    @SerialName("proposal_id")
    val proposalId: String,
    val component: GeneComponent,
    val title: String,
    val rationale: String,
    @SerialName("target_path")
    val targetPath: String,
    @SerialName("unified_diff")
    val unifiedDiff: String,
    val lane: ApprovalLane,
    val verdict: AttributionVerdict,
    val experimental: Boolean,
    @SerialName("quantified_goal")
    val quantifiedGoal: String,
    @SerialName("kill_date")
    val killDate: String,
    @SerialName("revert_rate")
    val revertRate: Double,
    @SerialName("parent_cas_hash")
    val parentCasHash: String,
    @SerialName("candidate_cas_hash")
    val candidateCasHash: String? = null,
    @SerialName("created_at")
    val createdAt: String,
)

@Serializable
data class UnitReworkTicket(
    @SerialName("unit_id")
    val unitId: String,
    @SerialName("failed_gate")
    val failedGate: String,
    val evidence: String,
    @SerialName("fix_instruction")
    val fixInstruction: String,
    val round: Int,
)

@Serializable
data class ToolActivityStep(
    @SerialName("step_id")
    val stepId: String,
    val category: String,
    val title: String,
    val target: String? = null,
    val status: String,
    @SerialName("exit_code")
    val exitCode: Int? = null,
    @SerialName("diff_summary")
    val diffSummary: String? = null,
    @SerialName("duration_ms")
    val durationMs: Long,
)

@OptIn(ExperimentalSerializationApi::class)
@Serializable
@JsonClassDiscriminator("event")
sealed class DaemonStreamEvent {
    @Serializable
    @SerialName("session_started")
    data class SessionStarted(
        @SerialName("session_id")
        val sessionId: String,
        val channel: AnimusChannel,
        @SerialName("genui_mode")
        val genUiMode: GenUiMode,
    ) : DaemonStreamEvent()

    @Serializable
    @SerialName("text_delta")
    data class TextDelta(
        @SerialName("session_id")
        val sessionId: String,
        val turn: Int,
        val delta: String,
    ) : DaemonStreamEvent()

    @Serializable
    @SerialName("tool_call_started")
    data class ToolCallStarted(
        @SerialName("session_id")
        val sessionId: String,
        val turn: Int,
        @SerialName("tool_call_id")
        val toolCallId: String,
        @SerialName("tool_name")
        val toolName: String,
    ) : DaemonStreamEvent()

    @Serializable
    @SerialName("tool_call_completed")
    data class ToolCallCompleted(
        @SerialName("session_id")
        val sessionId: String,
        val turn: Int,
        @SerialName("tool_call_id")
        val toolCallId: String,
        val ok: Boolean,
        val summary: String? = null,
    ) : DaemonStreamEvent()

    @Serializable
    @SerialName("gen_ui_card")
    data class GenUiCardEvent(
        @SerialName("session_id")
        val sessionId: String,
        val turn: Int,
        @SerialName("artifact_ref")
        val artifactRef: UiArtifactRef,
        val card: CardSchema,
    ) : DaemonStreamEvent()

    @Serializable
    @SerialName("gen_ui_widget")
    data class GenUiWidgetEvent(
        @SerialName("session_id")
        val sessionId: String,
        val turn: Int,
        @SerialName("artifact_ref")
        val artifactRef: UiArtifactRef,
        val widget: Tier2Widget,
    ) : DaemonStreamEvent()

    @Serializable
    @SerialName("context_meter_updated")
    data class ContextMeterUpdated(
        val meter: ContextMeter,
    ) : DaemonStreamEvent()

    @Serializable
    @SerialName("approval_requested")
    data class ApprovalRequested(
        val proposal: EvolutionProposal,
    ) : DaemonStreamEvent()

    @Serializable
    @SerialName("unit_rework_issued")
    data class UnitReworkIssued(
        val ticket: UnitReworkTicket,
    ) : DaemonStreamEvent()

    @Serializable
    @SerialName("dag_node_updated")
    data class DagNodeUpdated(
        @SerialName("dag_id")
        val dagId: String,
        @SerialName("node_id")
        val nodeId: String,
        val state: DagNodeState,
    ) : DaemonStreamEvent()

    @Serializable
    @SerialName("session_rollover")
    data class SessionRollover(
        @SerialName("old_session_id")
        val oldSessionId: String,
        @SerialName("new_session_id")
        val newSessionId: String,
        @SerialName("handoff_summary")
        val handoffSummary: String,
    ) : DaemonStreamEvent()

    @Serializable
    @SerialName("error")
    data class Error(
        @SerialName("session_id")
        val sessionId: String? = null,
        val code: String,
        val message: String,
    ) : DaemonStreamEvent()

    @Serializable
    @SerialName("thinking_delta")
    data class ThinkingDelta(
        @SerialName("session_id")
        val sessionId: String,
        @SerialName("turn_id")
        val turnId: String,
        @SerialName("phase_label")
        val phaseLabel: String? = null,
        val delta: String,
        @SerialName("elapsed_ms")
        val elapsedMs: Long,
    ) : DaemonStreamEvent()

    @Serializable
    @SerialName("thinking_summary")
    data class ThinkingSummary(
        @SerialName("session_id")
        val sessionId: String,
        @SerialName("turn_id")
        val turnId: String,
        val summary: String,
        @SerialName("duration_ms")
        val durationMs: Long,
        @SerialName("full_text_len")
        val fullTextLen: Int,
    ) : DaemonStreamEvent()

    @Serializable
    @SerialName("tool_activity_group")
    data class ToolActivityGroup(
        @SerialName("session_id")
        val sessionId: String,
        @SerialName("turn_id")
        val turnId: String,
        @SerialName("group_id")
        val groupId: String,
        val status: String,
        @SerialName("semantic_label")
        val semanticLabel: String,
        @SerialName("completed_count")
        val completedCount: Int,
        @SerialName("total_count")
        val totalCount: Int,
        @SerialName("duration_ms")
        val durationMs: Long,
        val steps: List<ToolActivityStep> = emptyList(),
    ) : DaemonStreamEvent()
}

typealias ThinkingDelta = DaemonStreamEvent.ThinkingDelta
typealias ThinkingSummary = DaemonStreamEvent.ThinkingSummary
typealias ToolActivityGroup = DaemonStreamEvent.ToolActivityGroup
