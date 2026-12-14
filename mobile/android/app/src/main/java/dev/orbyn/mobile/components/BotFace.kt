package dev.orbyn.mobile.components

import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.orbyn.mobile.model.OrbynBotRole
import dev.orbyn.mobile.model.OrbynBotShape
import dev.orbyn.mobile.model.OrbynBotState
import dev.orbyn.mobile.theme.OrbynMotion
import dev.orbyn.mobile.theme.OrbynTheme
import dev.orbyn.mobile.theme.botFaceSpec
import kotlin.math.PI
import kotlin.math.sin

@Composable
fun BotFace(
    role: OrbynBotRole,
    state: OrbynBotState = OrbynBotState.Idle,
    modifier: Modifier = Modifier,
    size: Dp = 36.dp,
    shape: OrbynBotShape = role.defaultShape,
    colorOverride: Color? = null,
    showHalo: Boolean = size >= 24.dp,
    animated: Boolean = true,
    contentDescriptionText: String? = null
) {
    val palette = OrbynTheme.palette
    val reducedMotion = OrbynTheme.reducedMotion
    val motionEnabled = animated && !reducedMotion
    val stateSpec = palette.botFaceSpec(state)
    val headColor = colorOverride ?: palette.botRoleColor(role)
    val eyeColor = if (colorOverride != null) palette.botEyeLight else palette.botRoleEye(role)
    val haloColor = when (state) {
        OrbynBotState.Waiting -> palette.warnSoft
        OrbynBotState.Failed -> palette.dangerSoft
        OrbynBotState.Done -> palette.greenSoft
        else -> if (colorOverride != null) colorOverride.copy(alpha = 0.15f) else palette.botRoleHalo(role)
    }

    val reducedFadeAlpha by animateFloatAsState(
        targetValue = if (state == OrbynBotState.Idle) 0.94f else 1f,
        animationSpec = tween(
            durationMillis = OrbynMotion.REDUCE_MOTION_DURATION_MS,
            easing = LinearEasing
        ),
        label = "reducedMotionFade"
    )

    val pulse: Float
    val sweepAngle: Float
    if (motionEnabled && state != OrbynBotState.Idle && state != OrbynBotState.Done) {
        val transition = rememberInfiniteTransition(label = "botFaceMotion")
        val cycleMs = stateSpec.durationMs
        val animatedPulse by transition.animateFloat(
            initialValue = 0f,
            targetValue = 1f,
            animationSpec = infiniteRepeatable(
                animation = tween(durationMillis = cycleMs / 2, easing = FastOutSlowInEasing),
                repeatMode = RepeatMode.Reverse
            ),
            label = "pulse"
        )
        val animatedSweep by transition.animateFloat(
            initialValue = 0f,
            targetValue = 360f,
            animationSpec = infiniteRepeatable(
                animation = tween(durationMillis = cycleMs, easing = LinearEasing),
                repeatMode = RepeatMode.Restart
            ),
            label = "sweep"
        )
        pulse = animatedPulse
        sweepAngle = animatedSweep
    } else {
        pulse = 0f
        sweepAngle = 0f
    }

    val paths = remember(shape) { buildShapePaths(shape) }
    val eyeSpec = remember(shape) { eyeSpecFor(shape) }
    val baseModifier = modifier
        .size(size)
        .graphicsLayer { alpha = if (motionEnabled) 1f else reducedFadeAlpha }
    val canvasModifier = if (contentDescriptionText != null) {
        baseModifier.semantics { contentDescription = contentDescriptionText }
    } else {
        baseModifier
    }

    Canvas(modifier = canvasModifier) {
        val scaleFactor = this.size.minDimension / 64f
        scale(scaleFactor, scaleFactor, pivot = Offset.Zero) {
            if (showHalo) {
                val haloAlpha = when (state) {
                    OrbynBotState.Waiting, OrbynBotState.Thinking -> 0.85f + 0.15f * pulse
                    else -> 1f
                }
                drawCircle(
                    color = haloColor.copy(alpha = (haloColor.alpha * haloAlpha).coerceIn(0f, 1f)),
                    radius = 30.5f,
                    center = Offset(32f, 32f)
                )
                if (state == OrbynBotState.Waiting || state == OrbynBotState.Done || state == OrbynBotState.Failed) {
                    drawCircle(
                        color = stateSpec.ringColor,
                        radius = 30f,
                        center = Offset(32f, 32f),
                        style = Stroke(width = if (state == OrbynBotState.Waiting) 1.4f + 0.6f * pulse else 1.5f)
                    )
                }
            }

            if (state == OrbynBotState.Coding || state == OrbynBotState.Thinking || state == OrbynBotState.Reviewing) {
                drawArc(
                    color = stateSpec.accentColor,
                    startAngle = sweepAngle - 90f,
                    sweepAngle = if (state == OrbynBotState.Thinking) 90f else 135f,
                    useCenter = false,
                    topLeft = Offset(3.5f, 3.5f),
                    size = Size(57f, 57f),
                    style = Stroke(width = 2.2f, cap = StrokeCap.Round)
                )
            }

            val bobY = if (!motionEnabled && OrbynMotion.REDUCE_MOTION_DISABLE_TRANSLATION) {
                0f
            } else {
                when (state) {
                    OrbynBotState.Coding -> -1.4f * sin(pulse * PI).toFloat()
                    OrbynBotState.Thinking -> -0.9f * pulse
                    else -> 0f
                }
            }

            translate(left = 0f, top = bobY) {
                drawHead(shape, paths, headColor, eyeColor)
                drawEyes(state, eyeSpec, eyeColor, pulse)
                if (state == OrbynBotState.Done) {
                    drawDoneOverlay(shape, eyeColor, stateSpec.accentColor)
                }
            }
        }
    }
}

