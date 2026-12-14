import SwiftUI

/// Living Team Collaboration Strip showing active bots, animated `──▶` handoffs, and tap-to-inspect selection.
public struct TeamCollabStripView: View {
    public let model: TeamCollabStripModel
    @Binding public var selectedBotId: String?

    @Environment(\.orbynTheme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var handoffPhase: CGFloat = 0

    public init(model: TeamCollabStripModel, selectedBotId: Binding<String?>) {
        self.model = model
        self._selectedBotId = selectedBotId
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            stripHeader

            if model.bots.isEmpty {
                emptyState
            } else {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 8) {
                        ForEach(Array(model.bots.enumerated()), id: \.element.id) { index, bot in
                            botChip(bot)
                            if index < model.bots.count - 1 {
                                handoffConnector(
                                    from: bot,
                                    to: model.bots[index + 1],
                                    edge: matchingEdge(from: bot.botId, to: model.bots[index + 1].botId)
                                )
                            }
                        }
                    }
                    .padding(.horizontal, 2)
                    .padding(.vertical, 2)
                }
            }
        }
        .padding(12)
        .background(
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .fill(theme.sidebar.color)
        )
        .overlay(
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .strokeBorder(theme.border, lineWidth: 1)
        )
        .task(id: "\(model.handoffs.count)-\(reduceMotion)") {
            guard !reduceMotion, !model.handoffs.isEmpty else {
                handoffPhase = 0
                return
            }
            handoffPhase = -1
            withAnimation(.linear(duration: 1.2).repeatForever(autoreverses: false)) {
                handoffPhase = 1
            }
        }
    }

    private var stripHeader: some View {
        HStack(spacing: 8) {
            Text("TEAM COLLABORATION")
                .font(OrbynTypography.ui(size: 11, weight: .semibold))
                .tracking(0.6)
                .foregroundStyle(theme.muted)

            Spacer()

            Text(model.channelState.replacingOccurrences(of: "_", with: " ").capitalized)
                .font(OrbynTypography.mono(size: 11, weight: .medium))
                .foregroundStyle(theme.textSoft)
                .padding(.horizontal, 8)
                .padding(.vertical, 3)
                .background(Capsule().fill(theme.sunken))
                .overlay(Capsule().strokeBorder(theme.border, lineWidth: 1))
        }
    }

    private var emptyState: some View {
        HStack(spacing: 8) {
            BotFaceView(role: .chiefOfStaff, state: .idle, size: 24, showHalo: true)
            Text("Chief of Staff standing by — no delegated bots yet.")
                .font(OrbynTypography.ui(size: 13))
                .foregroundStyle(theme.muted)
        }
        .padding(.vertical, 4)
    }

    private func botChip(_ bot: DelegatedBotSummary) -> some View {
        let isSelected = selectedBotId == bot.botId
        return Button {
            withAnimation(OrbynMotion.motion(OrbynMotion.fast, reduceMotion: reduceMotion)) {
                selectedBotId = isSelected ? nil : bot.botId
            }
        } label: {
            HStack(spacing: 8) {
                BotFaceView(
                    role: bot.role,
                    state: bot.state,
                    size: 28,
                    shape: bot.faceShape,
                    showHalo: true
                )

                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 4) {
                        Text(bot.botName)
                            .font(OrbynTypography.ui(size: 13, weight: .semibold))
                            .foregroundStyle(theme.text)
                            .lineLimit(1)
                        if bot.queueDepth > 0 {
                            Text("Q\(bot.queueDepth)")
                                .font(OrbynTypography.mono(size: 10, weight: .semibold))
                                .foregroundStyle(theme.warn.color)
                                .padding(.horizontal, 4)
                                .padding(.vertical, 1)
                                .background(Capsule().fill(theme.warnSoft))
                        }
                    }

                    statusBadge(for: bot)
                }
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 7)
            .background(
                RoundedRectangle(cornerRadius: 10, style: .continuous)
                    .fill(isSelected ? theme.background.color : theme.sunken)
            )
            .overlay(
                RoundedRectangle(cornerRadius: 10, style: .continuous)
                    .strokeBorder(
                        isSelected ? theme.botPalette(for: bot.role).fill.color : theme.border,
                        lineWidth: isSelected ? 1.5 : 1
                    )
            )
        }
        .buttonStyle(.plain)
        .accessibilityLabel("\(bot.botName), \(bot.role.roleLabel), \(bot.statusLabel)")
    }

    private func statusBadge(for bot: DelegatedBotSummary) -> some View {
        let dotColor: Color = switch bot.state {
        case .waiting: theme.warn.color
        case .failed: theme.danger.color
        case .done: theme.green.color
        case .idle: theme.muted
        default: theme.botPalette(for: bot.role).fill.color
        }

        return HStack(spacing: 4) {
            Circle()
                .fill(dotColor)
                .frame(width: 6, height: 6)
            Text(bot.statusLabel)
                .font(OrbynTypography.ui(size: 11, weight: .medium))
                .foregroundStyle(theme.textSoft)
                .lineLimit(1)
        }
    }

    private func handoffConnector(
        from sender: DelegatedBotSummary,
        to recipient: DelegatedBotSummary,
        edge: TeamHandoffEdge?
    ) -> some View {
        let active = edge != nil || sender.state == .done || recipient.state == .coding || recipient.state == .reviewing
        return VStack(spacing: 2) {
            HStack(spacing: 2) {
                Rectangle()
                    .fill(active ? theme.blue.color : theme.borderStrong)
                    .frame(width: 14, height: 1.5)
                Image(systemName: "arrowtriangle.right.fill")
                    .font(.system(size: 7))
                    .foregroundStyle(active ? theme.blue.color : theme.faint)
                    .offset(x: (active && !reduceMotion) ? handoffPhase * 2.5 : 0)
            }
            if let label = edge?.label, !label.isEmpty {
                Text(label)
                    .font(OrbynTypography.mono(size: 9))
                    .foregroundStyle(theme.muted)
                    .lineLimit(1)
            }
        }
        .accessibilityHidden(true)
    }

    private func matchingEdge(from senderId: String, to recipientId: String) -> TeamHandoffEdge? {
        model.handoffs.first {
            ($0.senderBotId == senderId && $0.recipientBotId == recipientId) ||
            ($0.senderBotId == recipientId && $0.recipientBotId == senderId)
        }
    }
}
