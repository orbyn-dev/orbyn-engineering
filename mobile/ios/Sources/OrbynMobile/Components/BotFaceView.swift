import SwiftUI

/// 64x64 normalized vector silhouette matching `BotFace.tsx`.
public struct BotHeadVectorShape: Shape {
    public let shape: OrbynBotShape

    public init(shape: OrbynBotShape) {
        self.shape = shape
    }

    public func path(in rect: CGRect) -> Path {
        let sx = rect.width / 64.0
        let sy = rect.height / 64.0
        func pt(_ x: CGFloat, _ y: CGFloat) -> CGPoint {
            CGPoint(x: rect.minX + x * sx, y: rect.minY + y * sy)
        }

        var path = Path()
        switch shape {
        case .diamond:
            path.move(to: pt(26.8, 17.7))
            path.addCurve(to: pt(37.2, 17.7), control1: pt(30, 14.5), control2: pt(34, 14.5))
            path.addLine(to: pt(49.8, 30.3))
            path.addCurve(to: pt(49.8, 40.7), control1: pt(53, 33.5), control2: pt(53, 37.5))
            path.addLine(to: pt(37.2, 53.3))
            path.addCurve(to: pt(26.8, 53.3), control1: pt(34, 56.5), control2: pt(30, 56.5))
            path.addLine(to: pt(14.2, 40.7))
            path.addCurve(to: pt(14.2, 30.3), control1: pt(11, 37.5), control2: pt(11, 33.5))
            path.closeSubpath()
            // Crown circle (cx=32, cy=9.5, r=2.8)
            let crownRect = CGRect(x: rect.minX + 29.2 * sx, y: rect.minY + 6.7 * sy, width: 5.6 * sx, height: 5.6 * sy)
            path.addEllipse(in: crownRect)

        case .block:
            path.move(to: pt(21, 14))
            path.addLine(to: pt(28, 14))
            path.addLine(to: pt(30, 16.5))
            path.addLine(to: pt(34, 16.5))
            path.addLine(to: pt(36, 14))
            path.addLine(to: pt(43, 14))
            path.addLine(to: pt(51, 22))
            path.addLine(to: pt(51, 42))
            path.addLine(to: pt(43, 50))
            path.addLine(to: pt(21, 50))
            path.addLine(to: pt(13, 42))
            path.addLine(to: pt(13, 22))
            path.closeSubpath()

        case .squircle:
            path.move(to: pt(32, 13))
            path.addCurve(to: pt(51, 32), control1: pt(44.5, 13), control2: pt(51, 19.5))
            path.addCurve(to: pt(32, 51), control1: pt(51, 44.5), control2: pt(44.5, 51))
            path.addCurve(to: pt(13, 32), control1: pt(19.5, 51), control2: pt(13, 44.5))
            path.addCurve(to: pt(32, 13), control1: pt(13, 19.5), control2: pt(19.5, 13))
            path.closeSubpath()

        case .shield:
            path.move(to: pt(14, 21))
            path.addCurve(to: pt(22, 13), control1: pt(14, 16.6), control2: pt(17.6, 13))
            path.addLine(to: pt(42, 13))
            path.addCurve(to: pt(50, 21), control1: pt(46.4, 13), control2: pt(50, 16.6))
            path.addLine(to: pt(50, 32.5))
            path.addCurve(to: pt(32, 53), control1: pt(50, 43.2), control2: pt(41.6, 49.8))
            path.addCurve(to: pt(14, 32.5), control1: pt(22.4, 49.8), control2: pt(14, 43.2))
            path.closeSubpath()

        case .hex:
            path.move(to: pt(29.4, 14.3))
            path.addCurve(to: pt(34.6, 14.3), control1: pt(31, 13.4), control2: pt(33, 13.4))
            path.addLine(to: pt(46.9, 21.4))
            path.addCurve(to: pt(49.5, 25.9), control1: pt(48.5, 22.3), control2: pt(49.5, 24))
            path.addLine(to: pt(49.5, 38.1))
            path.addCurve(to: pt(46.9, 42.6), control1: pt(49.5, 40), control2: pt(48.5, 41.7))
            path.addLine(to: pt(34.6, 49.7))
            path.addCurve(to: pt(29.4, 49.7), control1: pt(33, 50.6), control2: pt(31, 50.6))
            path.addLine(to: pt(17.1, 42.6))
            path.addCurve(to: pt(14.5, 38.1), control1: pt(15.5, 41.7), control2: pt(14.5, 40))
            path.addLine(to: pt(14.5, 25.9))
            path.addCurve(to: pt(17.1, 21.4), control1: pt(14.5, 24), control2: pt(15.5, 22.3))
            path.closeSubpath()

        case .cloud:
            path.move(to: pt(32, 13))
            path.addCurve(to: pt(43.4, 20.6), control1: pt(39.2, 13), control2: pt(42.6, 16.4))
            path.addCurve(to: pt(51, 32), control1: pt(47.6, 21.4), control2: pt(51, 24.8))
            path.addCurve(to: pt(43.4, 43.4), control1: pt(51, 39.2), control2: pt(47.6, 42.6))
            path.addCurve(to: pt(32, 51), control1: pt(42.6, 47.6), control2: pt(39.2, 51))
            path.addCurve(to: pt(20.6, 43.4), control1: pt(24.8, 51), control2: pt(21.4, 47.6))
            path.addCurve(to: pt(13, 32), control1: pt(16.4, 42.6), control2: pt(13, 39.2))
            path.addCurve(to: pt(20.6, 20.6), control1: pt(13, 24.8), control2: pt(16.4, 21.4))
            path.addCurve(to: pt(32, 13), control1: pt(21.4, 16.4), control2: pt(24.8, 13))
            path.closeSubpath()
        }
        return path
    }
}

