package dev.orbyn.mobile.components

import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.orbyn.mobile.model.DelegatedBotSummary
import dev.orbyn.mobile.model.OrbynBotState
import dev.orbyn.mobile.model.TeamCollabStripModel
import dev.orbyn.mobile.model.TeamHandoffEdge
import dev.orbyn.mobile.theme.GeistFontFamily
import dev.orbyn.mobile.theme.OrbynTheme

/**
 * Living Team Collaboration Strip showing active delegated bots, live status pills,
 * animated handoff connectors, and tap selection.
 */
@Composable
fun TeamCollabStrip(
    model: TeamCollabStripModel,
    onSelectBot: (String?) -> Unit,
    modifier: Modifier = Modifier
) {
    if (model.bots.isEmpty()) return
    val palette = OrbynTheme.palette
    val scrollState = rememberScrollState()

    Column(
        modifier = modifier
            .fillMaxWidth()
            .background(palette.sidebar)
            .padding(vertical = 8.dp)
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .horizontalScroll(scrollState)
                .padding(horizontal = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            model.bots.forEachIndexed { index, bot ->
                val selected = model.selectedBotId == bot.botId
                BotStripChip(
                    bot = bot,
                    selected = selected,
                    onClick = { onSelectBot(if (selected) null else bot.botId) }
                )
                val nextBot = model.bots.getOrNull(index + 1)
                if (nextBot != null) {
                    val edge = model.handoffs.firstOrNull {
                        (it.senderBotId == bot.botId && it.recipientBotId == nextBot.botId) ||
                            (it.senderBotId == nextBot.botId && it.recipientBotId == bot.botId)
                    }
                    if (edge != null) {
                        HandoffArrowBadge(
                            edge = edge,
                            reverse = edge.senderBotId == nextBot.botId
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun BotStripChip(
    bot: DelegatedBotSummary,
    selected: Boolean,
    onClick: () -> Unit
) {
    val palette = OrbynTheme.palette
    val effectiveRole = bot.effectiveRole
    val effectiveState = bot.effectiveState
    val statusLabel = bot.resolvedStatusLabel

    val borderColor = when {
        selected -> palette.primary
        effectiveState == OrbynBotState.Waiting -> palette.warnBorder
        effectiveState == OrbynBotState.Failed -> palette.dangerBorder
        else -> palette.borderStrong
    }
    val containerColor = if (selected) palette.sunken else palette.botPillBg
    val pillAccent = when (effectiveState) {
        OrbynBotState.Waiting -> palette.warn
        OrbynBotState.Failed -> palette.danger
        OrbynBotState.Done -> palette.green
        OrbynBotState.Idle -> palette.muted
        else -> palette.botRoleColor(effectiveRole)
    }

    Surface(
        modifier = Modifier
            .clip(RoundedCornerShape(12.dp))
            .clickable(role = Role.Button, onClick = onClick)
            .semantics {
                contentDescription = "${bot.botName}, $statusLabel"
            },
        shape = RoundedCornerShape(12.dp),
        color = containerColor,
        border = BorderStroke(if (selected) 1.5.dp else 1.dp, borderColor)
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
            verticalAlignment = Alignment.CenterVertically
        ) {
            BotFace(
                role = effectiveRole,
                state = effectiveState,
                shape = bot.faceShape,
                size = 28.dp,
                showHalo = true
            )
            Spacer(modifier = Modifier.width(8.dp))
            Column {
                Text(
                    text = bot.botName,
                    color = palette.text,
                    fontFamily = GeistFontFamily,
                    fontWeight = FontWeight.Medium,
                    fontSize = 12.5.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis
                )
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp)
                ) {
                    Box(
                        modifier = Modifier
                            .size(6.dp)
                            .clip(CircleShape)
                            .background(pillAccent)
                    )
                    Text(
                        text = statusLabel,
                        color = if (effectiveState == OrbynBotState.Idle) palette.muted else pillAccent,
                        fontFamily = GeistFontFamily,
                        fontWeight = FontWeight.Medium,
                        fontSize = 11.sp,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                }
            }
        }
    }
}

@Composable
private fun HandoffArrowBadge(
    edge: TeamHandoffEdge,
    reverse: Boolean
) {
    val palette = OrbynTheme.palette
    val reducedMotion = OrbynTheme.reducedMotion
    val alpha = if (reducedMotion) {
        0.9f
    } else {
        val transition = rememberInfiniteTransition(label = "handoffPulse")
        val value by transition.animateFloat(
            initialValue = 0.45f,
            targetValue = 1f,
            animationSpec = infiniteRepeatable(
                animation = tween(durationMillis = 850, easing = FastOutSlowInEasing),
                repeatMode = RepeatMode.Reverse
            ),
            label = "handoffAlpha"
        )
        value
    }

    Box(
        modifier = Modifier
            .alpha(alpha)
            .clip(RoundedCornerShape(999.dp))
            .background(palette.warnSoft)
            .border(1.dp, palette.warnBorder, RoundedCornerShape(999.dp))
            .padding(horizontal = 7.dp, vertical = 3.dp)
            .semantics {
                contentDescription = "Handoff ${edge.senderBotId} to ${edge.recipientBotId}"
            }
    ) {
        Text(
            text = if (reverse) "<-" else "->",
            color = palette.warn,
            fontSize = 11.sp,
            fontWeight = FontWeight.SemiBold
        )
    }
}
