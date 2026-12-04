package wiki.veritas.animus.data

import android.content.Context
import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.booleanPreferencesKey
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.stringPreferencesKey
import androidx.datastore.preferences.preferencesDataStore
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.map
import wiki.veritas.animus.BuildConfig
import wiki.veritas.animus.protocol.ThinkingDisplayMode
import wiki.veritas.animus.protocol.UiLanguage
import wiki.veritas.animus.protocol.UiThemeMode

private val Context.animusDataStore: DataStore<Preferences> by preferencesDataStore(
    name = "animus_settings_${BuildConfig.ANIMUS_CHANNEL}",
)

data class AnimusSettings(
    val language: UiLanguage = UiLanguage.System,
    val theme: UiThemeMode = UiThemeMode.System,
    val thinkingDisplay: ThinkingDisplayMode = ThinkingDisplayMode.AutoCollapse,
    val endpointUrl: String = BuildConfig.DEFAULT_ENDPOINT_URL,
    val demoMode: Boolean = true,
    val bearerToken: String = "",
    val cfAccessCookie: String = "",
)

interface AnimusSettingsStore {
    val settingsFlow: Flow<AnimusSettings>
    suspend fun update(transform: (AnimusSettings) -> AnimusSettings)
}

class DataStorePreferencesRepository(
    private val context: Context,
) : AnimusSettingsStore {

    private object Keys {
        val LANGUAGE = stringPreferencesKey("language")
        val THEME = stringPreferencesKey("theme")
        val THINKING_DISPLAY = stringPreferencesKey("thinking_display")
        val ENDPOINT_URL = stringPreferencesKey("endpoint_url")
        val DEMO_MODE = booleanPreferencesKey("demo_mode")
        val BEARER_TOKEN = stringPreferencesKey("bearer_token")
        val CF_ACCESS_COOKIE = stringPreferencesKey("cf_access_cookie")
    }

    override val settingsFlow: Flow<AnimusSettings> = context.animusDataStore.data.map { prefs ->
        AnimusSettings(
            language = UiLanguage.entries.firstOrNull {
                it.wireValue == prefs[Keys.LANGUAGE]
            } ?: UiLanguage.System,
            theme = UiThemeMode.entries.firstOrNull {
                it.wireValue == prefs[Keys.THEME]
            } ?: UiThemeMode.System,
            thinkingDisplay = ThinkingDisplayMode.entries.firstOrNull {
                it.wireValue == prefs[Keys.THINKING_DISPLAY]
            } ?: ThinkingDisplayMode.AutoCollapse,
            endpointUrl = prefs[Keys.ENDPOINT_URL]?.takeIf { it.isNotBlank() }
                ?: BuildConfig.DEFAULT_ENDPOINT_URL,
            demoMode = prefs[Keys.DEMO_MODE] ?: true,
            bearerToken = prefs[Keys.BEARER_TOKEN] ?: "",
            cfAccessCookie = prefs[Keys.CF_ACCESS_COOKIE] ?: "",
        )
    }

    override suspend fun update(transform: (AnimusSettings) -> AnimusSettings) {
        context.animusDataStore.edit { prefs ->
            val current = AnimusSettings(
                language = UiLanguage.entries.firstOrNull {
                    it.wireValue == prefs[Keys.LANGUAGE]
                } ?: UiLanguage.System,
                theme = UiThemeMode.entries.firstOrNull {
                    it.wireValue == prefs[Keys.THEME]
                } ?: UiThemeMode.System,
                thinkingDisplay = ThinkingDisplayMode.entries.firstOrNull {
                    it.wireValue == prefs[Keys.THINKING_DISPLAY]
                } ?: ThinkingDisplayMode.AutoCollapse,
                endpointUrl = prefs[Keys.ENDPOINT_URL]?.takeIf { it.isNotBlank() }
                    ?: BuildConfig.DEFAULT_ENDPOINT_URL,
                demoMode = prefs[Keys.DEMO_MODE] ?: true,
                bearerToken = prefs[Keys.BEARER_TOKEN] ?: "",
                cfAccessCookie = prefs[Keys.CF_ACCESS_COOKIE] ?: "",
            )
            val updated = transform(current)
            prefs[Keys.LANGUAGE] = updated.language.wireValue
            prefs[Keys.THEME] = updated.theme.wireValue
            prefs[Keys.THINKING_DISPLAY] = updated.thinkingDisplay.wireValue
            prefs[Keys.ENDPOINT_URL] = updated.endpointUrl.trim()
            prefs[Keys.DEMO_MODE] = updated.demoMode
            prefs[Keys.BEARER_TOKEN] = updated.bearerToken.trim()
            prefs[Keys.CF_ACCESS_COOKIE] = updated.cfAccessCookie.trim()
        }
    }
}
