package wiki.veritas.animus.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import wiki.veritas.animus.R
import wiki.veritas.animus.protocol.ActionStyle
import wiki.veritas.animus.protocol.ApprovalLane
import wiki.veritas.animus.protocol.CardBlock
import wiki.veritas.animus.protocol.CardSchema
import wiki.veritas.animus.protocol.DagNodeState
import wiki.veritas.animus.protocol.KpiTone
import wiki.veritas.animus.protocol.Severity
import wiki.veritas.animus.ui.i18n.t
import wiki.veritas.animus.ui.theme.LocalAnimusPalette
import wiki.veritas.animus.ui.theme.MonoCodeStyle

@Composable
fun GenUiCardView(
    card: CardSchema,
    onActionClick: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val p = LocalAnimusPalette.current
    AnimusCard(
        modifier = modifier,
        contentPadding = PaddingValues(12.dp),
    ) {
        if (!card.title.isNullOrBlank() || !card.subtitle.isNullOrBlank()) {
            Column(
                modifier = Modifier.padding(bottom = 8.dp),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                card.title?.let { title ->
                    Text(
                        text = title,
                        style = MaterialTheme.typography.titleSmall,
                        fontWeight = FontWeight.SemiBold,
                        color = p.text,
                    )
                }
                card.subtitle?.let { sub ->
                    Text(
                        text = sub,
                        style = MaterialTheme.typography.bodySmall,
                        color = p.textMuted,
                    )
                }
            }
            HorizontalDivider(color = p.border, thickness = 1.dp)
        }

        Column(
            modifier = Modifier.padding(top = 8.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            card.blocks.forEach { block ->
                when (block) {
                    is CardBlock.Summary -> SummaryBlockView(block)
                    is CardBlock.KpiRow -> KpiRowBlockView(block)
                    is CardBlock.CompareTable -> CompareTableBlockView(block)
                    is CardBlock.DiffApproval -> DiffApprovalBlockView(block, onActionClick)
                    is CardBlock.DagStatus -> DagStatusBlockView(block)
                    is CardBlock.CodeBlock -> CodeBlockView(block)
                    is CardBlock.ActionBar -> ActionBarBlockView(block, onActionClick)
                }
            }
        }
    }
}

@Composable
private fun SummaryBlockView(block: CardBlock.Summary) {
    val p = LocalAnimusPalette.current
    val tone = when (block.severity) {
        Severity.Success -> SemanticTone.Success
        Severity.Warning -> SemanticTone.Warning
        Severity.Error -> SemanticTone.Danger
        else -> SemanticTone.Accent
    }
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            StatusDot(tone = tone)
            Text(
                text = block.headline,
                style = MaterialTheme.typography.titleSmall,
                color = p.text,
            )
        }
        Text(
            text = block.body,
            style = MaterialTheme.typography.bodyMedium,
            color = p.textMuted,
        )
        if (block.badges.isNotEmpty()) {
            Row(
                modifier = Modifier
                    .padding(top = 2.dp)
                    .horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                block.badges.forEach { badge ->
                    HairlineTag(label = badge, tone = SemanticTone.Muted)
                }
            }
        }
    }
}

@Composable
private fun KpiRowBlockView(block: CardBlock.KpiRow) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        block.items.forEach { item ->
            val tone = when (item.tone) {
                KpiTone.Positive -> SemanticTone.Success
                KpiTone.Warning -> SemanticTone.Warning
                KpiTone.Negative -> SemanticTone.Danger
                KpiTone.Neutral -> SemanticTone.Neutral
            }
            MetricCell(
                label = item.label,
                value = item.value,
                delta = item.delta,
                tone = tone,
                modifier = Modifier.weight(1f),
            )
        }
    }
}

