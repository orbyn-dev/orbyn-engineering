package dev.orbyn.mobile.theme

import androidx.compose.animation.core.AnimationSpec
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.runtime.Immutable
import androidx.compose.ui.graphics.Color
import dev.orbyn.mobile.model.OrbynBotState
import kotlin.math.sqrt

/**
 * Spring presets from `native-tokens.json` (`motion.springs`).
 * Compose `dampingRatio` is derived from physical spring constants (`mass = 1`):
 * `zeta = damping / (2 * sqrt(stiffness * mass))`.
 */
enum class OrbynSpringPreset(
    val stiffness: Float,
    val damping: Float,
    val mass: Float = 1f
) {
    Snappy(stiffness = 480f, damping = 34f),
    Drawer(stiffness = 360f, damping = 32f),
    Handoff(stiffness = 280f, damping = 24f);

    val dampingRatio: Float
        get() = damping / (2f * sqrt(stiffness * mass))
}

object OrbynMotion {
    const val FPS_TARGET: Int = 120
    const val REDUCE_MOTION_DURATION_MS: Int = 120
    const val REDUCE_MOTION_DISABLE_TRANSLATION: Boolean = true

    fun <T> springSpec(
        preset: OrbynSpringPreset = OrbynSpringPreset.Snappy,
        reducedMotion: Boolean
    ): AnimationSpec<T> = if (reducedMotion) {
        tween(durationMillis = REDUCE_MOTION_DURATION_MS, easing = LinearEasing)
    } else {
        spring(dampingRatio = preset.dampingRatio, stiffness = preset.stiffness)
    }
}

object OrbynLayout {
    val radiiDp: List<Int> = listOf(4, 6, 8, 10, 12, 14, 999)
    const val SPACE_BASE_DP: Int = 4
    const val SPACE_XS_DP: Int = 4
    const val SPACE_SM_DP: Int = 8
    const val SPACE_MD_DP: Int = 12
    const val SPACE_LG_DP: Int = 16
    const val SPACE_XL_DP: Int = 24
    const val SPACE_XXL_DP: Int = 32
    const val SIDEBAR_WIDTH_DP: Int = 244
    const val INSPECTOR_WIDTH_DP: Int = 380
    const val TRAY_WIDTH_DP: Int = 336
    const val MOBILE_MAX_WIDTH_DP: Int = 430
}

@Immutable
data class BotFaceStateSpec(
    val label: String,
    val durationMs: Int,
    val ringColor: Color,
    val accentColor: Color
)

fun OrbynPalette.botFaceSpec(state: OrbynBotState): BotFaceStateSpec = when (state) {
    OrbynBotState.Idle -> BotFaceStateSpec(
        label = "Idle",
        durationMs = 4500,
        ringColor = botChief,
        accentColor = botChief
    )
    OrbynBotState.Thinking -> BotFaceStateSpec(
        label = "Thinking",
        durationMs = 3200,
        ringColor = botResearcher,
        accentColor = purple
    )
    OrbynBotState.Coding -> BotFaceStateSpec(
        label = "Coding",
        durationMs = 2000,
        ringColor = botBuilder,
        accentColor = blue
    )
    OrbynBotState.Reviewing -> BotFaceStateSpec(
        label = "Reviewing",
        durationMs = 2400,
        ringColor = botReviewer,
        accentColor = green
    )
    OrbynBotState.Waiting -> BotFaceStateSpec(
        label = "Waiting",
        durationMs = 2600,
        ringColor = warnBorder,
        accentColor = warn
    )
    OrbynBotState.Done -> BotFaceStateSpec(
        label = "Done",
        durationMs = 900,
        ringColor = greenBorder,
        accentColor = green
    )
    OrbynBotState.Failed -> BotFaceStateSpec(
        label = "Failed",
        durationMs = 1800,
        ringColor = dangerBorder,
        accentColor = danger
    )
}
