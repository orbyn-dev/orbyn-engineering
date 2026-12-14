import XCTest
@testable import OrbynMobile

final class OrbynModelsAndThemeTests: XCTestCase {
    func testLightDarkDimTokenParity() {
        let light = OrbynAppearance.light.tokens
        XCTAssertEqual(light.background.hex, "#FFFFFF")
        XCTAssertEqual(light.sidebar.hex, "#F6F6F6")
        XCTAssertEqual(light.primary.hex, "#111111")
        XCTAssertEqual(light.onAccent.hex, "#FFFFFF")
        XCTAssertEqual(light.warn.hex, "#C2710A")
        XCTAssertEqual(light.danger.hex, "#C22020")
        XCTAssertEqual(light.green.hex, "#046C4E")
        XCTAssertEqual(light.blue.hex, "#1D4ED8")
        XCTAssertEqual(light.botChief.fill.hex, "#F59E0B")
        XCTAssertEqual(light.botChief.eye.hex, "#1C1406")
        XCTAssertEqual(light.botBuilder.fill.hex, "#2563EB")
        XCTAssertEqual(light.botDesigner.fill.hex, "#DB2777")
        XCTAssertEqual(light.botReviewer.fill.hex, "#059669")
        XCTAssertEqual(light.botQA.fill.hex, "#0891B2")
        XCTAssertEqual(light.botResearcher.fill.hex, "#7C3AED")

        let dark = OrbynAppearance.dark.tokens
        XCTAssertEqual(dark.background.hex, "#0A0A0A")
        XCTAssertEqual(dark.sidebar.hex, "#000000")
        XCTAssertEqual(dark.primary.hex, "#FFFFFF")
        XCTAssertEqual(dark.onAccent.hex, "#000000")
        XCTAssertEqual(dark.warn.hex, "#FBBF24")
        XCTAssertEqual(dark.danger.hex, "#F05252")
        XCTAssertEqual(dark.green.hex, "#34D399")
        XCTAssertEqual(dark.blue.hex, "#60A5FA")
        XCTAssertEqual(dark.botChief.fill.hex, "#FBBF24")
        XCTAssertEqual(dark.botBuilder.fill.hex, "#3B82F6")
        XCTAssertEqual(dark.botDesigner.fill.hex, "#EC4899")
        XCTAssertEqual(dark.botReviewer.fill.hex, "#10B981")
        XCTAssertEqual(dark.botQA.fill.hex, "#22D3EE")
        XCTAssertEqual(dark.botQA.eye.hex, "#082F3A")
        XCTAssertEqual(dark.botResearcher.fill.hex, "#8B5CF6")

        let dim = OrbynAppearance.dim.tokens
        XCTAssertEqual(dim.background.hex, "#161616")
        XCTAssertEqual(dim.sidebar.hex, "#101010")
        XCTAssertEqual(dim.primary.hex, "#F2F2F2")
        XCTAssertEqual(dim.onAccent.hex, "#101010")
        XCTAssertEqual(dim.warn.hex, "#E8B44B")
        XCTAssertEqual(dim.danger.hex, "#EB6B63")
        XCTAssertEqual(dim.botChief, dark.botChief)
        XCTAssertEqual(dim.botBuilder, dark.botBuilder)
        XCTAssertEqual(dim.botDesigner, dark.botDesigner)
        XCTAssertEqual(dim.botReviewer, dark.botReviewer)
        XCTAssertEqual(dim.botQA, dark.botQA)
        XCTAssertEqual(dim.botResearcher, dark.botResearcher)
    }

    func testReduceMotionAndBotRoleAndStateMappings() {
        XCTAssertNil(OrbynMotion.motion(OrbynMotion.base, reduceMotion: true))
        XCTAssertNotNil(OrbynMotion.motion(OrbynMotion.base, reduceMotion: false))

        XCTAssertEqual(OrbynBotState.allCases.count, 7)
        let expectedStates: [OrbynBotState] = [.idle, .thinking, .coding, .reviewing, .waiting, .done, .failed]
        XCTAssertEqual(OrbynBotState.allCases, expectedStates)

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
    }

