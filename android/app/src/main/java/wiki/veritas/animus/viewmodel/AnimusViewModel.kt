package wiki.veritas.animus.viewmodel

import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import okhttp3.sse.EventSource
import wiki.veritas.animus.data.AnimusApiClient
import wiki.veritas.animus.data.AnimusSettings
import wiki.veritas.animus.data.AnimusSettingsStore
import wiki.veritas.animus.data.ApiResult
import wiki.veritas.animus.protocol.AcpProviderKind
import wiki.veritas.animus.protocol.ApprovalDecideRequest
import wiki.veritas.animus.protocol.DaemonStreamEvent
import wiki.veritas.animus.protocol.HotReloadRequest
import wiki.veritas.animus.protocol.LocusPromoteRequest
import wiki.veritas.animus.protocol.LocusRetireRequest
import wiki.veritas.animus.protocol.LocusRole
import wiki.veritas.animus.protocol.LocusSpawnRequest
import wiki.veritas.animus.protocol.MemoryDecayRequest
import wiki.veritas.animus.protocol.MeshControlAction
import wiki.veritas.animus.protocol.MeshDispatchRequest
import wiki.veritas.animus.protocol.MitosisUpgradeRequest
import wiki.veritas.animus.protocol.RolloverRequest
import wiki.veritas.animus.protocol.ThinkingDisplayMode
import wiki.veritas.animus.protocol.UiLanguage
import wiki.veritas.animus.protocol.UiPreferencesPatch
import wiki.veritas.animus.protocol.UiThemeMode

