package dev.orbyn.mobile.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationBarItemDefaults
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.orbyn.mobile.client.OrbynClient
import dev.orbyn.mobile.components.BotFace
import dev.orbyn.mobile.model.ApprovalItem
import dev.orbyn.mobile.model.ApprovalState
import dev.orbyn.mobile.model.DiffSummary
import dev.orbyn.mobile.model.OrbynBotRole
import dev.orbyn.mobile.model.OrbynBotState
import dev.orbyn.mobile.model.SessionPlanState
import dev.orbyn.mobile.model.TeamCollabStripModel
import dev.orbyn.mobile.model.ThreadMessage
import dev.orbyn.mobile.theme.GeistFontFamily
import dev.orbyn.mobile.theme.OrbynAppearance
import dev.orbyn.mobile.theme.OrbynTheme
import dev.orbyn.mobile.theme.ProvideOrbynTheme
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch

enum class CompanionTab(val label: String) {
    NeedsYou("Needs You"),
    Thread("Thread"),
    Plan("Plan"),
    Diff("Diff")
}

data class OrbynCompanionState(
    val threadId: String,
    val projectId: String,
    val approvals: List<ApprovalItem>,
    val strip: TeamCollabStripModel,
    val messages: List<ThreadMessage>,
    val planState: SessionPlanState,
    val diffSummary: DiffSummary
)

@Composable
fun OrbynCompanionApp(
    client: OrbynClient? = null,
    initialState: OrbynCompanionState = remember { sampleCompanionState() }
) {
    var appearance by remember { mutableStateOf(OrbynAppearance.Dark) }
    var selectedTab by remember { mutableStateOf(CompanionTab.NeedsYou) }
    var state by remember(initialState) { mutableStateOf(initialState) }
    var inFlightApprovals by remember { mutableStateOf(emptySet<String>()) }
    var highlightedDiffPath by remember { mutableStateOf<String?>(null) }
    var errorBanner by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()

    ProvideOrbynTheme(appearance = appearance) {
        val palette = OrbynTheme.palette
        val pendingCount = state.approvals.count { it.state == ApprovalState.Pending }

        Scaffold(
            containerColor = palette.background,
            topBar = {
                CompanionTopBar(
                    appearance = appearance,
                    onSelectAppearance = { appearance = it }
                )
            },
            bottomBar = {
                CompanionBottomBar(
                    selectedTab = selectedTab,
                    pendingCount = pendingCount,
                    onSelectTab = { selectedTab = it }
                )
            }
        ) { innerPadding ->
            Column(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(innerPadding)
            ) {
                errorBanner?.let { message ->
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .background(palette.dangerSoft)
                            .padding(horizontal = 14.dp, vertical = 8.dp),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Text(
                            text = message,
                            color = palette.danger,
                            fontSize = 12.5.sp,
                            modifier = Modifier.weight(1f)
                        )
                        Text(
                            text = "Dismiss",
                            color = palette.danger,
                            fontWeight = FontWeight.SemiBold,
                            fontSize = 12.sp,
                            modifier = Modifier.clickable { errorBanner = null }
                        )
                    }
                }

                when (selectedTab) {
                    CompanionTab.NeedsYou -> NeedsYouScreen(
                        approvals = state.approvals,
                        pendingIdsInFlight = inFlightApprovals,
                        onDecide = { approvalId, allow, rememberChoice ->
                            scope.launch {
                                inFlightApprovals = inFlightApprovals + approvalId
                                try {
                                    client?.decideApproval(approvalId, allow, rememberChoice)
                                    val nextState = if (allow) ApprovalState.Allowed else ApprovalState.Denied
                                    state = state.copy(
                                        approvals = state.approvals.map {
                                            if (it.id == approvalId) it.copy(state = nextState) else it
                                        }
                                    )
                                } catch (cancelled: CancellationException) {
                                    throw cancelled
                                } catch (failure: Exception) {
                                    errorBanner = failure.message ?: "Failed to submit decision"
                                } finally {
                                    inFlightApprovals = inFlightApprovals - approvalId
                                }
                            }
                        }
                    )
                    CompanionTab.Thread -> ThreadScreen(
                        stripModel = state.strip,
                        messages = state.messages,
                        onSelectBot = { botId ->
                            state = state.copy(strip = state.strip.copy(selectedBotId = botId))
                        },
                        onFilePathClick = { path ->
                            highlightedDiffPath = path
                            selectedTab = CompanionTab.Diff
                        },
                        onSendFollowup = { text, targetBotId ->
                            scope.launch {
                                try {
                                    client?.sendCrewFollowup(
                                        threadId = state.threadId,
                                        projectId = state.projectId,
                                        text = text,
                                        targetBotId = targetBotId
                                    )
                                    val nextSeq = (state.messages.maxOfOrNull { it.seq } ?: 0L) + 1L
                                    val appended = ThreadMessage(
                                        messageId = "local-$nextSeq",
                                        seq = nextSeq,
                                        role = "user",
                                        ts = "now",
                                        text = text
                                    )
                                    state = state.copy(messages = state.messages + appended)
                                } catch (cancelled: CancellationException) {
                                    throw cancelled
                                } catch (failure: Exception) {
                                    errorBanner = failure.message ?: "Failed to send message"
                                }
                            }
                        }
                    )
                    CompanionTab.Plan -> SessionPlanScreen(
                        planState = state.planState,
                        onBotClick = { botId ->
                            state = state.copy(strip = state.strip.copy(selectedBotId = botId))
                            selectedTab = CompanionTab.Thread
                        }
                    )
                    CompanionTab.Diff -> DiffPreviewScreen(
                        diffSummary = state.diffSummary,
                        highlightedPath = highlightedDiffPath
                    )
                }
            }
        }
    }
}

