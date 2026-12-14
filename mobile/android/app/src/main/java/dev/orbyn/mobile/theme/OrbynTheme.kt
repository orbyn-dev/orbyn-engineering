package dev.orbyn.mobile.theme

import android.content.Context
import android.provider.Settings
import androidx.compose.animation.core.AnimationSpec
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.sp
import dev.orbyn.mobile.model.OrbynBotRole

enum class OrbynAppearance(val label: String) {
    Light("Light"),
    Dark("Dark"),
    Dim("Dim")
}

@Immutable
data class OrbynPalette(
    val appearance: OrbynAppearance,
    val isDark: Boolean,
    val background: Color,
    val surface: Color,
    val sidebar: Color,
    val sunken: Color,
    val popover: Color,
    val sel: Color,
    val hover: Color,
    val border: Color,
    val borderStrong: Color,
    val text: Color,
    val textSoft: Color,
    val muted: Color,
    val faint: Color,
    val primary: Color,
    val onAccent: Color,
    val warn: Color,
    val warnSoft: Color,
    val warnBorder: Color,
    val danger: Color,
    val onDanger: Color,
    val dangerSoft: Color,
    val dangerBorder: Color,
    val green: Color,
    val greenSoft: Color,
    val greenBorder: Color,
    val blue: Color,
    val blueSoft: Color,
    val accentBorder: Color,
    val purple: Color,
    val purpleBg: Color,
    val diffAdd: Color,
    val diffAddText: Color,
    val diffDel: Color,
    val diffDelText: Color,
    val botChief: Color,
    val botChiefHalo: Color,
    val botChiefEye: Color,
    val botBuilder: Color,
    val botBuilderHalo: Color,
    val botDesigner: Color,
    val botDesignerHalo: Color,
    val botReviewer: Color,
    val botReviewerHalo: Color,
    val botQa: Color,
    val botQaHalo: Color,
    val botQaEye: Color,
    val botResearcher: Color,
    val botResearcherHalo: Color,
    val botEyeLight: Color,
    val botPillBg: Color,
    val botPillBorder: Color
) {
    val bg: Color get() = sidebar
    val main: Color get() = background
    val raise: Color get() = sunken
    val line: Color get() = border
    val line2: Color get() = borderStrong
    val t1: Color get() = text
    val t2: Color get() = textSoft
    val t3: Color get() = muted
    val t4: Color get() = faint
    val btn: Color get() = primary
    val btnt: Color get() = onAccent
    val accent: Color get() = blue
    val accentBg: Color get() = blueSoft
    val greenBg: Color get() = greenSoft
    val amber: Color get() = warn
    val amberBg: Color get() = warnSoft
    val amberBorder: Color get() = warnBorder
    val red: Color get() = danger
    val redBg: Color get() = dangerSoft
    val redBorder: Color get() = dangerBorder

    fun botRoleColor(role: OrbynBotRole): Color = when (role) {
        OrbynBotRole.ChiefOfStaff -> botChief
        OrbynBotRole.Builder -> botBuilder
        OrbynBotRole.Designer -> botDesigner
        OrbynBotRole.Reviewer -> botReviewer
        OrbynBotRole.Qa -> botQa
        OrbynBotRole.Researcher -> botResearcher
        OrbynBotRole.Custom -> primary
    }

    fun botRoleHalo(role: OrbynBotRole): Color = when (role) {
        OrbynBotRole.ChiefOfStaff -> botChiefHalo
        OrbynBotRole.Builder -> botBuilderHalo
        OrbynBotRole.Designer -> botDesignerHalo
        OrbynBotRole.Reviewer -> botReviewerHalo
        OrbynBotRole.Qa -> botQaHalo
        OrbynBotRole.Researcher -> botResearcherHalo
        OrbynBotRole.Custom -> sunken
    }

    fun botRoleEye(role: OrbynBotRole): Color = when (role) {
        OrbynBotRole.ChiefOfStaff -> botChiefEye
        OrbynBotRole.Qa -> botQaEye
        OrbynBotRole.Custom -> onAccent
        else -> botEyeLight
    }
}