/// Geometric Orbyn Bot Face avatar rendering all 6 silhouettes and 7 activity states.
public struct BotFaceView: View {
    public let role: OrbynBotRole
    public let state: OrbynBotState
    public let size: CGFloat
    public let shapeOverride: OrbynBotShape?
    public let showHalo: Bool

    @Environment(\.orbynTheme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    @State private var pulse = false
    @State private var blink = false
    @State private var orbitRotation: Double = 0
    @State private var scanOffset: CGFloat = -0.35

    public init(
        role: OrbynBotRole,
        state: OrbynBotState = .idle,
        size: CGFloat = 40,
        shape: OrbynBotShape? = nil,
        showHalo: Bool = true
    ) {
        self.role = role
        self.state = state
        self.size = size
        self.shapeOverride = shape
        self.showHalo = showHalo
    }

    private var resolvedShape: OrbynBotShape {
        shapeOverride ?? role.shape
    }

    private var palette: OrbynBotRolePalette {
        theme.botPalette(for: role)
    }

    private var statePalette: OrbynBotStatePalette {
        theme.botStatePalette(for: state)
    }

    private var stateSpec: OrbynBotStateSpec {
        OrbynBotStateSpec.forState(state)
    }

    private var outerSize: CGFloat {
        showHalo ? size * 1.32 : size
    }

    public var body: some View {
        ZStack {
            if showHalo {
                haloLayer
            }

            ZStack {
                BotHeadVectorShape(shape: resolvedShape)
                    .fill(palette.fill.color)
                    .frame(width: size, height: size)

                if state == .reviewing && !reduceMotion {
                    scanOverlay
                }

                eyesLayer
            }
            .scaleEffect(headScale)
            .offset(y: state == .coding && pulse && !reduceMotion ? -size * 0.03 : 0)

            stateBadge
        }
        .frame(width: outerSize, height: outerSize)
        .opacity(reduceMotion && pulse ? 0.88 : 1.0)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(role.roleLabel), \(stateSpec.label)")
        .task(id: "\(state.rawValue)-\(reduceMotion)") {
            await runStateAnimation()
        }
    }

    @ViewBuilder
    private var haloLayer: some View {
        let haloFill: Color = switch state {
        case .waiting: theme.warnSoft
        case .failed: theme.dangerSoft
        case .done: theme.greenSoft
        default: palette.halo.color
        }
        let strokeWidth = max(1.2, size * 0.04)
        Circle()
            .fill(haloFill)
            .overlay {
                switch state {
                case .waiting, .done, .failed:
                    Circle().strokeBorder(statePalette.ring.color, lineWidth: strokeWidth)
                case .thinking:
                    Circle()
                        .trim(from: 0.08, to: 0.36)
                        .stroke(
                            statePalette.accent.opacity(0.85),
                            style: StrokeStyle(lineWidth: max(1.5, size * 0.045), lineCap: .round)
                        )
                        .rotationEffect(.degrees(reduceMotion ? 0 : orbitRotation))
                case .coding, .reviewing:
                    Circle().strokeBorder(statePalette.ring.opacity(0.45), lineWidth: max(1.0, size * 0.03))
                case .idle:
                    EmptyView()
                }
            }
            .scaleEffect(state == .coding && pulse && !reduceMotion ? 1.07 : 1.0)
    }

    private var scanOverlay: some View {
        BotHeadVectorShape(shape: resolvedShape)
            .fill(Color.clear)
            .overlay {
                Rectangle()
                    .fill(
                        LinearGradient(
                            colors: [.clear, Color.white.opacity(0.32), .clear],
                            startPoint: .top,
                            endPoint: .bottom
                        )
                    )
                    .frame(height: size * 0.22)
                    .offset(y: scanOffset * size)
            }
            .clipShape(BotHeadVectorShape(shape: resolvedShape))
            .frame(width: size, height: size)
    }

    private var eyesLayer: some View {
        let specs = EyeSpecs.forShape(resolvedShape)
        let scale = size / 64.0
        let eyeFill = palette.eye.color
        return ZStack {
            if state == .failed {
                crossEye(specs.left, crossR: specs.crossR, scale: scale, color: eyeFill)
                crossEye(specs.right, crossR: specs.crossR, scale: scale, color: eyeFill)
            } else {
                capsuleEye(specs.left, pad: state == .waiting ? specs.waitPad : .zero, scale: scale, color: eyeFill)
                capsuleEye(specs.right, pad: state == .waiting ? specs.waitPad : .zero, scale: scale, color: eyeFill)
            }
        }
        .frame(width: size, height: size)
    }

    private func capsuleEye(_ rect: CGRect, pad: CGSize, scale: CGFloat, color: Color) -> some View {
        let w = (rect.width + pad.width) * scale
        let h = (rect.height + pad.height) * scale
        let cx = (rect.midX) * scale
        let cy = (rect.midY) * scale
        return Capsule()
            .fill(color)
            .frame(width: w, height: h)
            .scaleEffect(y: blink ? 0.14 : 1.0)
            .position(x: cx, y: cy)
    }

    private func crossEye(_ rect: CGRect, crossR: CGFloat, scale: CGFloat, color: Color) -> some View {
        let r = crossR * scale
        return Path { p in
            let cx = rect.midX * scale
            let cy = rect.midY * scale
            p.move(to: CGPoint(x: cx - r, y: cy - r))
            p.addLine(to: CGPoint(x: cx + r, y: cy + r))
            p.move(to: CGPoint(x: cx + r, y: cy - r))
            p.addLine(to: CGPoint(x: cx - r, y: cy + r))
        }
        .stroke(color, style: StrokeStyle(lineWidth: max(1.5, 2.4 * scale), lineCap: .round))
    }

    @ViewBuilder
    private var stateBadge: some View {
        if state == .done || state == .failed {
            let badgeSize = max(12, size * 0.34)
            let bg = statePalette.accent.color
            let symbol = state == .done ? "checkmark" : "exclamationmark"
            Image(systemName: symbol)
                .font(.system(size: badgeSize * 0.56, weight: .bold))
                .foregroundStyle(Color.white)
                .frame(width: badgeSize, height: badgeSize)
                .background(Circle().fill(bg))
                .overlay(Circle().strokeBorder(theme.background.color, lineWidth: 1.5))
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottomTrailing)
        }
    }

