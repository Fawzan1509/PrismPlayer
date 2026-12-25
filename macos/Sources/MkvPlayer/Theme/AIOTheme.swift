import SwiftUI

/// AIOStreams-inspired obsidian/zinc dark theme (#09090B canvas, #111116 cards, #1A1A22 hover,
/// 1px #FFFFFF14 borders) with selective violet (#7C3AED / #8B5CF6) accents.
enum AIOTheme {
    // Surfaces
    static let background = Color(hex: 0x09090B)
    static let sidebar = Color(hex: 0x0C0C10)
    static let card = Color(hex: 0x111116)
    static let hover = Color(hex: 0x1A1A22)
    static let elevated = Color(hex: 0x16161D)

    // Borders (#FFFFFF14)
    static let border = Color.white.opacity(0.08)
    static let borderStrong = Color.white.opacity(0.14)

    // Selective accent (primary actions, active tabs, selected chips, focus rings only)
    static let accent = Color(hex: 0x7C3AED)       // Violet 600
    static let accentBright = Color(hex: 0x8B5CF6) // Violet 500
    static let accentIndigo = Color(hex: 0x6366F1)
    static let accentMuted = Color(hex: 0x52525B)  // Subdued when window inactive
    static let accentGlow = Color(hex: 0x7C3AED).opacity(0.24)
    static let accentSurface = Color(hex: 0x7C3AED).opacity(0.15)
    static let matchGreen = Color(hex: 0x22C55E)

    // Semantic pill tints
    static let dvTint = Color(hex: 0x9333EA).opacity(0.22)
    static let dvBorder = Color(hex: 0xC084FC).opacity(0.42)
    static let dvText = Color(hex: 0xE9D5FF)

    static let hdrTint = Color(hex: 0xEA580C).opacity(0.20)
    static let hdrBorder = Color(hex: 0xFB923C).opacity(0.40)
    static let hdrText = Color(hex: 0xFED7AA)

    static let atmosTint = Color(hex: 0x4F46E5).opacity(0.22)
    static let atmosBorder = Color(hex: 0x818CF8).opacity(0.42)
    static let atmosText = Color(hex: 0xE0E7FF)

    static let res4kTint = Color(hex: 0x7C3AED).opacity(0.22)
    static let res4kBorder = Color(hex: 0xA78BFA).opacity(0.42)
    static let res4kText = Color(hex: 0xEDE9FE)

    static let cachedTint = Color(hex: 0x059669).opacity(0.20)
    static let cachedBorder = Color(hex: 0x34D399).opacity(0.42)
    static let cachedText = Color(hex: 0xA7F3D0)

    static let hlsTint = Color(hex: 0x0D9488).opacity(0.20)
    static let hlsBorder = Color(hex: 0x2DD4BF).opacity(0.40)
    static let hlsText = Color(hex: 0x99F6E4)

    // Typography hierarchy (#A1A1AA muted metadata)
    static let textPrimary = Color.white.opacity(0.95)
    static let textSecondary = Color(hex: 0xA1A1AA)
    static let textTertiary = Color(hex: 0x71717A)

    static let success = Color(hex: 0x22C55E)
    static let warning = Color(hex: 0xF59E0B)
    static let danger = Color(hex: 0xEF4444)

    // 8pt spacing grid & concentric radii (outer = inner + padding)
    static let space1: CGFloat = 8
    static let space2: CGFloat = 16
    static let space3: CGFloat = 24
    static let radiusInner: CGFloat = 6
    static let radiusSM: CGFloat = 8
    static let radiusMD: CGFloat = 12
    static let radiusLG: CGFloat = 16
}

extension Color {
    init(hex: UInt32, alpha: Double = 1.0) {
        let r = Double((hex >> 16) & 0xFF) / 255.0
        let g = Double((hex >> 8) & 0xFF) / 255.0
        let b = Double(hex & 0xFF) / 255.0
        self.init(.sRGB, red: r, green: g, blue: b, opacity: alpha)
    }
}

struct AIOCardModifier: ViewModifier {
    var highlighted: Bool = false
    var cornerRadius: CGFloat = AIOTheme.radiusMD
    @Environment(\.appearsActive) private var appearsActive

    func body(content: Content) -> some View {
        let activeStroke = appearsActive ? AIOTheme.accentBright.opacity(0.6) : AIOTheme.borderStrong
        content
            .background(
                highlighted ? AIOTheme.hover : AIOTheme.card,
                in: RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
            )
            .overlay(
                RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
                    .stroke(highlighted ? activeStroke : AIOTheme.border, lineWidth: 1)
            )
            .shadow(
                color: (highlighted && appearsActive) ? AIOTheme.accentGlow : .clear,
                radius: highlighted ? 10 : 0,
                x: 0,
                y: 2
            )
    }
}

/// Control-layer glass overlay helper: uses `.ultraThinMaterial` cleanly on macOS 14–25+
/// (and respects CLT builds without requiring macro plugins). Never apply to content cards.
struct AIOControlGlassModifier: ViewModifier {
    var cornerRadius: CGFloat = AIOTheme.radiusMD

    func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
        if #available(macOS 26.0, *) {
            content
                .background(Color.black.opacity(0.32), in: shape)
                .glassEffect(.clear.interactive(), in: shape)
                .overlay(shape.stroke(AIOTheme.borderStrong, lineWidth: 1))
        } else {
            content
                .background(.ultraThinMaterial, in: shape)
                .background(AIOTheme.sidebar.opacity(0.72), in: shape)
                .overlay(shape.stroke(AIOTheme.borderStrong, lineWidth: 1))
        }
    }
}

extension View {
    func aioCard(highlighted: Bool = false, cornerRadius: CGFloat = AIOTheme.radiusMD) -> some View {
        modifier(AIOCardModifier(highlighted: highlighted, cornerRadius: cornerRadius))
    }

    func aioControlGlass(cornerRadius: CGFloat = AIOTheme.radiusMD) -> some View {
        modifier(AIOControlGlassModifier(cornerRadius: cornerRadius))
    }

    func aioFocusRing(_ isFocused: Bool, cornerRadius: CGFloat = AIOTheme.radiusMD) -> some View {
        overlay(
            RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
                .stroke(isFocused ? AIOTheme.accentBright : .clear, lineWidth: 1.5)
        )
        .shadow(color: isFocused ? AIOTheme.accentGlow : .clear, radius: isFocused ? 8 : 0)
    }
}
