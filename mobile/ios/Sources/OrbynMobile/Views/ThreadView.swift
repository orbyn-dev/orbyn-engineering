import SwiftUI

/// Thread companion view with live Team Collaboration Strip, workspace path chips, and Crew follow-up composer.
public struct ThreadView: View {
    public let thread: ThreadSummary?
    public let teamStrip: TeamCollabStripModel
    public let workspacePaths: [String]
    public let isSending: Bool
    public let errorMessage: String?
    public let onSelectPath: ((String) -> Void)?
    public let onSendFollowup: @Sendable (String, String?) async -> Void

    @Environment(\.orbynTheme) private var theme
    @State private var selectedBotId: String?
    @State private var targetBotId: String?
    @State private var draftText: String = ""

    public init(
        thread: ThreadSummary?,
        teamStrip: TeamCollabStripModel,
        workspacePaths: [String] = [],
        isSending: Bool = false,
        errorMessage: String? = nil,
        onSelectPath: ((String) -> Void)? = nil,
        onSendFollowup: @escaping @Sendable (String, String?) async -> Void
    ) {
        self.thread = thread
        self.teamStrip = teamStrip
        self.workspacePaths = workspacePaths
        self.isSending = isSending
        self.errorMessage = errorMessage
        self.onSelectPath = onSelectPath
        self.onSendFollowup = onSendFollowup
    }

    private var selectedBot: DelegatedBotSummary? {
        guard let selectedBotId else { return nil }
        return teamStrip.bots.first { $0.botId == selectedBotId }
    }

    private var allWorkspacePaths: [String] {
        var seen = Set<String>()
        var result: [String] = []
        for path in workspacePaths + teamStrip.bots.flatMap(\.ownedPaths) where !path.isEmpty {
            if seen.insert(path).inserted {
                result.append(path)
            }
        }
        return result
    }

    public var body: some View {
        VStack(spacing: 0) {
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    threadHeader
                    TeamCollabStripView(model: teamStrip, selectedBotId: $selectedBotId)

                    if let bot = selectedBot {
                        botInspectorCard(bot)
                    }

                    if !allWorkspacePaths.isEmpty {
                        workspaceChipsSection
                    }

                    if let errorMessage, !errorMessage.isEmpty {
                        Text(errorMessage)
                            .font(OrbynTypography.ui(size: 13))
                            .foregroundStyle(theme.danger.color)
                            .padding(10)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(RoundedRectangle(cornerRadius: 8).fill(theme.dangerSoft))
                    }
                }
                .padding(16)
            }