    private var headScale: CGFloat {
        guard !reduceMotion else { return 1.0 }
        switch state {
        case .idle: return pulse ? 1.02 : 1.0
        case .coding: return pulse ? 1.04 : 0.98
        default: return 1.0
        }
    }

    @MainActor
    private func runStateAnimation() async {
        pulse = false
        blink = false
        orbitRotation = 0
        scanOffset = -0.35

        if reduceMotion {
            withAnimation(OrbynMotion.reduceMotionFade) {
                pulse = state != .idle
            }
            return
        }

        let duration = stateSpec.durationSeconds
        switch state {
        case .idle:
            withAnimation(.easeInOut(duration: duration / 2.0).repeatForever(autoreverses: true)) {
                pulse = true
            }
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(duration))
                guard !Task.isCancelled else { break }
                withAnimation(.easeInOut(duration: 0.1)) { blink = true }
                try? await Task.sleep(for: .milliseconds(130))
                withAnimation(.easeInOut(duration: 0.12)) { blink = false }
            }
        case .thinking:
            withAnimation(.linear(duration: duration).repeatForever(autoreverses: false)) {
                orbitRotation = 360
            }
        case .coding:
            withAnimation(.easeInOut(duration: duration / 2.0).repeatForever(autoreverses: true)) {
                pulse = true
            }
        case .reviewing:
            withAnimation(.easeInOut(duration: duration / 2.0).repeatForever(autoreverses: true)) {
                scanOffset = 0.35
            }
        case .waiting:
            withAnimation(.easeInOut(duration: duration / 2.0).repeatForever(autoreverses: true)) {
                pulse = true
            }
        case .done:
            withAnimation(OrbynMotion.snappy) {
                pulse = true
            }
        case .failed:
            withAnimation(.easeInOut(duration: duration / 2.0).repeatForever(autoreverses: true)) {
                pulse = true
            }
        }
    }
}

