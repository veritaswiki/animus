package wiki.veritas.animus

import android.graphics.Color
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Forum
import androidx.compose.material.icons.outlined.Hub
import androidx.compose.material.icons.outlined.Memory
import androidx.compose.material.icons.outlined.Tune
import androidx.compose.material3.Badge
import androidx.compose.material3.BadgedBox
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationBarItemDefaults
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import wiki.veritas.animus.data.DataStorePreferencesRepository
import wiki.veritas.animus.ui.components.HairlineTag
import wiki.veritas.animus.ui.components.SemanticTone
import wiki.veritas.animus.ui.components.StatusDot
import wiki.veritas.animus.ui.i18n.AnimusLocaleProvider
import wiki.veritas.animus.ui.i18n.t
import wiki.veritas.animus.ui.screens.ChatScreen
import wiki.veritas.animus.ui.screens.ContextScreen
import wiki.veritas.animus.ui.screens.FieldScreen
import wiki.veritas.animus.ui.screens.SettingsScreen
import wiki.veritas.animus.ui.theme.AnimusTheme
import wiki.veritas.animus.ui.theme.LocalAnimusPalette
import wiki.veritas.animus.viewmodel.AnimusTab
import wiki.veritas.animus.viewmodel.AnimusUiState
import wiki.veritas.animus.viewmodel.AnimusViewModel
import wiki.veritas.animus.viewmodel.ConnectionStatus

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent {
            val store = remember { DataStorePreferencesRepository(applicationContext) }
            val vm: AnimusViewModel = viewModel(factory = AnimusViewModel.factory(store))
            val state by vm.uiState.collectAsStateWithLifecycle()

            AnimusTheme(themeMode = state.settings.theme) { isDark ->
                SideEffect {
                    val barStyle = if (isDark) {
                        SystemBarStyle.dark(Color.TRANSPARENT)
                    } else {
                        SystemBarStyle.light(Color.TRANSPARENT, Color.TRANSPARENT)
                    }
                    enableEdgeToEdge(statusBarStyle = barStyle, navigationBarStyle = barStyle)
                }

                AnimusLocaleProvider(language = state.settings.language) {
                    AnimusAppShell(state = state, viewModel = vm)
                }
            }
        }
    }
}

@Composable
private fun AnimusAppShell(
    state: AnimusUiState,
    viewModel: AnimusViewModel,
) {
    val p = LocalAnimusPalette.current
    val navItems = listOf(
        Triple(AnimusTab.Chat, t(R.string.nav_chat), Icons.Outlined.Forum),
        Triple(AnimusTab.Field, t(R.string.nav_field), Icons.Outlined.Hub),
        Triple(AnimusTab.Context, t(R.string.nav_context), Icons.Outlined.Memory),
        Triple(AnimusTab.Settings, t(R.string.nav_settings), Icons.Outlined.Tune),
    )

    Scaffold(
        modifier = Modifier.fillMaxSize(),
        containerColor = p.background,
        topBar = { AnimusTopBar(state = state) },
        bottomBar = {
            Column {
                HorizontalDivider(color = p.border, thickness = 1.dp)
                NavigationBar(
                    containerColor = p.surface,
                    tonalElevation = 0.dp,
                ) {
                    navItems.forEach { (tab, label, icon) ->
                        val selected = state.activeTab == tab
                        NavigationBarItem(
                            selected = selected,
                            onClick = { viewModel.selectTab(tab) },
                            icon = {
                                NavIconWithBadge(
                                    icon = icon,
                                    label = label,
                                    badgeCount = if (tab == AnimusTab.Context) state.pendingApprovals.size else 0,
                                )
                            },
                            label = {
                                Text(
                                    text = label,
                                    style = MaterialTheme.typography.labelMedium,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            },
                            colors = NavigationBarItemDefaults.colors(
                                selectedIconColor = p.accent,
                                selectedTextColor = p.accent,
                                indicatorColor = p.accentSoft,
                                unselectedIconColor = p.textMuted,
                                unselectedTextColor = p.textMuted,
                            ),
                        )
                    }
                }
            }
        },
    ) { innerPadding ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(innerPadding),
        ) {
            state.lastError?.let { errorMsg ->
                StatusBannerRow(text = errorMsg, tone = SemanticTone.Danger)
            }
            state.statusBanner?.let { infoMsg ->
                StatusBannerRow(text = infoMsg, tone = SemanticTone.Accent)
            }

            when (state.activeTab) {
                AnimusTab.Chat -> ChatScreen(
                    state = state,
                    onSendPrompt = viewModel::sendPrompt,
                    onSelectHost = viewModel::selectHost,
                    onSelectAgent = viewModel::selectAgent,
                    onSelectAction = viewModel::selectControlAction,
                    onToggleThinking = viewModel::toggleThinking,
                    onToggleToolGroup = viewModel::toggleToolGroup,
                    onCardAction = viewModel::triggerCardAction,
                )
                AnimusTab.Field -> FieldScreen(
                    state = state,
                    onSpawnLoci = viewModel::spawnLoci,
                    onPromoteLocus = viewModel::promoteLocus,
                    onRetireLocus = viewModel::retireLocus,
                    onRunMitosis = viewModel::runLivingMitosis,
                )
                AnimusTab.Context -> ContextScreen(
                    state = state,
                    onDecideApproval = viewModel::decideApproval,
                    onHotReload = viewModel::triggerHotReload,
                    onSessionRollover = viewModel::triggerSessionRollover,
                    onEvaluateDecay = viewModel::evaluateMemoryDecay,
                )
                AnimusTab.Settings -> SettingsScreen(
                    state = state,
                    onSearchChange = viewModel::updateSettingsSearch,
                    onSelectTheme = viewModel::setTheme,
                    onSelectLanguage = viewModel::setLanguage,
                    onSelectThinking = viewModel::setThinkingDisplay,
                    onToggleDemoMode = viewModel::setDemoMode,
                    onSaveConnection = viewModel::updateConnection,
                    onToggleDiagnostics = viewModel::toggleDiagnostics,
                )
            }
        }
    }
}