    func testWireCircleShapeMapsToCloud() throws {
        let decoded = try JSONDecoder().decode(OrbynBotShape.self, from: Data(#""circle""#.utf8))
        XCTAssertEqual(decoded, .cloud)

        let squircle = try JSONDecoder().decode(OrbynBotShape.self, from: Data(#""squircle""#.utf8))
        XCTAssertEqual(squircle, .squircle)

        let pill = try JSONDecoder().decode(OrbynBotShape.self, from: Data(#""pill""#.utf8))
        XCTAssertEqual(pill, .block)

        let arch = try JSONDecoder().decode(OrbynBotShape.self, from: Data(#""arch""#.utf8))
        XCTAssertEqual(arch, .shield)
    }

    func testDecodeSnakeCaseApprovalItem() throws {
        let json = """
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
        let decoded = try JSONDecoder().decode(ApprovalItem.self, from: Data(json.utf8))
        XCTAssertEqual(decoded.id, "appr_1")
        XCTAssertEqual(decoded.threadId, "thr_42")
        XCTAssertEqual(decoded.runId, "run_9")
        XCTAssertEqual(decoded.kind, "command")
        XCTAssertEqual(decoded.summary, "Run cargo test -p orbyn-core")
        XCTAssertEqual(decoded.state, "pending")
        XCTAssertEqual(decoded.createdAt, "2026-12-14T12:00:00Z")
    }

    func testDecodeSnakeCaseDelegatedBotSummary() throws {
        let json = """
        {
          "thread_id": "thr_42",
          "bot_id": "bot_builder",
          "bot_name": "Builder",
          "role": "builder",
          "face_shape": "block",
          "face_color": "#3B82F6",
          "state": "coding",
          "status_label": "Editing SwiftUI views",
          "active_task_id": "task_7",
          "queue_depth": 2,
          "worker_thread_id": "thr_worker_1",
          "worktree": "/tmp/wt-builder",
          "owned_paths": ["mobile/ios/Sources/OrbynMobile/Views/NeedsYouView.swift"],
          "context_percent": 41,
          "last_summary": "Updated approval card"
        }
        """
        let decoded = try JSONDecoder().decode(DelegatedBotSummary.self, from: Data(json.utf8))
        XCTAssertEqual(decoded.threadId, "thr_42")
        XCTAssertEqual(decoded.botId, "bot_builder")
        XCTAssertEqual(decoded.botName, "Builder")
        XCTAssertEqual(decoded.role, .builder)
        XCTAssertEqual(decoded.faceShape, .block)
        XCTAssertEqual(decoded.state, .coding)
        XCTAssertEqual(decoded.queueDepth, 2)
        XCTAssertEqual(decoded.ownedPaths, ["mobile/ios/Sources/OrbynMobile/Views/NeedsYouView.swift"])
        XCTAssertEqual(decoded.contextPercent, 41)
    }

    func testDecodeSnakeCaseSessionPlanState() throws {
        let json = """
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
                "status": "completed",
                "acceptance": "Matches tokens.css"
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
        let decoded = try JSONDecoder().decode(SessionPlanState.self, from: Data(json.utf8))
        XCTAssertEqual(decoded.revision, 3)
        XCTAssertEqual(decoded.plan?.id, "plan_99")
        XCTAssertEqual(decoded.plan?.steps.count, 2)
        XCTAssertEqual(decoded.plan?.steps[0].ownerBot, "designer")
        XCTAssertEqual(decoded.plan?.steps[1].dependsOn, ["step_1"])
        XCTAssertEqual(decoded.plan?.steps[1].status, "in_progress")
    }

    func testDecodeSnakeCaseFileDiff() throws {
        let json = """
        {
          "path": "mobile/ios/Sources/OrbynMobile/Client/OrbynClient.swift",
          "status": "modified",
          "additions": 18,
          "deletions": 4,
          "patch": "@@ -1,3 +1,5 @@\\n+import Foundation",
          "repo_id": "repo_main"
        }
        """
        let decoded = try JSONDecoder().decode(FileDiff.self, from: Data(json.utf8))
        XCTAssertEqual(decoded.path, "mobile/ios/Sources/OrbynMobile/Client/OrbynClient.swift")
        XCTAssertEqual(decoded.status, "modified")
        XCTAssertEqual(decoded.additions, 18)
        XCTAssertEqual(decoded.deletions, 4)
        XCTAssertEqual(decoded.repoId, "repo_main")
    }
}
