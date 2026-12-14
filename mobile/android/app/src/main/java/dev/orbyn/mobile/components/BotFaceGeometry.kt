package dev.orbyn.mobile.components

import androidx.compose.ui.graphics.Path
import dev.orbyn.mobile.model.OrbynBotShape

internal data class EyeRect(val x: Float, val y: Float, val w: Float, val h: Float)

internal data class EyeSpec(
    val left: EyeRect,
    val right: EyeRect,
    val waitPadW: Float,
    val waitPadH: Float,
    val crossR: Float
)

internal data class ShapePaths(
    val body: Path,
    val sheen: Path?,
    val accent: Path?
)

internal fun eyeSpecFor(shape: OrbynBotShape): EyeSpec = when (shape) {
    OrbynBotShape.Diamond -> EyeSpec(
        left = EyeRect(24.2f, 30.5f, 4.4f, 10f),
        right = EyeRect(35.4f, 30.5f, 4.4f, 10f),
        waitPadW = 1.2f,
        waitPadH = 0.8f,
        crossR = 3f
    )
    OrbynBotShape.Block -> EyeSpec(
        left = EyeRect(23f, 27.5f, 4.8f, 9.2f),
        right = EyeRect(36.2f, 27.5f, 4.8f, 9.2f),
        waitPadW = 1.2f,
        waitPadH = 0.8f,
        crossR = 3f
    )
    OrbynBotShape.Squircle -> EyeSpec(
        left = EyeRect(23.6f, 27.2f, 4.6f, 9.4f),
        right = EyeRect(35.8f, 27.2f, 4.6f, 9.4f),
        waitPadW = 1.2f,
        waitPadH = 0.8f,
        crossR = 3f
    )
    OrbynBotShape.Shield -> EyeSpec(
        left = EyeRect(24.2f, 26.5f, 4.2f, 7.5f),
        right = EyeRect(35.6f, 26.5f, 4.2f, 7.5f),
        waitPadW = 1f,
        waitPadH = 0.8f,
        crossR = 2.6f
    )
    OrbynBotShape.Hex -> EyeSpec(
        left = EyeRect(23.8f, 27.4f, 4.5f, 9.2f),
        right = EyeRect(35.7f, 27.4f, 4.5f, 9.2f),
        waitPadW = 1.2f,
        waitPadH = 0.8f,
        crossR = 3f
    )
    OrbynBotShape.Cloud -> EyeSpec(
        left = EyeRect(23.8f, 27.2f, 4.5f, 9.6f),
        right = EyeRect(35.7f, 28.6f, 4.5f, 7.6f),
        waitPadW = 1.2f,
        waitPadH = 0.8f,
        crossR = 3f
    )
}