private val LightPalette = OrbynPalette(
    appearance = OrbynAppearance.Light,
    isDark = false,
    background = Color(0xFFFFFFFF),
    surface = Color(0xFFFFFFFF),
    sidebar = Color(0xFFF6F6F6),
    sunken = Color(0x09000000),
    popover = Color(0xF0FFFFFF),
    sel = Color(0x11000000),
    hover = Color(0x0B000000),
    border = Color(0x12000000),
    borderStrong = Color(0x1F000000),
    text = Color(0xEB000000),
    textSoft = Color(0xBD000000),
    muted = Color(0x99000000),
    faint = Color(0x70000000),
    primary = Color(0xFF111111),
    onAccent = Color(0xFFFFFFFF),
    warn = Color(0xFF8F5004),
    warnSoft = Color(0x12F59E0B),
    warnBorder = Color(0x52D97706),
    danger = Color(0xFFC22020),
    onDanger = Color(0xFFFFFFFF),
    dangerSoft = Color(0x12EF4444),
    dangerBorder = Color(0x47C22020),
    green = Color(0xFF046C4E),
    greenSoft = Color(0x1710B981),
    greenBorder = Color(0x3D046C4E),
    blue = Color(0xFF1D4ED8),
    blueSoft = Color(0x173B82F6),
    accentBorder = Color(0x3D1D4ED8),
    purple = Color(0xFF7C3AED),
    purpleBg = Color(0x1A7C3AED),
    diffAdd = Color(0x12000000),
    diffAddText = Color(0xFF171717),
    diffDel = Color(0x14DC2626),
    diffDelText = Color(0xFFB91C1C),
    botChief = Color(0xFFF59E0B),
    botChiefHalo = Color(0x26F59E0B),
    botChiefEye = Color(0xFF1C1406),
    botBuilder = Color(0xFF2563EB),
    botBuilderHalo = Color(0x242563EB),
    botDesigner = Color(0xFFDB2777),
    botDesignerHalo = Color(0x24DB2777),
    botReviewer = Color(0xFF059669),
    botReviewerHalo = Color(0x24059669),
    botQa = Color(0xFF0891B2),
    botQaHalo = Color(0x240891B2),
    botQaEye = Color(0xFFFFFFFF),
    botResearcher = Color(0xFF7C3AED),
    botResearcherHalo = Color(0x247C3AED),
    botEyeLight = Color(0xFFFFFFFF),
    botPillBg = Color(0xFFFFFFFF),
    botPillBorder = Color(0x17000000)
)

