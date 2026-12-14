package dev.orbyn.mobile.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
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
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.orbyn.mobile.model.ActionKind
import dev.orbyn.mobile.model.ApprovalItem
import dev.orbyn.mobile.model.ApprovalState
import dev.orbyn.mobile.theme.GeistFontFamily
import dev.orbyn.mobile.theme.JetBrainsMonoFontFamily
import dev.orbyn.mobile.theme.OrbynTheme
import dev.orbyn.mobile.theme.tabularNums

@Composable
fun NeedsYouScreen(
    approvals: List<ApprovalItem>,
    pendingIdsInFlight: Set<String> = emptySet(),
    onDecide: (approvalId: String, allow: Boolean, remember: Boolean) -> Unit,
    modifier: Modifier = Modifier
) {
    val palette = OrbynTheme.palette
    val pending = approvals.filter { it.state == ApprovalState.Pending }

    if (pending.isEmpty()) {
        Box(
            modifier = modifier
                .fillMaxSize()
                .background(palette.background)
                .padding(24.dp),
            contentAlignment = Alignment.Center
        ) {
            Column(horizontalAlignment = Alignment.CenterHorizontally) {
                Text(
                    text = "All clear",
                    color = palette.text,
                    fontFamily = GeistFontFamily,
                    fontWeight = FontWeight.SemiBold,
                    fontSize = 18.sp
                )
                Spacer(modifier = Modifier.height(6.dp))
                Text(
                    text = "No pending approvals right now.",
                    color = palette.muted,
                    fontFamily = GeistFontFamily,
                    fontSize = 14.sp
                )
            }
        }
        return
    }

    LazyColumn(
        modifier = modifier
            .fillMaxSize()
            .background(palette.background),
        contentPadding = PaddingValues(16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp)
    ) {
        item {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween
            ) {
                Text(
                    text = "Needs You",
                    color = palette.text,
                    fontFamily = GeistFontFamily,
                    fontWeight = FontWeight.SemiBold,
                    fontSize = 18.sp
                )
                Box(
                    modifier = Modifier
                        .clip(RoundedCornerShape(999.dp))
                        .background(palette.warnSoft)
                        .padding(horizontal = 10.dp, vertical = 4.dp)
                ) {
                    Text(
                        text = "${pending.size} pending",
                        color = palette.warn,
                        style = MaterialTheme.typography.labelMedium.tabularNums,
                        fontWeight = FontWeight.SemiBold
                    )
                }
            }
        }

        items(pending, key = { it.id }) { item ->
            ApprovalCard(
                item = item,
                busy = item.id in pendingIdsInFlight,
                onDecide = onDecide
            )
        }
    }
}

@Composable
private fun ApprovalCard(
    item: ApprovalItem,
    busy: Boolean,
    onDecide: (approvalId: String, allow: Boolean, remember: Boolean) -> Unit
) {
    val palette = OrbynTheme.palette
    Surface(
        modifier = Modifier.fillMaxWidth(),
        shape = RoundedCornerShape(14.dp),
        color = palette.surface,
        border = BorderStroke(1.dp, palette.warnBorder)
    ) {
        Column(modifier = Modifier.padding(14.dp)) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Box(
                    modifier = Modifier
                        .clip(RoundedCornerShape(6.dp))
                        .background(palette.warnSoft)
                        .padding(horizontal = 8.dp, vertical = 3.dp)
                ) {
                    Text(
                        text = actionKindLabel(item.kind),
                        color = palette.warn,
                        fontFamily = GeistFontFamily,
                        fontWeight = FontWeight.SemiBold,
                        fontSize = 11.5.sp
                    )
                }
                Text(
                    text = item.threadId,
                    color = palette.faint,
                    fontFamily = JetBrainsMonoFontFamily,
                    fontSize = 11.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis
                )
            }

            Spacer(modifier = Modifier.height(10.dp))
            Text(
                text = item.summary,
                color = palette.text,
                fontFamily = GeistFontFamily,
                fontWeight = FontWeight.Medium,
                fontSize = 15.sp
            )

            item.detail?.let { detail ->
                Spacer(modifier = Modifier.height(8.dp))
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(8.dp))
                        .background(palette.sunken)
                        .padding(10.dp)
                ) {
                    Text(
                        text = detail.toString(),
                        color = palette.textSoft,
                        fontFamily = JetBrainsMonoFontFamily,
                        fontSize = 12.sp,
                        maxLines = 4,
                        overflow = TextOverflow.Ellipsis
                    )
                }
            }

            Spacer(modifier = Modifier.height(12.dp))
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Button(
                    onClick = { onDecide(item.id, true, false) },
                    enabled = !busy,
                    modifier = Modifier.weight(1f),
                    shape = RoundedCornerShape(8.dp),
                    colors = ButtonDefaults.buttonColors(
                        containerColor = palette.primary,
                        contentColor = palette.onAccent
                    ),
                    contentPadding = PaddingValues(horizontal = 10.dp, vertical = 8.dp)
                ) {
                    Text("Approve", fontSize = 13.sp, maxLines = 1)
                }
                OutlinedButton(
                    onClick = { onDecide(item.id, true, true) },
                    enabled = !busy,
                    modifier = Modifier.weight(1.2f),
                    shape = RoundedCornerShape(8.dp),
                    border = BorderStroke(1.dp, palette.borderStrong),
                    colors = ButtonDefaults.outlinedButtonColors(contentColor = palette.text),
                    contentPadding = PaddingValues(horizontal = 10.dp, vertical = 8.dp)
                ) {
                    Text("Always allow", fontSize = 13.sp, maxLines = 1)
                }
                OutlinedButton(
                    onClick = { onDecide(item.id, false, false) },
                    enabled = !busy,
                    shape = RoundedCornerShape(8.dp),
                    border = BorderStroke(1.dp, palette.dangerBorder),
                    colors = ButtonDefaults.outlinedButtonColors(contentColor = palette.danger),
                    contentPadding = PaddingValues(horizontal = 12.dp, vertical = 8.dp)
                ) {
                    Text("Deny", fontSize = 13.sp, maxLines = 1)
                }
            }
        }
    }
}

private fun actionKindLabel(kind: ActionKind): String = when (kind) {
    ActionKind.Command -> "Command"
    ActionKind.FileChange -> "File change"
    ActionKind.Tool -> "Tool"
    ActionKind.Computer -> "Computer"
    ActionKind.Browser -> "Browser"
    ActionKind.Network -> "Network"
    ActionKind.Device -> "Device"
}
