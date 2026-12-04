package wiki.veritas.animus.viewmodel

import wiki.veritas.animus.data.AnimusSettings
import wiki.veritas.animus.protocol.AiMemoryFrame
import wiki.veritas.animus.protocol.CardSchema
import wiki.veritas.animus.protocol.ContextMeter
import wiki.veritas.animus.protocol.EvolutionProposal
import wiki.veritas.animus.protocol.HealthResponse
import wiki.veritas.animus.protocol.MemoryDecayReport
import wiki.veritas.animus.protocol.MemoryGraphResponse
import wiki.veritas.animus.protocol.MeshControlAction
import wiki.veritas.animus.protocol.MeshHostsResponse
import wiki.veritas.animus.protocol.NoemaTopologyResponse
import wiki.veritas.animus.protocol.SelfPrRun
import wiki.veritas.animus.protocol.ThinkingDisplayMode
import wiki.veritas.animus.protocol.ThinkingSummary
import wiki.veritas.animus.protocol.ToolActivityGroup

enum class AnimusTab {
    Chat,
    Field,
    Context,
    Settings,
}

enum class ChatMessageRole {
    User,
    Assistant,
}

enum class ConnectionStatus {
    Demo,
    Connected,
    Syncing,
    Offline,
}

enum class SettingsSection(
    val searchKeywords: List<String>,
) {
    Appearance(
        listOf("theme", "dark", "light", "language", "locale", "chinese", "english", "appearance", "外观", "主题", "深色", "浅色", "语言", "中文"),
    ),
    Output(
        listOf("thinking", "reasoning", "collapse", "expand", "hide", "output", "思考", "推理", "折叠", "展开", "隐藏", "输出"),
    ),
    Connection(
        listOf("connection", "server", "endpoint", "url", "demo", "channel", "token", "cookie", "sync", "连接", "地址", "通道", "演示", "令牌", "同步"),
    ),
    Safety(
        listOf("safety", "approval", "guarded", "https", "tls", "security", "confirm", "安全", "审批", "确认", "加密"),
    ),
    Diagnostics(
        listOf("diagnostics", "advanced", "package", "version", "protocol", "epoch", "cipher", "诊断", "高级", "包名", "版本", "协议", "纪元"),
    ),
}

data class ChatTurnItem(
    val turnId: String,
    val role: ChatMessageRole,
    val text: String,
    val timestamp: String,
    val hostId: String,
    val agentName: String,
    val thinkingSummary: ThinkingSummary? = null,
    val thinkingDetail: String? = null,
    val toolGroups: List<ToolActivityGroup> = emptyList(),
    val genUiCard: CardSchema? = null,
)

data class AnimusUiState(
    val activeTab: AnimusTab = AnimusTab.Chat,
    val settings: AnimusSettings = AnimusSettings(),
    val connectionStatus: ConnectionStatus = ConnectionStatus.Demo,
    val lastError: String? = null,
    val statusBanner: String? = null,
    val health: HealthResponse? = null,
    // Chat
    val chatTurns: List<ChatTurnItem> = emptyList(),
    val selectedHostId: String = "brain-01",
    val selectedAgentId: String = "brain-01:antigravity",
    val selectedControlAction: MeshControlAction = MeshControlAction.Prompt,
    val expandedThinkingTurnIds: Set<String> = emptySet(),
    val collapsedThinkingTurnIds: Set<String> = emptySet(),
    val expandedToolGroupIds: Set<String> = emptySet(),
    val isSending: Boolean = false,
    // Field & Mesh
    val meshHosts: MeshHostsResponse? = null,
    val topology: NoemaTopologyResponse? = null,
    // Context & Memory & Governance
    val contextMeter: ContextMeter? = null,
    val memoryFrame: AiMemoryFrame? = null,
    val memoryGraph: MemoryGraphResponse? = null,
    val pendingApprovals: List<EvolutionProposal> = emptyList(),
    val selfPrRuns: List<SelfPrRun> = emptyList(),
    val hotReloadGeneration: Long = 7,
    val lastDecayReport: MemoryDecayReport? = null,
    // Settings UI
    val settingsSearchQuery: String = "",
    val diagnosticsExpanded: Boolean = false,
) {
    fun isThinkingVisible(): Boolean =
        settings.thinkingDisplay != ThinkingDisplayMode.AlwaysHide

    fun isThinkingExpanded(turnId: String): Boolean = when (settings.thinkingDisplay) {
        ThinkingDisplayMode.AlwaysHide -> false
        ThinkingDisplayMode.AutoCollapse -> turnId in expandedThinkingTurnIds
        ThinkingDisplayMode.AlwaysExpand -> turnId !in collapsedThinkingTurnIds
    }

    fun isToolGroupExpanded(groupId: String): Boolean = groupId in expandedToolGroupIds

    fun matchingSettingsSections(): List<SettingsSection> {
        val q = settingsSearchQuery.trim().lowercase()
        if (q.isEmpty()) return SettingsSection.entries
        return SettingsSection.entries.filter { section ->
            section.name.lowercase().contains(q) ||
                section.searchKeywords.any { it.contains(q) }
        }
    }
}
