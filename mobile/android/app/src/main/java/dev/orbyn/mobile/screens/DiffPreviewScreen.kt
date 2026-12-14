package dev.orbyn.mobile.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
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
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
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
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.orbyn.mobile.model.DiffSummary
import dev.orbyn.mobile.model.FileDiff
import dev.orbyn.mobile.theme.GeistFontFamily
import dev.orbyn.mobile.theme.JetBrainsMonoFontFamily
import dev.orbyn.mobile.theme.OrbynTheme
import dev.orbyn.mobile.theme.tabularNums

@Composable
fun DiffPreviewScreen(
    diffSummary: DiffSummary,
    highlightedPath: String? = null,
    modifier: Modifier = Modifier
) {
    val palette = OrbynTheme.palette
    var expandedPaths by remember(highlightedPath) {
        mutableStateOf(
            if (highlightedPath != null) setOf(highlightedPath)
            else diffSummary.files.firstOrNull()?.let { setOf(it.path) }.orEmpty()
        )
    }

    if (diffSummary.files.isEmpty()) {
        Box(
            modifier = modifier
                .fillMaxSize()
                .background(palette.background)
                .padding(24.dp),
            contentAlignment = Alignment.Center
        ) {
            Text(
                text = "No uncommitted changes in this thread.",
                color = palette.muted,
                fontFamily = GeistFontFamily,
                fontSize = 14.sp
            )
        }
        return
    }

    LazyColumn(
        modifier = modifier
            .fillMaxSize()
            .background(palette.background),
        contentPadding = PaddingValues(16.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp)
    ) {
        item {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Text(
                    text = "${diffSummary.files.size} files changed",
                    color = palette.text,
                    fontFamily = GeistFontFamily,
                    fontWeight = FontWeight.SemiBold,
                    fontSize = 16.sp
                )
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    StatPill(
                        text = "+${diffSummary.totalAdditions}",
                        textColor = palette.green,
                        bgColor = palette.greenSoft
                    )
                    StatPill(
                        text = "-${diffSummary.totalDeletions}",
                        textColor = palette.danger,
                        bgColor = palette.dangerSoft
                    )
                }
            }
        }

        items(diffSummary.files, key = { "${it.repoId.orEmpty()}:${it.path}" }) { file ->
            val expanded = file.path in expandedPaths
            FileDiffCard(
                file = file,
                expanded = expanded,
                highlighted = file.path == highlightedPath,
                onToggle = {
                    expandedPaths = if (expanded) {
                        expandedPaths - file.path
                    } else {
                        expandedPaths + file.path
                    }
                }
            )
        }
    }
}

@Composable
private fun StatPill(
    text: String,
    textColor: Color,
    bgColor: Color
) {
    Box(
        modifier = Modifier
            .clip(RoundedCornerShape(999.dp))
            .background(bgColor)
            .padding(horizontal = 9.dp, vertical = 3.dp)
    ) {
        Text(
            text = text,
            color = textColor,
            style = MaterialTheme.typography.labelSmall.tabularNums,
            fontWeight = FontWeight.SemiBold
        )
    }
}

@Composable
private fun FileDiffCard(
    file: FileDiff,
    expanded: Boolean,
    highlighted: Boolean,
    onToggle: () -> Unit
) {
    val palette = OrbynTheme.palette
    Surface(
        modifier = Modifier.fillMaxWidth(),
        shape = RoundedCornerShape(12.dp),
        color = palette.surface,
        border = BorderStroke(
            width = if (highlighted) 1.5.dp else 1.dp,
            color = if (highlighted) palette.blue else palette.borderStrong
        )
    ) {
        Column {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clickable(onClick = onToggle)
                    .padding(horizontal = 12.dp, vertical = 11.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                Box(
                    modifier = Modifier
                        .clip(RoundedCornerShape(5.dp))
                        .background(palette.sunken)
                        .padding(horizontal = 6.dp, vertical = 2.dp)
                ) {
                    Text(
                        text = file.status.uppercase(),
                        color = palette.textSoft,
                        fontFamily = JetBrainsMonoFontFamily,
                        fontSize = 10.sp,
                        fontWeight = FontWeight.SemiBold
                    )
                }
                Spacer(modifier = Modifier.width(8.dp))
                Text(
                    text = file.path,
                    color = palette.text,
                    fontFamily = JetBrainsMonoFontFamily,
                    fontSize = 12.5.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f)
                )
                Spacer(modifier = Modifier.width(8.dp))
                Text(
                    text = "+${file.additions}",
                    color = palette.green,
                    style = MaterialTheme.typography.labelSmall.tabularNums
                )
                Spacer(modifier = Modifier.width(5.dp))
                Text(
                    text = "-${file.deletions}",
                    color = palette.danger,
                    style = MaterialTheme.typography.labelSmall.tabularNums
                )
                Spacer(modifier = Modifier.width(8.dp))
                Text(
                    text = if (expanded) "Hide" else "Patch",
                    color = palette.muted,
                    fontFamily = GeistFontFamily,
                    fontSize = 11.5.sp
                )
            }

            if (expanded) {
                val lines = remember(file.patch) { file.patch.lines() }
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(palette.sidebar)
                        .horizontalScroll(rememberScrollState())
                        .padding(10.dp)
                ) {
                    if (lines.isEmpty() || (lines.size == 1 && lines[0].isBlank())) {
                        Text(
                            text = "(No textual diff)",
                            color = palette.faint,
                            fontFamily = JetBrainsMonoFontFamily,
                            fontSize = 11.5.sp
                        )
                    } else {
                        lines.forEach { line ->
                            val bg = when {
                                line.startsWith("+") && !line.startsWith("+++") -> palette.diffAdd
                                line.startsWith("-") && !line.startsWith("---") -> palette.diffDel
                                else -> Color.Transparent
                            }
                            val fg = when {
                                line.startsWith("+") && !line.startsWith("+++") -> palette.diffAddText
                                line.startsWith("-") && !line.startsWith("---") -> palette.diffDelText
                                line.startsWith("@@") -> palette.blue
                                else -> palette.textSoft
                            }
                            Text(
                                text = if (line.isEmpty()) " " else line,
                                color = fg,
                                fontFamily = JetBrainsMonoFontFamily,
                                fontSize = 11.5.sp,
                                lineHeight = 16.sp,
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .background(bg)
                                    .padding(horizontal = 4.dp, vertical = 1.dp)
                            )
                        }
                    }
                }
                Spacer(modifier = Modifier.height(2.dp))
            }
        }
    }
}
