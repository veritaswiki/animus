package wiki.veritas.animus

import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNotNull
import kotlin.test.assertTrue
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Before
import org.junit.Test
import wiki.veritas.animus.data.AnimusSettings
import wiki.veritas.animus.data.AnimusSettingsStore
import wiki.veritas.animus.protocol.LocusRole
import wiki.veritas.animus.protocol.MitosisStage
import wiki.veritas.animus.protocol.ThinkingDisplayMode
import wiki.veritas.animus.protocol.UiLanguage
import wiki.veritas.animus.protocol.UiThemeMode
import wiki.veritas.animus.viewmodel.AnimusViewModel
import wiki.veritas.animus.viewmodel.SettingsSection

@OptIn(ExperimentalCoroutinesApi::class)
class ViewModelStateTest {

    private val testDispatcher = UnconfinedTestDispatcher()

    private class FakeSettingsStore(
        initial: AnimusSettings = AnimusSettings(demoMode = true),
    ) : AnimusSettingsStore {
        private val flow = MutableStateFlow(initial)
        override val settingsFlow: Flow<AnimusSettings> = flow
        override suspend fun update(transform: (AnimusSettings) -> AnimusSettings) {
            flow.update(transform)
        }
    }

    @Before
    fun setUp() {
        Dispatchers.setMain(testDispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    @Test
    fun thinkingThreeModesAndToolGroupToggleBehaveDeterministically() = runTest(testDispatcher) {
        val vm = AnimusViewModel(FakeSettingsStore(), ioDispatcher = testDispatcher)
        val turnId = "turn-demo-2"
        val groupId = "grp-demo-01"

        // Default: AutoCollapse (visible, collapsed by default, toggleable)
        assertTrue(vm.uiState.value.isThinkingVisible())
        assertFalse(vm.uiState.value.isThinkingExpanded(turnId))
        vm.toggleThinking(turnId)
        assertTrue(vm.uiState.value.isThinkingExpanded(turnId))

        // AlwaysHide hides reasoning completely
        vm.setThinkingDisplay(ThinkingDisplayMode.AlwaysHide)
        assertFalse(vm.uiState.value.isThinkingVisible())
        assertFalse(vm.uiState.value.isThinkingExpanded(turnId))

        // AlwaysExpand opens by default and permits manual collapse
        vm.setThinkingDisplay(ThinkingDisplayMode.AlwaysExpand)
        assertTrue(vm.uiState.value.isThinkingVisible())
        assertTrue(vm.uiState.value.isThinkingExpanded(turnId))
        vm.toggleThinking(turnId)
        assertFalse(vm.uiState.value.isThinkingExpanded(turnId))

        // Tool group collapse/expand toggle
        assertFalse(vm.uiState.value.isToolGroupExpanded(groupId))
        vm.toggleToolGroup(groupId)
        assertTrue(vm.uiState.value.isToolGroupExpanded(groupId))
        vm.toggleToolGroup(groupId)
        assertFalse(vm.uiState.value.isToolGroupExpanded(groupId))
    }

    @Test
    fun animusFieldSpawnPromoteMitosisAndRollbackStateMachine() = runTest(testDispatcher) {
        val vm = AnimusViewModel(FakeSettingsStore(), ioDispatcher = testDispatcher)
        val initialTopo = assertNotNull(vm.uiState.value.topology)
        val startCount = initialTopo.totalParallelLoci
        val startEpoch = initialTopo.currentFencingEpoch

        // Parallel fission +10 loci
        vm.spawnLoci(10)
        val afterSpawn = assertNotNull(vm.uiState.value.topology)
        assertEquals(startCount + 10, afterSpawn.totalParallelLoci)

        // Promote standby shadow to Prime advances fencing epoch monotonically
        vm.promoteLocus("locus-shadow-01")
        val afterPromote = assertNotNull(vm.uiState.value.topology)
        assertEquals("locus-shadow-01", afterPromote.primeLocusId)
        assertEquals(startEpoch + 1, afterPromote.currentFencingEpoch)
        assertEquals(
            LocusRole.Prime,
            afterPromote.loci.first { it.locusId == "locus-shadow-01" }.role,
        )

        // Living Mitosis happy path (zero downtime)
        vm.runLivingMitosis(simulateFailure = false)
        val afterUpgrade = assertNotNull(vm.uiState.value.topology)
        val upgradeRun = afterUpgrade.mitosisRuns.first()
        assertEquals(MitosisStage.PrimaryReclaimed, upgradeRun.stage)
        assertFalse(upgradeRun.rolledBack)
        assertTrue(upgradeRun.isZeroDowntime())
        assertEquals(startEpoch + 3, afterUpgrade.currentFencingEpoch)

        // Living Mitosis simulated candidate failure -> zero-downtime auto rollback to shadow
        vm.runLivingMitosis(simulateFailure = true)
        val afterRollback = assertNotNull(vm.uiState.value.topology)
        val rollbackRun = afterRollback.mitosisRuns.first()
        assertEquals(MitosisStage.RolledBackToShadow, rollbackRun.stage)
        assertTrue(rollbackRun.rolledBack)
        assertTrue(rollbackRun.isZeroDowntime())
        assertEquals(0L, rollbackRun.droppedRequests)
    }

    @Test
    fun settingsSearchFilteringAndGovernanceActionsWorkEndToEnd() = runTest(testDispatcher) {
        val vm = AnimusViewModel(FakeSettingsStore(), ioDispatcher = testDispatcher)

        // Empty query shows all 5 sections
        assertEquals(5, vm.uiState.value.matchingSettingsSections().size)

        // English search filter
        vm.updateSettingsSearch("thinking")
        assertEquals(listOf(SettingsSection.Output), vm.uiState.value.matchingSettingsSections())

        // Chinese search filter
        vm.updateSettingsSearch("语言")
        assertEquals(listOf(SettingsSection.Appearance), vm.uiState.value.matchingSettingsSections())

        // Non-matching query returns empty list
        vm.updateSettingsSearch("nonexistent-xyz-term")
        assertTrue(vm.uiState.value.matchingSettingsSections().isEmpty())

        // Language & theme updates persist cleanly
        vm.setLanguage(UiLanguage.ZhCn)
        vm.setTheme(UiThemeMode.Light)
        assertEquals(UiLanguage.ZhCn, vm.uiState.value.settings.language)
        assertEquals(UiThemeMode.Light, vm.uiState.value.settings.theme)

        // Sending a prompt appends User + Assistant turns
        val beforeTurns = vm.uiState.value.chatTurns.size
        vm.sendPrompt("Verify mobile chat flow")
        assertEquals(beforeTurns + 2, vm.uiState.value.chatTurns.size)

        // Approving guarded proposal clears pending queue & hot reload advances generation
        val approvalId = vm.uiState.value.pendingApprovals.first().proposalId
        vm.decideApproval(approvalId, approve = true)
        assertTrue(vm.uiState.value.pendingApprovals.isEmpty())

        val genBefore = vm.uiState.value.hotReloadGeneration
        vm.triggerHotReload()
        assertEquals(genBefore + 1, vm.uiState.value.hotReloadGeneration)
    }
}
