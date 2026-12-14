import XCTest
@testable import OrbynMobile

final class OrbynModelsAndThemeTests: XCTestCase {
    func testLightDarkDimTokenParity() {
        let light = OrbynAppearance.light.tokens
        XCTAssertEqual(light.main.hex, "#FFFFFF")
        XCTAssertEqual(light.bg.hex, "#F6F6F6")
        XCTAssertEqual(light.raise.alpha, 0.035, accuracy: 0.0001)
        XCTAssertEqual(light.popover.alpha, 0.94, accuracy: 0.0001)
        XCTAssertEqual(light.sel.alpha, 0.065, accuracy: 0.0001)
        XCTAssertEqual(light.hover.alpha, 0.045, accuracy: 0.0001)
        XCTAssertEqual(light.line.alpha, 0.07, accuracy: 0.0001)
        XCTAssertEqual(light.line2.alpha, 0.12, accuracy: 0.0001)
        XCTAssertEqual(light.t1.alpha, 0.92, accuracy: 0.0001)
        XCTAssertEqual(light.t2.alpha, 0.74, accuracy: 0.0001)
        XCTAssertEqual(light.t3.alpha, 0.60, accuracy: 0.0001)
        XCTAssertEqual(light.t4.alpha, 0.44, accuracy: 0.0001)
        XCTAssertEqual(light.btn.hex, "#111111")
        XCTAssertEqual(light.btnt.hex, "#FFFFFF")
        XCTAssertEqual(light.accent.hex, "#1D4ED8")
        XCTAssertEqual(light.green.hex, "#046C4E")
        XCTAssertEqual(light.amber.hex, "#8F5004")
        XCTAssertEqual(light.red.hex, "#C22020")
        XCTAssertEqual(light.purple.hex, "#7C3AED")
        XCTAssertEqual(light.botChief.fill.hex, "#F59E0B")
        XCTAssertEqual(light.botChief.eye.hex, "#1C1406")
        XCTAssertEqual(light.botBuilder.fill.hex, "#2563EB")
        XCTAssertEqual(light.botDesigner.fill.hex, "#DB2777")
        XCTAssertEqual(light.botReviewer.fill.hex, "#059669")
        XCTAssertEqual(light.botQA.fill.hex, "#0891B2")
        XCTAssertEqual(light.botResearcher.fill.hex, "#7C3AED")

        let dark = OrbynAppearance.dark.tokens
        XCTAssertEqual(dark.main.hex, "#0A0A0A")
        XCTAssertEqual(dark.bg.hex, "#000000")
        XCTAssertEqual(dark.btn.hex, "#FFFFFF")
        XCTAssertEqual(dark.btnt.hex, "#000000")
        XCTAssertEqual(dark.accent.hex, "#60A5FA")
        XCTAssertEqual(dark.green.hex, "#34D399")
        XCTAssertEqual(dark.amber.hex, "#FBBF24")
        XCTAssertEqual(dark.red.hex, "#F05252")
        XCTAssertEqual(dark.purple.hex, "#A78BFA")
        XCTAssertEqual(dark.botChief.fill.hex, "#FBBF24")
        XCTAssertEqual(dark.botBuilder.fill.hex, "#3B82F6")
        XCTAssertEqual(dark.botDesigner.fill.hex, "#EC4899")
        XCTAssertEqual(dark.botReviewer.fill.hex, "#10B981")
        XCTAssertEqual(dark.botQA.fill.hex, "#22D3EE")
        XCTAssertEqual(dark.botQA.eye.hex, "#082F3A")
        XCTAssertEqual(dark.botResearcher.fill.hex, "#8B5CF6")

        let dim = OrbynAppearance.dim.tokens
        XCTAssertEqual(dim.main.hex, "#161616")
        XCTAssertEqual(dim.bg.hex, "#101010")
        XCTAssertEqual(dim.btn.hex, "#F2F2F2")
        XCTAssertEqual(dim.btnt.hex, "#101010")
        XCTAssertEqual(dim.accent.hex, "#93C5FD")
        XCTAssertEqual(dim.green.hex, "#6EE7B7")
        XCTAssertEqual(dim.amber.hex, "#EAB34B")
        XCTAssertEqual(dim.red.hex, "#F16860")
        XCTAssertEqual(dim.purple.hex, "#C4B5FD")
        XCTAssertEqual(dim.amberBg.alpha, 0.10, accuracy: 0.0001)
        XCTAssertEqual(dim.redBorder.alpha, 0.32, accuracy: 0.0001)
        XCTAssertEqual(dim.botChief, dark.botChief)
        XCTAssertEqual(dim.botBuilder, dark.botBuilder)
        XCTAssertEqual(dim.botReviewer, dark.botReviewer)
        XCTAssertEqual(dim.botResearcher, dark.botResearcher)
    }