private val DarkPalette = OrbynPalette(
    appearance = OrbynAppearance.Dark,
    isDark = true,
    background = Color(0xFF0A0A0A),
    surface = Color(0xFF0A0A0A),
    sidebar = Color(0xFF000000),
    sunken = Color(0x0DFFFFFF),
    popover = Color(0xF0141416),
    sel = Color(0x16FFFFFF),
    hover = Color(0x0FFFFFFF),
    border = Color(0x13FFFFFF),
    borderStrong = Color(0x24FFFFFF),
    text = Color(0xF0FFFFFF),
    textSoft = Color(0xBDFFFFFF),
    muted = Color(0x94FFFFFF),
    faint = Color(0x6BFFFFFF),
    primary = Color(0xFFFFFFFF),
    onAccent = Color(0xFF000000),
    warn = Color(0xFFFBBF24),
    warnSoft = Color(0x14F59E0B),
    warnBorder = Color(0x4DFBBF24),
    danger = Color(0xFFF05252),
    onDanger = Color(0xFFFFFFFF),
    dangerSoft = Color(0x1AEF4444),
    dangerBorder = Color(0x57F05252),
    green = Color(0xFF34D399),
    greenSoft = Color(0x1F10B981),
    greenBorder = Color(0x4734D399),
    blue = Color(0xFF60A5FA),
    blueSoft = Color(0x213B82F6),
    accentBorder = Color(0x5260A5FA),
    purple = Color(0xFFA78BFA),
    purpleBg = Color(0x248B5CF6),
    diffAdd = Color(0x17FFFFFF),
    diffAddText = Color(0xFFF2F2F2),
    diffDel = Color(0x24EF4444),
    diffDelText = Color(0xFFF87171),
    botChief = Color(0xFFFBBF24),
    botChiefHalo = Color(0x29FBBF24),
    botChiefEye = Color(0xFF1C1406),
    botBuilder = Color(0xFF3B82F6),
    botBuilderHalo = Color(0x293B82F6),
    botDesigner = Color(0xFFEC4899),
    botDesignerHalo = Color(0x29EC4899),
    botReviewer = Color(0xFF10B981),
    botReviewerHalo = Color(0x2910B981),
    botQa = Color(0xFF22D3EE),
    botQaHalo = Color(0x2922D3EE),
    botQaEye = Color(0xFF082F3A),
    botResearcher = Color(0xFF8B5CF6),
    botResearcherHalo = Color(0x298B5CF6),
    botEyeLight = Color(0xFFFFFFFF),
    botPillBg = Color(0xFF1A1A1A),
    botPillBorder = Color(0x29FFFFFF)
)

private val DimPalette = DarkPalette.copy(
    appearance = OrbynAppearance.Dim,
    background = Color(0xFF161616),
    surface = Color(0xFF161616),
    sidebar = Color(0xFF101010),
    sunken = Color(0x0AFFFFFF),
    popover = Color(0xF21C1C20),
    sel = Color(0x14FFFFFF),
    hover = Color(0x0EFFFFFF),
    border = Color(0x14FFFFFF),
    borderStrong = Color(0x24FFFFFF),
    text = Color(0xEBFFFFFF),
    textSoft = Color(0xC7FFFFFF),
    muted = Color(0xA3FFFFFF),
    faint = Color(0x7AFFFFFF),
    primary = Color(0xFFF2F2F2),
    onAccent = Color(0xFF101010),
    warn = Color(0xFFEAB34B),
    warnSoft = Color(0x1ADBA224),
    warnBorder = Color(0x52D9A53B),
    danger = Color(0xFFF16860),
    dangerSoft = Color(0x24DE443B),
    dangerBorder = Color(0x52F87171),
    green = Color(0xFF6EE7B7),
    greenSoft = Color(0x1F10B981),
    greenBorder = Color(0x476EE7B7),
    blue = Color(0xFF93C5FD),
    blueSoft = Color(0x213B82F6),
    accentBorder = Color(0x5293C5FD),
    purple = Color(0xFFC4B5FD),
    purpleBg = Color(0x248B5CF6),
    diffAdd = Color(0x14FFFFFF),
    diffAddText = Color(0xEBFFFFFF),
    diffDel = Color(0x24DE443B),
    diffDelText = Color(0xFFF07B75),
    botChiefHalo = Color(0x26FBBF24),
    botBuilderHalo = Color(0x263B82F6),
    botDesignerHalo = Color(0x26EC4899),
    botReviewerHalo = Color(0x2610B981),
    botQaHalo = Color(0x2622D3EE),
    botResearcherHalo = Color(0x268B5CF6),
    botPillBg = Color(0xFF222222)
)

fun orbynPalette(appearance: OrbynAppearance): OrbynPalette = when (appearance) {
    OrbynAppearance.Light -> LightPalette
    OrbynAppearance.Dark -> DarkPalette
    OrbynAppearance.Dim -> DimPalette
}

val GeistFontFamily: FontFamily = FontFamily.SansSerif
val JetBrainsMonoFontFamily: FontFamily = FontFamily.Monospace

