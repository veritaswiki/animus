package wiki.veritas.animus.ui.screens

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.Send
import androidx.compose.material.icons.rounded.ArrowDownward
import androidx.compose.material.icons.rounded.KeyboardArrowDown
import androidx.compose.material.icons.rounded.KeyboardArrowUp
import androidx.compose.material.icons.rounded.Psychology
import androidx.compose.material.icons.rounded.Terminal
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch
import wiki.veritas.animus.R
import wiki.veritas.animus.protocol.MeshControlAction
import wiki.veritas.animus.protocol.ToolActivityGroup
import wiki.veritas.animus.ui.components.GenUiCardView
import wiki.veritas.animus.ui.components.HairlineTag
import wiki.veritas.animus.ui.components.SemanticTone
import wiki.veritas.animus.ui.components.StatusDot
import wiki.veritas.animus.ui.i18n.controlActionLabel
import wiki.veritas.animus.ui.i18n.t
import wiki.veritas.animus.ui.theme.LocalAnimusPalette
import wiki.veritas.animus.ui.theme.MonoCodeStyle
import wiki.veritas.animus.viewmodel.AnimusUiState
import wiki.veritas.animus.viewmodel.ChatMessageRole
import wiki.veritas.animus.viewmodel.ChatTurnItem

private val COMPOSER_ACTIONS = listOf(
    MeshControlAction.Prompt,
    MeshControlAction.Steer,
    MeshControlAction.Interrupt,
    MeshControlAction.Fork,
)

@Composable
fun ChatScreen(
    state: AnimusUiState,
    onSendPrompt: (String) -> Unit,
    onSelectHost: (String) -> Unit,
    onSelectAgent: (String) -> Unit,
    onSelectAction: (MeshControlAction) -> Unit,
    onToggleThinking: (String) -> Unit,
    onToggleToolGroup: (String) -> Unit,
    onCardAction: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val p = LocalAnimusPalette.current
    val listState = rememberLazyListState()
    val scope = rememberCoroutineScope()
    var draftText by rememberSaveable { mutableStateOf("") }

    // Smart Sticky Scroll: lock scroll when user scrolls up away from the latest item.
    val isNearBottom by remember {
        derivedStateOf {
            val total = listState.layoutInfo.totalItemsCount
            if (total == 0) return@derivedStateOf true
            val lastVisible = listState.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0
            lastVisible >= total - 2
        }
    }

    LaunchedEffect(state.chatTurns.size) {
        if (state.chatTurns.isNotEmpty() && isNearBottom) {
            listState.animateScrollToItem(state.chatTurns.lastIndex)
        }
    }

    Column(
        modifier = modifier
            .fillMaxSize()
            .background(p.background),
    ) {
        Box(
            modifier = Modifier
                .weight(1f)
                .fillMaxWidth(),
        ) {
            LazyColumn(
                state = listState,
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(horizontal = 14.dp, vertical = 12.dp),
                verticalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                items(items = state.chatTurns, key = { it.turnId }) { turn ->
                    ChatTurnView(
                        turn = turn,
                        showThinking = state.isThinkingVisible(),
                        thinkingExpanded = state.isThinkingExpanded(turn.turnId),
                        isToolGroupExpanded = state::isToolGroupExpanded,
                        onToggleThinking = { onToggleThinking(turn.turnId) },
                        onToggleToolGroup = onToggleToolGroup,
                        onCardAction = onCardAction,
                    )
                }
            }

            // Centered floating "Jump to bottom" compact micro-button
            androidx.compose.animation.AnimatedVisibility(
                visible = !isNearBottom && state.chatTurns.isNotEmpty(),
                enter = fadeIn(),
                exit = fadeOut(),
                modifier = Modifier
                    .align(Alignment.BottomCenter)
                    .padding(bottom = 12.dp),
            ) {
                Surface(
                    onClick = {
                        scope.launch {
                            listState.animateScrollToItem(state.chatTurns.lastIndex)
                        }
                    },
                    shape = RoundedCornerShape(18.dp),
                    color = p.surface,
                    border = BorderStroke(1.dp, p.borderStrong),
                    shadowElevation = 4.dp,
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 7.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(5.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.ArrowDownward,
                            contentDescription = null,
                            tint = p.accent,
                            modifier = Modifier.size(14.dp),
                        )
                        Text(
                            text = t(R.string.chat_jump_bottom),
                            style = MaterialTheme.typography.labelMedium,
                            color = p.text,
                        )
                    }
                }
            }
        }

        HorizontalDivider(color = p.border, thickness = 1.dp)

        ComposerDock(
            state = state,
            draftText = draftText,
            onDraftChange = { draftText = it },
            onSelectHost = onSelectHost,
            onSelectAgent = onSelectAgent,
            onSelectAction = onSelectAction,
            onSend = {
                val payload = draftText
                draftText = ""
                onSendPrompt(payload)
            },
        )
    }
}

