package wiki.veritas.animus.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import java.util.Locale
import wiki.veritas.animus.R
import wiki.veritas.animus.protocol.AiMemoryFrame
import wiki.veritas.animus.protocol.CausalMemoryEdge
import wiki.veritas.animus.protocol.ContextMeter
import wiki.veritas.animus.protocol.EvolutionProposal
import wiki.veritas.animus.protocol.SelfPrRun
import wiki.veritas.animus.ui.components.AnimusCard
import wiki.veritas.animus.ui.components.HairlineActionButton
import wiki.veritas.animus.ui.components.HairlineTag
import wiki.veritas.animus.ui.components.MetricCell
import wiki.veritas.animus.ui.components.PrimaryActionButton
import wiki.veritas.animus.ui.components.SectionHeader
import wiki.veritas.animus.ui.components.SemanticTone
import wiki.veritas.animus.ui.components.StatusDot
import wiki.veritas.animus.ui.i18n.t
import wiki.veritas.animus.ui.theme.LocalAnimusPalette
import wiki.veritas.animus.ui.theme.MonoCodeStyle
import wiki.veritas.animus.viewmodel.AnimusUiState

@Composable
fun ContextScreen(
    state: AnimusUiState,
    onDecideApproval: (proposalId: String, approve: Boolean) -> Unit,
    onHotReload: () -> Unit,
    onSessionRollover: () -> Unit,
    onEvaluateDecay: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val p = LocalAnimusPalette.current
    LazyColumn(
        modifier = modifier
            .fillMaxSize()
            .background(p.background),
        contentPadding = PaddingValues(horizontal = 14.dp, vertical = 12.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        // 1. High-Priority Pinned Pending Approvals
        item(key = "approvals-header") {
            SectionHeader(
                title = t(R.string.context_section_approvals),
                trailing = {
                    HairlineTag(
                        label = "${state.pendingApprovals.size}",
                        tone = if (state.pendingApprovals.isEmpty()) SemanticTone.Success else SemanticTone.Warning,
                    )
                },
            )
        }

        if (state.pendingApprovals.isEmpty()) {
            item(key = "approvals-empty") {
                AnimusCard(contentPadding = PaddingValues(12.dp)) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        StatusDot(tone = SemanticTone.Success)
                        Text(
                            text = t(R.string.context_no_pending_approvals),
                            style = MaterialTheme.typography.bodyMedium,
                            color = p.textMuted,
                        )
                    }
                }
            }
        } else {
            items(items = state.pendingApprovals, key = { it.proposalId }) { proposal ->
                ApprovalCard(
                    proposal = proposal,
                    onApprove = { onDecideApproval(proposal.proposalId, true) },
                    onReject = { onDecideApproval(proposal.proposalId, false) },
                )
            }
        }

        // 2. Self-PR 4-Layer Verification Gate Cards
        if (state.selfPrRuns.isNotEmpty()) {
            item(key = "selfpr-header") {
                SectionHeader(
                    title = t(R.string.context_section_self_pr),
                    trailing = {
                        HairlineTag(
                            label = t(R.string.context_hot_reload_gen, state.hotReloadGeneration),
                            tone = SemanticTone.Accent,
                        )
                    },
                )
            }
            items(items = state.selfPrRuns, key = { it.runId }) { run ->
                SelfPrGateCard(run = run, onHotReload = onHotReload)
            }
        }

        // 3. Context Pulse (Window + KV Cache + Rollover)
        state.contextMeter?.let { meter ->
            item(key = "pulse-header") {
                SectionHeader(title = t(R.string.context_section_pulse))
            }
            item(key = "pulse-card") {
                ContextPulseCard(meter = meter, onRollover = onSessionRollover)
            }
        }

        // 4. AI 4-Layer Memory Frame
        state.memoryFrame?.let { frame ->
            item(key = "memory-header") {
                SectionHeader(title = t(R.string.context_section_memory))
            }
            item(key = "memory-card") {
                MemoryFrameCard(frame = frame)
            }
        }

        // 5. Causal Memory Graph
        val edges = state.memoryGraph?.edges.orEmpty()
        if (edges.isNotEmpty()) {
            item(key = "causal-header") {
                SectionHeader(
                    title = t(R.string.context_section_causal),
                    trailing = {
                        HairlineActionButton(
                            text = t(R.string.context_decay_action),
                            onClick = onEvaluateDecay,
                        )
                    },
                )
            }
            items(items = edges, key = { it.edgeId }) { edge ->
                CausalEdgeCard(edge = edge)
            }
        }
    }
}