    func testMotionSpringsLayoutAndBotFaceSpecs() {
        XCTAssertEqual(OrbynMotion.snappySpec, OrbynSpringSpec(stiffness: 480, damping: 34, mass: 1))
        XCTAssertEqual(OrbynMotion.drawerSpec, OrbynSpringSpec(stiffness: 360, damping: 32, mass: 1))
        XCTAssertEqual(OrbynMotion.handoffSpec, OrbynSpringSpec(stiffness: 280, damping: 24, mass: 1))
        XCTAssertEqual(OrbynMotion.reduceMotionDurationMs, 120)
        XCTAssertNil(OrbynMotion.motion(OrbynMotion.snappy, reduceMotion: true))
        XCTAssertEqual(
            OrbynMotion.motion(OrbynMotion.snappy, reduceMotion: true, opacityOnlyFade: true),
            OrbynMotion.reduceMotionFade
        )
        XCTAssertNotNil(OrbynMotion.motion(OrbynMotion.snappy, reduceMotion: false))

        XCTAssertEqual(OrbynLayout.mobileMaxWidth, 430)
        XCTAssertEqual(OrbynLayout.radii, [4, 6, 8, 10, 12, 14, 999])
        XCTAssertEqual(OrbynLayout.spacingLG, 16)

        let expectedDurations: [(OrbynBotState, Int)] = [
            (.idle, 4500),
            (.thinking, 3200),
            (.coding, 2000),
            (.reviewing, 2400),
            (.waiting, 2600),
            (.done, 900),
            (.failed, 1800),
        ]
        for (state, durationMs) in expectedDurations {
            XCTAssertEqual(OrbynBotStateSpec.forState(state).durationMs, durationMs)
        }

        let light = OrbynAppearance.light.tokens
        XCTAssertEqual(light.botStatePalette(for: .idle), OrbynBotStatePalette(ring: light.botChief.fill, accent: light.botChief.fill))
        XCTAssertEqual(light.botStatePalette(for: .thinking), OrbynBotStatePalette(ring: light.botResearcher.fill, accent: light.purple))
        XCTAssertEqual(light.botStatePalette(for: .coding), OrbynBotStatePalette(ring: light.botBuilder.fill, accent: light.accent))
        XCTAssertEqual(light.botStatePalette(for: .reviewing), OrbynBotStatePalette(ring: light.botReviewer.fill, accent: light.green))
        XCTAssertEqual(light.botStatePalette(for: .waiting), OrbynBotStatePalette(ring: light.amberBorder, accent: light.amber))
        XCTAssertEqual(light.botStatePalette(for: .done), OrbynBotStatePalette(ring: light.greenBorder, accent: light.green))
        XCTAssertEqual(light.botStatePalette(for: .failed), OrbynBotStatePalette(ring: light.redBorder, accent: light.red))
    }

