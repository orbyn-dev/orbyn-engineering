package dev.orbyn.mobile

import androidx.compose.ui.graphics.Color
import dev.orbyn.mobile.model.ActionKind
import dev.orbyn.mobile.model.ApprovalItem
import dev.orbyn.mobile.model.ApprovalState
import dev.orbyn.mobile.model.ContextUsage
import dev.orbyn.mobile.model.DelegatedBotSummary
import dev.orbyn.mobile.model.FileDiff
import dev.orbyn.mobile.model.OrbynBotRole
import dev.orbyn.mobile.model.OrbynBotShape
import dev.orbyn.mobile.model.OrbynBotState
import dev.orbyn.mobile.model.OrbynJson
import dev.orbyn.mobile.model.SessionPlanStep
import dev.orbyn.mobile.model.ThreadSummary
import dev.orbyn.mobile.theme.OrbynAppearance
import dev.orbyn.mobile.theme.OrbynLayout
import dev.orbyn.mobile.theme.OrbynMotion
import dev.orbyn.mobile.theme.OrbynSpringPreset
import dev.orbyn.mobile.theme.botFaceSpec
import dev.orbyn.mobile.theme.orbynPalette
import kotlinx.serialization.encodeToString
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class OrbynModelsAndThemeTest {

    @Test
    fun lightDarkDimTokensMatchNativeTokensJson() {
        val light = orbynPalette(OrbynAppearance.Light)
        assertEquals(Color(0xFFFFFFFF), light.background)
        assertEquals(Color(0xFFF6F6F6), light.sidebar)
        assertEquals(Color(0x09000000), light.raise)
        assertEquals(Color(0xF0FFFFFF), light.popover)
        assertEquals(Color(0x11000000), light.sel)
        assertEquals(Color(0x0B000000), light.hover)
        assertEquals(Color(0x12000000), light.line)
        assertEquals(Color(0x1F000000), light.line2)
        assertEquals(Color(0xEB000000), light.t1)
        assertEquals(Color(0xBD000000), light.t2)
        assertEquals(Color(0x99000000), light.t3)
        assertEquals(Color(0x70000000), light.t4)
        assertEquals(Color(0xFF111111), light.primary)
        assertEquals(Color(0xFFFFFFFF), light.onAccent)
        assertEquals(Color(0xFF8F5004), light.warn)
        assertEquals(Color(0xFFC22020), light.danger)
        assertEquals(Color(0xFF046C4E), light.green)
        assertEquals(Color(0xFF1D4ED8), light.blue)
        assertEquals(Color(0xFF7C3AED), light.purple)
        assertEquals(Color(0xFFF59E0B), light.botChief)
        assertEquals(Color(0xFF1C1406), light.botChiefEye)
        assertEquals(Color(0xFF2563EB), light.botBuilder)
        assertEquals(Color(0xFF059669), light.botReviewer)
        assertEquals(Color(0xFF7C3AED), light.botResearcher)

        val dark = orbynPalette(OrbynAppearance.Dark)
        assertEquals(Color(0xFF0A0A0A), dark.background)
        assertEquals(Color(0xFF000000), dark.sidebar)
        assertEquals(Color(0xF0141416), dark.popover)
        assertEquals(Color(0x16FFFFFF), dark.sel)
        assertEquals(Color(0x0FFFFFFF), dark.hover)
        assertEquals(Color(0xFFFFFFFF), dark.primary)
        assertEquals(Color(0xFF000000), dark.onAccent)
        assertEquals(Color(0xFFFBBF24), dark.warn)
        assertEquals(Color(0xFFF05252), dark.danger)
        assertEquals(Color(0xFF34D399), dark.green)
        assertEquals(Color(0xFF60A5FA), dark.blue)
        assertEquals(Color(0xFFA78BFA), dark.purple)
        assertEquals(Color(0xFFFBBF24), dark.botChief)
        assertEquals(Color(0xFF3B82F6), dark.botBuilder)
        assertEquals(Color(0xFF10B981), dark.botReviewer)
        assertEquals(Color(0xFF8B5CF6), dark.botResearcher)

        val dim = orbynPalette(OrbynAppearance.Dim)
        assertEquals(Color(0xFF161616), dim.background)
        assertEquals(Color(0xFF101010), dim.sidebar)
        assertEquals(Color(0xF21C1C20), dim.popover)
        assertEquals(Color(0x14FFFFFF), dim.sel)
        assertEquals(Color(0x0EFFFFFF), dim.hover)
        assertEquals(Color(0xFFF2F2F2), dim.primary)
        assertEquals(Color(0xFF101010), dim.onAccent)
        assertEquals(Color(0xFFEAB34B), dim.warn)
        assertEquals(Color(0xFFF16860), dim.danger)
        assertEquals(Color(0xFF6EE7B7), dim.green)
        assertEquals(Color(0xFF93C5FD), dim.blue)
        assertEquals(Color(0xFFC4B5FD), dim.purple)
        assertEquals(dark.botChief, dim.botChief)
        assertEquals(dark.botBuilder, dim.botBuilder)
        assertEquals(dark.botReviewer, dim.botReviewer)
        assertEquals(dark.botResearcher, dim.botResearcher)
    }

    @Test
    fun motionSpringsLayoutAndBotFaceSevenStateSpecsMatchNativeTokensJson() {
        assertEquals(430, OrbynLayout.MOBILE_MAX_WIDTH_DP)
        assertEquals(listOf(4, 6, 8, 10, 12, 14, 999), OrbynLayout.radiiDp)
        assertEquals(120, OrbynMotion.REDUCE_MOTION_DURATION_MS)
        assertTrue(OrbynMotion.REDUCE_MOTION_DISABLE_TRANSLATION)

        assertEquals(480f, OrbynSpringPreset.Snappy.stiffness, 0.001f)
        assertEquals(34f, OrbynSpringPreset.Snappy.damping, 0.001f)
        assertEquals(360f, OrbynSpringPreset.Drawer.stiffness, 0.001f)
        assertEquals(32f, OrbynSpringPreset.Drawer.damping, 0.001f)
        assertEquals(280f, OrbynSpringPreset.Handoff.stiffness, 0.001f)
        assertEquals(24f, OrbynSpringPreset.Handoff.damping, 0.001f)
        assertTrue(OrbynSpringPreset.Snappy.dampingRatio in 0.77f..0.78f)
        assertTrue(OrbynSpringPreset.Drawer.dampingRatio in 0.84f..0.85f)
        assertTrue(OrbynSpringPreset.Handoff.dampingRatio in 0.71f..0.72f)

        val dim = orbynPalette(OrbynAppearance.Dim)
        assertEquals(4500, dim.botFaceSpec(OrbynBotState.Idle).durationMs)
        assertEquals(dim.botChief, dim.botFaceSpec(OrbynBotState.Idle).ringColor)
        assertEquals(3200, dim.botFaceSpec(OrbynBotState.Thinking).durationMs)
        assertEquals(dim.purple, dim.botFaceSpec(OrbynBotState.Thinking).accentColor)
        assertEquals(2000, dim.botFaceSpec(OrbynBotState.Coding).durationMs)
        assertEquals(dim.blue, dim.botFaceSpec(OrbynBotState.Coding).accentColor)
        assertEquals(2400, dim.botFaceSpec(OrbynBotState.Reviewing).durationMs)
        assertEquals(dim.green, dim.botFaceSpec(OrbynBotState.Reviewing).accentColor)
        assertEquals(2600, dim.botFaceSpec(OrbynBotState.Waiting).durationMs)
        assertEquals(dim.amberBorder, dim.botFaceSpec(OrbynBotState.Waiting).ringColor)
        assertEquals(dim.amber, dim.botFaceSpec(OrbynBotState.Waiting).accentColor)
        assertEquals(900, dim.botFaceSpec(OrbynBotState.Done).durationMs)
        assertEquals(dim.greenBorder, dim.botFaceSpec(OrbynBotState.Done).ringColor)
        assertEquals(1800, dim.botFaceSpec(OrbynBotState.Failed).durationMs)
        assertEquals(dim.redBorder, dim.botFaceSpec(OrbynBotState.Failed).ringColor)
        assertEquals(dim.red, dim.botFaceSpec(OrbynBotState.Failed).accentColor)
    }

    @Test
    fun allSevenStatesAndSixRoleShapeMappingsRoundTrip() {
        assertEquals(7, OrbynBotState.entries.size)
        val expectedStates = listOf(
            OrbynBotState.Idle to "\"idle\"",
            OrbynBotState.Thinking to "\"thinking\"",
            OrbynBotState.Coding to "\"coding\"",
            OrbynBotState.Reviewing to "\"reviewing\"",
            OrbynBotState.Waiting to "\"waiting\"",
            OrbynBotState.Done to "\"done\"",
            OrbynBotState.Failed to "\"failed\""
        )
        expectedStates.forEach { (state, wire) ->
            assertEquals(wire, OrbynJson.encodeToString(state))
            assertEquals(state, OrbynJson.decodeFromString<OrbynBotState>(wire))
        }

        assertEquals(OrbynBotState.Waiting, OrbynBotState.fromWire("queued"))
        assertEquals(OrbynBotState.Waiting, OrbynJson.decodeFromString<OrbynBotState>("\"queued\""))

        assertEquals(OrbynBotShape.Diamond, OrbynBotRole.ChiefOfStaff.defaultShape)
        assertEquals(OrbynBotShape.Block, OrbynBotRole.Builder.defaultShape)
        assertEquals(OrbynBotShape.Squircle, OrbynBotRole.Designer.defaultShape)
        assertEquals(OrbynBotShape.Shield, OrbynBotRole.Reviewer.defaultShape)
        assertEquals(OrbynBotShape.Hex, OrbynBotRole.Qa.defaultShape)
        assertEquals(OrbynBotShape.Cloud, OrbynBotRole.Researcher.defaultShape)

        assertEquals(OrbynBotRole.Qa, OrbynBotRole.fromWire("tester"))
        assertEquals(OrbynBotRole.Custom, OrbynBotRole.fromWire("architect"))
        assertEquals(OrbynBotRole.Custom, OrbynJson.decodeFromString<OrbynBotRole>("\"architect\""))
        assertEquals(OrbynBotRole.ChiefOfStaff, OrbynBotRole.fromWire("builder", botId = "chief"))
    }

    @Test
    fun effectiveStateFollowsSessionPrecedenceOverStaleLastError() {
        val activeWithStaleError = DelegatedBotSummary(
            threadId = "th-1",
            botId = "b-1",
            botName = "Builder",
            state = OrbynBotState.Coding,
            statusLabel = "Coding",
            lastError = "previous timeout"
        )
        assertEquals(OrbynBotState.Coding, activeWithStaleError.effectiveState)

        val doneWithStaleError = DelegatedBotSummary(
            threadId = "th-1",
            botId = "b-1",
            botName = "Builder",
            state = OrbynBotState.Idle,
            statusLabel = "Done",
            lastError = "previous timeout"
        )
        assertEquals(OrbynBotState.Done, doneWithStaleError.effectiveState)

        val idleWithBlankLabelAndError = DelegatedBotSummary(
            threadId = "th-1",
            botId = "b-1",
            botName = "Builder",
            state = OrbynBotState.Idle,
            statusLabel = "",
            lastError = "boom"
        )
        assertEquals(OrbynBotState.Failed, idleWithBlankLabelAndError.effectiveState)

        val activeWaitingLabel = DelegatedBotSummary(
            threadId = "th-1",
            botId = "b-1",
            botName = "Builder",
            state = OrbynBotState.Coding,
            statusLabel = "Waiting on approval"
        )
        assertEquals(OrbynBotState.Waiting, activeWaitingLabel.effectiveState)
    }

    @Test
    fun contractSnakeCaseFieldsSerializeAndDeserialize() {
        val bot = DelegatedBotSummary(
            threadId = "th-1",
            botId = "b-1",
            botName = "Builder",
            role = OrbynBotRole.Builder,
            faceShape = OrbynBotShape.Block,
            faceColor = "#2563EB",
            state = OrbynBotState.Coding,
            statusLabel = "Coding",
            queueDepth = 2
        )
        val botJson = OrbynJson.encodeToString(bot)
        assertTrue(botJson.contains("\"thread_id\":\"th-1\""))
        assertTrue(botJson.contains("\"bot_id\":\"b-1\""))
        assertTrue(botJson.contains("\"face_shape\":\"block\""))
        assertTrue(botJson.contains("\"face_color\":\"#2563EB\""))
        assertTrue(botJson.contains("\"status_label\":\"Coding\""))
        assertEquals(bot, OrbynJson.decodeFromString<DelegatedBotSummary>(botJson))

        val step = SessionPlanStep(
            id = "step-1",
            title = "Write tests",
            completed = false,
            dependsOn = listOf("step-0"),
            ownerBot = "qa",
            status = "pending"
        )
        val stepJson = OrbynJson.encodeToString(step)
        assertTrue(stepJson.contains("\"depends_on\":[\"step-0\"]"))
        assertTrue(stepJson.contains("\"owner_bot\":\"qa\""))
        assertEquals(step, OrbynJson.decodeFromString<SessionPlanStep>(stepJson))

        val approval = ApprovalItem(
            id = "ap-1",
            threadId = "th-1",
            runId = "run-1",
            kind = ActionKind.Command,
            summary = "Run tests",
            state = ApprovalState.Pending,
            createdAt = "2026-12-14T13:00:00Z"
        )
        val approvalJson = OrbynJson.encodeToString(approval)
        assertTrue(approvalJson.contains("\"created_at\":\"2026-12-14T13:00:00Z\""))
        assertTrue(approvalJson.contains("\"thread_id\":\"th-1\""))
        assertEquals(approval, OrbynJson.decodeFromString<ApprovalItem>(approvalJson))

        val thread = ThreadSummary(
            id = "th-1",
            projectId = "proj-1",
            title = "Mobile",
            engine = "codex",
            createdAt = "2026-12-14T12:00:00Z",
            updatedAt = "2026-12-14T13:00:00Z",
            contextUsage = ContextUsage(used = 12_400L, total = 200_000L)
        )
        val threadJson = OrbynJson.encodeToString(thread)
        assertTrue(threadJson.contains("\"used\":12400"))
        assertTrue(threadJson.contains("\"project_id\":\"proj-1\""))
        assertEquals(thread, OrbynJson.decodeFromString<ThreadSummary>(threadJson))

        val diff = FileDiff(
            path = "mobile/android/README.md",
            status = "added",
            additions = 12,
            deletions = 0,
            patch = "+# Orbyn",
            hunkStaging = listOf("none")
        )
        val diffJson = OrbynJson.encodeToString(diff)
        assertTrue(diffJson.contains("\"hunk_staging\":[\"none\"]"))
        assertEquals(diff, OrbynJson.decodeFromString<FileDiff>(diffJson))
    }
}
