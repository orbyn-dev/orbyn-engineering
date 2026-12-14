package dev.orbyn.mobile.screens

import dev.orbyn.mobile.model.ActionKind
import dev.orbyn.mobile.model.ApprovalItem
import dev.orbyn.mobile.model.ApprovalState
import dev.orbyn.mobile.model.DelegatedBotSummary
import dev.orbyn.mobile.model.DiffSummary
import dev.orbyn.mobile.model.FileDiff
import dev.orbyn.mobile.model.OrbynBotRole
import dev.orbyn.mobile.model.OrbynBotShape
import dev.orbyn.mobile.model.OrbynBotState
import dev.orbyn.mobile.model.SessionPlan
import dev.orbyn.mobile.model.SessionPlanState
import dev.orbyn.mobile.model.SessionPlanStep
import dev.orbyn.mobile.model.TeamCollabStripModel
import dev.orbyn.mobile.model.TeamHandoffEdge
import dev.orbyn.mobile.model.ThreadMessage
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

fun sampleCompanionState(): OrbynCompanionState = OrbynCompanionState(
    threadId = "th-mobile-preview",
    projectId = "proj-orbyn",
    approvals = listOf(
        ApprovalItem(
            id = "appr-1",
            threadId = "th-mobile-preview",
            runId = "run-42",
            kind = ActionKind.Command,
            summary = "Run cargo test -p orbyn-contracts",
            detail = buildJsonObject { put("command", "cargo test -p orbyn-contracts") },
            state = ApprovalState.Pending,
            createdAt = "2026-12-14T13:20:00Z"
        ),
        ApprovalItem(
            id = "appr-2",
            threadId = "th-mobile-preview",
            runId = "run-42",
            kind = ActionKind.FileChange,
            summary = "Update Theme tokens in OrbynTheme.kt",
            detail = buildJsonObject { put("path", "theme/OrbynTheme.kt") },
            state = ApprovalState.Pending,
            createdAt = "2026-12-14T13:21:00Z"
        )
    ),
    strip = TeamCollabStripModel(
        threadId = "th-mobile-preview",
        bots = listOf(
            DelegatedBotSummary(
                threadId = "th-mobile-preview",
                botId = "builder",
                botName = "Builder",
                role = OrbynBotRole.Builder,
                faceShape = OrbynBotShape.Block,
                state = OrbynBotState.Coding,
                statusLabel = "Coding"
            ),
            DelegatedBotSummary(
                threadId = "th-mobile-preview",
                botId = "reviewer",
                botName = "Reviewer",
                role = OrbynBotRole.Reviewer,
                faceShape = OrbynBotShape.Shield,
                state = OrbynBotState.Reviewing,
                statusLabel = "Reviewing"
            ),
            DelegatedBotSummary(
                threadId = "th-mobile-preview",
                botId = "qa",
                botName = "QA",
                role = OrbynBotRole.Qa,
                faceShape = OrbynBotShape.Hex,
                state = OrbynBotState.Waiting,
                statusLabel = "Waiting on you"
            )
        ),
        handoffs = listOf(
            TeamHandoffEdge(
                taskId = "task-9",
                senderBotId = "builder",
                recipientBotId = "reviewer"
            )
        )
    ),
    messages = listOf(
        ThreadMessage(
            messageId = "m-1",
            seq = 1,
            role = "user",
            ts = "13:18",
            text = "Implement native Android companion screens matching tokens.css."
        ),
        ThreadMessage(
            messageId = "m-2",
            seq = 2,
            role = "assistant",
            ts = "13:20",
            text = "Wired Light/Dark/Dim palettes in theme/OrbynTheme.kt and SSE client in client/OrbynClient.kt."
        )
    ),
    planState = SessionPlanState(
        revision = 3,
        plan = SessionPlan(
            id = "plan-1",
            title = "Android Companion Parity",
            constraints = "Kotlin + Compose, <= 450 lines/file",
            steps = listOf(
                SessionPlanStep(
                    id = "s-1",
                    title = "Port Light / Dark / Dim theme tokens",
                    completed = true,
                    ownerBot = "designer",
                    status = "completed"
                ),
                SessionPlanStep(
                    id = "s-2",
                    title = "Build bounded SSE parser & OrbynClient",
                    completed = true,
                    ownerBot = "builder",
                    status = "completed"
                ),
                SessionPlanStep(
                    id = "s-3",
                    title = "Review TeamCollabStrip & BotFace states",
                    completed = false,
                    ownerBot = "reviewer",
                    status = "in_progress",
                    acceptance = "All 7 bot states and 6 shapes render cleanly"
                ),
                SessionPlanStep(
                    id = "s-4",
                    title = "Verify unit tests for client and models",
                    completed = false,
                    ownerBot = "qa",
                    status = "pending"
                )
            )
        )
    ),
    diffSummary = DiffSummary(
        files = listOf(
            FileDiff(
                path = "theme/OrbynTheme.kt",
                status = "added",
                additions = 42,
                deletions = 0,
                patch = "@@ -0,0 +1,6 @@\n+val LightPalette = OrbynPalette(\n+    background = Color(0xFFFFFFFF),\n+    sidebar = Color(0xFFF6F6F6),\n+    primary = Color(0xFF111111)\n+)"
            ),
            FileDiff(
                path = "client/OrbynClient.kt",
                status = "modified",
                additions = 18,
                deletions = 3,
                patch = "@@ -10,3 +10,5 @@\n-val url = rawUrl\n+val url = validateEndpointUrl(rawUrl)\n+headers[PERSON_HEADER] = personKey"
            )
        )
    )
)