internal fun buildShapePaths(shape: OrbynBotShape): ShapePaths = when (shape) {
    OrbynBotShape.Diamond -> ShapePaths(
        body = Path().apply {
            moveTo(26.8f, 17.7f)
            cubicTo(30f, 14.5f, 34f, 14.5f, 37.2f, 17.7f)
            lineTo(49.8f, 30.3f)
            cubicTo(53f, 33.5f, 53f, 37.5f, 49.8f, 40.7f)
            lineTo(37.2f, 53.3f)
            cubicTo(34f, 56.5f, 30f, 56.5f, 26.8f, 53.3f)
            lineTo(14.2f, 40.7f)
            cubicTo(11f, 37.5f, 11f, 33.5f, 14.2f, 30.3f)
            close()
        },
        sheen = Path().apply {
            moveTo(28.2f, 19.6f)
            cubicTo(30.6f, 17.2f, 33.4f, 17.2f, 35.8f, 19.6f)
            lineTo(44.5f, 28.3f)
        },
        accent = null
    )
    OrbynBotShape.Block -> ShapePaths(
        body = Path().apply {
            moveTo(21f, 14f)
            lineTo(28f, 14f)
            lineTo(30f, 16.5f)
            lineTo(34f, 16.5f)
            lineTo(36f, 14f)
            lineTo(43f, 14f)
            lineTo(51f, 22f)
            lineTo(51f, 42f)
            lineTo(43f, 50f)
            lineTo(21f, 50f)
            lineTo(13f, 42f)
            lineTo(13f, 22f)
            close()
        },
        sheen = Path().apply {
            moveTo(18f, 22f)
            lineTo(22f, 18f)
            lineTo(27f, 18f)
        },
        accent = null
    )
    OrbynBotShape.Squircle -> ShapePaths(
        body = Path().apply {
            moveTo(32f, 13f)
            cubicTo(44.5f, 13f, 51f, 19.5f, 51f, 32f)
            cubicTo(51f, 44.5f, 44.5f, 51f, 32f, 51f)
            cubicTo(19.5f, 51f, 13f, 44.5f, 13f, 32f)
            cubicTo(13f, 19.5f, 19.5f, 13f, 32f, 13f)
            close()
        },
        sheen = Path().apply {
            moveTo(25.5f, 17.3f)
            cubicTo(28f, 16.5f, 31f, 16.3f, 34.5f, 16.5f)
        },
        accent = null
    )
    OrbynBotShape.Shield -> ShapePaths(
        body = Path().apply {
            moveTo(14f, 21f)
            cubicTo(14f, 16.6f, 17.6f, 13f, 22f, 13f)
            lineTo(42f, 13f)
            cubicTo(46.4f, 13f, 50f, 16.6f, 50f, 21f)
            lineTo(50f, 32.5f)
            cubicTo(50f, 43.2f, 41.6f, 49.8f, 32f, 53f)
            cubicTo(22.4f, 49.8f, 14f, 43.2f, 14f, 32.5f)
            close()
        },
        sheen = null,
        accent = Path().apply {
            moveTo(40.5f, 18.2f)
            lineTo(42.3f, 20f)
            lineTo(45.5f, 16.6f)
        }
    )
    OrbynBotShape.Hex -> ShapePaths(
        body = Path().apply {
            moveTo(29.4f, 14.3f)
            cubicTo(31f, 13.4f, 33f, 13.4f, 34.6f, 14.3f)
            lineTo(46.9f, 21.4f)
            cubicTo(48.5f, 22.3f, 49.5f, 24f, 49.5f, 25.9f)
            lineTo(49.5f, 38.1f)
            cubicTo(49.5f, 40f, 48.5f, 41.7f, 46.9f, 42.6f)
            lineTo(34.6f, 49.7f)
            cubicTo(33f, 50.6f, 31f, 50.6f, 29.4f, 49.7f)
            lineTo(17.1f, 42.6f)
            cubicTo(15.5f, 41.7f, 14.5f, 40f, 14.5f, 38.1f)
            lineTo(14.5f, 25.9f)
            cubicTo(14.5f, 24f, 15.5f, 22.3f, 17.1f, 21.4f)
            close()
        },
        sheen = Path().apply {
            moveTo(20.5f, 21.2f)
            lineTo(29.2f, 16.2f)
        },
        accent = Path().apply {
            moveTo(40.2f, 21.4f)
            lineTo(42f, 23.2f)
            lineTo(45.2f, 19.8f)
        }
    )
    OrbynBotShape.Cloud -> ShapePaths(
        body = Path().apply {
            moveTo(32f, 13f)
            cubicTo(39.2f, 13f, 42.6f, 16.4f, 43.4f, 20.6f)
            cubicTo(47.6f, 21.4f, 51f, 24.8f, 51f, 32f)
            cubicTo(51f, 39.2f, 47.6f, 42.6f, 43.4f, 43.4f)
            cubicTo(42.6f, 47.6f, 39.2f, 51f, 32f, 51f)
            cubicTo(24.8f, 51f, 21.4f, 47.6f, 20.6f, 43.4f)
            cubicTo(16.4f, 42.6f, 13f, 39.2f, 13f, 32f)
            cubicTo(13f, 24.8f, 16.4f, 21.4f, 20.6f, 20.6f)
            cubicTo(21.4f, 16.4f, 24.8f, 13f, 32f, 13f)
            close()
        },
        sheen = Path().apply {
            moveTo(21f, 20.5f)
            cubicTo(23.2f, 17.8f, 26.2f, 16.5f, 29.5f, 16.3f)
        },
        accent = null
    )
}