private fun DrawScope.drawHead(
    shape: OrbynBotShape,
    paths: ShapePaths,
    fill: Color,
    eyeFill: Color
) {
    if (shape == OrbynBotShape.Diamond) {
        drawCircle(color = fill, radius = 2.8f, center = Offset(32f, 9.5f))
    }
    drawPath(path = paths.body, color = fill)
    if (shape == OrbynBotShape.Block) {
        drawPath(
            path = paths.body,
            color = fill,
            style = Stroke(width = 2f, join = StrokeJoin.Round)
        )
    }
    if (shape == OrbynBotShape.Squircle) {
        drawCircle(color = Color.White.copy(alpha = 0.78f), radius = 1.9f, center = Offset(20.5f, 20.5f))
    }
    if (shape == OrbynBotShape.Shield) {
        drawRoundRect(
            color = Color(0x47062419),
            topLeft = Offset(19f, 23.5f),
            size = Size(26f, 13.5f),
            cornerRadius = CornerRadius(6.75f, 6.75f)
        )
    }
    paths.sheen?.let {
        drawPath(
            path = it,
            color = Color.White.copy(alpha = 0.30f),
            style = Stroke(width = 1.6f, cap = StrokeCap.Round)
        )
    }
    paths.accent?.let {
        val accentColor = if (shape == OrbynBotShape.Hex) eyeFill.copy(alpha = 0.88f) else Color.White.copy(alpha = 0.88f)
        drawPath(
            path = it,
            color = accentColor,
            style = Stroke(width = 1.8f, cap = StrokeCap.Round, join = StrokeJoin.Round)
        )
    }
}

private fun DrawScope.drawEyes(
    state: OrbynBotState,
    spec: EyeSpec,
    eyeFill: Color,
    pulse: Float
) {
    if (state == OrbynBotState.Failed) {
        drawCrossEye(spec.left, spec.crossR, eyeFill)
        drawCrossEye(spec.right, spec.crossR, eyeFill)
        return
    }
    val lookOffsetX = if (state == OrbynBotState.Thinking) (pulse - 0.5f) * 2.2f else 0f
    val heightScale = if (state == OrbynBotState.Reviewing) 0.72f else 1f
    drawCapsuleEye(spec.left, state, spec, eyeFill, lookOffsetX, heightScale)
    drawCapsuleEye(spec.right, state, spec, eyeFill, lookOffsetX, heightScale)
}

private fun DrawScope.drawCrossEye(rect: EyeRect, crossR: Float, eyeFill: Color) {
    val cx = rect.x + rect.w / 2f
    val cy = rect.y + rect.h / 2f
    drawLine(
        color = eyeFill,
        start = Offset(cx - crossR, cy - crossR),
        end = Offset(cx + crossR, cy + crossR),
        strokeWidth = 2.5f,
        cap = StrokeCap.Round
    )
    drawLine(
        color = eyeFill,
        start = Offset(cx + crossR, cy - crossR),
        end = Offset(cx - crossR, cy + crossR),
        strokeWidth = 2.5f,
        cap = StrokeCap.Round
    )
}

private fun DrawScope.drawCapsuleEye(
    rect: EyeRect,
    state: OrbynBotState,
    spec: EyeSpec,
    eyeFill: Color,
    offsetX: Float,
    heightScale: Float
) {
    val w = if (state == OrbynBotState.Waiting) rect.w + spec.waitPadW else rect.w
    val baseH = if (state == OrbynBotState.Waiting) rect.h + spec.waitPadH else rect.h
    val h = baseH * heightScale
    val x = (if (state == OrbynBotState.Waiting) rect.x - spec.waitPadW / 2f else rect.x) + offsetX
    val y = (if (state == OrbynBotState.Waiting) rect.y - spec.waitPadH / 2f else rect.y) +
        (baseH - h) / 2f
    drawRoundRect(
        color = eyeFill,
        topLeft = Offset(x, y),
        size = Size(w, h),
        cornerRadius = CornerRadius(w / 2f, w / 2f)
    )
}

private fun DrawScope.drawDoneOverlay(
    shape: OrbynBotShape,
    eyeFill: Color,
    green: Color
) {
    val smileY = if (shape == OrbynBotShape.Diamond) 42f else 39f
    val smile = Path().apply {
        moveTo(27f, smileY)
        quadraticTo(32f, smileY + 5f, 37f, smileY)
    }
    drawPath(
        path = smile,
        color = eyeFill,
        style = Stroke(width = 2f, cap = StrokeCap.Round)
    )
    drawCircle(color = green, radius = 6.5f, center = Offset(50f, 50f))
    val check = Path().apply {
        moveTo(46.8f, 50.2f)
        lineTo(49.2f, 52.6f)
        lineTo(53.4f, 47.8f)
    }
    drawPath(
        path = check,
        color = Color.White,
        style = Stroke(width = 1.8f, cap = StrokeCap.Round, join = StrokeJoin.Round)
    )
}
