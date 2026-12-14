import Foundation

public extension OrbynThemeTokens {
    static let light = OrbynThemeTokens(
        appearance: .light,
        bg: OrbynColorToken(hex: "#F6F6F6"),
        main: OrbynColorToken(hex: "#FFFFFF"),
        raise: OrbynColorToken(r: 0, g: 0, b: 0, a: 0.035),
        popover: OrbynColorToken(r: 255, g: 255, b: 255, a: 0.94),
        sel: OrbynColorToken(r: 0, g: 0, b: 0, a: 0.065),
        hover: OrbynColorToken(r: 0, g: 0, b: 0, a: 0.045),
        line: OrbynColorToken(r: 0, g: 0, b: 0, a: 0.07),
        line2: OrbynColorToken(r: 0, g: 0, b: 0, a: 0.12),
        t1: OrbynColorToken(r: 0, g: 0, b: 0, a: 0.92),
        t2: OrbynColorToken(r: 0, g: 0, b: 0, a: 0.74),
        t3: OrbynColorToken(r: 0, g: 0, b: 0, a: 0.60),
        t4: OrbynColorToken(r: 0, g: 0, b: 0, a: 0.44),
        btn: OrbynColorToken(hex: "#111111"),
        btnt: OrbynColorToken(hex: "#FFFFFF"),
        accent: OrbynColorToken(hex: "#1D4ED8"),
        accentBg: OrbynColorToken(r: 59, g: 130, b: 246, a: 0.09),
        accentBorder: OrbynColorToken(r: 29, g: 78, b: 216, a: 0.24),
        green: OrbynColorToken(hex: "#046C4E"),
        greenBg: OrbynColorToken(r: 16, g: 185, b: 129, a: 0.09),
        greenBorder: OrbynColorToken(r: 4, g: 108, b: 78, a: 0.24),
        amber: OrbynColorToken(hex: "#8F5004"),
        amberBg: OrbynColorToken(r: 245, g: 158, b: 11, a: 0.07),
        amberBorder: OrbynColorToken(r: 217, g: 119, b: 6, a: 0.32),
        red: OrbynColorToken(hex: "#C22020"),
        redBg: OrbynColorToken(r: 239, g: 68, b: 68, a: 0.07),
        redBorder: OrbynColorToken(r: 194, g: 32, b: 32, a: 0.28),
        purple: OrbynColorToken(hex: "#7C3AED"),
        purpleBg: OrbynColorToken(r: 124, g: 58, b: 237, a: 0.10),
        botChief: OrbynBotRolePalette(
            fill: OrbynColorToken(hex: "#F59E0B"),
            halo: OrbynColorToken(r: 245, g: 158, b: 11, a: 0.15),
            eye: OrbynColorToken(hex: "#1C1406")
        ),
        botBuilder: OrbynBotRolePalette(
            fill: OrbynColorToken(hex: "#2563EB"),
            halo: OrbynColorToken(r: 37, g: 99, b: 235, a: 0.14),
            eye: OrbynColorToken(hex: "#FFFFFF")
        ),
        botDesigner: OrbynBotRolePalette(
            fill: OrbynColorToken(hex: "#DB2777"),
            halo: OrbynColorToken(r: 219, g: 39, b: 119, a: 0.14),
            eye: OrbynColorToken(hex: "#FFFFFF")
        ),
        botReviewer: OrbynBotRolePalette(
            fill: OrbynColorToken(hex: "#059669"),
            halo: OrbynColorToken(r: 5, g: 150, b: 105, a: 0.14),
            eye: OrbynColorToken(hex: "#FFFFFF")
        ),
        botQA: OrbynBotRolePalette(
            fill: OrbynColorToken(hex: "#0891B2"),
            halo: OrbynColorToken(r: 8, g: 145, b: 178, a: 0.14),
            eye: OrbynColorToken(hex: "#FFFFFF")
        ),
        botResearcher: OrbynBotRolePalette(
            fill: OrbynColorToken(hex: "#7C3AED"),
            halo: OrbynColorToken(r: 124, g: 58, b: 237, a: 0.14),
            eye: OrbynColorToken(hex: "#FFFFFF")
        )
    )

