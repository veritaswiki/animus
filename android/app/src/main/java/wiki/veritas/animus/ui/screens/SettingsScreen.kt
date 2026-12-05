package wiki.veritas.animus.ui.screens

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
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
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.KeyboardArrowDown
import androidx.compose.material.icons.rounded.KeyboardArrowUp
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import wiki.veritas.animus.BuildConfig
import wiki.veritas.animus.R
import wiki.veritas.animus.protocol.NOEMA_CIPHER_PROTOCOL
import wiki.veritas.animus.protocol.ThinkingDisplayMode
import wiki.veritas.animus.protocol.UiLanguage
import wiki.veritas.animus.protocol.UiThemeMode
import wiki.veritas.animus.ui.components.AnimusCard
import wiki.veritas.animus.ui.components.HairlineTag
import wiki.veritas.animus.ui.components.PrimaryActionButton
import wiki.veritas.animus.ui.components.SectionHeader
import wiki.veritas.animus.ui.components.SegmentedSelector
import wiki.veritas.animus.ui.components.SemanticTone
import wiki.veritas.animus.ui.i18n.t
import wiki.veritas.animus.ui.theme.LocalAnimusPalette
import wiki.veritas.animus.ui.theme.MonoCodeStyle
import wiki.veritas.animus.viewmodel.AnimusUiState
import wiki.veritas.animus.viewmodel.SettingsSection