@Composable
private fun ApprovalCard(
    proposal: EvolutionProposal,
    onApprove: () -> Unit,
    onReject: () -> Unit,
) {
    val p = LocalAnimusPalette.current
    val revertPct = String.format(Locale.US, "%.0f%%", proposal.revertRate * 100.0)
    AnimusCard {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = proposal.title,
                style = MaterialTheme.typography.titleSmall,
                fontWeight = FontWeight.SemiBold,
                color = p.text,
                modifier = Modifier.weight(1f),
            )
            HairlineTag(label = proposal.lane.name, tone = SemanticTone.Warning)
        }

        Text(
            text = proposal.rationale,
            style = MaterialTheme.typography.bodySmall,
            color = p.textMuted,
            modifier = Modifier.padding(top = 4.dp),
        )

        Text(
            text = t(R.string.context_approval_goal, proposal.quantifiedGoal),
            style = MaterialTheme.typography.labelMedium,
            color = p.text,
            modifier = Modifier.padding(top = 6.dp),
        )

        Text(
            text = t(R.string.context_approval_meta, revertPct, proposal.killDate),
            style = MonoCodeStyle,
            color = p.textSubtle,
            modifier = Modifier.padding(top = 2.dp),
        )

        Box(
            modifier = Modifier
                .fillMaxWidth()
                .padding(top = 8.dp)
                .clip(RoundedCornerShape(6.dp))
                .background(p.codeBackground)
                .border(1.dp, p.border, RoundedCornerShape(6.dp))
                .padding(8.dp),
        ) {
            Text(
                text = "${proposal.targetPath}\n${proposal.unifiedDiff.trim()}",
                style = MonoCodeStyle,
                color = p.text,
            )
        }

        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(top = 10.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            PrimaryActionButton(
                text = t(R.string.context_approval_approve),
                onClick = onApprove,
                modifier = Modifier.weight(1f),
            )
            HairlineActionButton(
                text = t(R.string.context_approval_reject),
                tone = SemanticTone.Danger,
                onClick = onReject,
                modifier = Modifier.weight(1f),
            )
        }
    }
}

@Composable
private fun SelfPrGateCard(
    run: SelfPrRun,
    onHotReload: () -> Unit,
) {
    val p = LocalAnimusPalette.current
    val gatesOk = run.allGatesPassed()
    AnimusCard {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = run.defect.title,
                style = MaterialTheme.typography.titleSmall,
                fontWeight = FontWeight.SemiBold,
                color = p.text,
                modifier = Modifier.weight(1f),
            )
            HairlineTag(
                label = run.stage.name,
                tone = if (gatesOk) SemanticTone.Success else SemanticTone.Warning,
            )
        }

        Text(
            text = if (gatesOk) t(R.string.context_self_pr_gates_pass) else t(R.string.context_self_pr_gates_fail),
            style = MaterialTheme.typography.labelLarge,
            color = if (gatesOk) p.success else p.warning,
            modifier = Modifier.padding(top = 6.dp),
        )

        Column(
            modifier = Modifier.padding(top = 8.dp),
            verticalArrangement = Arrangement.spacedBy(5.dp),
        ) {
            run.verificationLayers.forEach { layer ->
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        modifier = Modifier.weight(1f),
                    ) {
                        StatusDot(tone = if (layer.passed) SemanticTone.Success else SemanticTone.Danger)
                        Text(
                            text = layer.layer.name,
                            style = MaterialTheme.typography.labelMedium,
                            color = p.text,
                        )
                        Text(
                            text = layer.summary,
                            style = MaterialTheme.typography.bodySmall,
                            color = p.textMuted,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    Text(
                        text = "${layer.durationMs}ms",
                        style = MonoCodeStyle,
                        color = p.textSubtle,
                    )
                }
            }
        }

        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(top = 10.dp),
            horizontalArrangement = Arrangement.End,
        ) {
            PrimaryActionButton(
                text = t(R.string.context_hot_reload),
                onClick = onHotReload,
                enabled = gatesOk,
            )
        }
    }
}

