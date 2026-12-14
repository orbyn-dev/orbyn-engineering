import CoreText
import Foundation
import SwiftUI

/// Appearance presets matching Orbyn web (`tokens.css`).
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

/// Exact sRGB color token preserving its canonical hex representation.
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

/// Full color token palette for a given `OrbynAppearance`.
public struct OrbynThemeTokens: Sendable, Equatable {
    public let appearance: OrbynAppearance
    public let background: OrbynColorToken
    public let surface: OrbynColorToken
    public let sidebar: OrbynColorToken
    public let sunken: Color
    public let border: Color
    public let borderStrong: Color
    public let text: Color
    public let textSoft: Color
    public let muted: Color
    public let faint: Color
    public let primary: OrbynColorToken
    public let onAccent: OrbynColorToken
    public let warn: OrbynColorToken
    public let warnSoft: Color
    public let warnBorder: Color
    public let danger: OrbynColorToken
    public let dangerSoft: Color
    public let dangerBorder: Color
    public let onDanger: OrbynColorToken
    public let green: OrbynColorToken
    public let greenSoft: Color
    public let blue: OrbynColorToken
    public let blueSoft: Color

    public let botChief: OrbynBotRolePalette
    public let botBuilder: OrbynBotRolePalette
    public let botDesigner: OrbynBotRolePalette
    public let botReviewer: OrbynBotRolePalette
    public let botQA: OrbynBotRolePalette
    public let botResearcher: OrbynBotRolePalette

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

    public static let light = OrbynThemeTokens(
        appearance: .light,
        background: OrbynColorToken(hex: "#FFFFFF"),
        surface: OrbynColorToken(hex: "#FFFFFF"),
        sidebar: OrbynColorToken(hex: "#F6F6F6"),
        sunken: Color.black.opacity(0.035),
        border: Color.black.opacity(0.07),
        borderStrong: Color.black.opacity(0.12),
        text: Color.black.opacity(0.92),
        textSoft: Color.black.opacity(0.74),
        muted: Color.black.opacity(0.60),
        faint: Color.black.opacity(0.44),
        primary: OrbynColorToken(hex: "#111111"),
        onAccent: OrbynColorToken(hex: "#FFFFFF"),
        warn: OrbynColorToken(hex: "#C2710A"),
        warnSoft: OrbynColorToken(hex: "#F59E0B", alpha: 0.07).color,
        warnBorder: OrbynColorToken(hex: "#D97706", alpha: 0.32).color,
        danger: OrbynColorToken(hex: "#C22020"),
        dangerSoft: OrbynColorToken(hex: "#EF4444", alpha: 0.07).color,
        dangerBorder: OrbynColorToken(hex: "#DC2626", alpha: 0.25).color,
        onDanger: OrbynColorToken(hex: "#FFFFFF"),
        green: OrbynColorToken(hex: "#046C4E"),
        greenSoft: OrbynColorToken(hex: "#10B981", alpha: 0.09).color,
        blue: OrbynColorToken(hex: "#1D4ED8"),
        blueSoft: OrbynColorToken(hex: "#3B82F6", alpha: 0.09).color,
        botChief: OrbynBotRolePalette(
            fill: OrbynColorToken(hex: "#F59E0B"),
            halo: OrbynColorToken(hex: "#F59E0B", alpha: 0.15),
            eye: OrbynColorToken(hex: "#1C1406")
        ),
        botBuilder: OrbynBotRolePalette(
            fill: OrbynColorToken(hex: "#2563EB"),
            halo: OrbynColorToken(hex: "#2563EB", alpha: 0.14),
            eye: OrbynColorToken(hex: "#FFFFFF")
        ),
        botDesigner: OrbynBotRolePalette(
            fill: OrbynColorToken(hex: "#DB2777"),
            halo: OrbynColorToken(hex: "#DB2777", alpha: 0.14),
            eye: OrbynColorToken(hex: "#FFFFFF")
        ),
        botReviewer: OrbynBotRolePalette(
            fill: OrbynColorToken(hex: "#059669"),
            halo: OrbynColorToken(hex: "#059669", alpha: 0.14),
            eye: OrbynColorToken(hex: "#FFFFFF")
        ),
        botQA: OrbynBotRolePalette(
            fill: OrbynColorToken(hex: "#0891B2"),
            halo: OrbynColorToken(hex: "#0891B2", alpha: 0.14),
            eye: OrbynColorToken(hex: "#FFFFFF")
        ),
        botResearcher: OrbynBotRolePalette(
            fill: OrbynColorToken(hex: "#7C3AED"),
            halo: OrbynColorToken(hex: "#7C3AED", alpha: 0.14),
            eye: OrbynColorToken(hex: "#FFFFFF")
        )
    )

