package wiki.veritas.animus.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Dns
import androidx.compose.material.icons.rounded.Security
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import wiki.veritas.animus.R
import wiki.veritas.animus.protocol.LocusRole
import wiki.veritas.animus.protocol.MeshAgentStatus
import wiki.veritas.animus.protocol.MeshHostSummary
import wiki.veritas.animus.protocol.MitosisStage
import wiki.veritas.animus.protocol.MitosisUpgradeRun
import wiki.veritas.animus.protocol.NoemaLocusDescriptor
import wiki.veritas.animus.protocol.NoemaTopologyResponse
import wiki.veritas.animus.ui.components.AnimusCard
import wiki.veritas.animus.ui.components.HairlineActionButton
import wiki.veritas.animus.ui.components.HairlineTag
import wiki.veritas.animus.ui.components.MetricCell
import wiki.veritas.animus.ui.components.PrimaryActionButton
import wiki.veritas.animus.ui.components.SectionHeader
import wiki.veritas.animus.ui.components.SemanticTone
import wiki.veritas.animus.ui.components.StatusDot
import wiki.veritas.animus.ui.i18n.locusRoleLabel
import wiki.veritas.animus.ui.i18n.t
import wiki.veritas.animus.ui.theme.LocalAnimusPalette
import wiki.veritas.animus.ui.theme.MonoCodeStyle
import wiki.veritas.animus.viewmodel.AnimusUiState

@Composable
fun FieldScreen(
    state: AnimusUiState,
    onSpawnLoci: (Int) -> Unit,
    onPromoteLocus: (String) -> Unit,
    onRetireLocus: (String) -> Unit,
    onRunMitosis: (simulateFailure: Boolean) -> Unit,
    modifier: Modifier = Modifier,
) {
    val p = LocalAnimusPalette.current
    val topology = state.topology
    val hosts = state.meshHosts?.hosts.orEmpty()

    LazyColumn(
        modifier = modifier
            .fillMaxSize()
            .background(p.background),
        contentPadding = PaddingValues(horizontal = 14.dp, vertical = 12.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        if (topology != null) {
            item(key = "field-header") {
                SectionHeader(title = t(R.string.field_section_topology))
            }

            item(key = "field-overview") {
                FieldOverviewCard(topology = topology, onSpawnLoci = onSpawnLoci)
            }

            item(key = "mitosis-header") {
                SectionHeader(title = t(R.string.field_section_mitosis))
            }

            item(key = "mitosis-card") {
                MitosisPanelCard(
                    latestRun = topology.mitosisRuns.firstOrNull(),
                    onRunMitosis = onRunMitosis,
                )
            }

            item(key = "loci-header") {
                SectionHeader(
                    title = t(R.string.field_section_loci),
                    trailing = {
                        HairlineTag(
                            label = "${topology.totalParallelLoci}",
                            tone = SemanticTone.Accent,
                        )
                    },
                )
            }

            items(items = topology.loci, key = { it.locusId }) { locus ->
                LocusRowCard(
                    locus = locus,
                    isPrime = locus.locusId == topology.primeLocusId,
                    onPromote = { onPromoteLocus(locus.locusId) },
                    onRetire = { onRetireLocus(locus.locusId) },
                )
            }
        }

        item(key = "fleet-header") {
            SectionHeader(
                title = t(R.string.field_section_fleet),
                trailing = {
                    HairlineTag(
                        label = "${state.meshHosts?.onlineHosts ?: 0} / ${hosts.size}",
                        tone = SemanticTone.Success,
                    )
                },
            )
        }

        items(items = hosts, key = { it.hostId }) { host ->
            MeshHostCard(host = host)
        }
    }
}

@Composable
private fun FieldOverviewCard(
    topology: NoemaTopologyResponse,
    onSpawnLoci: (Int) -> Unit,
) {
    val p = LocalAnimusPalette.current
    AnimusCard {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Icon(
                    imageVector = Icons.Rounded.Security,
                    contentDescription = null,
                    tint = p.success,
                    modifier = Modifier.size(16.dp),
                )
                Text(
                    text = t(R.string.field_cipher_e2ee, topology.protocol),
                    style = MaterialTheme.typography.labelLarge,
                    color = p.success,
                )
            }
            Text(
                text = topology.fieldRootId,
                style = MonoCodeStyle,
                color = p.textSubtle,
            )
        }

        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(top = 10.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            MetricCell(
                label = t(R.string.field_metric_epoch),
                value = "#${topology.currentFencingEpoch}",
                tone = SemanticTone.Accent,
                modifier = Modifier.weight(1f),
            )
            MetricCell(
                label = t(R.string.field_metric_loci),
                value = "${topology.totalParallelLoci}",
                tone = SemanticTone.Success,
                modifier = Modifier.weight(1f),
            )
            MetricCell(
                label = t(R.string.field_metric_depth),
                value = "${topology.maxLineageDepth}",
                tone = SemanticTone.Neutral,
                modifier = Modifier.weight(1f),
            )
        }

        HorizontalDivider(
            color = p.border,
            thickness = 1.dp,
            modifier = Modifier.padding(vertical = 10.dp),
        )

        Text(
            text = t(R.string.field_spawn_title),
            style = MaterialTheme.typography.labelLarge,
            color = p.textMuted,
            modifier = Modifier.padding(bottom = 6.dp),
        )
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            HairlineActionButton(
                text = t(R.string.field_spawn_plus_1),
                onClick = { onSpawnLoci(1) },
                modifier = Modifier.weight(1f),
            )
            HairlineActionButton(
                text = t(R.string.field_spawn_plus_5),
                onClick = { onSpawnLoci(5) },
                modifier = Modifier.weight(1f),
            )
            PrimaryActionButton(
                text = t(R.string.field_spawn_plus_10),
                onClick = { onSpawnLoci(10) },
                modifier = Modifier.weight(1f),
            )
        }
    }
}