    static let dark = OrbynThemeTokens(
        appearance: .dark,
        bg: OrbynColorToken(hex: "#000000"),
        main: OrbynColorToken(hex: "#0A0A0A"),
        raise: OrbynColorToken(r: 255, g: 255, b: 255, a: 0.05),
        popover: OrbynColorToken(r: 20, g: 20, b: 22, a: 0.94),
        sel: OrbynColorToken(r: 255, g: 255, b: 255, a: 0.085),
        hover: OrbynColorToken(r: 255, g: 255, b: 255, a: 0.06),
        line: OrbynColorToken(r: 255, g: 255, b: 255, a: 0.075),
        line2: OrbynColorToken(r: 255, g: 255, b: 255, a: 0.14),
        t1: OrbynColorToken(r: 255, g: 255, b: 255, a: 0.94),
        t2: OrbynColorToken(r: 255, g: 255, b: 255, a: 0.74),
        t3: OrbynColorToken(r: 255, g: 255, b: 255, a: 0.58),
        t4: OrbynColorToken(r: 255, g: 255, b: 255, a: 0.42),
        btn: OrbynColorToken(hex: "#FFFFFF"),
        btnt: OrbynColorToken(hex: "#000000"),
        accent: OrbynColorToken(hex: "#60A5FA"),
        accentBg: OrbynColorToken(r: 59, g: 130, b: 246, a: 0.13),
        accentBorder: OrbynColorToken(r: 96, g: 165, b: 250, a: 0.32),
        green: OrbynColorToken(hex: "#34D399"),
        greenBg: OrbynColorToken(r: 16, g: 185, b: 129, a: 0.12),
        greenBorder: OrbynColorToken(r: 52, g: 211, b: 153, a: 0.28),
        amber: OrbynColorToken(hex: "#FBBF24"),
        amberBg: OrbynColorToken(r: 245, g: 158, b: 11, a: 0.08),
        amberBorder: OrbynColorToken(r: 251, g: 191, b: 36, a: 0.30),
        red: OrbynColorToken(hex: "#F05252"),
        redBg: OrbynColorToken(r: 239, g: 68, b: 68, a: 0.10),
        redBorder: OrbynColorToken(r: 240, g: 82, b: 82, a: 0.34),
        purple: OrbynColorToken(hex: "#A78BFA"),
        purpleBg: OrbynColorToken(r: 139, g: 92, b: 246, a: 0.14),
        botChief: OrbynBotRolePalette(
            fill: OrbynColorToken(hex: "#FBBF24"),
            halo: OrbynColorToken(r: 251, g: 191, b: 36, a: 0.16),
            eye: OrbynColorToken(hex: "#1C1406")
        ),
        botBuilder: OrbynBotRolePalette(
            fill: OrbynColorToken(hex: "#3B82F6"),
            halo: OrbynColorToken(r: 59, g: 130, b: 246, a: 0.16),
            eye: OrbynColorToken(hex: "#FFFFFF")
        ),
        botDesigner: OrbynBotRolePalette(
            fill: OrbynColorToken(hex: "#EC4899"),
            halo: OrbynColorToken(r: 236, g: 72, b: 153, a: 0.16),
            eye: OrbynColorToken(hex: "#FFFFFF")
        ),
        botReviewer: OrbynBotRolePalette(
            fill: OrbynColorToken(hex: "#10B981"),
            halo: OrbynColorToken(r: 16, g: 185, b: 129, a: 0.16),
            eye: OrbynColorToken(hex: "#FFFFFF")
        ),
        botQA: OrbynBotRolePalette(
            fill: OrbynColorToken(hex: "#22D3EE"),
            halo: OrbynColorToken(r: 34, g: 211, b: 238, a: 0.16),
            eye: OrbynColorToken(hex: "#082F3A")
        ),
        botResearcher: OrbynBotRolePalette(
            fill: OrbynColorToken(hex: "#8B5CF6"),
            halo: OrbynColorToken(r: 139, g: 92, b: 246, a: 0.16),
            eye: OrbynColorToken(hex: "#FFFFFF")
        )
    )

    static let dim = OrbynThemeTokens(
        appearance: .dim,
        bg: OrbynColorToken(hex: "#101010"),
        main: OrbynColorToken(hex: "#161616"),
        raise: OrbynColorToken(r: 255, g: 255, b: 255, a: 0.04),
        popover: OrbynColorToken(r: 28, g: 28, b: 32, a: 0.95),
        sel: OrbynColorToken(r: 255, g: 255, b: 255, a: 0.08),
        hover: OrbynColorToken(r: 255, g: 255, b: 255, a: 0.055),
        line: OrbynColorToken(r: 255, g: 255, b: 255, a: 0.08),
        line2: OrbynColorToken(r: 255, g: 255, b: 255, a: 0.14),
        t1: OrbynColorToken(r: 255, g: 255, b: 255, a: 0.92),
        t2: OrbynColorToken(r: 255, g: 255, b: 255, a: 0.78),
        t3: OrbynColorToken(r: 255, g: 255, b: 255, a: 0.64),
        t4: OrbynColorToken(r: 255, g: 255, b: 255, a: 0.48),
        btn: OrbynColorToken(hex: "#F2F2F2"),
        btnt: OrbynColorToken(hex: "#101010"),
        accent: OrbynColorToken(hex: "#93C5FD"),
        accentBg: OrbynColorToken(r: 59, g: 130, b: 246, a: 0.13),
        accentBorder: OrbynColorToken(r: 147, g: 197, b: 253, a: 0.32),
        green: OrbynColorToken(hex: "#6EE7B7"),
        greenBg: OrbynColorToken(r: 16, g: 185, b: 129, a: 0.12),
        greenBorder: OrbynColorToken(r: 110, g: 231, b: 183, a: 0.28),
        amber: OrbynColorToken(hex: "#EAB34B"),
        amberBg: OrbynColorToken(r: 219, g: 162, b: 36, a: 0.10),
        amberBorder: OrbynColorToken(r: 217, g: 165, b: 59, a: 0.32),
        red: OrbynColorToken(hex: "#F16860"),
        redBg: OrbynColorToken(r: 222, g: 68, b: 59, a: 0.14),
        redBorder: OrbynColorToken(r: 248, g: 113, b: 113, a: 0.32),
        purple: OrbynColorToken(hex: "#C4B5FD"),
        purpleBg: OrbynColorToken(r: 139, g: 92, b: 246, a: 0.14),
        botChief: dark.botChief,
        botBuilder: dark.botBuilder,
        botDesigner: dark.botDesigner,
        botReviewer: dark.botReviewer,
        botQA: dark.botQA,
        botResearcher: dark.botResearcher
    )
}