class AnimusViewModel(
    private val settingsStore: AnimusSettingsStore,
    private val apiClientFactory: (AnimusSettings) -> AnimusApiClient = { cfg ->
        AnimusApiClient(
            endpointUrl = cfg.endpointUrl,
            bearerToken = cfg.bearerToken,
            cfAccessCookie = cfg.cfAccessCookie,
        )
    },
    private val ioDispatcher: CoroutineDispatcher = Dispatchers.IO,
) : ViewModel() {

    private val _uiState = MutableStateFlow(DemoSimulationEngine.initialDemoState())
    val uiState: StateFlow<AnimusUiState> = _uiState.asStateFlow()

    private var activeSse: EventSource? = null
    private var locusSequence: Int = 2
    private var mitosisSequence: Int = 2
    private var turnSequence: Int = 3

    init {
        viewModelScope.launch {
            settingsStore.settingsFlow.collect { loaded ->
                val wasDemo = _uiState.value.settings.demoMode
                _uiState.update { cur ->
                    cur.copy(
                        settings = loaded,
                        connectionStatus = when {
                            loaded.demoMode -> ConnectionStatus.Demo
                            wasDemo -> ConnectionStatus.Syncing
                            else -> cur.connectionStatus
                        },
                    )
                }
                if (loaded.demoMode) {
                    closeSse()
                } else if (wasDemo) {
                    syncLiveServer(loaded)
                }
            }
        }
    }

    fun selectTab(tab: AnimusTab) {
        _uiState.update { it.copy(activeTab = tab, statusBanner = null) }
    }

    fun selectHost(hostId: String) {
        val agents = _uiState.value.meshHosts?.hosts
            ?.firstOrNull { it.hostId == hostId }
            ?.agents
            .orEmpty()
        val nextAgentId = agents.firstOrNull()?.agentId ?: _uiState.value.selectedAgentId
        _uiState.update { it.copy(selectedHostId = hostId, selectedAgentId = nextAgentId) }
    }

    fun selectAgent(agentId: String) {
        _uiState.update { it.copy(selectedAgentId = agentId) }
    }

    fun selectControlAction(action: MeshControlAction) {
        _uiState.update { it.copy(selectedControlAction = action) }
    }

    fun toggleThinking(turnId: String) {
        _uiState.update { cur ->
            when (cur.settings.thinkingDisplay) {
                ThinkingDisplayMode.AlwaysHide -> cur
                ThinkingDisplayMode.AutoCollapse -> {
                    val next = if (turnId in cur.expandedThinkingTurnIds) {
                        cur.expandedThinkingTurnIds - turnId
                    } else {
                        cur.expandedThinkingTurnIds + turnId
                    }
                    cur.copy(expandedThinkingTurnIds = next)
                }
                ThinkingDisplayMode.AlwaysExpand -> {
                    val next = if (turnId in cur.collapsedThinkingTurnIds) {
                        cur.collapsedThinkingTurnIds - turnId
                    } else {
                        cur.collapsedThinkingTurnIds + turnId
                    }
                    cur.copy(collapsedThinkingTurnIds = next)
                }
            }
        }
    }

    fun toggleToolGroup(groupId: String) {
        _uiState.update { cur ->
            val next = if (groupId in cur.expandedToolGroupIds) {
                cur.expandedToolGroupIds - groupId
            } else {
                cur.expandedToolGroupIds + groupId
            }
            cur.copy(expandedToolGroupIds = next)
        }
    }

    fun sendPrompt(rawPrompt: String) {
        val prompt = rawPrompt.trim()
        if (prompt.isEmpty() || _uiState.value.isSending) return
        val snapshot = _uiState.value
        val selectedAgent = snapshot.meshHosts?.hosts
            ?.flatMap { it.agents }
            ?.firstOrNull { it.agentId == snapshot.selectedAgentId }
        val agentDisplay = selectedAgent?.displayName ?: "Antigravity ACP"
        val provider = selectedAgent?.provider ?: AcpProviderKind.Antigravity
        val userTurn = ChatTurnItem(
            turnId = "turn-${turnSequence++}",
            role = ChatMessageRole.User,
            text = prompt,
            timestamp = DemoSimulationEngine.nowShortTime(),
            hostId = snapshot.selectedHostId,
            agentName = agentDisplay,
        )
        _uiState.update { it.copy(chatTurns = it.chatTurns + userTurn, isSending = true, lastError = null) }

        if (snapshot.settings.demoMode) {
            val replyTurnId = "turn-${turnSequence++}"
            _uiState.update { cur ->
                DemoSimulationEngine.buildDemoReply(
                    state = cur,
                    turnId = replyTurnId,
                    prompt = prompt,
                    hostId = snapshot.selectedHostId,
                    agentDisplay = agentDisplay,
                    action = snapshot.selectedControlAction,
                )
            }
            return
        }

        viewModelScope.launch(ioDispatcher) {
            val api = apiClientFactory(snapshot.settings)
            val result = api.dispatchMesh(
                MeshDispatchRequest(
                    targetHostId = snapshot.selectedHostId,
                    targetProvider = provider,
                    targetAgentId = snapshot.selectedAgentId,
                    sessionId = snapshot.contextMeter?.sessionId,
                    action = snapshot.selectedControlAction,
                    prompt = prompt,
                ),
            )
            when (result) {
                is ApiResult.Success -> {
                    val replyTurn = ChatTurnItem(
                        turnId = "turn-${turnSequence++}",
                        role = ChatMessageRole.Assistant,
                        text = result.data.reply ?: "Dispatched (${result.data.status.name.lowercase()}).",
                        timestamp = DemoSimulationEngine.nowShortTime(),
                        hostId = result.data.hostId,
                        agentName = agentDisplay,
                        genUiCard = result.data.genuiCards.firstOrNull(),
                    )
                    _uiState.update { cur ->
                        cur.copy(
                            chatTurns = cur.chatTurns + replyTurn,
                            isSending = false,
                            connectionStatus = ConnectionStatus.Connected,
                        )
                    }
                }
                is ApiResult.Failure -> {
                    _uiState.update { cur ->
                        cur.copy(
                            isSending = false,
                            lastError = result.message,
                            connectionStatus = ConnectionStatus.Offline,
                        )
                    }
                }
            }
        }
    }

    fun triggerCardAction(actionId: String) {
        when (actionId) {
            "field:mitosis" -> runLivingMitosis(simulateFailure = false)
            "context:hot_reload" -> triggerHotReload()
            else -> _uiState.update { it.copy(statusBanner = actionId) }
        }
    }

    fun spawnLoci(count: Int) {
        if (count < 1) return
        val snapshot = _uiState.value
        val current = snapshot.topology ?: return
        if (snapshot.settings.demoMode) {
            val startSeq = locusSequence
            locusSequence += count
            val (updated, banner) = DemoSimulationEngine.spawnLoci(current, count, startSeq)
            _uiState.update { it.copy(topology = updated, statusBanner = banner) }
            return
        }

        viewModelScope.launch(ioDispatcher) {
            val api = apiClientFactory(snapshot.settings)
            when (val res = api.spawnLoci(LocusSpawnRequest(count = count, role = LocusRole.Fork))) {
                is ApiResult.Success -> refreshTopologyLive(api)
                is ApiResult.Failure -> _uiState.update { it.copy(lastError = res.message) }
            }
        }
    }

    fun promoteLocus(locusId: String) {
        val snapshot = _uiState.value
        val current = snapshot.topology ?: return
        if (current.primeLocusId == locusId) return
        if (snapshot.settings.demoMode) {
            val (updated, banner) = DemoSimulationEngine.promoteLocus(current, locusId)
            _uiState.update { it.copy(topology = updated, statusBanner = banner) }
            return
        }

        viewModelScope.launch(ioDispatcher) {
            val api = apiClientFactory(snapshot.settings)
            when (val res = api.promoteLocus(locusId, LocusPromoteRequest())) {
                is ApiResult.Success -> refreshTopologyLive(api)
                is ApiResult.Failure -> _uiState.update { it.copy(lastError = res.message) }
            }
        }
    }

    fun retireLocus(locusId: String) {
        val snapshot = _uiState.value
        val current = snapshot.topology ?: return
        if (locusId == current.primeLocusId) return
        if (snapshot.settings.demoMode) {
            val (updated, banner) = DemoSimulationEngine.retireLocus(current, locusId)
            _uiState.update { it.copy(topology = updated, statusBanner = banner) }
            return
        }

        viewModelScope.launch(ioDispatcher) {
            val api = apiClientFactory(snapshot.settings)
            when (val res = api.retireLocus(locusId, LocusRetireRequest())) {
                is ApiResult.Success -> refreshTopologyLive(api)
                is ApiResult.Failure -> _uiState.update { it.copy(lastError = res.message) }
            }
        }
    }

    fun runLivingMitosis(simulateFailure: Boolean) {
        val snapshot = _uiState.value
        val current = snapshot.topology ?: return
        if (snapshot.settings.demoMode) {
            val runId = "mitosis-run-${(mitosisSequence++).toString().padStart(3, '0')}"
            val (updated, banner) = DemoSimulationEngine.runLivingMitosis(current, runId, simulateFailure)
            _uiState.update { it.copy(topology = updated, statusBanner = banner) }
            return
        }

        viewModelScope.launch(ioDispatcher) {
            val api = apiClientFactory(snapshot.settings)
            val res = api.triggerMitosis(
                MitosisUpgradeRequest(
                    simulateCandidateFailure = simulateFailure,
                    reason = "Triggered from Animus Android",
                ),
            )
            when (res) {
                is ApiResult.Success -> refreshTopologyLive(api)
                is ApiResult.Failure -> _uiState.update { it.copy(lastError = res.message) }
            }
        }
    }

    fun decideApproval(proposalId: String, approve: Boolean) {
        val snapshot = _uiState.value
        val target = snapshot.pendingApprovals.firstOrNull { it.proposalId == proposalId } ?: return
        val decision = if (approve) "approve" else "reject"
        if (snapshot.settings.demoMode) {
            _uiState.update { cur ->
                cur.copy(
                    pendingApprovals = cur.pendingApprovals.filterNot { it.proposalId == proposalId },
                    statusBanner = "${decision.uppercase()}: ${target.title}",
                )
            }
            return
        }

        viewModelScope.launch(ioDispatcher) {
            val api = apiClientFactory(snapshot.settings)
            val res = api.decideApproval(
                approvalId = proposalId,
                request = ApprovalDecideRequest(
                    decision = decision,
                    diffSha256 = target.candidateCasHash ?: target.parentCasHash,
                    approver = "operator@animus.wiki",
                    reason = "Reviewed on Animus Android",
                ),
            )
            when (res) {
                is ApiResult.Success -> _uiState.update { cur ->
                    cur.copy(
                        pendingApprovals = cur.pendingApprovals.filterNot { it.proposalId == proposalId },
                        statusBanner = "${decision.uppercase()}: ${target.title}",
                    )
                }
                is ApiResult.Failure -> _uiState.update { it.copy(lastError = res.message) }
            }
        }
    }

    fun triggerHotReload() {
        val snapshot = _uiState.value
        if (snapshot.settings.demoMode) {
            _uiState.update(DemoSimulationEngine::applyHotReload)
            return
        }

        viewModelScope.launch(ioDispatcher) {
            val api = apiClientFactory(snapshot.settings)
            when (val res = api.triggerHotReload(HotReloadRequest(reason = "Animus Android hot reload"))) {
                is ApiResult.Success -> _uiState.update {
                    it.copy(
                        hotReloadGeneration = res.data.generation,
                        statusBanner = "Hot Reload complete (Generation #${res.data.generation})",
                    )
                }
                is ApiResult.Failure -> _uiState.update { it.copy(lastError = res.message) }
            }
        }
    }

    fun triggerSessionRollover() {
        val snapshot = _uiState.value
        val meter = snapshot.contextMeter ?: return
        if (snapshot.settings.demoMode) {
            _uiState.update {
                it.copy(
                    contextMeter = meter.copy(
                        sessionId = "sess-demo-${turnSequence++}",
                        turn = 1,
                        inputTokens = 18_400,
                        outputTokens = 620,
                        cacheReadTokens = 16_560,
                        rolloverRecommended = false,
                    ),
                    statusBanner = "Session rollover completed with preserved handoff summary",
                )
            }
            return
        }

        viewModelScope.launch(ioDispatcher) {
            val api = apiClientFactory(snapshot.settings)
            when (val res = api.triggerRollover(meter.sessionId, RolloverRequest("Operator rollover"))) {
                is ApiResult.Success -> _uiState.update {
                    it.copy(
                        contextMeter = meter.copy(sessionId = res.data.newSessionId, turn = 1, rolloverRecommended = false),
                        statusBanner = "Rolled over → ${res.data.newSessionId}",
                    )
                }
                is ApiResult.Failure -> _uiState.update { it.copy(lastError = res.message) }
            }
        }
    }

    fun evaluateMemoryDecay() {
        val snapshot = _uiState.value
        if (snapshot.settings.demoMode) {
            _uiState.update(DemoSimulationEngine::evaluateDecay)
            return
        }

        viewModelScope.launch(ioDispatcher) {
            val api = apiClientFactory(snapshot.settings)
            when (val res = api.runMemoryDecay(MemoryDecayRequest(dryRun = true))) {
                is ApiResult.Success -> _uiState.update { it.copy(lastDecayReport = res.data) }
                is ApiResult.Failure -> _uiState.update { it.copy(lastError = res.message) }
            }
        }
    }

    fun setLanguage(language: UiLanguage) {
        updateSettings { it.copy(language = language) }
        syncPreferencePatch(UiPreferencesPatch(language = language))
    }

    fun setTheme(theme: UiThemeMode) {
        updateSettings { it.copy(theme = theme) }
        syncPreferencePatch(UiPreferencesPatch(theme = theme))
    }

    fun setThinkingDisplay(mode: ThinkingDisplayMode) {
        updateSettings { it.copy(thinkingDisplay = mode) }
        syncPreferencePatch(UiPreferencesPatch(thinkingDisplay = mode))
    }

    fun setDemoMode(enabled: Boolean) {
        updateSettings { it.copy(demoMode = enabled) }
        if (enabled) {
            closeSse()
            _uiState.update { cur ->
                DemoSimulationEngine.initialDemoState().copy(
                    activeTab = cur.activeTab,
                    settings = cur.settings.copy(demoMode = true),
                    connectionStatus = ConnectionStatus.Demo,
                )
            }
        } else {
            syncLiveServer(_uiState.value.settings.copy(demoMode = false))
        }
    }

    fun updateConnection(endpointUrl: String, bearerToken: String, cfAccessCookie: String) {
        val next = _uiState.value.settings.copy(
            endpointUrl = endpointUrl.trim(),
            bearerToken = bearerToken.trim(),
            cfAccessCookie = cfAccessCookie.trim(),
        )
        updateSettings { next }
        if (!next.demoMode) {
            syncLiveServer(next)
        } else {
            _uiState.update { it.copy(statusBanner = "Saved endpoint configuration") }
        }
    }

    fun updateSettingsSearch(query: String) {
        _uiState.update { it.copy(settingsSearchQuery = query) }
    }

    fun toggleDiagnostics() {
        _uiState.update { it.copy(diagnosticsExpanded = !it.diagnosticsExpanded) }
    }

    private fun updateSettings(transform: (AnimusSettings) -> AnimusSettings) {
        _uiState.update { it.copy(settings = transform(it.settings)) }
        viewModelScope.launch { settingsStore.update(transform) }
    }

    private fun syncPreferencePatch(patch: UiPreferencesPatch) {
        val cfg = _uiState.value.settings
        if (cfg.demoMode) return
        viewModelScope.launch(ioDispatcher) {
            runCatching { apiClientFactory(cfg).patchPreferences(patch) }
        }
    }

    private fun syncLiveServer(cfg: AnimusSettings) {
        _uiState.update { it.copy(connectionStatus = ConnectionStatus.Syncing, lastError = null) }
        viewModelScope.launch(ioDispatcher) {
            val api = apiClientFactory(cfg)
            when (val health = api.getHealth()) {
                is ApiResult.Success -> {
                    _uiState.update {
                        it.copy(health = health.data, connectionStatus = ConnectionStatus.Connected, lastError = null)
                    }
                    refreshLiveData(api)
                    openSse(api)
                }
                is ApiResult.Failure -> {
                    _uiState.update {
                        it.copy(connectionStatus = ConnectionStatus.Offline, lastError = health.message)
                    }
                }
            }
        }
    }

    private suspend fun refreshLiveData(api: AnimusApiClient) {
        (api.getMeshHosts() as? ApiResult.Success)?.let { res -> _uiState.update { it.copy(meshHosts = res.data) } }
        refreshTopologyLive(api)
        (api.getMemoryFrame() as? ApiResult.Success)?.let { res -> _uiState.update { it.copy(memoryFrame = res.data) } }
        (api.getMemoryGraph() as? ApiResult.Success)?.let { res -> _uiState.update { it.copy(memoryGraph = res.data) } }
        (api.getApprovals() as? ApiResult.Success)?.let { res -> _uiState.update { it.copy(pendingApprovals = res.data) } }
        (api.getSelfImproveRuns() as? ApiResult.Success)?.let { res -> _uiState.update { it.copy(selfPrRuns = res.data.runs) } }
    }

    private suspend fun refreshTopologyLive(api: AnimusApiClient) {
        (api.getNoemaTopology() as? ApiResult.Success)?.let { res -> _uiState.update { it.copy(topology = res.data) } }
    }

    private fun openSse(api: AnimusApiClient) {
        closeSse()
        activeSse = api.openEventStream(
            onEvent = ::handleStreamEvent,
            onConnected = { _uiState.update { it.copy(connectionStatus = ConnectionStatus.Connected) } },
            onFailure = { reason -> _uiState.update { it.copy(lastError = reason) } },
        )
    }

    private fun handleStreamEvent(event: DaemonStreamEvent) {
        when (event) {
            is DaemonStreamEvent.ContextMeterUpdated ->
                _uiState.update { it.copy(contextMeter = event.meter) }
            is DaemonStreamEvent.ApprovalRequested ->
                _uiState.update { cur ->
                    val exists = cur.pendingApprovals.any { it.proposalId == event.proposal.proposalId }
                    if (exists) cur else cur.copy(pendingApprovals = listOf(event.proposal) + cur.pendingApprovals)
                }
            is DaemonStreamEvent.GenUiCardEvent -> {
                val turn = ChatTurnItem(
                    turnId = "sse-card-${turnSequence++}",
                    role = ChatMessageRole.Assistant,
                    text = event.artifactRef.summary,
                    timestamp = DemoSimulationEngine.nowShortTime(),
                    hostId = _uiState.value.selectedHostId,
                    agentName = "Animus SSE",
                    genUiCard = event.card,
                )
                _uiState.update { it.copy(chatTurns = it.chatTurns + turn) }
            }
            is DaemonStreamEvent.ToolActivityGroup -> {
                val turn = ChatTurnItem(
                    turnId = event.turnId,
                    role = ChatMessageRole.Assistant,
                    text = event.semanticLabel,
                    timestamp = DemoSimulationEngine.nowShortTime(),
                    hostId = _uiState.value.selectedHostId,
                    agentName = "Animus SSE",
                    toolGroups = listOf(event),
                )
                _uiState.update { it.copy(chatTurns = it.chatTurns + turn) }
            }
            else -> Unit
        }
    }

    private fun closeSse() {
        activeSse?.cancel()
        activeSse = null
    }

    override fun onCleared() {
        closeSse()
        super.onCleared()
    }

    companion object {
        fun factory(store: AnimusSettingsStore): ViewModelProvider.Factory =
            object : ViewModelProvider.Factory {
                @Suppress("UNCHECKED_CAST")
                override fun <T : ViewModel> create(modelClass: Class<T>): T =
                    AnimusViewModel(settingsStore = store) as T
            }
    }
}