    func testBotRoleAndShapeMappings() throws {
        XCTAssertEqual(OrbynBotState.allCases.count, 7)
        let roleExpectations: [(OrbynBotRole, OrbynBotShape, String)] = [
            (.chiefOfStaff, .diamond, "Chief of Staff"),
            (.builder, .block, "Builder"),
            (.designer, .squircle, "Designer"),
            (.reviewer, .shield, "Reviewer"),
            (.qa, .hex, "QA"),
            (.researcher, .cloud, "Researcher"),
        ]
        for (role, shape, label) in roleExpectations {
            XCTAssertEqual(role.shape, shape)
            XCTAssertEqual(role.roleLabel, label)
        }
        XCTAssertEqual(OrbynBotShape.allCases.count, 6)

        XCTAssertEqual(try JSONDecoder().decode(OrbynBotShape.self, from: Data(#""circle""#.utf8)), .cloud)
        XCTAssertEqual(try JSONDecoder().decode(OrbynBotShape.self, from: Data(#""squircle""#.utf8)), .squircle)
        XCTAssertEqual(try JSONDecoder().decode(OrbynBotShape.self, from: Data(#""pill""#.utf8)), .block)
        XCTAssertEqual(try JSONDecoder().decode(OrbynBotShape.self, from: Data(#""arch""#.utf8)), .shield)
    }

    func testDecodeSnakeCaseContracts() throws {
        let approvalJSON = """
        {
          "id": "appr_1",
          "thread_id": "thr_42",
          "run_id": "run_9",
          "kind": "command",
          "summary": "Run cargo test -p orbyn-core",
          "state": "pending",
          "created_at": "2026-12-14T12:00:00Z"
        }
        """
        let approval = try JSONDecoder().decode(ApprovalItem.self, from: Data(approvalJSON.utf8))
        XCTAssertEqual(approval.threadId, "thr_42")
        XCTAssertEqual(approval.runId, "run_9")

        let botJSON = """
        {
          "thread_id": "thr_42",
          "bot_id": "bot_builder",
          "bot_name": "Builder",
          "role": "builder",
          "face_shape": "block",
          "face_color": "#3B82F6",
          "state": "coding",
          "status_label": "Editing SwiftUI views",
          "queue_depth": 2,
          "owned_paths": ["mobile/ios/Sources/OrbynMobile/Views/NeedsYouView.swift"],
          "context_percent": 41
        }
        """
        let bot = try JSONDecoder().decode(DelegatedBotSummary.self, from: Data(botJSON.utf8))
        XCTAssertEqual(bot.role, .builder)
        XCTAssertEqual(bot.state, .coding)
        XCTAssertEqual(bot.contextPercent, 41)

        let planJSON = """
        {
          "revision": 3,
          "plan": {
            "id": "plan_99",
            "title": "Ship iOS Companion",
            "markdown": "- Step 1",
            "constraints": "macOS SwiftPM compatible",
            "steps": [
              {
                "id": "step_1",
                "title": "Build OrbynTheme tokens",
                "completed": true,
                "owner_bot": "designer",
                "status": "completed"
              },
              {
                "id": "step_2",
                "title": "Wire SSE parser",
                "completed": false,
                "depends_on": ["step_1"],
                "owner_bot": "builder",
                "status": "in_progress"
              }
            ]
          }
        }
        """
        let planState = try JSONDecoder().decode(SessionPlanState.self, from: Data(planJSON.utf8))
        XCTAssertEqual(planState.revision, 3)
        XCTAssertEqual(planState.plan?.steps[1].dependsOn, ["step_1"])

        let diffJSON = """
        {
          "path": "mobile/ios/Sources/OrbynMobile/Client/OrbynClient.swift",
          "status": "modified",
          "additions": 18,
          "deletions": 4,
          "patch": "@@ -1,3 +1,5 @@\\n+import Foundation",
          "repo_id": "repo_main"
        }
        """
        let diff = try JSONDecoder().decode(FileDiff.self, from: Data(diffJSON.utf8))
        XCTAssertEqual(diff.additions, 18)
        XCTAssertEqual(diff.repoId, "repo_main")
    }
}