@Composable
private fun AnimusTopBar(state: AnimusUiState) {
    val p = LocalAnimusPalette.current
    val statusTone = when (state.connectionStatus) {
        ConnectionStatus.Connected -> SemanticTone.Success
        ConnectionStatus.Demo -> SemanticTone.Accent
        ConnectionStatus.Syncing -> SemanticTone.Warning
        ConnectionStatus.Offline -> SemanticTone.Danger
    }
    val statusText = when (state.connectionStatus) {
        ConnectionStatus.Connected -> t(R.string.status_connected)
        ConnectionStatus.Demo -> t(R.string.badge_demo)
        ConnectionStatus.Syncing -> t(R.string.status_connecting)
        ConnectionStatus.Offline -> t(R.string.status_offline)
    }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(p.surface)
            .statusBarsPadding(),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 14.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(9.dp),
            ) {
                Image(
                    painter = painterResource(id = R.drawable.ic_animus_mark),
                    contentDescription = null,
                    modifier = Modifier.size(22.dp),
                )
                Text(
                    text = t(R.string.app_name),
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold,
                    color = p.text,
                )
                if (BuildConfig.ANIMUS_CHANNEL == "dev") {
                    HairlineTag(label = t(R.string.badge_channel_dev), tone = SemanticTone.Warning)
                }
            }
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                StatusDot(tone = statusTone)
                Text(
                    text = statusText,
                    style = MaterialTheme.typography.labelMedium,
                    color = p.textMuted,
                )
            }
        }
        HorizontalDivider(color = p.border, thickness = 1.dp)
    }
}

@Composable
private fun NavIconWithBadge(
    icon: ImageVector,
    label: String,
    badgeCount: Int,
) {
    if (badgeCount > 0) {
        BadgedBox(
            badge = {
                Badge { Text(text = badgeCount.toString()) }
            },
        ) {
            Icon(imageVector = icon, contentDescription = label)
        }
    } else {
        Icon(imageVector = icon, contentDescription = label)
    }
}

@Composable
private fun StatusBannerRow(
    text: String,
    tone: SemanticTone,
) {
    val p = LocalAnimusPalette.current
    val bg = if (tone == SemanticTone.Danger) p.dangerSoft else p.accentSoft
    val fg = if (tone == SemanticTone.Danger) p.danger else p.accent
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .background(bg)
            .padding(horizontal = 14.dp, vertical = 7.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        StatusDot(tone = tone)
        Text(
            text = text,
            style = MaterialTheme.typography.labelMedium,
            color = fg,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
        )
    }
}