@Composable
fun SettingsScreen(
    state: AnimusUiState,
    onSearchChange: (String) -> Unit,
    onSelectTheme: (UiThemeMode) -> Unit,
    onSelectLanguage: (UiLanguage) -> Unit,
    onSelectThinking: (ThinkingDisplayMode) -> Unit,
    onToggleDemoMode: (Boolean) -> Unit,
    onSaveConnection: (url: String, token: String, cookie: String) -> Unit,
    onToggleDiagnostics: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val p = LocalAnimusPalette.current
    val visibleSections = state.matchingSettingsSections()

    var endpointDraft by rememberSaveable { mutableStateOf(state.settings.endpointUrl) }
    var tokenDraft by remember { mutableStateOf(state.settings.bearerToken) }
    var cookieDraft by remember { mutableStateOf(state.settings.cfAccessCookie) }

    LaunchedEffect(state.settings.endpointUrl) {
        if (endpointDraft.isBlank()) endpointDraft = state.settings.endpointUrl
    }

    LazyColumn(
        modifier = modifier
            .fillMaxSize()
            .background(p.background),
        contentPadding = PaddingValues(horizontal = 14.dp, vertical = 12.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        // Real-time Settings Search Bar
        item(key = "settings-search") {
            SettingsSearchBar(
                query = state.settingsSearchQuery,
                onQueryChange = onSearchChange,
            )
        }

        if (visibleSections.isEmpty()) {
            item(key = "settings-empty") {
                AnimusCard {
                    Text(
                        text = t(R.string.settings_empty_search),
                        style = MaterialTheme.typography.bodyMedium,
                        color = p.textMuted,
                    )
                }
            }
        }

        // Section 1: Appearance & Language
        if (SettingsSection.Appearance in visibleSections) {
            item(key = "sec-appearance") {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    SectionHeader(title = t(R.string.settings_sec_appearance))
                    AnimusCard {
                        Text(
                            text = t(R.string.settings_theme_label),
                            style = MaterialTheme.typography.labelLarge,
                            color = p.textMuted,
                            modifier = Modifier.padding(bottom = 6.dp),
                        )
                        SegmentedSelector(
                            options = listOf(
                                UiThemeMode.System to t(R.string.settings_theme_system),
                                UiThemeMode.Dark to t(R.string.settings_theme_dark),
                                UiThemeMode.Light to t(R.string.settings_theme_light),
                            ),
                            selected = state.settings.theme,
                            onSelect = onSelectTheme,
                        )

                        HorizontalDivider(
                            color = p.border,
                            thickness = 1.dp,
                            modifier = Modifier.padding(vertical = 12.dp),
                        )

                        Text(
                            text = t(R.string.settings_lang_label),
                            style = MaterialTheme.typography.labelLarge,
                            color = p.textMuted,
                            modifier = Modifier.padding(bottom = 6.dp),
                        )
                        SegmentedSelector(
                            options = listOf(
                                UiLanguage.System to t(R.string.settings_lang_system),
                                UiLanguage.ZhCn to t(R.string.settings_lang_zh),
                                UiLanguage.En to t(R.string.settings_lang_en),
                            ),
                            selected = state.settings.language,
                            onSelect = onSelectLanguage,
                        )
                    }
                }
            }
        }

        // Section 2: Output & Thinking (3 modes)
        if (SettingsSection.Output in visibleSections) {
            item(key = "sec-output") {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    SectionHeader(title = t(R.string.settings_sec_output))
                    AnimusCard {
                        Text(
                            text = t(R.string.settings_thinking_label),
                            style = MaterialTheme.typography.labelLarge,
                            color = p.textMuted,
                            modifier = Modifier.padding(bottom = 6.dp),
                        )
                        SegmentedSelector(
                            options = listOf(
                                ThinkingDisplayMode.AutoCollapse to t(R.string.settings_thinking_auto),
                                ThinkingDisplayMode.AlwaysHide to t(R.string.settings_thinking_hide),
                                ThinkingDisplayMode.AlwaysExpand to t(R.string.settings_thinking_expand),
                            ),
                            selected = state.settings.thinkingDisplay,
                            onSelect = onSelectThinking,
                        )
                        Text(
                            text = t(R.string.settings_thinking_desc),
                            style = MaterialTheme.typography.bodySmall,
                            color = p.textSubtle,
                            modifier = Modifier.padding(top = 8.dp),
                        )
                    }
                }
            }
        }

        // Section 3: Connection & Channel
        if (SettingsSection.Connection in visibleSections) {
            item(key = "sec-connection") {
                val isDev = BuildConfig.ANIMUS_CHANNEL == "dev"
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    SectionHeader(
                        title = t(R.string.settings_sec_connection),
                        trailing = {
                            HairlineTag(
                                label = if (isDev) t(R.string.badge_channel_dev) else t(R.string.badge_channel_stable),
                                tone = if (isDev) SemanticTone.Warning else SemanticTone.Success,
                            )
                        },
                    )
                    AnimusCard {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.SpaceBetween,
                        ) {
                            Column(modifier = Modifier.weight(1f)) {
                                Text(
                                    text = t(R.string.settings_demo_title),
                                    style = MaterialTheme.typography.titleSmall,
                                    color = p.text,
                                )
                                Text(
                                    text = t(R.string.settings_demo_desc),
                                    style = MaterialTheme.typography.bodySmall,
                                    color = p.textMuted,
                                )
                            }
                            Spacer(modifier = Modifier.width(12.dp))
                            Switch(
                                checked = state.settings.demoMode,
                                onCheckedChange = onToggleDemoMode,
                                colors = SwitchDefaults.colors(
                                    checkedThumbColor = p.onAccent,
                                    checkedTrackColor = p.accent,
                                ),
                            )
                        }

                        HorizontalDivider(
                            color = p.border,
                            thickness = 1.dp,
                            modifier = Modifier.padding(vertical = 10.dp),
                        )

                        SettingsTextField(
                            label = t(R.string.settings_endpoint_label),
                            value = endpointDraft,
                            placeholder = t(R.string.settings_endpoint_hint),
                            onValueChange = { endpointDraft = it },
                        )

                        Spacer(modifier = Modifier.padding(top = 8.dp))

                        SettingsTextField(
                            label = t(R.string.settings_token_label),
                            value = tokenDraft,
                            placeholder = t(R.string.settings_token_hint),
                            secret = true,
                            onValueChange = { tokenDraft = it },
                        )

                        Spacer(modifier = Modifier.padding(top = 8.dp))

                        SettingsTextField(
                            label = t(R.string.settings_cookie_label),
                            value = cookieDraft,
                            placeholder = t(R.string.settings_cookie_hint),
                            secret = true,
                            onValueChange = { cookieDraft = it },
                        )

                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(top = 12.dp),
                            horizontalArrangement = Arrangement.End,
                        ) {
                            PrimaryActionButton(
                                text = t(R.string.settings_sync_now),
                                onClick = { onSaveConnection(endpointDraft, tokenDraft, cookieDraft) },
                            )
                        }
                    }
                }
            }
        }

        // Section 4: Safety & Approvals
        if (SettingsSection.Safety in visibleSections) {
            item(key = "sec-safety") {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    SectionHeader(title = t(R.string.settings_sec_safety))
                    AnimusCard {
                        Text(
                            text = t(R.string.settings_safety_title),
                            style = MaterialTheme.typography.titleSmall,
                            color = p.text,
                        )
                        Text(
                            text = t(R.string.settings_safety_desc),
                            style = MaterialTheme.typography.bodySmall,
                            color = p.textMuted,
                            modifier = Modifier.padding(top = 4.dp),
                        )
                        HorizontalDivider(
                            color = p.border,
                            thickness = 1.dp,
                            modifier = Modifier.padding(vertical = 8.dp),
                        )
                        Text(
                            text = t(R.string.settings_safety_tls),
                            style = MaterialTheme.typography.bodySmall,
                            color = p.textSubtle,
                        )
                    }
                }
            }
        }

        // Section 5: Advanced Diagnostics (collapsed by default)
        if (SettingsSection.Diagnostics in visibleSections) {
            item(key = "sec-diagnostics") {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    SectionHeader(title = t(R.string.settings_sec_diagnostics))
                    AnimusCard {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clickable(onClick = onToggleDiagnostics),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                text = if (state.diagnosticsExpanded) {
                                    t(R.string.settings_diag_collapse)
                                } else {
                                    t(R.string.settings_diag_expand)
                                },
                                style = MaterialTheme.typography.titleSmall,
                                color = p.text,
                            )
                            Icon(
                                imageVector = if (state.diagnosticsExpanded) {
                                    Icons.Rounded.KeyboardArrowUp
                                } else {
                                    Icons.Rounded.KeyboardArrowDown
                                },
                                contentDescription = null,
                                tint = p.textMuted,
                            )
                        }

                        AnimatedVisibility(visible = state.diagnosticsExpanded) {
                            Column(
                                modifier = Modifier.padding(top = 10.dp),
                                verticalArrangement = Arrangement.spacedBy(6.dp),
                            ) {
                                HorizontalDivider(color = p.border, thickness = 1.dp)
                                DiagnosticRow(t(R.string.settings_diag_package), BuildConfig.APPLICATION_ID)
                                DiagnosticRow(t(R.string.settings_diag_version), BuildConfig.VERSION_NAME)
                                DiagnosticRow(t(R.string.settings_channel_label), BuildConfig.ANIMUS_CHANNEL)
                                DiagnosticRow(t(R.string.settings_diag_protocol), state.topology?.protocol ?: NOEMA_CIPHER_PROTOCOL)
                                DiagnosticRow(
                                    t(R.string.settings_diag_epoch),
                                    "#${state.topology?.currentFencingEpoch ?: 0}",
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun SettingsSearchBar(
    query: String,
    onQueryChange: (String) -> Unit,
) {
    val p = LocalAnimusPalette.current
    val shape = RoundedCornerShape(10.dp)
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(p.surface)
            .border(1.dp, p.borderStrong, shape)
            .padding(horizontal = 10.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(
            imageVector = Icons.Rounded.Search,
            contentDescription = null,
            tint = p.textMuted,
            modifier = Modifier.size(18.dp),
        )
        Spacer(modifier = Modifier.width(8.dp))
        Box(modifier = Modifier.weight(1f)) {
            if (query.isEmpty()) {
                Text(
                    text = t(R.string.settings_search_placeholder),
                    style = MaterialTheme.typography.bodyMedium,
                    color = p.textSubtle,
                )
            }
            BasicTextField(
                value = query,
                onValueChange = onQueryChange,
                singleLine = true,
                textStyle = MaterialTheme.typography.bodyMedium.copy(color = p.text),
                cursorBrush = SolidColor(p.accent),
                modifier = Modifier.fillMaxWidth(),
            )
        }
        if (query.isNotEmpty()) {
            IconButton(
                onClick = { onQueryChange("") },
                modifier = Modifier.size(48.dp),
            ) {
                Icon(
                    imageVector = Icons.Rounded.Close,
                    contentDescription = null,
                    tint = p.textMuted,
                    modifier = Modifier.size(16.dp),
                )
            }
        }
    }
}

@Composable
private fun SettingsTextField(
    label: String,
    value: String,
    placeholder: String,
    secret: Boolean = false,
    onValueChange: (String) -> Unit,
) {
    val p = LocalAnimusPalette.current
    val shape = RoundedCornerShape(8.dp)
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelMedium,
            color = p.textMuted,
        )
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .clip(shape)
                .background(p.surfaceElevated)
                .border(1.dp, p.border, shape)
                .padding(horizontal = 10.dp, vertical = 9.dp),
        ) {
            if (value.isEmpty()) {
                Text(
                    text = placeholder,
                    style = MaterialTheme.typography.bodySmall,
                    color = p.textSubtle,
                )
            }
            BasicTextField(
                value = value,
                onValueChange = onValueChange,
                singleLine = true,
                textStyle = MonoCodeStyle.copy(color = p.text),
                cursorBrush = SolidColor(p.accent),
                visualTransformation = if (secret) PasswordVisualTransformation() else VisualTransformation.None,
                modifier = Modifier.fillMaxWidth(),
            )
        }
    }
}

@Composable
private fun DiagnosticRow(label: String, value: String) {
    val p = LocalAnimusPalette.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(top = 4.dp),
        horizontalArrangement = Arrangement.SpaceBetween,
    ) {
        Text(text = label, style = MaterialTheme.typography.bodySmall, color = p.textMuted)
        Text(text = value, style = MonoCodeStyle, color = p.text)
    }
}
