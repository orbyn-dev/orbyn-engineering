package dev.orbyn.mobile.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.orbyn.mobile.components.BotFace
import dev.orbyn.mobile.model.OrbynBotRole
import dev.orbyn.mobile.model.OrbynBotState
import dev.orbyn.mobile.model.SessionPlanState
import dev.orbyn.mobile.model.SessionPlanStep
import dev.orbyn.mobile.theme.GeistFontFamily
import dev.orbyn.mobile.theme.JetBrainsMonoFontFamily
import dev.orbyn.mobile.theme.OrbynTheme
import dev.orbyn.mobile.theme.tabularNums

@Composable
fun SessionPlanScreen(
    planState: SessionPlanState,
    onBotClick: (String) -> Unit,
    modifier: Modifier = Modifier
) {
    val palette = OrbynTheme.palette
    val plan = planState.plan

    if (plan == null) {
        Box(
            modifier = modifier
                .fillMaxSize()
                .background(palette.background)
                .padding(24.dp),
            contentAlignment = Alignment.Center
        ) {
            Text(
                text = "No session plan attached to this thread.",
                color = palette.muted,
                fontFamily = GeistFontFamily,
                fontSize = 14.sp
            )
        }
        return
    }

    val totalSteps = plan.steps.size
    val completedSteps = plan.steps.count { it.completed || it.status == "completed" }
    val progress = if (totalSteps == 0) 0f else completedSteps.toFloat() / totalSteps.toFloat()

    LazyColumn(
        modifier = modifier
            .fillMaxSize()
            .background(palette.background),
        contentPadding = PaddingValues(16.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp)
    ) {
        item {
            Surface(
                modifier = Modifier.fillMaxWidth(),
                shape = RoundedCornerShape(14.dp),
                color = palette.surface,
                border = BorderStroke(1.dp, palette.borderStrong)
            ) {
                Column(modifier = Modifier.padding(14.dp)) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Text(
                            text = plan.title,
                            color = palette.text,
                            fontFamily = GeistFontFamily,
                            fontWeight = FontWeight.SemiBold,
                            fontSize = 16.sp,
                            modifier = Modifier.weight(1f)
                        )
                        Spacer(modifier = Modifier.width(8.dp))
                        Text(
                            text = "$completedSteps / $totalSteps",
                            color = palette.text,
                            style = MaterialTheme.typography.labelMedium.tabularNums,
                            fontWeight = FontWeight.SemiBold
                        )
                    }
                    Spacer(modifier = Modifier.height(10.dp))
                    LinearProgressIndicator(
                        progress = { progress },
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(6.dp)
                            .clip(RoundedCornerShape(999.dp)),
                        color = palette.green,
                        trackColor = palette.sunken
                    )
                    Spacer(modifier = Modifier.height(8.dp))
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween
                    ) {
                        Text(
                            text = "rev ${planState.revision}",
                            color = palette.faint,
                            style = MaterialTheme.typography.labelSmall.tabularNums
                        )
                        if (plan.constraints.isNotBlank()) {
                            Text(
                                text = plan.constraints,
                                color = palette.muted,
                                fontFamily = GeistFontFamily,
                                fontSize = 12.sp
                            )
                        }
                    }
                }
            }
        }

        items(plan.steps, key = { it.id }) { step ->
            PlanStepRow(step = step, onBotClick = onBotClick)
        }
    }
}

@Composable
private fun PlanStepRow(
    step: SessionPlanStep,
    onBotClick: (String) -> Unit
) {
    val palette = OrbynTheme.palette
    val done = step.completed || step.status == "completed"
    val inProgress = step.status == "in_progress"
    val failed = step.status == "failed"

    val dotColor = when {
        done -> palette.green
        failed -> palette.danger
        inProgress -> palette.blue
        else -> palette.borderStrong
    }

    val ownerBot = step.ownerBot?.takeIf { it.isNotBlank() }

    Surface(
        modifier = Modifier
            .fillMaxWidth()
            .then(
                if (ownerBot != null) {
                    Modifier.clickable { onBotClick(ownerBot) }
                } else {
                    Modifier
                }
            ),
        shape = RoundedCornerShape(12.dp),
        color = palette.surface,
        border = BorderStroke(1.dp, if (inProgress) palette.blue.copy(alpha = 0.4f) else palette.border)
    ) {
        Row(
            modifier = Modifier.padding(12.dp),
            verticalAlignment = Alignment.Top
        ) {
            Box(
                modifier = Modifier
                    .padding(top = 4.dp)
                    .size(10.dp)
                    .clip(CircleShape)
                    .background(dotColor)
            )
            Spacer(modifier = Modifier.width(10.dp))
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = step.title,
                    color = if (done) palette.muted else palette.text,
                    fontFamily = GeistFontFamily,
                    fontWeight = FontWeight.Medium,
                    fontSize = 14.sp,
                    textDecoration = if (done) TextDecoration.LineThrough else TextDecoration.None
                )
                step.acceptance?.takeIf { it.isNotBlank() }?.let { acceptance ->
                    Spacer(modifier = Modifier.height(4.dp))
                    Text(
                        text = acceptance,
                        color = palette.textSoft,
                        fontFamily = GeistFontFamily,
                        fontSize = 12.5.sp
                    )
                }
                if (!step.ownerBot.isNullOrBlank() || !step.status.isNullOrBlank()) {
                    Spacer(modifier = Modifier.height(8.dp))
                    Row(
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        step.ownerBot?.takeIf { it.isNotBlank() }?.let { owner ->
                            val role = OrbynBotRole.fromWire(owner)
                            val botState = when (step.status) {
                                "in_progress" -> OrbynBotState.Coding
                                "completed" -> OrbynBotState.Done
                                "failed" -> OrbynBotState.Failed
                                else -> OrbynBotState.Idle
                            }
                            Row(
                                modifier = Modifier
                                    .clip(RoundedCornerShape(999.dp))
                                    .background(palette.sunken)
                                    .clickable { onBotClick(owner) }
                                    .padding(horizontal = 8.dp, vertical = 3.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(5.dp)
                            ) {
                                BotFace(
                                    role = role,
                                    state = botState,
                                    size = 16.dp,
                                    showHalo = false,
                                    animated = false
                                )
                                Text(
                                    text = owner,
                                    color = palette.textSoft,
                                    fontFamily = JetBrainsMonoFontFamily,
                                    fontSize = 11.sp
                                )
                            }
                        }
                        step.status?.takeIf { it.isNotBlank() }?.let { status ->
                            Text(
                                text = status.replace('_', ' '),
                                color = palette.muted,
                                fontFamily = GeistFontFamily,
                                fontSize = 11.5.sp
                            )
                        }
                    }
                }
            }
        }
    }
}