val TextStyle.tabularNums: TextStyle
    get() = copy(fontFeatureSettings = "tnum")

val OrbynTypography: Typography = Typography(
    titleLarge = TextStyle(
        fontFamily = GeistFontFamily,
        fontWeight = FontWeight.SemiBold,
        fontSize = 18.sp,
        lineHeight = 24.sp
    ),
    titleMedium = TextStyle(
        fontFamily = GeistFontFamily,
        fontWeight = FontWeight.SemiBold,
        fontSize = 15.sp,
        lineHeight = 20.sp
    ),
    bodyMedium = TextStyle(
        fontFamily = GeistFontFamily,
        fontWeight = FontWeight.Normal,
        fontSize = 14.sp,
        lineHeight = 20.sp
    ),
    bodySmall = TextStyle(
        fontFamily = GeistFontFamily,
        fontWeight = FontWeight.Normal,
        fontSize = 12.5.sp,
        lineHeight = 17.sp
    ),
    labelMedium = TextStyle(
        fontFamily = GeistFontFamily,
        fontWeight = FontWeight.Medium,
        fontSize = 12.sp,
        lineHeight = 16.sp
    ),
    labelSmall = TextStyle(
        fontFamily = JetBrainsMonoFontFamily,
        fontWeight = FontWeight.Medium,
        fontSize = 11.sp,
        lineHeight = 14.sp
    )
)

fun isSystemReduceMotionEnabled(context: Context): Boolean = try {
    Settings.Global.getFloat(
        context.contentResolver,
        Settings.Global.ANIMATOR_DURATION_SCALE,
        1f
    ) == 0f
} catch (_: SecurityException) {
    false
}

fun <T> orbynSpringSpec(reducedMotion: Boolean): AnimationSpec<T> =
    OrbynMotion.springSpec(OrbynSpringPreset.Snappy, reducedMotion)

val LocalOrbynPalette = staticCompositionLocalOf { DarkPalette }
val LocalOrbynReducedMotion = staticCompositionLocalOf { false }

object OrbynTheme {
    val palette: OrbynPalette
        @Composable get() = LocalOrbynPalette.current

    val reducedMotion: Boolean
        @Composable get() = LocalOrbynReducedMotion.current
}

@Composable
fun ProvideOrbynTheme(
    appearance: OrbynAppearance = OrbynAppearance.Dark,
    reducedMotionOverride: Boolean? = null,
    content: @Composable () -> Unit
) {
    val context = LocalContext.current
    val palette = remember(appearance) { orbynPalette(appearance) }
    val reducedMotion = remember(context, reducedMotionOverride) {
        reducedMotionOverride ?: isSystemReduceMotionEnabled(context)
    }
    val colorScheme = remember(palette) {
        if (palette.isDark) {
            darkColorScheme(
                primary = palette.primary,
                onPrimary = palette.onAccent,
                background = palette.background,
                onBackground = palette.text,
                surface = palette.surface,
                onSurface = palette.text,
                surfaceVariant = palette.sidebar,
                onSurfaceVariant = palette.textSoft,
                outline = palette.borderStrong,
                error = palette.danger,
                onError = palette.onDanger
            )
        } else {
            lightColorScheme(
                primary = palette.primary,
                onPrimary = palette.onAccent,
                background = palette.background,
                onBackground = palette.text,
                surface = palette.surface,
                onSurface = palette.text,
                surfaceVariant = palette.sidebar,
                onSurfaceVariant = palette.textSoft,
                outline = palette.borderStrong,
                error = palette.danger,
                onError = palette.onDanger
            )
        }
    }

    CompositionLocalProvider(
        LocalOrbynPalette provides palette,
        LocalOrbynReducedMotion provides reducedMotion
    ) {
        MaterialTheme(
            colorScheme = colorScheme,
            typography = OrbynTypography,
            content = content
        )
    }
}
