import CoreText
import Foundation
import SwiftUI

/// Appearance presets matching `native-tokens.json`.
public enum OrbynAppearance: String, CaseIterable, Codable, Sendable, Equatable, Hashable, Identifiable {
    case light
    case dark
    case dim

    public var id: String { rawValue }

    public var label: String {
        switch self {
        case .light: return "Light"
        case .dark: return "Dark"
        case .dim: return "Dim"
        }
    }

    public var colorScheme: ColorScheme {
        switch self {
        case .light: return .light
        case .dark, .dim: return .dark
        }
    }

    public var tokens: OrbynThemeTokens {
        switch self {
        case .light: return .light
        case .dark: return .dark
        case .dim: return .dim
        }
    }
}

/// Exact sRGB color token preserving its canonical hex or rgba representation.
public struct OrbynColorToken: Sendable, Equatable, Hashable {
    public let hex: String
    public let red: Double
    public let green: Double
    public let blue: Double
    public let alpha: Double

    public init(hex: String, alpha: Double = 1.0) {
        self.hex = hex.uppercased()
        let cleaned = hex.trimmingCharacters(in: CharacterSet(charactersIn: "#"))
        let value = UInt32(cleaned, radix: 16) ?? 0
        self.red = Double((value >> 16) & 0xFF) / 255.0
        self.green = Double((value >> 8) & 0xFF) / 255.0
        self.blue = Double(value & 0xFF) / 255.0
        self.alpha = alpha
    }

    public init(r: Int, g: Int, b: Int, a: Double) {
        self.red = Double(r) / 255.0
        self.green = Double(g) / 255.0
        self.blue = Double(b) / 255.0
        self.alpha = a
        self.hex = String(format: "#%02X%02X%02X", r, g, b)
    }

    public init(red: Double, green: Double, blue: Double, alpha: Double, hex: String) {
        self.hex = hex.uppercased()
        self.red = red
        self.green = green
        self.blue = blue
        self.alpha = alpha
    }

    public var color: Color {
        Color(.sRGB, red: red, green: green, blue: blue, opacity: alpha)
    }

    public func opacity(_ multiplier: Double) -> Color {
        Color(.sRGB, red: red, green: green, blue: blue, opacity: alpha * multiplier)
    }
}

public struct OrbynBotRolePalette: Sendable, Equatable {
    public let fill: OrbynColorToken
    public let halo: OrbynColorToken
    public let eye: OrbynColorToken
}

public struct OrbynBotStatePalette: Sendable, Equatable {
    public let ring: OrbynColorToken
    public let accent: OrbynColorToken
}

public struct OrbynBotStateSpec: Sendable, Equatable {
    public let label: String
    public let animation: String
    public let durationMs: Int

    public var durationSeconds: Double {
        Double(durationMs) / 1000.0
    }

    public static func forState(_ state: OrbynBotState) -> OrbynBotStateSpec {
        switch state {
        case .idle:
            return OrbynBotStateSpec(label: "Idle", animation: "blink-breathe", durationMs: 4500)
        case .thinking:
            return OrbynBotStateSpec(label: "Thinking", animation: "orbital-glance", durationMs: 3200)
        case .coding:
            return OrbynBotStateSpec(label: "Coding", animation: "rhythmic-pulse", durationMs: 2000)
        case .reviewing:
            return OrbynBotStateSpec(label: "Reviewing", animation: "scan-sweep", durationMs: 2400)
        case .waiting:
            return OrbynBotStateSpec(label: "Waiting", animation: "amber-breathe", durationMs: 2600)
        case .done:
            return OrbynBotStateSpec(label: "Done", animation: "spring-settle", durationMs: 900)
        case .failed:
            return OrbynBotStateSpec(label: "Failed", animation: "calm-alert", durationMs: 1800)
        }
    }
}

/// Full token palette aligned to `native-tokens.json`.
public struct OrbynThemeTokens: Sendable, Equatable {
    public let appearance: OrbynAppearance
    // Surfaces
    public let bg: OrbynColorToken
    public let main: OrbynColorToken
    public let raise: OrbynColorToken
    public let popover: OrbynColorToken
    public let sel: OrbynColorToken
    public let hover: OrbynColorToken
    // Borders
    public let line: OrbynColorToken
    public let line2: OrbynColorToken
    // Text
    public let t1: OrbynColorToken
    public let t2: OrbynColorToken
    public let t3: OrbynColorToken
    public let t4: OrbynColorToken
    // Button
    public let btn: OrbynColorToken
    public let btnt: OrbynColorToken
    // Semantic
    public let accent: OrbynColorToken
    public let accentBg: OrbynColorToken
    public let accentBorder: OrbynColorToken
    public let green: OrbynColorToken
    public let greenBg: OrbynColorToken
    public let greenBorder: OrbynColorToken
    public let amber: OrbynColorToken
    public let amberBg: OrbynColorToken
    public let amberBorder: OrbynColorToken
    public let red: OrbynColorToken
    public let redBg: OrbynColorToken
    public let redBorder: OrbynColorToken
    public let purple: OrbynColorToken
    public let purpleBg: OrbynColorToken
    // Roles
    public let botChief: OrbynBotRolePalette
    public let botBuilder: OrbynBotRolePalette
    public let botDesigner: OrbynBotRolePalette
    public let botReviewer: OrbynBotRolePalette
    public let botQA: OrbynBotRolePalette
    public let botResearcher: OrbynBotRolePalette

