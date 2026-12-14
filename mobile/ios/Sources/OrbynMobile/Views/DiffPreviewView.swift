import SwiftUI

/// Diff summary pills (`+add / -del`) and expandable `JetBrains Mono` patch viewer.
public struct DiffPreviewView: View {
    public let diffSummary: DiffSummary
    @State private var expandedFileIds: Set<String> = []

    @Environment(\.orbynTheme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    public init(diffSummary: DiffSummary) {
        self.diffSummary = diffSummary
    }

    public var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                summaryHeader

                if diffSummary.files.isEmpty {
                    emptyDiffCard
                } else {
                    LazyVStack(spacing: 10) {
                        ForEach(diffSummary.files) { file in
                            fileDiffCard(file)
                        }
                    }
                }
            }
            .padding(16)
        }
        .background(theme.background.color)
    }

    private var summaryHeader: some View {
        HStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                Text("Diff Preview")
                    .font(OrbynTypography.ui(size: 20, weight: .semibold))
                    .foregroundStyle(theme.text)
                Text("\(diffSummary.files.count) changed file\(diffSummary.files.count == 1 ? "" : "s")")
                    .font(OrbynTypography.metric(size: 13, weight: .medium))
                    .foregroundStyle(theme.muted)
            }

            Spacer()

            HStack(spacing: 6) {
                statPill("+\(diffSummary.totalAdditions)", color: theme.green.color, fill: theme.greenSoft)
                statPill("-\(diffSummary.totalDeletions)", color: theme.danger.color, fill: theme.dangerSoft)
            }
        }
    }

    private func statPill(_ text: String, color: Color, fill: Color) -> some View {
        Text(text)
            .font(OrbynTypography.mono(size: 12, weight: .semibold))
            .foregroundStyle(color)
            .padding(.horizontal, 9)
            .padding(.vertical, 4)
            .background(Capsule().fill(fill))
    }

    private var emptyDiffCard: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("Clean Working Tree")
                .font(OrbynTypography.ui(size: 15, weight: .semibold))
                .foregroundStyle(theme.text)
            Text("No modified, added, or deleted files in this thread scope.")
                .font(OrbynTypography.ui(size: 13))
                .foregroundStyle(theme.muted)
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(theme.sidebar.color))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(theme.border, lineWidth: 1))
    }

    private func fileDiffCard(_ file: FileDiff) -> some View {
        let isExpanded = expandedFileIds.contains(file.id)
        return VStack(alignment: .leading, spacing: 0) {
            Button {
                withAnimation(OrbynMotion.motion(OrbynMotion.fast, reduceMotion: reduceMotion)) {
                    if isExpanded {
                        expandedFileIds.remove(file.id)
                    } else {
                        expandedFileIds.insert(file.id)
                    }
                }
            } label: {
                HStack(spacing: 8) {
                    statusBadge(file.status)

                    Text(file.path)
                        .font(OrbynTypography.mono(size: 12, weight: .medium))
                        .foregroundStyle(theme.text)
                        .lineLimit(1)
                        .truncationMode(.middle)

                    Spacer()

                    HStack(spacing: 4) {
                        Text("+\(file.additions)")
                            .foregroundStyle(theme.green.color)
                        Text("-\(file.deletions)")
                            .foregroundStyle(theme.danger.color)
                    }
                    .font(OrbynTypography.mono(size: 11, weight: .semibold))

                    Image(systemName: isExpanded ? "chevron.up" : "chevron.down")
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(theme.muted)
                }
                .padding(12)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)

            if isExpanded {
                Divider().overlay(theme.border)
                patchViewer(file.patch)
            }
        }
        .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(theme.sidebar.color))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(theme.border, lineWidth: 1))
    }

    private func statusBadge(_ status: String) -> some View {
        let lower = status.lowercased()
        let (label, color, bg): (String, Color, Color) = switch lower {
        case "added", "a": ("A", theme.green.color, theme.greenSoft)
        case "deleted", "d": ("D", theme.danger.color, theme.dangerSoft)
        case "renamed", "r": ("R", theme.botResearcher.fill.color, theme.botResearcher.halo.color)
        default: ("M", theme.blue.color, theme.blueSoft)
        }
        return Text(label)
            .font(OrbynTypography.mono(size: 10, weight: .bold))
            .foregroundStyle(color)
            .frame(width: 20, height: 20)
            .background(RoundedRectangle(cornerRadius: 5, style: .continuous).fill(bg))
    }

    private func patchViewer(_ patch: String) -> some View {
        let lines = patch.split(separator: "\n", omittingEmptySubsequences: false).map(String.init)
        return ScrollView(.horizontal, showsIndicators: true) {
            VStack(alignment: .leading, spacing: 1) {
                ForEach(Array(lines.enumerated()), id: \.offset) { _, line in
                    patchLine(line)
                }
            }
            .padding(10)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .background(theme.background.color)
    }

    private func patchLine(_ line: String) -> some View {
        let textColor: Color
        let bgColor: Color
        if line.hasPrefix("+") && !line.hasPrefix("+++") {
            textColor = theme.green.color
            bgColor = theme.greenSoft
        } else if line.hasPrefix("-") && !line.hasPrefix("---") {
            textColor = theme.danger.color
            bgColor = theme.dangerSoft
        } else if line.hasPrefix("@@") {
            textColor = theme.blue.color
            bgColor = theme.blueSoft
        } else {
            textColor = theme.textSoft
            bgColor = .clear
        }

        return Text(line.isEmpty ? " " : line)
            .font(OrbynTypography.mono(size: 11.5))
            .foregroundStyle(textColor)
            .padding(.horizontal, 6)
            .padding(.vertical, 1)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(bgColor)
    }
}