@Composable
private fun ChatTurnView(
    turn: ChatTurnItem,
    showThinking: Boolean,
    thinkingExpanded: Boolean,
    isToolGroupExpanded: (String) -> Boolean,
    onToggleThinking: () -> Unit,
    onToggleToolGroup: (String) -> Unit,
    onCardAction: (String) -> Unit,
) {
    val p = LocalAnimusPalette.current
    val isUser = turn.role == ChatMessageRole.User

    Column(
        modifier = Modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                StatusDot(tone = if (isUser) SemanticTone.Muted else SemanticTone.Accent)
                Text(
                    text = if (isUser) t(R.string.chat_role_you) else t(R.string.chat_role_animus),
                    style = MaterialTheme.typography.labelLarge,
                    fontWeight = FontWeight.SemiBold,
                    color = p.text,
                )
                Text(
                    text = "${turn.hostId} · ${turn.agentName}",
                    style = MaterialTheme.typography.labelSmall,
                    color = p.textSubtle,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            Text(
                text = turn.timestamp,
                style = MaterialTheme.typography.labelSmall,
                color = p.textSubtle,
            )
        }

        if (isUser) {
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(10.dp))
                    .background(p.surfaceElevated)
                    .border(1.dp, p.border, RoundedCornerShape(10.dp))
                    .padding(horizontal = 12.dp, vertical = 10.dp),
            ) {
                Text(
                    text = turn.text,
                    style = MaterialTheme.typography.bodyLarge,
                    color = p.text,
                )
            }
        } else {
            if (showThinking && turn.thinkingSummary != null) {
                ThinkingBlock(
                    summaryText = turn.thinkingSummary.summary,
                    durationMs = turn.thinkingSummary.durationMs,
                    detailText = turn.thinkingDetail,
                    expanded = thinkingExpanded,
                    onToggle = onToggleThinking,
                )
            }

            turn.toolGroups.forEach { group ->
                ToolActivityGroupBlock(
                    group = group,
                    expanded = isToolGroupExpanded(group.groupId),
                    onToggle = { onToggleToolGroup(group.groupId) },
                )
            }

            Text(
                text = turn.text,
                style = MaterialTheme.typography.bodyLarge,
                color = p.text,
                modifier = Modifier.padding(horizontal = 2.dp),
            )

            turn.genUiCard?.let { card ->
                GenUiCardView(card = card, onActionClick = onCardAction)
            }
        }
    }
}