            Divider().overlay(theme.border)
            composerBar
        }
        .background(theme.background.color)
    }

    private var threadHeader: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(thread?.title ?? "Active Thread")
                .font(OrbynTypography.ui(size: 19, weight: .semibold))
                .foregroundStyle(theme.text)

            HStack(spacing: 8) {
                if let engine = thread?.engine {
                    metaPill(engine)
                }
                if let model = thread?.model, !model.isEmpty {
                    metaPill(model)
                }
                if let cwd = thread?.cwd, !cwd.isEmpty {
                    metaPill((cwd as NSString).lastPathComponent)
                }
            }
        }
    }

    private func metaPill(_ label: String) -> some View {
        Text(label)
            .font(OrbynTypography.mono(size: 11, weight: .medium))
            .foregroundStyle(theme.textSoft)
            .padding(.horizontal, 8)
            .padding(.vertical, 3)
            .background(Capsule().fill(theme.sunken))
            .overlay(Capsule().strokeBorder(theme.border, lineWidth: 1))
    }

    private func botInspectorCard(_ bot: DelegatedBotSummary) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 10) {
                BotFaceView(role: bot.role, state: bot.state, size: 32, shape: bot.faceShape)
                VStack(alignment: .leading, spacing: 2) {
                    Text("\(bot.botName) · \(bot.role.roleLabel)")
                        .font(OrbynTypography.ui(size: 14, weight: .semibold))
                        .foregroundStyle(theme.text)
                    Text(bot.statusLabel)
                        .font(OrbynTypography.ui(size: 12))
                        .foregroundStyle(theme.textSoft)
                }
                Spacer()
                if let contextPercent = bot.contextPercent {
                    Text("\(contextPercent)% ctx")
                        .font(OrbynTypography.mono(size: 11, weight: .medium))
                        .foregroundStyle(theme.muted)
                }
            }

            if let summary = bot.lastSummary, !summary.isEmpty {
                Text(summary)
                    .font(OrbynTypography.ui(size: 13))
                    .foregroundStyle(theme.textSoft)
            }
            if let error = bot.lastError, !error.isEmpty {
                Text(error)
                    .font(OrbynTypography.ui(size: 12))
                    .foregroundStyle(theme.danger.color)
            }
            if let worktree = bot.worktree, !worktree.isEmpty {
                Text("Worktree: \(worktree)")
                    .font(OrbynTypography.mono(size: 11))
                    .foregroundStyle(theme.muted)
                    .lineLimit(1)
            }

            Button("Message @\(bot.botName)") {
                targetBotId = bot.botId
            }
            .font(OrbynTypography.ui(size: 12, weight: .semibold))
            .foregroundStyle(theme.blue.color)
            .buttonStyle(.plain)
        }
        .padding(12)
        .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(theme.sidebar.color))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(theme.borderStrong, lineWidth: 1))
    }

    private var workspaceChipsSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("WORKSPACE PATHS")
                .font(OrbynTypography.ui(size: 11, weight: .semibold))
                .tracking(0.6)
                .foregroundStyle(theme.muted)

            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 8) {
                    ForEach(allWorkspacePaths, id: \.self) { path in
                        Button {
                            onSelectPath?(path)
                        } label: {
                            HStack(spacing: 5) {
                                Image(systemName: "doc.text")
                                    .font(.system(size: 11))
                                Text(path)
                                    .font(OrbynTypography.mono(size: 12))
                                    .lineLimit(1)
                            }
                            .foregroundStyle(theme.textSoft)
                            .padding(.horizontal, 10)
                            .padding(.vertical, 6)
                            .background(Capsule().fill(theme.sunken))
                            .overlay(Capsule().strokeBorder(theme.border, lineWidth: 1))
                        }
                        .buttonStyle(.plain)
                    }
                }
            }
        }
    }

    private var composerBar: some View {
        VStack(alignment: .leading, spacing: 8) {
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 6) {
                    targetChip(label: "Chief of Staff", botId: nil)
                    ForEach(teamStrip.bots) { bot in
                        targetChip(label: "@\(bot.botName)", botId: bot.botId)
                    }
                }
            }

            HStack(spacing: 8) {
                TextField("Send follow-up...", text: $draftText, axis: .vertical)
                    .font(OrbynTypography.ui(size: 14))
                    .lineLimit(1...4)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 9)
                    .background(RoundedRectangle(cornerRadius: 10, style: .continuous).fill(theme.sunken))
                    .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(theme.borderStrong, lineWidth: 1))

                Button {
                    let trimmed = draftText.trimmingCharacters(in: .whitespacesAndNewlines)
                    guard !trimmed.isEmpty else { return }
                    let target = targetBotId
                    draftText = ""
                    Task { await onSendFollowup(trimmed, target) }
                } label: {
                    Group {
                        if isSending {
                            ProgressView().controlSize(.small)
                        } else {
                            Image(systemName: "arrow.up")
                                .font(.system(size: 14, weight: .bold))
                        }
                    }
                    .foregroundStyle(theme.onAccent.color)
                    .frame(width: 38, height: 38)
                    .background(Circle().fill(theme.primary.color))
                }
                .buttonStyle(.plain)
                .disabled(isSending || draftText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                .accessibilityLabel("Send follow-up")
            }
        }
        .padding(12)
        .background(theme.sidebar.color)
    }

    private func targetChip(label: String, botId: String?) -> some View {
        let selected = targetBotId == botId
        return Button {
            targetBotId = botId
        } label: {
            Text(label)
                .font(OrbynTypography.ui(size: 12, weight: selected ? .semibold : .medium))
                .foregroundStyle(selected ? theme.onAccent.color : theme.textSoft)
                .padding(.horizontal, 10)
                .padding(.vertical, 5)
                .background(Capsule().fill(selected ? theme.primary.color : theme.sunken))
                .overlay(Capsule().strokeBorder(selected ? theme.primary.color : theme.border, lineWidth: 1))
        }
        .buttonStyle(.plain)
    }
}
