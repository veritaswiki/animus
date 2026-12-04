package wiki.veritas.animus.ui.components

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import wiki.veritas.animus.ui.theme.LocalAnimusPalette
import wiki.veritas.animus.ui.theme.TabularMetricStyle

enum class SemanticTone {
    Neutral,
    Muted,
    Accent,
    Success,
    Warning,
    Danger,
}

@Composable
fun toneForeground(tone: SemanticTone): Color {
    val p = LocalAnimusPalette.current
    return when (tone) {
        SemanticTone.Accent -> p.accent
        SemanticTone.Success -> p.success
        SemanticTone.Warning -> p.warning
        SemanticTone.Danger -> p.danger
        SemanticTone.Neutral -> p.text
        SemanticTone.Muted -> p.textMuted
    }
}

@Composable
fun toneBackground(tone: SemanticTone): Color {
    val p = LocalAnimusPalette.current
    return when (tone) {
        SemanticTone.Accent -> p.accentSoft
        SemanticTone.Success -> p.successSoft
        SemanticTone.Warning -> p.warningSoft
        SemanticTone.Danger -> p.dangerSoft
        SemanticTone.Neutral -> p.surfaceElevated
        SemanticTone.Muted -> p.surfaceElevated
    }
}

@Composable
fun AnimusCard(
    modifier: Modifier = Modifier,
    elevated: Boolean = false,
    contentPadding: PaddingValues = PaddingValues(14.dp),
    content: @Composable ColumnScope.() -> Unit,
) {
    val p = LocalAnimusPalette.current
    Surface(
        modifier = modifier.fillMaxWidth(),
        shape = RoundedCornerShape(10.dp),
        color = if (elevated) p.surfaceElevated else p.surface,
        border = BorderStroke(1.dp, p.border),
        tonalElevation = 0.dp,
    ) {
        Column(
            modifier = Modifier.padding(contentPadding),
            content = content,
        )
    }
}

@Composable
fun StatusDot(
    tone: SemanticTone,
    modifier: Modifier = Modifier,
) {
    val color = toneForeground(tone)
    Box(
        modifier = modifier
            .size(7.dp)
            .clip(CircleShape)
            .background(color),
    )
}

@Composable
fun HairlineTag(
    label: String,
    tone: SemanticTone = SemanticTone.Muted,
    modifier: Modifier = Modifier,
) {
    val fg = toneForeground(tone)
    val bg = toneBackground(tone)
    val shape = RoundedCornerShape(6.dp)
    Box(
        modifier = modifier
            .clip(shape)
            .background(bg)
            .padding(horizontal = 7.dp, vertical = 3.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelMedium,
            color = fg,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
fun SectionHeader(
    title: String,
    modifier: Modifier = Modifier,
    trailing: (@Composable () -> Unit)? = null,
) {
    val p = LocalAnimusPalette.current
    Row(
        modifier = modifier
            .fillMaxWidth()
            .padding(vertical = 2.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.SpaceBetween,
    ) {
        Text(
            text = title,
            style = MaterialTheme.typography.titleMedium,
            color = p.text,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f),
        )
        if (trailing != null) {
            Spacer(modifier = Modifier.width(8.dp))
            trailing()
        }
    }
}

@Composable
fun MetricCell(
    label: String,
    value: String,
    modifier: Modifier = Modifier,
    delta: String? = null,
    tone: SemanticTone = SemanticTone.Neutral,
) {
    val p = LocalAnimusPalette.current
    val shape = RoundedCornerShape(8.dp)
    Column(
        modifier = modifier
            .clip(shape)
            .background(p.surfaceElevated)
            .border(1.dp, p.border, shape)
            .padding(horizontal = 10.dp, vertical = 8.dp),
        verticalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelMedium,
            color = p.textMuted,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        Row(
            verticalAlignment = Alignment.Bottom,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Text(
                text = value,
                style = TabularMetricStyle,
                color = if (tone == SemanticTone.Neutral) p.text else toneForeground(tone),
                maxLines = 1,
            )
            if (!delta.isNullOrBlank()) {
                Text(
                    text = delta,
                    style = MaterialTheme.typography.labelSmall,
                    color = toneForeground(tone),
                    maxLines = 1,
                )
            }
        }
    }
}

@Composable
fun <T> SegmentedSelector(
    options: List<Pair<T, String>>,
    selected: T,
    onSelect: (T) -> Unit,
    modifier: Modifier = Modifier,
) {
    val p = LocalAnimusPalette.current
    val containerShape = RoundedCornerShape(8.dp)
    Row(
        modifier = modifier
            .fillMaxWidth()
            .clip(containerShape)
            .background(p.surfaceElevated)
            .border(1.dp, p.border, containerShape)
            .padding(3.dp),
        horizontalArrangement = Arrangement.spacedBy(3.dp),
    ) {
        options.forEach { (value, label) ->
            val isSelected = value == selected
            val itemShape = RoundedCornerShape(6.dp)
            Box(
                modifier = Modifier
                    .weight(1f)
                    .clip(itemShape)
                    .background(if (isSelected) p.surface else Color.Transparent)
                    .then(
                        if (isSelected) Modifier.border(1.dp, p.borderStrong, itemShape)
                        else Modifier,
                    )
                    .clickable { onSelect(value) }
                    .padding(horizontal = 8.dp, vertical = 8.dp),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    text = label,
                    style = MaterialTheme.typography.labelLarge,
                    fontWeight = if (isSelected) FontWeight.SemiBold else FontWeight.Medium,
                    color = if (isSelected) p.text else p.textMuted,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

@Composable
fun PrimaryActionButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
) {
    val p = LocalAnimusPalette.current
    Button(
        onClick = onClick,
        enabled = enabled,
        modifier = modifier,
        shape = RoundedCornerShape(8.dp),
        colors = ButtonDefaults.buttonColors(
            containerColor = p.accent,
            contentColor = p.onAccent,
            disabledContainerColor = p.surfaceSubtle,
            disabledContentColor = p.textSubtle,
        ),
        contentPadding = PaddingValues(horizontal = 12.dp, vertical = 8.dp),
    ) {
        Text(
            text = text,
            style = MaterialTheme.typography.labelLarge,
            fontWeight = FontWeight.SemiBold,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
fun HairlineActionButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    tone: SemanticTone = SemanticTone.Neutral,
    enabled: Boolean = true,
) {
    val p = LocalAnimusPalette.current
    val fg = if (tone == SemanticTone.Neutral) p.text else toneForeground(tone)
    val borderColor = if (tone == SemanticTone.Neutral) p.borderStrong else fg.copy(alpha = 0.45f)
    OutlinedButton(
        onClick = onClick,
        enabled = enabled,
        modifier = modifier,
        shape = RoundedCornerShape(8.dp),
        border = BorderStroke(1.dp, borderColor),
        colors = ButtonDefaults.outlinedButtonColors(
            containerColor = p.surface,
            contentColor = fg,
        ),
        contentPadding = PaddingValues(horizontal = 10.dp, vertical = 7.dp),
    ) {
        Text(
            text = text,
            style = MaterialTheme.typography.labelLarge,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}