@Composable
private fun ThinkingBlock(
    summaryText: String,
    durationMs: Long,
    detailText: String?,
    expanded: Boolean,
    onToggle: () -> Unit,
) {
    val p = LocalAnimusPalette.current
    val shape = RoundedCornerShape(8.dp)
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(p.surface)
            .border(1.dp, p.border, shape)
            .clickable(onClick = onToggle)
            .padding(horizontal = 10.dp, vertical = 8.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                modifier = Modifier.weight(1f),
            ) {
                Icon(
                    imageVector = Icons.Rounded.Psychology,
                    contentDescription = null,
                    tint = p.accent,
                    modifier = Modifier.size(15.dp),
                )
                Text(
                    text = t(R.string.chat_thinking_label),
                    style = MaterialTheme.typography.labelLarge,
                    color = p.text,
                )
                Text(
                    text = t(R.string.chat_thinking_duration, durationMs),
                    style = MaterialTheme.typography.labelSmall,
                    color = p.textSubtle,
                )
            }
            Icon(
                imageVector = if (expanded) Icons.Rounded.KeyboardArrowUp else Icons.Rounded.KeyboardArrowDown,
                contentDescription = if (expanded) t(R.string.chat_thinking_hide) else t(R.string.chat_thinking_show),
                tint = p.textMuted,
                modifier = Modifier.size(18.dp),
            )
        }
        Text(
            text = summaryText,
            style = MaterialTheme.typography.bodySmall,
            color = p.textMuted,
            maxLines = if (expanded) Int.MAX_VALUE else 2,
            overflow = TextOverflow.Ellipsis,
        )
        AnimatedVisibility(visible = expanded && !detailText.isNullOrBlank()) {
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(6.dp))
                    .background(p.surfaceElevated)
                    .padding(8.dp),
            ) {
                Text(
                    text = detailText.orEmpty(),
                    style = MonoCodeStyle,
                    color = p.textMuted,
                )
            }
        }
    }
}