private struct EyeSpecs {
    let left: CGRect
    let right: CGRect
    let waitPad: CGSize
    let crossR: CGFloat

    static func forShape(_ shape: OrbynBotShape) -> EyeSpecs {
        switch shape {
        case .diamond:
            return EyeSpecs(left: CGRect(x: 24.2, y: 30.5, width: 4.4, height: 10), right: CGRect(x: 35.4, y: 30.5, width: 4.4, height: 10), waitPad: CGSize(width: 1.2, height: 0.8), crossR: 3)
        case .block:
            return EyeSpecs(left: CGRect(x: 23, y: 27.5, width: 4.8, height: 9.2), right: CGRect(x: 36.2, y: 27.5, width: 4.8, height: 9.2), waitPad: CGSize(width: 1.2, height: 0.8), crossR: 3)
        case .squircle:
            return EyeSpecs(left: CGRect(x: 23.6, y: 27.2, width: 4.6, height: 9.4), right: CGRect(x: 35.8, y: 27.2, width: 4.6, height: 9.4), waitPad: CGSize(width: 1.2, height: 0.8), crossR: 3)
        case .shield:
            return EyeSpecs(left: CGRect(x: 24.2, y: 26.5, width: 4.2, height: 7.5), right: CGRect(x: 35.6, y: 26.5, width: 4.2, height: 7.5), waitPad: CGSize(width: 1.0, height: 0.8), crossR: 2.6)
        case .hex:
            return EyeSpecs(left: CGRect(x: 23.8, y: 27.4, width: 4.5, height: 9.2), right: CGRect(x: 35.7, y: 27.4, width: 4.5, height: 9.2), waitPad: CGSize(width: 1.2, height: 0.8), crossR: 3)
        case .cloud:
            return EyeSpecs(left: CGRect(x: 23.8, y: 27.2, width: 4.5, height: 9.6), right: CGRect(x: 35.7, y: 28.6, width: 4.5, height: 7.6), waitPad: CGSize(width: 1.2, height: 0.8), crossR: 3)
        }
    }
}
