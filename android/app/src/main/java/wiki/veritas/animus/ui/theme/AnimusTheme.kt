package wiki.veritas.animus.ui.theme

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.sp
import wiki.veritas.animus.protocol.UiThemeMode

@Immutable
data class AnimusPalette(
    val isDark: Boolean,
    val background: Color,
    val surface: Color,
    val surfaceElevated: Color,
    val surfaceSubtle: Color,
    val border: Color,
    val borderStrong: Color,
    val text: Color,
    val textMuted: Color,
    val textSubtle: Color,
    val accent: Color,
    val accentSoft: Color,
    val onAccent: Color,
    val success: Color,
    val successSoft: Color,
    val warning: Color,
    val warningSoft: Color,
    val danger: Color,
    val dangerSoft: Color,
    val codeBackground: Color,
)

val ObsidianDarkPalette = AnimusPalette(
    isDark = true,
    background = Color(0xFF0B0D11),
    surface = Color(0xFF111318),
    surfaceElevated = Color(0xFF171A22),
    surfaceSubtle = Color(0xFF1F232E),
    border = Color(0xFF232836),
    borderStrong = Color(0xFF343C4F),
    text = Color(0xFFF1F3F6),
    textMuted = Color(0xFF949EAE),
    textSubtle = Color(0xFF858FA0),
    accent = Color(0xFF38BDF8),
    accentSoft = Color(0x1F38BDF8),
    onAccent = Color(0xFF04101C),
    success = Color(0xFF4ADE80),
    successSoft = Color(0x1F4ADE80),
    warning = Color(0xFFFBBF24),
    warningSoft = Color(0x21FBBF24),
    danger = Color(0xFFFB7185),
    dangerSoft = Color(0x21FB7185),
    codeBackground = Color(0xFF06070A),
)

val WarmPorcelainLightPalette = AnimusPalette(
    isDark = false,
    background = Color(0xFFF7F6F3),
    surface = Color(0xFFFFFFFF),
    surfaceElevated = Color(0xFFEFEEE9),
    surfaceSubtle = Color(0xFFE5E3DC),
    border = Color(0xFFE2E0D8),
    borderStrong = Color(0xFFCBC8BE),
    text = Color(0xFF14151A),
    textMuted = Color(0xFF525763),
    textSubtle = Color(0xFF5E6472),
    accent = Color(0xFF0369A1),
    accentSoft = Color(0x170369A1),
    onAccent = Color(0xFFFFFFFF),
    success = Color(0xFF166534),
    successSoft = Color(0x1A166534),
    warning = Color(0xFF92400E),
    warningSoft = Color(0x1CD97706),
    danger = Color(0xFFBE123C),
    dangerSoft = Color(0x1ABE123C),
    codeBackground = Color(0xFFF1F0EB),
)

val LocalAnimusPalette = staticCompositionLocalOf { ObsidianDarkPalette }

val AnimusTypography = Typography(
    titleLarge = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.SemiBold,
        fontSize = 18.sp,
        lineHeight = 24.sp,
        letterSpacing = (-0.2).sp,
    ),
    titleMedium = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.SemiBold,
        fontSize = 15.sp,
        lineHeight = 20.sp,
        letterSpacing = (-0.15).sp,
    ),
    titleSmall = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.Medium,
        fontSize = 13.sp,
        lineHeight = 18.sp,
    ),
    bodyLarge = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.Normal,
        fontSize = 14.5.sp,
        lineHeight = 21.sp,
    ),
    bodyMedium = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.Normal,
        fontSize = 13.5.sp,
        lineHeight = 19.sp,
    ),
    bodySmall = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.Normal,
        fontSize = 12.sp,
        lineHeight = 17.sp,
    ),
    labelLarge = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.Medium,
        fontSize = 12.5.sp,
        lineHeight = 16.sp,
        fontFeatureSettings = "tnum, zero",
    ),
    labelMedium = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.Medium,
        fontSize = 11.5.sp,
        lineHeight = 15.sp,
        fontFeatureSettings = "tnum, zero",
    ),
    labelSmall = TextStyle(
        fontFamily = FontFamily.Monospace,
        fontWeight = FontWeight.Normal,
        fontSize = 11.sp,
        lineHeight = 15.sp,
        fontFeatureSettings = "tnum, zero",
    ),
)

val TabularMetricStyle = TextStyle(
    fontFamily = FontFamily.SansSerif,
    fontWeight = FontWeight.SemiBold,
    fontSize = 18.sp,
    lineHeight = 22.sp,
    fontFeatureSettings = "tnum, zero",
)

val MonoCodeStyle = TextStyle(
    fontFamily = FontFamily.Monospace,
    fontWeight = FontWeight.Normal,
    fontSize = 11.5.sp,
    lineHeight = 16.sp,
    fontFeatureSettings = "tnum, zero",
)

@Composable
fun AnimusTheme(
    themeMode: UiThemeMode,
    content: @Composable (isDark: Boolean) -> Unit,
) {
    val isDark = when (themeMode) {
        UiThemeMode.Dark -> true
        UiThemeMode.Light -> false
        UiThemeMode.System -> isSystemInDarkTheme()
    }
    val palette = if (isDark) ObsidianDarkPalette else WarmPorcelainLightPalette
    val colorScheme = if (isDark) {
        darkColorScheme(
            primary = palette.accent,
            onPrimary = palette.onAccent,
            background = palette.background,
            onBackground = palette.text,
            surface = palette.surface,
            onSurface = palette.text,
            surfaceVariant = palette.surfaceElevated,
            onSurfaceVariant = palette.textMuted,
            outline = palette.border,
            error = palette.danger,
        )
    } else {
        lightColorScheme(
            primary = palette.accent,
            onPrimary = palette.onAccent,
            background = palette.background,
            onBackground = palette.text,
            surface = palette.surface,
            onSurface = palette.text,
            surfaceVariant = palette.surfaceElevated,
            onSurfaceVariant = palette.textMuted,
            outline = palette.border,
            error = palette.danger,
        )
    }

    CompositionLocalProvider(LocalAnimusPalette provides palette) {
        MaterialTheme(
            colorScheme = colorScheme,
            typography = AnimusTypography,
        ) {
            content(isDark)
        }
    }
}