    public static let dark = OrbynThemeTokens(
        appearance: .dark,
        background: OrbynColorToken(hex: "#0A0A0A"),
        surface: OrbynColorToken(hex: "#0A0A0A"),
        sidebar: OrbynColorToken(hex: "#000000"),
        sunken: Color.white.opacity(0.05),
        border: Color.white.opacity(0.075),
        borderStrong: Color.white.opacity(0.14),
        text: Color.white.opacity(0.94),
        textSoft: Color.white.opacity(0.74),
        muted: Color.white.opacity(0.58),
        faint: Color.white.opacity(0.42),
        primary: OrbynColorToken(hex: "#FFFFFF"),
        onAccent: OrbynColorToken(hex: "#000000"),
        warn: OrbynColorToken(hex: "#FBBF24"),
        warnSoft: OrbynColorToken(hex: "#F59E0B", alpha: 0.08).color,
        warnBorder: OrbynColorToken(hex: "#FBBF24", alpha: 0.30).color,
        danger: OrbynColorToken(hex: "#F05252"),
        dangerSoft: OrbynColorToken(hex: "#EF4444", alpha: 0.10).color,
        dangerBorder: OrbynColorToken(hex: "#EF4444", alpha: 0.32).color,
        onDanger: OrbynColorToken(hex: "#FFFFFF"),
        green: OrbynColorToken(hex: "#34D399"),
        greenSoft: OrbynColorToken(hex: "#10B981", alpha: 0.12).color,
        blue: OrbynColorToken(hex: "#60A5FA"),
        blueSoft: OrbynColorToken(hex: "#3B82F6", alpha: 0.13).color,
        botChief: OrbynBotRolePalette(
            fill: OrbynColorToken(hex: "#FBBF24"),
            halo: OrbynColorToken(hex: "#FBBF24", alpha: 0.16),
            eye: OrbynColorToken(hex: "#1C1406")
        ),
        botBuilder: OrbynBotRolePalette(
            fill: OrbynColorToken(hex: "#3B82F6"),
            halo: OrbynColorToken(hex: "#3B82F6", alpha: 0.16),
            eye: OrbynColorToken(hex: "#FFFFFF")
        ),
        botDesigner: OrbynBotRolePalette(
            fill: OrbynColorToken(hex: "#EC4899"),
            halo: OrbynColorToken(hex: "#EC4899", alpha: 0.16),
            eye: OrbynColorToken(hex: "#FFFFFF")
        ),
        botReviewer: OrbynBotRolePalette(
            fill: OrbynColorToken(hex: "#10B981"),
            halo: OrbynColorToken(hex: "#10B981", alpha: 0.16),
            eye: OrbynColorToken(hex: "#FFFFFF")
        ),
        botQA: OrbynBotRolePalette(
            fill: OrbynColorToken(hex: "#22D3EE"),
            halo: OrbynColorToken(hex: "#22D3EE", alpha: 0.16),
            eye: OrbynColorToken(hex: "#082F3A")
        ),
        botResearcher: OrbynBotRolePalette(
            fill: OrbynColorToken(hex: "#8B5CF6"),
            halo: OrbynColorToken(hex: "#8B5CF6", alpha: 0.16),
            eye: OrbynColorToken(hex: "#FFFFFF")
        )
    )

    public static let dim = OrbynThemeTokens(
        appearance: .dim,
        background: OrbynColorToken(hex: "#161616"),
        surface: OrbynColorToken(hex: "#161616"),
        sidebar: OrbynColorToken(hex: "#101010"),
        sunken: Color.white.opacity(0.04),
        border: Color.white.opacity(0.08),
        borderStrong: Color.white.opacity(0.14),
        text: Color.white.opacity(0.92),
        textSoft: Color.white.opacity(0.78),
        muted: Color.white.opacity(0.64),
        faint: Color.white.opacity(0.48),
        primary: OrbynColorToken(hex: "#F2F2F2"),
        onAccent: OrbynColorToken(hex: "#101010"),
        warn: OrbynColorToken(hex: "#E8B44B"),
        warnSoft: OrbynColorToken(hex: "#E8B44B", alpha: 0.10).color,
        warnBorder: OrbynColorToken(hex: "#E8B44B", alpha: 0.32).color,
        danger: OrbynColorToken(hex: "#EB6B63"),
        dangerSoft: OrbynColorToken(hex: "#EB6B63", alpha: 0.14).color,
        dangerBorder: OrbynColorToken(hex: "#EB6B63", alpha: 0.34).color,
        onDanger: OrbynColorToken(hex: "#FFFFFF"),
        green: OrbynColorToken(hex: "#6EE7B7"),
        greenSoft: OrbynColorToken(hex: "#10B981", alpha: 0.12).color,
        blue: OrbynColorToken(hex: "#93C5FD"),
        blueSoft: OrbynColorToken(hex: "#3B82F6", alpha: 0.13).color,
        botChief: dark.botChief,
        botBuilder: dark.botBuilder,
        botDesigner: dark.botDesigner,
        botReviewer: dark.botReviewer,
        botQA: dark.botQA,
        botResearcher: dark.botResearcher
    )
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

/// Spring motion curves honoring `accessibilityReduceMotion`.
public enum OrbynMotion {
    public static let fast = Animation.spring(response: 0.24, dampingFraction: 0.86)
    public static let base = Animation.spring(response: 0.32, dampingFraction: 0.84)
    public static let slow = Animation.spring(response: 0.44, dampingFraction: 0.88)
    public static let botPulse = Animation.spring(response: 0.9, dampingFraction: 0.72)
    public static let handoff = Animation.spring(response: 0.38, dampingFraction: 0.82)

    public static func motion(_ animation: Animation, reduceMotion: Bool) -> Animation? {
        reduceMotion ? nil : animation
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
