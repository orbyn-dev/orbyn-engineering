import SwiftUI

/// Session plan checklist with tabular progress header, rounded progress bar, and owner bot badges.
public struct SessionPlanView: View {
    public let planState: SessionPlanState
    public let onSelectBot: ((String) -> Void)?

    @Environment(\.orbynTheme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    public init(planState: SessionPlanState, onSelectBot: ((String) -> Void)? = nil) {
        self.planState = planState
        self.onSelectBot = onSelectBot
    }

    public var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                if let plan = planState.plan {
                    planHeader(plan)
                    progressCard(plan)
                    stepsList(plan.steps)
                } else {
                    emptyPlanCard
                }
            }
            .padding(16)
        }
        .background(theme.background.color)
    }

    private func planHeader(_ plan: SessionPlan) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 8) {
                Text("Session Plan")
                    .font(OrbynTypography.ui(size: 20, weight: .semibold))
                    .foregroundStyle(theme.text)
                Spacer()
                Text("rev \(planState.revision)")
                    .font(OrbynTypography.mono(size: 11, weight: .medium))
                    .foregroundStyle(theme.muted)
                    .padding(.horizontal, 8)
                    .padding(.vertical, 3)
                    .background(Capsule().fill(theme.sunken))
            }

            if !plan.title.isEmpty {
                Text(plan.title)
                    .font(OrbynTypography.ui(size: 14, weight: .medium))
                    .foregroundStyle(theme.textSoft)
            }
        }
    }

    private func progressCard(_ plan: SessionPlan) -> some View {
        let total = plan.steps.count
        let completed = plan.steps.filter { $0.completed || $0.status == "completed" }.count
        let fraction = total > 0 ? Double(completed) / Double(total) : 0
        let percent = Int((fraction * 100).rounded())

        return VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .firstTextBaseline) {
                Text("\(completed)/\(total) steps")
                    .font(OrbynTypography.metric(size: 16, weight: .semibold))
                    .foregroundStyle(theme.text)
                Spacer()
                Text("\(percent)%")
                    .font(OrbynTypography.metric(size: 14, weight: .semibold))
                    .foregroundStyle(completed == total && total > 0 ? theme.green.color : theme.textSoft)
            }

            GeometryReader { geo in
                ZStack(alignment: .leading) {
                    RoundedRectangle(cornerRadius: 6, style: .continuous)
                        .fill(theme.sunken)
                    RoundedRectangle(cornerRadius: 6, style: .continuous)
                        .fill(completed == total && total > 0 ? theme.green.color : theme.primary.color)
                        .frame(width: max(0, geo.size.width * fraction))
                        .animation(OrbynMotion.motion(OrbynMotion.base, reduceMotion: reduceMotion), value: fraction)
                }
            }
            .frame(height: 8)
        }
        .padding(14)
        .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(theme.sidebar.color))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(theme.border, lineWidth: 1))
    }

    private func stepsList(_ steps: [SessionPlanStep]) -> some View {
        LazyVStack(spacing: 10) {
            ForEach(Array(steps.enumerated()), id: \.element.id) { index, step in
                stepRow(index: index + 1, step: step)
            }
        }
    }

    private func stepRow(index: Int, step: SessionPlanStep) -> some View {
        let isDone = step.completed || step.status == "completed"
        let isFailed = step.status == "failed"
        let isInProgress = step.status == "in_progress"

        let content = HStack(alignment: .top, spacing: 10) {
            statusIndicator(isDone: isDone, isFailed: isFailed, isInProgress: isInProgress)

            VStack(alignment: .leading, spacing: 6) {
                HStack(alignment: .top, spacing: 6) {
                    Text("\(index).")
                        .font(OrbynTypography.mono(size: 13, weight: .medium))
                        .foregroundStyle(theme.muted)
                    Text(step.title)
                        .font(OrbynTypography.ui(size: 14, weight: .medium))
                        .foregroundStyle(isDone ? theme.textSoft : theme.text)
                        .strikethrough(isDone, color: theme.muted)
                        .fixedSize(horizontal: false, vertical: true)
                }

                if let acceptance = step.acceptance, !acceptance.isEmpty {
                    Text(acceptance)
                        .font(OrbynTypography.ui(size: 12))
                        .foregroundStyle(theme.muted)
                        .fixedSize(horizontal: false, vertical: true)
                }

                HStack(spacing: 8) {
                    if let owner = step.ownerBot, !owner.isEmpty {
                        ownerBotBadge(owner)
                    }
                    if let status = step.status, !status.isEmpty {
                        Text(status.replacingOccurrences(of: "_", with: " ").capitalized)
                            .font(OrbynTypography.mono(size: 11))
                            .foregroundStyle(isFailed ? theme.danger.color : (isInProgress ? theme.blue.color : theme.muted))
                    }
                }
            }
            Spacer(minLength: 0)
        }
        .padding(12)
        .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(theme.sidebar.color))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(theme.border, lineWidth: 1))

        return Group {
            if let owner = step.ownerBot, !owner.isEmpty, let onSelectBot {
                Button {
                    onSelectBot(owner)
                } label: {
                    content
                }
                .buttonStyle(.plain)
            } else {
                content
            }
        }
    }

    private func statusIndicator(isDone: Bool, isFailed: Bool, isInProgress: Bool) -> some View {
        let symbol: String
        let color: Color
        if isDone {
            symbol = "checkmark.circle.fill"
            color = theme.green.color
        } else if isFailed {
            symbol = "xmark.circle.fill"
            color = theme.danger.color
        } else if isInProgress {
            symbol = "circle.inset.filled"
            color = theme.blue.color
        } else {
            symbol = "circle"
            color = theme.faint
        }

        return Image(systemName: symbol)
            .font(.system(size: 16))
            .foregroundStyle(color)
            .padding(.top, 1)
    }

    private func ownerBotBadge(_ owner: String) -> some View {
        let role = resolveRole(owner)
        let palette = theme.botPalette(for: role)
        return HStack(spacing: 5) {
            BotFaceView(role: role, state: .idle, size: 16, showHalo: false)
            Text(owner)
                .font(OrbynTypography.mono(size: 11, weight: .semibold))
                .foregroundStyle(palette.fill.color)
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 3)
        .background(Capsule().fill(palette.halo.color))
    }

    private var emptyPlanCard: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("No Session Plan Attached")
                .font(OrbynTypography.ui(size: 15, weight: .semibold))
                .foregroundStyle(theme.text)
            Text("When Chief of Staff attaches a multi-step plan to this thread, checklist progress will appear here.")
                .font(OrbynTypography.ui(size: 13))
                .foregroundStyle(theme.muted)
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(theme.sidebar.color))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(theme.border, lineWidth: 1))
    }

    private func resolveRole(_ owner: String) -> OrbynBotRole {
        switch owner.lowercased() {
        case "chief_of_staff", "chief", "cos": return .chiefOfStaff
        case "builder", "build": return .builder
        case "designer", "design": return .designer
        case "reviewer", "review": return .reviewer
        case "qa", "tester": return .qa
        case "researcher", "research": return .researcher
        default: return .custom
        }
    }
}
