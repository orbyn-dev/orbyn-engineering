import SwiftUI

/// 1-tap engine governance inbox (`Needs You`) with optimistic in-flight state and error reporting.
public struct NeedsYouView: View {
    public let approvals: [ApprovalItem]
    public let inFlightIds: Set<String>
    public let errorMessage: String?
    public let onDecide: @Sendable (ApprovalItem, Bool, Bool) async -> Void
    public let onRefresh: (@Sendable () async -> Void)?

    @Environment(\.orbynTheme) private var theme

    public init(
        approvals: [ApprovalItem],
        inFlightIds: Set<String> = [],
        errorMessage: String? = nil,
        onDecide: @escaping @Sendable (ApprovalItem, Bool, Bool) async -> Void,
        onRefresh: (@Sendable () async -> Void)? = nil
    ) {
        self.approvals = approvals
        self.inFlightIds = inFlightIds
        self.errorMessage = errorMessage
        self.onDecide = onDecide
        self.onRefresh = onRefresh
    }

    public var body: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 12) {
                headerRow

                if let errorMessage, !errorMessage.isEmpty {
                    errorBanner(errorMessage)
                }

                if approvals.isEmpty {
                    emptyCard
                } else {
                    ForEach(approvals) { item in
                        approvalCard(item)
                    }
                }
            }
            .padding(16)
        }
        .background(theme.background.color)
    }

    private var headerRow: some View {
        HStack {
            VStack(alignment: .leading, spacing: 2) {
                Text("Needs You")
                    .font(OrbynTypography.ui(size: 20, weight: .semibold))
                    .foregroundStyle(theme.text)
                Text("\(approvals.count) pending decision\(approvals.count == 1 ? "" : "s")")
                    .font(OrbynTypography.metric(size: 13, weight: .medium))
                    .foregroundStyle(approvals.isEmpty ? theme.muted : theme.warn.color)
            }
            Spacer()
            if let onRefresh {
                Button {
                    Task { await onRefresh() }
                } label: {
                    Label("Refresh", systemImage: "arrow.clockwise")
                        .font(OrbynTypography.ui(size: 13, weight: .medium))
                        .foregroundStyle(theme.textSoft)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 6)
                        .background(Capsule().fill(theme.sunken))
                }
                .buttonStyle(.plain)
            }
        }
    }

    private func errorBanner(_ message: String) -> some View {
        HStack(spacing: 8) {
            Image(systemName: "exclamationmark.triangle.fill")
                .foregroundStyle(theme.danger.color)
            Text(message)
                .font(OrbynTypography.ui(size: 13))
                .foregroundStyle(theme.danger.color)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 10, style: .continuous).fill(theme.dangerSoft))
        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(theme.dangerBorder, lineWidth: 1))
    }

    private var emptyCard: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("All clear")
                .font(OrbynTypography.ui(size: 15, weight: .semibold))
                .foregroundStyle(theme.text)
            Text("No pending approvals right now. Your crew will surface actions here when your sign-off is needed.")
                .font(OrbynTypography.ui(size: 13))
                .foregroundStyle(theme.muted)
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(theme.sidebar.color))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(theme.border, lineWidth: 1))
    }

    private func approvalCard(_ item: ApprovalItem) -> some View {
        let isBusy = inFlightIds.contains(item.id)
        return VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                Text(item.kind.replacingOccurrences(of: "_", with: " ").uppercased())
                    .font(OrbynTypography.mono(size: 11, weight: .semibold))
                    .foregroundStyle(theme.warn.color)
                    .padding(.horizontal, 8)
                    .padding(.vertical, 3)
                    .background(Capsule().fill(theme.warnSoft))
                    .overlay(Capsule().strokeBorder(theme.warnBorder, lineWidth: 1))

                Spacer()

                if isBusy {
                    ProgressView()
                        .controlSize(.small)
                } else {
                    Text(item.state.capitalized)
                        .font(OrbynTypography.mono(size: 11))
                        .foregroundStyle(theme.muted)
                }
            }

            Text(item.summary)
                .font(OrbynTypography.ui(size: 14, weight: .medium))
                .foregroundStyle(theme.text)
                .fixedSize(horizontal: false, vertical: true)

            HStack(spacing: 8) {
                Text("Thread \(item.threadId)")
                    .font(OrbynTypography.mono(size: 11))
                    .foregroundStyle(theme.muted)
                    .lineLimit(1)
                Text("·")
                    .foregroundStyle(theme.faint)
                Text("Run \(item.runId)")
                    .font(OrbynTypography.mono(size: 11))
                    .foregroundStyle(theme.muted)
                    .lineLimit(1)
            }

            HStack(spacing: 8) {
                decisionButton(
                    title: "Approve",
                    fill: theme.primary.color,
                    foreground: theme.onAccent.color,
                    disabled: isBusy
                ) {
                    await onDecide(item, true, false)
                }

                decisionButton(
                    title: "Always allow",
                    fill: theme.greenSoft,
                    foreground: theme.green.color,
                    border: theme.green.opacity(0.35),
                    disabled: isBusy
                ) {
                    await onDecide(item, true, true)
                }

                decisionButton(
                    title: "Deny",
                    fill: theme.dangerSoft,
                    foreground: theme.danger.color,
                    border: theme.dangerBorder,
                    disabled: isBusy
                ) {
                    await onDecide(item, false, false)
                }
            }
        }
        .padding(14)
        .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(theme.sidebar.color))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(theme.warnBorder, lineWidth: 1))
        .opacity(isBusy ? 0.72 : 1.0)
    }

    private func decisionButton(
        title: String,
        fill: Color,
        foreground: Color,
        border: Color? = nil,
        disabled: Bool,
        action: @escaping @Sendable () async -> Void
    ) -> some View {
        Button {
            Task { await action() }
        } label: {
            Text(title)
                .font(OrbynTypography.ui(size: 13, weight: .semibold))
                .foregroundStyle(foreground)
                .frame(maxWidth: .infinity)
                .frame(minHeight: 38)
                .padding(.horizontal, 10)
                .background(RoundedRectangle(cornerRadius: 8, style: .continuous).fill(fill))
                .overlay {
                    if let border {
                        RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(border, lineWidth: 1)
                    }
                }
        }
        .buttonStyle(.plain)
        .disabled(disabled)
    }
}