@Composable
private fun ContextPulseCard(
    meter: ContextMeter,
    onRollover: () -> Unit,
) {
    val p = LocalAnimusPalette.current
    val util = meter.utilizationRatio().toFloat().coerceIn(0f, 1f)
    val cacheHitPct = String.format(Locale.US, "%.0f%%", meter.cacheHitRatio() * 100.0)
    val utilPct = String.format(Locale.US, "%.1f%%", meter.utilizationRatio() * 100.0)

    AnimusCard {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            MetricCell(
                label = t(R.string.context_window_usage),
                value = utilPct,
                delta = "${meter.inputTokens / 1000}K",
                tone = if (meter.rolloverRecommended) SemanticTone.Warning else SemanticTone.Accent,
                modifier = Modifier.weight(1f),
            )
            MetricCell(
                label = t(R.string.context_kv_cache_hit),
                value = cacheHitPct,
                delta = t(R.string.context_turn_count, meter.turn),
                tone = SemanticTone.Success,
                modifier = Modifier.weight(1f),
            )
        }

        LinearProgressIndicator(
            progress = { util },
            modifier = Modifier
                .fillMaxWidth()
                .padding(top = 10.dp)
                .height(6.dp)
                .clip(RoundedCornerShape(3.dp)),
            color = if (meter.rolloverRecommended) p.warning else p.accent,
            trackColor = p.surfaceSubtle,
        )

        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(top = 10.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            HairlineTag(
                label = if (meter.rolloverRecommended) {
                    t(R.string.context_rollover_recommended)
                } else {
                    t(R.string.context_rollover_healthy)
                },
                tone = if (meter.rolloverRecommended) SemanticTone.Warning else SemanticTone.Success,
            )
            HairlineActionButton(
                text = t(R.string.context_rollover_action),
                onClick = onRollover,
            )
        }
    }
}

@Composable
private fun MemoryFrameCard(frame: AiMemoryFrame) {
    val p = LocalAnimusPalette.current
    val valid = frame.validateBudget()
    val ratio = if (frame.maxBytes > 0) {
        (frame.usedBytes.toFloat() / frame.maxBytes.toFloat()).coerceIn(0f, 1f)
    } else {
        0f
    }

    AnimusCard {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = t(R.string.context_memory_budget, frame.usedBytes, frame.maxBytes),
                style = MaterialTheme.typography.titleSmall,
                fontWeight = FontWeight.SemiBold,
                color = p.text,
            )
            HairlineTag(
                label = if (valid) t(R.string.context_memory_budget_ok) else t(R.string.context_memory_budget_bad),
                tone = if (valid) SemanticTone.Success else SemanticTone.Danger,
            )
        }

        LinearProgressIndicator(
            progress = { ratio },
            modifier = Modifier
                .fillMaxWidth()
                .padding(top = 8.dp)
                .height(6.dp)
                .clip(RoundedCornerShape(3.dp)),
            color = if (valid) p.success else p.danger,
            trackColor = p.surfaceSubtle,
        )

        Text(
            text = t(R.string.context_memory_prefix_hash, frame.prefixHash.take(16)),
            style = MonoCodeStyle,
            color = p.textSubtle,
            modifier = Modifier.padding(top = 6.dp),
        )

        Column(
            modifier = Modifier.padding(top = 8.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            frame.slots.forEach { slot ->
                HorizontalDivider(color = p.border, thickness = 1.dp)
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(top = 4.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = slot.content,
                        style = MaterialTheme.typography.bodySmall,
                        color = p.text,
                        modifier = Modifier.weight(1f),
                    )
                    HairlineTag(
                        label = if (slot.stablePrefix) t(R.string.context_slot_stable) else t(R.string.context_slot_dynamic),
                        tone = if (slot.stablePrefix) SemanticTone.Accent else SemanticTone.Muted,
                    )
                }
            }
        }
    }
}

@Composable
private fun CausalEdgeCard(edge: CausalMemoryEdge) {
    val p = LocalAnimusPalette.current
    val utilStr = String.format(Locale.US, "%.2f", edge.utilityScore)
    AnimusCard(contentPadding = PaddingValues(12.dp)) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = edge.invariant,
                style = MaterialTheme.typography.titleSmall,
                color = p.text,
                modifier = Modifier.weight(1f),
            )
            if (edge.promotedToFederated) {
                HairlineTag(label = t(R.string.context_causal_federated), tone = SemanticTone.Accent)
            }
        }
        Text(
            text = "${edge.symptom} → ${edge.rootCause}",
            style = MaterialTheme.typography.bodySmall,
            color = p.textMuted,
            modifier = Modifier.padding(top = 4.dp),
        )
        Text(
            text = t(R.string.context_causal_utility, utilStr, edge.preventedFailures),
            style = MonoCodeStyle,
            color = p.textSubtle,
            modifier = Modifier.padding(top = 4.dp),
        )
    }
}