    // Ergonomic aliases used across views
    public var background: OrbynColorToken { main }
    public var surface: OrbynColorToken { main }
    public var sidebar: OrbynColorToken { bg }
    public var sunken: Color { raise.color }
    public var border: Color { line.color }
    public var borderStrong: Color { line2.color }
    public var text: Color { t1.color }
    public var textSoft: Color { t2.color }
    public var muted: Color { t3.color }
    public var faint: Color { t4.color }
    public var primary: OrbynColorToken { btn }
    public var onAccent: OrbynColorToken { btnt }
    public var warn: OrbynColorToken { amber }
    public var warnSoft: Color { amberBg.color }
    public var warnBorder: Color { amberBorder.color }
    public var danger: OrbynColorToken { red }
    public var dangerSoft: Color { redBg.color }
    public var dangerBorder: Color { redBorder.color }
    public var greenSoft: Color { greenBg.color }
    public var blue: OrbynColorToken { accent }
    public var blueSoft: Color { accentBg.color }

    public func botPalette(for role: OrbynBotRole) -> OrbynBotRolePalette {
        switch role {
        case .chiefOfStaff: return botChief
        case .builder: return botBuilder
        case .designer: return botDesigner
        case .reviewer: return botReviewer
        case .qa: return botQA
        case .researcher: return botResearcher
        case .custom:
            return OrbynBotRolePalette(
                fill: primary,
                halo: OrbynColorToken(red: primary.red, green: primary.green, blue: primary.blue, alpha: 0.14, hex: primary.hex),
                eye: onAccent
            )
        }
    }

    public func botStatePalette(for state: OrbynBotState) -> OrbynBotStatePalette {
        switch state {
        case .idle:
            return OrbynBotStatePalette(ring: botChief.fill, accent: botChief.fill)
        case .thinking:
            return OrbynBotStatePalette(ring: botResearcher.fill, accent: purple)
        case .coding:
            return OrbynBotStatePalette(ring: botBuilder.fill, accent: accent)
        case .reviewing:
            return OrbynBotStatePalette(ring: botReviewer.fill, accent: green)
        case .waiting:
            return OrbynBotStatePalette(ring: amberBorder, accent: amber)
        case .done:
            return OrbynBotStatePalette(ring: greenBorder, accent: green)
        case .failed:
            return OrbynBotStatePalette(ring: redBorder, accent: red)
        }
    }
}

/// Layout constants matching `native-tokens.json`.
public enum OrbynLayout {
    public static let radii: [CGFloat] = [4, 6, 8, 10, 12, 14, 999]
    public static let spacingBase: CGFloat = 4
    public static let spacingXS: CGFloat = 4
    public static let spacingSM: CGFloat = 8
    public static let spacingMD: CGFloat = 12
    public static let spacingLG: CGFloat = 16
    public static let spacingXL: CGFloat = 24
    public static let spacingXXL: CGFloat = 32
    public static let sidebarWidth: CGFloat = 244
    public static let inspectorWidth: CGFloat = 380
    public static let trayWidth: CGFloat = 336
    public static let mobileMaxWidth: CGFloat = 430
}

/// Typography helpers using Geist (UI) and JetBrains Mono (code/diff/metrics) with system fallback.
public enum OrbynTypography {
    public static func ui(size: CGFloat, weight: Font.Weight = .regular) -> Font {
        if hasFontFamily("Geist") {
            return .custom("Geist", size: size).weight(weight)
        }
        return .system(size: size, weight: weight, design: .default)
    }

    public static func mono(size: CGFloat, weight: Font.Weight = .regular, tabularDigits: Bool = true) -> Font {
        let base: Font
        if hasFontFamily("JetBrains Mono") {
            base = .custom("JetBrains Mono", size: size).weight(weight)
        } else {
            base = .system(size: size, weight: weight, design: .monospaced)
        }
        return tabularDigits ? base.monospacedDigit() : base
    }

    public static func metric(size: CGFloat, weight: Font.Weight = .semibold) -> Font {
        ui(size: size, weight: weight).monospacedDigit()
    }

    private static func hasFontFamily(_ family: String) -> Bool {
        guard let names = CTFontManagerCopyAvailableFontFamilyNames() as? [String] else {
            return false
        }
        return names.contains(family)
    }
}

public struct OrbynSpringSpec: Sendable, Equatable {
    public let stiffness: Double
    public let damping: Double
    public let mass: Double

    public var animation: Animation {
        .interpolatingSpring(mass: mass, stiffness: stiffness, damping: damping)
    }
}

/// Spring motion curves & reduce-motion contract matching `native-tokens.json`.
public enum OrbynMotion {
    public static let fpsTarget = 120
    public static let snappySpec = OrbynSpringSpec(stiffness: 480, damping: 34, mass: 1)
    public static let drawerSpec = OrbynSpringSpec(stiffness: 360, damping: 32, mass: 1)
    public static let handoffSpec = OrbynSpringSpec(stiffness: 280, damping: 24, mass: 1)

    public static let snappy = snappySpec.animation
    public static let drawer = drawerSpec.animation
    public static let handoff = handoffSpec.animation
    public static let fast = snappy
    public static let base = drawer
    public static let slow = drawer
    public static let botPulse = Animation.easeInOut(duration: 2.25)

    public static let reduceMotionDurationMs = 120
    public static let reduceMotionFade = Animation.linear(duration: Double(reduceMotionDurationMs) / 1000.0)

    public static func motion(
        _ animation: Animation,
        reduceMotion: Bool,
        opacityOnlyFade: Bool = false
    ) -> Animation? {
        if reduceMotion {
            return opacityOnlyFade ? reduceMotionFade : nil
        }
        return animation
    }
}

private struct OrbynThemeEnvironmentKey: EnvironmentKey {
    static let defaultValue: OrbynThemeTokens = .light
}

public extension EnvironmentValues {
    var orbynTheme: OrbynThemeTokens {
        get { self[OrbynThemeEnvironmentKey.self] }
        set { self[OrbynThemeEnvironmentKey.self] = newValue }
    }
}
