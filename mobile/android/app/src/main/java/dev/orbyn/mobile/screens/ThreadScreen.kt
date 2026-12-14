package dev.orbyn.mobile.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.orbyn.mobile.components.TeamCollabStrip
import dev.orbyn.mobile.model.TeamCollabStripModel
import dev.orbyn.mobile.model.ThreadMessage
import dev.orbyn.mobile.theme.GeistFontFamily
import dev.orbyn.mobile.theme.JetBrainsMonoFontFamily
import dev.orbyn.mobile.theme.OrbynTheme

private val FILE_PATH_REGEX = Regex("""(?:[A-Za-z0-9_.-]+/)+[A-Za-z0-9_.-]+\.[A-Za-z0-9]+""")

@Composable
fun ThreadScreen(
    stripModel: TeamCollabStripModel,
    messages: List<ThreadMessage>,
    onSelectBot: (String?) -> Unit,
    onFilePathClick: (String) -> Unit,
    onSendFollowup: (text: String, targetBotId: String?) -> Unit,
    modifier: Modifier = Modifier
) {
    val palette = OrbynTheme.palette
    var draft by remember { mutableStateOf("") }
    val selectedBot = stripModel.bots.firstOrNull { it.botId == stripModel.selectedBotId }

    Column(
        modifier = modifier
            .fillMaxSize()
            .background(palette.background)
    ) {
        TeamCollabStrip(
            model = stripModel,
            onSelectBot = onSelectBot
        )
        HorizontalDivider(color = palette.border)

        LazyColumn(
            modifier = Modifier
                .weight(1f)
                .fillMaxWidth(),
            contentPadding = PaddingValues(14.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            items(messages, key = { it.messageId }) { msg ->
                MessageBubble(
                    message = msg,
                    onFilePathClick = onFilePathClick
                )
            }
        }

        HorizontalDivider(color = palette.border)
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .background(palette.sidebar)
                .padding(horizontal = 12.dp, vertical = 10.dp)
        ) {
            if (selectedBot != null) {
                Row(
                    modifier = Modifier.padding(bottom = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        text = "Directing @${selectedBot.botName}",
                        color = palette.blue,
                        fontFamily = GeistFontFamily,
                        fontWeight = FontWeight.Medium,
                        fontSize = 12.sp
                    )
                    Text(
                        text = "Clear",
                        color = palette.muted,
                        fontSize = 12.sp,
                        modifier = Modifier.clickable { onSelectBot(null) }
                    )
                }
            }
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically
            ) {
                OutlinedTextField(
                    value = draft,
                    onValueChange = { draft = it },
                    modifier = Modifier.weight(1f),
                    placeholder = {
                        Text(
                            text = if (selectedBot != null) {
                                "Message ${selectedBot.botName}..."
                            } else {
                                "Follow up with the team..."
                            },
                            color = palette.faint,
                            fontSize = 14.sp
                        )
                    },
                    singleLine = true,
                    shape = RoundedCornerShape(10.dp),
                    colors = OutlinedTextFieldDefaults.colors(
                        focusedBorderColor = palette.primary,
                        unfocusedBorderColor = palette.borderStrong,
                        focusedTextColor = palette.text,
                        unfocusedTextColor = palette.text,
                        focusedContainerColor = palette.surface,
                        unfocusedContainerColor = palette.surface
                    )
                )
                Spacer(modifier = Modifier.width(8.dp))
                Button(
                    onClick = {
                        val trimmed = draft.trim()
                        if (trimmed.isNotEmpty()) {
                            onSendFollowup(trimmed, stripModel.selectedBotId)
                            draft = ""
                        }
                    },
                    enabled = draft.trim().isNotEmpty(),
                    shape = RoundedCornerShape(10.dp),
                    colors = ButtonDefaults.buttonColors(
                        containerColor = palette.primary,
                        contentColor = palette.onAccent
                    ),
                    contentPadding = PaddingValues(horizontal = 16.dp, vertical = 14.dp)
                ) {
                    Text("Send", fontSize = 13.5.sp, fontWeight = FontWeight.Medium)
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun MessageBubble(
    message: ThreadMessage,
    onFilePathClick: (String) -> Unit
) {
    val palette = OrbynTheme.palette
    val isUser = message.role.equals("user", ignoreCase = true)
    val paths = remember(message.text) {
        FILE_PATH_REGEX.findAll(message.text).map { it.value }.distinct().toList()
    }

    Surface(
        modifier = Modifier.fillMaxWidth(),
        shape = RoundedCornerShape(12.dp),
        color = if (isUser) palette.sunken else palette.surface,
        border = BorderStroke(1.dp, palette.border)
    ) {
        Column(modifier = Modifier.padding(12.dp)) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Text(
                    text = if (isUser) "You" else message.role.replaceFirstChar { it.uppercase() },
                    color = if (isUser) palette.text else palette.blue,
                    fontFamily = GeistFontFamily,
                    fontWeight = FontWeight.SemiBold,
                    fontSize = 12.sp
                )
                Text(
                    text = message.ts,
                    color = palette.faint,
                    fontFamily = JetBrainsMonoFontFamily,
                    fontSize = 11.sp
                )
            }
            Spacer(modifier = Modifier.height(6.dp))
            Text(
                text = message.text,
                color = palette.text,
                fontFamily = GeistFontFamily,
                fontSize = 14.sp,
                lineHeight = 20.sp
            )
            if (paths.isNotEmpty()) {
                Spacer(modifier = Modifier.height(8.dp))
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    paths.forEach { path ->
                        Box(
                            modifier = Modifier
                                .clip(RoundedCornerShape(6.dp))
                                .background(palette.blueSoft)
                                .clickable { onFilePathClick(path) }
                                .padding(horizontal = 8.dp, vertical = 4.dp)
                        ) {
                            Text(
                                text = path,
                                color = palette.blue,
                                fontFamily = JetBrainsMonoFontFamily,
                                fontSize = 11.5.sp
                            )
                        }
                    }
                }
            }
        }
    }
}
