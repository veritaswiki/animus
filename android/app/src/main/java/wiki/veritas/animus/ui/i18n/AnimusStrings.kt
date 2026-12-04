package wiki.veritas.animus.ui.i18n

import android.content.res.Configuration
import android.content.res.Resources
import androidx.annotation.StringRes
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.platform.LocalContext
import java.util.Locale
import wiki.veritas.animus.R
import wiki.veritas.animus.protocol.LocusRole
import wiki.veritas.animus.protocol.MeshControlAction
import wiki.veritas.animus.protocol.UiLanguage

val LocalAnimusResources = staticCompositionLocalOf<Resources> {
    error("LocalAnimusResources must be provided inside AnimusLocaleProvider")
}

@Composable
fun AnimusLocaleProvider(
    language: UiLanguage,
    content: @Composable () -> Unit,
) {
    val baseContext = LocalContext.current
    val localizedResources = remember(baseContext, language) {
        when (language) {
            UiLanguage.System -> baseContext.resources
            UiLanguage.ZhCn -> {
                val cfg = Configuration(baseContext.resources.configuration)
                cfg.setLocale(Locale.SIMPLIFIED_CHINESE)
                baseContext.createConfigurationContext(cfg).resources
            }
            UiLanguage.En -> {
                val cfg = Configuration(baseContext.resources.configuration)
                cfg.setLocale(Locale.ENGLISH)
                baseContext.createConfigurationContext(cfg).resources
            }
        }
    }

    CompositionLocalProvider(LocalAnimusResources provides localizedResources) {
        content()
    }
}

@Composable
fun t(@StringRes id: Int): String = LocalAnimusResources.current.getString(id)

@Composable
fun t(@StringRes id: Int, vararg args: Any): String =
    LocalAnimusResources.current.getString(id, *args)

@Composable
fun locusRoleLabel(role: LocusRole): String = when (role) {
    LocusRole.Prime -> t(R.string.field_role_prime)
    LocusRole.ActingPrime -> t(R.string.field_role_acting_prime)
    LocusRole.Shadow -> t(R.string.field_role_shadow)
    LocusRole.Fork -> t(R.string.field_role_fork)
    LocusRole.Draining -> t(R.string.field_role_draining)
    LocusRole.Standby -> t(R.string.field_role_standby)
    LocusRole.Retired -> t(R.string.field_role_retired)
}

@Composable
fun controlActionLabel(action: MeshControlAction): String = when (action) {
    MeshControlAction.Prompt -> t(R.string.chat_action_prompt)
    MeshControlAction.Steer -> t(R.string.chat_action_steer)
    MeshControlAction.Interrupt -> t(R.string.chat_action_interrupt)
    MeshControlAction.Fork -> t(R.string.chat_action_fork)
    MeshControlAction.Attach -> "Attach"
    MeshControlAction.Cancel -> "Cancel"
}