@Composable
private fun CompareTableBlockView(block: CardBlock.CompareTable) {
    val p = LocalAnimusPalette.current
    val shape = RoundedCornerShape(8.dp)
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .border(1.dp, p.border, shape),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .background(p.surfaceElevated)
                .padding(horizontal = 10.dp, vertical = 6.dp),
        ) {
            block.columns.forEachIndexed { idx, col ->
                Text(
                    text = col,
                    style = MaterialTheme.typography.labelMedium,
                    color = if (idx == block.highlightColumn) p.accent else p.textMuted,
                    modifier = Modifier.weight(1f),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        block.rows.forEach { row ->
            HorizontalDivider(color = p.border, thickness = 1.dp)
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 10.dp, vertical = 6.dp),
            ) {
                row.forEachIndexed { idx, cell ->
                    Text(
                        text = cell,
                        style = MaterialTheme.typography.labelSmall,
                        color = if (idx == block.highlightColumn) p.text else p.textMuted,
                        modifier = Modifier.weight(1f),
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
        if (!block.caption.isNullOrBlank()) {
            HorizontalDivider(color = p.border, thickness = 1.dp)
            Text(
                text = block.caption,
                style = MaterialTheme.typography.bodySmall,
                color = p.textSubtle,
                modifier = Modifier.padding(horizontal = 10.dp, vertical = 5.dp),
            )
        }
    }
}

@Composable
private fun DiffApprovalBlockView(
    block: CardBlock.DiffApproval,
    onActionClick: (String) -> Unit,
) {
    val p = LocalAnimusPalette.current
    val laneTone = when (block.lane) {
        ApprovalLane.Open -> SemanticTone.Success
        ApprovalLane.Guarded -> SemanticTone.Warning
        ApprovalLane.Closed -> SemanticTone.Danger
    }
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(8.dp))
            .background(p.surfaceElevated)
            .border(1.dp, p.border, RoundedCornerShape(8.dp))
            .padding(10.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = block.title,
                style = MaterialTheme.typography.titleSmall,
                color = p.text,
                modifier = Modifier.weight(1f),
            )
            HairlineTag(label = block.lane.name, tone = laneTone)
        }
        Text(
            text = block.summary,
            style = MaterialTheme.typography.bodySmall,
            color = p.textMuted,
        )
        block.files.forEach { file ->
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                Text(
                    text = file.path,
                    style = MonoCodeStyle,
                    color = p.text,
                    modifier = Modifier.weight(1f),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = "+${file.additions} -${file.deletions}",
                    style = MonoCodeStyle,
                    color = p.success,
                )
            }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            PrimaryActionButton(
                text = t(R.string.chat_card_approve),
                onClick = { onActionClick(block.approveActionId) },
            )
            HairlineActionButton(
                text = t(R.string.chat_card_reject),
                tone = SemanticTone.Danger,
                onClick = { onActionClick(block.rejectActionId) },
            )
        }
    }
}

@Composable
private fun DagStatusBlockView(block: CardBlock.DagStatus) {
    val p = LocalAnimusPalette.current
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Text(
            text = t(R.string.chat_card_rework_rounds, block.activeReworkRounds),
            style = MaterialTheme.typography.labelMedium,
            color = p.textMuted,
        )
        block.nodes.forEach { node ->
            val tone = when (node.state) {
                DagNodeState.Succeeded -> SemanticTone.Success
                DagNodeState.Running -> SemanticTone.Accent
                DagNodeState.GateFailed, DagNodeState.CircuitBroken -> SemanticTone.Danger
                DagNodeState.Skipped -> SemanticTone.Muted
                DagNodeState.Pending -> SemanticTone.Warning
            }
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    StatusDot(tone = tone)
                    Text(
                        text = node.label,
                        style = MaterialTheme.typography.bodySmall,
                        color = p.text,
                    )
                }
                HairlineTag(label = node.state.name.lowercase(), tone = tone)
            }
        }
    }
}

@Composable
private fun CodeBlockView(block: CardBlock.CodeBlock) {
    val p = LocalAnimusPalette.current
    val shape = RoundedCornerShape(8.dp)
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(p.codeBackground)
            .border(1.dp, p.border, shape),
    ) {
        if (!block.filename.isNullOrBlank() || !block.language.isNullOrBlank()) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(p.surfaceElevated)
                    .padding(horizontal = 10.dp, vertical = 5.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                Text(
                    text = block.filename ?: block.language.orEmpty(),
                    style = MonoCodeStyle,
                    color = p.textMuted,
                )
            }
        }
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .horizontalScroll(rememberScrollState())
                .padding(10.dp),
        ) {
            Text(
                text = block.code,
                style = MonoCodeStyle,
                color = p.text,
            )
        }
    }
}

@Composable
private fun ActionBarBlockView(
    block: CardBlock.ActionBar,
    onActionClick: (String) -> Unit,
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .horizontalScroll(rememberScrollState()),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        block.actions.forEach { action ->
            when (action.style) {
                ActionStyle.Primary -> PrimaryActionButton(
                    text = action.label,
                    onClick = { onActionClick(action.id) },
                )
                ActionStyle.Danger -> HairlineActionButton(
                    text = action.label,
                    tone = SemanticTone.Danger,
                    onClick = { onActionClick(action.id) },
                )
                else -> HairlineActionButton(
                    text = action.label,
                    onClick = { onActionClick(action.id) },
                )
            }
        }
    }
}