@Composable
private fun CompanionTopBar(
    appearance: OrbynAppearance,
    onSelectAppearance: (OrbynAppearance) -> Unit
) {
    val palette = OrbynTheme.palette
    Column(modifier = Modifier.fillMaxWidth().background(palette.sidebar)) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 14.dp, vertical = 10.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically
        ) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                BotFace(
                    role = OrbynBotRole.ChiefOfStaff,
                    state = OrbynBotState.Idle,
                    size = 24.dp,
                    showHalo = false,
                    animated = false
                )
                Spacer(modifier = Modifier.width(8.dp))
                Text(
                    text = "Orbyn",
                    color = palette.text,
                    fontFamily = GeistFontFamily,
                    fontWeight = FontWeight.SemiBold,
                    fontSize = 16.sp
                )
            }
            Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                OrbynAppearance.entries.forEach { mode ->
                    val selected = mode == appearance
                    Surface(
                        modifier = Modifier
                            .clip(RoundedCornerShape(7.dp))
                            .clickable { onSelectAppearance(mode) },
                        shape = RoundedCornerShape(7.dp),
                        color = if (selected) palette.primary else palette.surface,
                        border = BorderStroke(1.dp, if (selected) palette.primary else palette.borderStrong)
                    ) {
                        Text(
                            text = mode.label,
                            color = if (selected) palette.onAccent else palette.textSoft,
                            fontFamily = GeistFontFamily,
                            fontWeight = FontWeight.Medium,
                            fontSize = 11.5.sp,
                            modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp)
                        )
                    }
                }
            }
        }
        HorizontalDivider(color = palette.border)
    }
}

@Composable
private fun CompanionBottomBar(
    selectedTab: CompanionTab,
    pendingCount: Int,
    onSelectTab: (CompanionTab) -> Unit
) {
    val palette = OrbynTheme.palette
    Column {
        HorizontalDivider(color = palette.border)
        NavigationBar(containerColor = palette.sidebar) {
            CompanionTab.entries.forEach { tab ->
                val selected = tab == selectedTab
                NavigationBarItem(
                    selected = selected,
                    onClick = { onSelectTab(tab) },
                    icon = {
                        Box(contentAlignment = Alignment.TopEnd) {
                            Box(
                                modifier = Modifier
                                    .size(8.dp)
                                    .clip(CircleShape)
                                    .background(
                                        when {
                                            tab == CompanionTab.NeedsYou && pendingCount > 0 -> palette.warn
                                            selected -> palette.primary
                                            else -> palette.faint
                                        }
                                    )
                            )
                        }
                    },
                    label = {
                        val suffix = if (tab == CompanionTab.NeedsYou && pendingCount > 0) {
                            " ($pendingCount)"
                        } else {
                            ""
                        }
                        Text(
                            text = "${tab.label}$suffix",
                            fontFamily = GeistFontFamily,
                            fontSize = 11.5.sp,
                            fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal
                        )
                    },
                    colors = NavigationBarItemDefaults.colors(
                        selectedTextColor = palette.text,
                        unselectedTextColor = palette.muted,
                        indicatorColor = palette.sunken
                    )
                )
            }
        }
    }
}
