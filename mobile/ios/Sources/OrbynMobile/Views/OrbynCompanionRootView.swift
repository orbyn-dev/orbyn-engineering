import SwiftUI

public enum OrbynCompanionTab: String, CaseIterable, Sendable, Identifiable {
    case needsYou = "Needs You"
    case thread = "Thread"
    case plan = "Plan"
    case diff = "Diff"

    public var id: String { rawValue }

    public var systemImage: String {
        switch self {
        case .needsYou: return "exclamationmark.shield"
        case .thread: return "bubble.left.and.bubble.right"
        case .plan: return "checklist"
        case .diff: return "doc.text.magnifyingglass"
        }
    }
}

/// Root companion shell with 4 mobile tabs and Light / Dark / Dim appearance switcher.
public struct OrbynCompanionRootView: View {
    public let thread: ThreadSummary?
    public let approvals: [ApprovalItem]
    public let inFlightApprovalIds: Set<String>
    public let approvalError: String?
    public let teamStrip: TeamCollabStripModel
    public let workspacePaths: [String]
    public let planState: SessionPlanState
    public let diffSummary: DiffSummary
    public let isSendingFollowup: Bool
    public let threadError: String?
    public let onDecideApproval: @Sendable (ApprovalItem, Bool, Bool) async -> Void
    public let onRefreshApprovals: (@Sendable () async -> Void)?
    public let onSendFollowup: @Sendable (String, String?) async -> Void

    @State private var selectedTab: OrbynCompanionTab = .needsYou
    @State private var appearance: OrbynAppearance = .dark

    public init(
        thread: ThreadSummary?,
        approvals: [ApprovalItem] = [],
        inFlightApprovalIds: Set<String> = [],
        approvalError: String? = nil,
        teamStrip: TeamCollabStripModel,
        workspacePaths: [String] = [],
        planState: SessionPlanState = SessionPlanState(revision: 0, plan: nil),
        diffSummary: DiffSummary,
        isSendingFollowup: Bool = false,
        threadError: String? = nil,
        initialAppearance: OrbynAppearance = .dark,
        initialTab: OrbynCompanionTab = .needsYou,
        onDecideApproval: @escaping @Sendable (ApprovalItem, Bool, Bool) async -> Void,
        onRefreshApprovals: (@Sendable () async -> Void)? = nil,
        onSendFollowup: @escaping @Sendable (String, String?) async -> Void
    ) {
        self.thread = thread
        self.approvals = approvals
        self.inFlightApprovalIds = inFlightApprovalIds
        self.approvalError = approvalError
        self.teamStrip = teamStrip
        self.workspacePaths = workspacePaths
        self.planState = planState
        self.diffSummary = diffSummary
        self.isSendingFollowup = isSendingFollowup
        self.threadError = threadError
        self._appearance = State(initialValue: initialAppearance)
        self._selectedTab = State(initialValue: initialTab)
        self.onDecideApproval = onDecideApproval
        self.onRefreshApprovals = onRefreshApprovals
        self.onSendFollowup = onSendFollowup
    }

    public var body: some View {
        let tokens = appearance.tokens
        VStack(spacing: 0) {
            topAppearanceBar(tokens: tokens)
            Divider().overlay(tokens.border)

            TabView(selection: $selectedTab) {
                NeedsYouView(
                    approvals: approvals,
                    inFlightIds: inFlightApprovalIds,
                    errorMessage: approvalError,
                    onDecide: onDecideApproval,
                    onRefresh: onRefreshApprovals
                )
                .tabItem {
                    Label(OrbynCompanionTab.needsYou.rawValue, systemImage: OrbynCompanionTab.needsYou.systemImage)
                }
                .badge(approvals.count)
                .tag(OrbynCompanionTab.needsYou)

                ThreadView(
                    thread: thread,
                    teamStrip: teamStrip,
                    workspacePaths: workspacePaths,
                    isSending: isSendingFollowup,
                    errorMessage: threadError,
                    onSelectPath: { _ in selectedTab = .diff },
                    onSendFollowup: onSendFollowup
                )
                .tabItem {
                    Label(OrbynCompanionTab.thread.rawValue, systemImage: OrbynCompanionTab.thread.systemImage)
                }
                .tag(OrbynCompanionTab.thread)

                SessionPlanView(
                    planState: planState,
                    onSelectBot: { _ in selectedTab = .thread }
                )
                .tabItem {
                    Label(OrbynCompanionTab.plan.rawValue, systemImage: OrbynCompanionTab.plan.systemImage)
                }
                .tag(OrbynCompanionTab.plan)

                DiffPreviewView(diffSummary: diffSummary)
                    .tabItem {
                        Label(OrbynCompanionTab.diff.rawValue, systemImage: OrbynCompanionTab.diff.systemImage)
                    }
                    .tag(OrbynCompanionTab.diff)
            }
        }
        .environment(\.orbynTheme, tokens)
        .preferredColorScheme(appearance.colorScheme)
        .background(tokens.background.color)
    }

    private func topAppearanceBar(tokens: OrbynThemeTokens) -> some View {
        HStack(spacing: 12) {
            HStack(spacing: 6) {
                Circle()
                    .fill(tokens.blue.color)
                    .frame(width: 8, height: 8)
                Text("Orbyn")
                    .font(OrbynTypography.ui(size: 15, weight: .semibold))
                    .foregroundStyle(tokens.text)
            }

            Spacer()

            Picker("Appearance", selection: $appearance) {
                ForEach(OrbynAppearance.allCases) { preset in
                    Text(preset.label).tag(preset)
                }
            }
            .pickerStyle(.segmented)
            .frame(maxWidth: 210)
            .accessibilityLabel("Appearance")
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 8)
        .background(tokens.sidebar.color)
    }
}