@Composable
private fun MitosisPanelCard(
    latestRun: MitosisUpgradeRun?,
    onRunMitosis: (simulateFailure: Boolean) -> Unit,
) {
    val p = LocalAnimusPalette.current
    AnimusCard {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            PrimaryActionButton(
                text = t(R.string.field_mitosis_upgrade),
                onClick = { onRunMitosis(false) },
                modifier = Modifier.weight(1f),
            )
            HairlineActionButton(
                text = t(R.string.field_mitosis_rollback_demo),
                tone = SemanticTone.Warning,
                onClick = { onRunMitosis(true) },
                modifier = Modifier.weight(1f),
            )
        }

        if (latestRun != null) {
            val stageTone = when (latestRun.stage) {
                MitosisStage.PrimaryReclaimed -> SemanticTone.Success
                MitosisStage.RolledBackToShadow -> SemanticTone.Warning
                MitosisStage.Aborted -> SemanticTone.Danger
                else -> SemanticTone.Accent
            }
            HorizontalDivider(
                color = p.border,
                thickness = 1.dp,
                modifier = Modifier.padding(vertical = 10.dp),
            )
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                HairlineTag(
                    label = latestRun.stage.wireName,
                    tone = stageTone,
                )
                Text(
                    text = t(R.string.field_mitosis_epochs, latestRun.startEpoch, latestRun.currentEpoch),
                    style = MonoCodeStyle,
                    color = p.textMuted,
                )
            }
            if (latestRun.isZeroDowntime()) {
                Text(
                    text = t(
                        R.string.field_mitosis_zero_downtime,
                        latestRun.droppedRequests,
                        latestRun.handoverLatencyMs,
                    ),
                    style = MaterialTheme.typography.labelLarge,
                    color = p.success,
                    modifier = Modifier.padding(top = 6.dp),
                )
            }
            Text(
                text = latestRun.summary,
                style = MaterialTheme.typography.bodySmall,
                color = p.textMuted,
                modifier = Modifier.padding(top = 4.dp),
            )
            Column(
                modifier = Modifier.padding(top = 8.dp),
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                latestRun.steps.takeLast(4).forEach { step ->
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
                            StatusDot(tone = stageTone)
                            Text(
                                text = step.detail,
                                style = MaterialTheme.typography.bodySmall,
                                color = p.text,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        Text(
                            text = "E${step.fencingEpoch} · ${step.durationMs}ms",
                            style = MonoCodeStyle,
                            color = p.textSubtle,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun LocusRowCard(
    locus: NoemaLocusDescriptor,
    isPrime: Boolean,
    onPromote: () -> Unit,
    onRetire: () -> Unit,
) {
    val p = LocalAnimusPalette.current
    val roleTone = when (locus.role) {
        LocusRole.Prime -> SemanticTone.Accent
        LocusRole.ActingPrime -> SemanticTone.Success
        LocusRole.Draining -> SemanticTone.Warning
        LocusRole.Retired -> SemanticTone.Muted
        else -> SemanticTone.Neutral
    }

    AnimusCard(contentPadding = PaddingValues(12.dp)) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                modifier = Modifier.weight(1f),
            ) {
                StatusDot(tone = if (locus.healthy && locus.role.isActive()) roleTone else SemanticTone.Muted)
                Text(
                    text = locus.locusId,
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.SemiBold,
                    color = p.text,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            HairlineTag(label = locusRoleLabel(locus.role), tone = roleTone)
        }

        Text(
            text = t(
                R.string.field_locus_meta,
                locus.hostId,
                locus.lineageDepth,
                locus.activeSessions,
                locus.ratchetStep,
            ),
            style = MonoCodeStyle,
            color = p.textMuted,
            modifier = Modifier.padding(top = 5.dp),
        )

        if (!isPrime && locus.role.isActive()) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(top = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                HairlineActionButton(
                    text = t(R.string.field_promote_prime),
                    tone = SemanticTone.Accent,
                    onClick = onPromote,
                    modifier = Modifier.weight(1f),
                )
                HairlineActionButton(
                    text = t(R.string.field_retire_locus),
                    tone = SemanticTone.Muted,
                    onClick = onRetire,
                )
            }
        }
    }
}

@Composable
private fun MeshHostCard(host: MeshHostSummary) {
    val p = LocalAnimusPalette.current
    AnimusCard(contentPadding = PaddingValues(12.dp)) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                modifier = Modifier.weight(1f),
            ) {
                Icon(
                    imageVector = Icons.Rounded.Dns,
                    contentDescription = null,
                    tint = if (host.online) p.success else p.textSubtle,
                    modifier = Modifier.size(16.dp),
                )
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = host.hostname,
                        style = MaterialTheme.typography.titleSmall,
                        color = p.text,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        text = t(R.string.field_host_summary, host.hostId, host.os, host.arch, host.agents.size),
                        style = MonoCodeStyle,
                        color = p.textMuted,
                    )
                }
            }
            HairlineTag(
                label = host.transport.name.lowercase(),
                tone = if (host.online) SemanticTone.Success else SemanticTone.Muted,
            )
        }

        Column(
            modifier = Modifier.padding(top = 8.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            host.agents.forEach { agent ->
                val statusTone = when (agent.status) {
                    MeshAgentStatus.Ready -> SemanticTone.Success
                    MeshAgentStatus.Busy -> SemanticTone.Warning
                    MeshAgentStatus.Degraded -> SemanticTone.Danger
                    MeshAgentStatus.Offline -> SemanticTone.Muted
                }
                HorizontalDivider(color = p.border, thickness = 1.dp)
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(top = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        modifier = Modifier.weight(1f),
                    ) {
                        StatusDot(tone = statusTone)
                        Column {
                            Text(
                                text = agent.displayName,
                                style = MaterialTheme.typography.bodyMedium,
                                color = p.text,
                            )
                            Text(
                                text = "${agent.provider.wireName} · v${agent.version}",
                                style = MonoCodeStyle,
                                color = p.textSubtle,
                            )
                        }
                    }
                    HairlineTag(
                        label = t(R.string.field_agent_sessions, agent.activeSessions),
                        tone = statusTone,
                    )
                }
            }
        }
    }
}