@Composable
private fun ToolActivityGroupBlock(
    group: ToolActivityGroup,
    expanded: Boolean,
    onToggle: () -> Unit,
) {
    val p = LocalAnimusPalette.current
    val shape = RoundedCornerShape(8.dp)
    val groupTone = when (group.status) {
        "completed" -> SemanticTone.Success
        "running" -> SemanticTone.Accent
        "failed" -> SemanticTone.Danger
        else -> SemanticTone.Warning
    }
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(p.surface)
            .border(1.dp, p.border, shape)
            .clickable(onClick = onToggle)
            .padding(horizontal = 10.dp, vertical = 8.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                modifier = Modifier.weight(1f),
            ) {
                Icon(
                    imageVector = Icons.Rounded.Terminal,
                    contentDescription = null,
                    tint = p.textMuted,
                    modifier = Modifier.size(15.dp),
                )
                StatusDot(tone = groupTone)
                Text(
                    text = group.semanticLabel,
                    style = MaterialTheme.typography.labelLarge,
                    color = p.text,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            Spacer(modifier = Modifier.width(6.dp))
            Text(
                text = t(R.string.chat_tools_count, group.completedCount, group.totalCount),
                style = MaterialTheme.typography.labelSmall,
                color = p.textSubtle,
            )
            Icon(
                imageVector = if (expanded) Icons.Rounded.KeyboardArrowUp else Icons.Rounded.KeyboardArrowDown,
                contentDescription = null,
                tint = p.textMuted,
                modifier = Modifier.size(18.dp),
            )
        }

        AnimatedVisibility(visible = expanded) {
            Column(
                modifier = Modifier.padding(top = 4.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                HorizontalDivider(color = p.border, thickness = 1.dp)
                group.steps.forEach { step ->
                    val stepTone = when (step.status) {
                        "completed" -> SemanticTone.Success
                        "running" -> SemanticTone.Accent
                        "failed" -> SemanticTone.Danger
                        else -> SemanticTone.Warning
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.SpaceBetween,
                    ) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                            modifier = Modifier.weight(1f),
                        ) {
                            StatusDot(tone = stepTone)
                            HairlineTag(label = step.category, tone = SemanticTone.Muted)
                            Column(modifier = Modifier.weight(1f)) {
                                Text(
                                    text = step.title,
                                    style = MaterialTheme.typography.bodySmall,
                                    color = p.text,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                step.target?.let { tgt ->
                                    Text(
                                        text = tgt,
                                        style = MonoCodeStyle,
                                        color = p.textSubtle,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                }
                            }
                        }
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            step.exitCode?.let { code ->
                                HairlineTag(
                                    label = t(R.string.chat_tool_exit_code, code),
                                    tone = if (code == 0) SemanticTone.Success else SemanticTone.Danger,
                                )
                            }
                            Text(
                                text = "${step.durationMs}ms",
                                style = MaterialTheme.typography.labelSmall,
                                color = p.textSubtle,
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun ComposerDock(
    state: AnimusUiState,
    draftText: String,
    onDraftChange: (String) -> Unit,
    onSelectHost: (String) -> Unit,
    onSelectAgent: (String) -> Unit,
    onSelectAction: (MeshControlAction) -> Unit,
    onSend: () -> Unit,
) {
    val p = LocalAnimusPalette.current
    val hosts = state.meshHosts?.hosts.orEmpty()
    val currentHost = hosts.firstOrNull { it.hostId == state.selectedHostId } ?: hosts.firstOrNull()
    val agents = currentHost?.agents.orEmpty()

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(p.surface)
            .padding(horizontal = 12.dp, vertical = 10.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        // Host + Agent + Control verb selector strip
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .horizontalScroll(rememberScrollState()),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            hosts.forEach { host ->
                SelectorChip(
                    label = host.hostId,
                    selected = host.hostId == state.selectedHostId,
                    onClick = { onSelectHost(host.hostId) },
                )
            }
            agents.forEach { agent ->
                SelectorChip(
                    label = agent.displayName,
                    selected = agent.agentId == state.selectedAgentId,
                    onClick = { onSelectAgent(agent.agentId) },
                )
            }
            COMPOSER_ACTIONS.forEach { action ->
                SelectorChip(
                    label = controlActionLabel(action),
                    selected = action == state.selectedControlAction,
                    accent = true,
                    onClick = { onSelectAction(action) },
                )
            }
        }

        val inputShape = RoundedCornerShape(10.dp)
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .clip(inputShape)
                .background(p.surfaceElevated)
                .border(1.dp, p.borderStrong, inputShape)
                .padding(start = 12.dp, end = 6.dp, top = 6.dp, bottom = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(modifier = Modifier.weight(1f)) {
                if (draftText.isEmpty()) {
                    Text(
                        text = t(R.string.chat_composer_placeholder),
                        style = MaterialTheme.typography.bodyMedium,
                        color = p.textSubtle,
                    )
                }
                BasicTextField(
                    value = draftText,
                    onValueChange = onDraftChange,
                    textStyle = MaterialTheme.typography.bodyMedium.copy(color = p.text),
                    cursorBrush = SolidColor(p.accent),
                    maxLines = 4,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
            Spacer(modifier = Modifier.width(6.dp))
            IconButton(
                onClick = onSend,
                enabled = draftText.isNotBlank() && !state.isSending,
                colors = IconButtonDefaults.filledIconButtonColors(
                    containerColor = p.accent,
                    contentColor = p.onAccent,
                    disabledContainerColor = p.surfaceSubtle,
                    disabledContentColor = p.textSubtle,
                ),
                modifier = Modifier.size(36.dp),
            ) {
                Icon(
                    imageVector = Icons.AutoMirrored.Rounded.Send,
                    contentDescription = t(R.string.chat_composer_send),
                    modifier = Modifier.size(18.dp),
                )
            }
        }
    }
}

@Composable
private fun SelectorChip(
    label: String,
    selected: Boolean,
    accent: Boolean = false,
    onClick: () -> Unit,
) {
    val p = LocalAnimusPalette.current
    val shape = RoundedCornerShape(6.dp)
    val bg = when {
        selected && accent -> p.accentSoft
        selected -> p.surfaceSubtle
        else -> p.surface
    }
    val border = when {
        selected && accent -> p.accent.copy(alpha = 0.6f)
        selected -> p.borderStrong
        else -> p.border
    }
    val fg = when {
        selected && accent -> p.accent
        selected -> p.text
        else -> p.textMuted
    }
    Box(
        modifier = Modifier
            .clip(shape)
            .background(bg)
            .border(1.dp, border, shape)
            .clickable(onClick = onClick)
            .padding(horizontal = 8.dp, vertical = 4.dp),
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelMedium,
            color = fg,
            maxLines = 1,
        )
    }
}
