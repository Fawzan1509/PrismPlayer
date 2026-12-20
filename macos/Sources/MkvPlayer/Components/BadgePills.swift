import SwiftUI

struct BadgePill: View {
    let text: String
    var background: Color = Color.white.opacity(0.08)
    var border: Color = AIOTheme.border
    var foreground: Color = AIOTheme.textPrimary
    var monospaced: Bool = false

    var body: some View {
        Text(text)
            .font(monospaced ? .system(size: 11, weight: .semibold, design: .monospaced) : .system(size: 11, weight: .semibold))
            .monospacedDigit()
            .foregroundStyle(foreground)
            .padding(.horizontal, 7)
            .padding(.vertical, 3)
            .background(background, in: RoundedRectangle(cornerRadius: 6, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 6, style: .continuous)
                    .stroke(border, lineWidth: 1)
            )
            .fixedSize()
    }
}

extension BadgePill {
    static func resolution(_ quality: String) -> BadgePill {
        let is4k = quality == "4K" || quality.lowercased().contains("2160")
        return BadgePill(
            text: quality,
            background: is4k ? AIOTheme.res4kTint : Color.white.opacity(0.08),
            border: is4k ? AIOTheme.res4kBorder : AIOTheme.borderStrong,
            foreground: is4k ? AIOTheme.res4kText : AIOTheme.textPrimary,
            monospaced: true
        )
    }

    static func hdr(_ tag: String) -> BadgePill {
        let isDV = tag.uppercased().contains("DV") || tag.lowercased().contains("dolby")
        return BadgePill(
            text: tag,
            background: isDV ? AIOTheme.dvTint : AIOTheme.hdrTint,
            border: isDV ? AIOTheme.dvBorder : AIOTheme.hdrBorder,
            foreground: isDV ? AIOTheme.dvText : AIOTheme.hdrText
        )
    }

    static func audio(_ tag: String) -> BadgePill {
        let isAtmos = tag.lowercased().contains("atmos")
        return BadgePill(
            text: tag,
            background: isAtmos ? AIOTheme.atmosTint : Color.white.opacity(0.07),
            border: isAtmos ? AIOTheme.atmosBorder : AIOTheme.border,
            foreground: isAtmos ? AIOTheme.atmosText : AIOTheme.textSecondary
        )
    }

    static func size(_ text: String) -> BadgePill {
        BadgePill(
            text: text,
            background: Color.white.opacity(0.05),
            border: AIOTheme.border,
            foreground: AIOTheme.textSecondary,
            monospaced: true
        )
    }

    static func cached(_ label: String) -> BadgePill {
        BadgePill(
            text: label,
            background: AIOTheme.cachedTint,
            border: AIOTheme.cachedBorder,
            foreground: AIOTheme.cachedText
        )
    }

    static func hls() -> BadgePill {
        BadgePill(
            text: "HLS",
            background: AIOTheme.hlsTint,
            border: AIOTheme.hlsBorder,
            foreground: AIOTheme.hlsText,
            monospaced: true
        )
    }
}

/// Small subtle status indicator showing proxy health and active provider count.
struct ProxyStatusPill: View {
    let isReady: Bool
    let activeProviders: Int

    var body: some View {
        HStack(spacing: 6) {
            Circle()
                .fill(isReady ? AIOTheme.success : AIOTheme.warning)
                .frame(width: 7, height: 7)
                .shadow(color: (isReady ? AIOTheme.success : AIOTheme.warning).opacity(0.6), radius: 4)
            Text(isReady ? "Proxy Ready" : "Starting…")
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(AIOTheme.textPrimary)
            if activeProviders > 0 {
                Text("•")
                    .foregroundStyle(AIOTheme.textTertiary)
                Text("\(activeProviders) active")
                    .font(.system(size: 11, weight: .medium).monospacedDigit())
                    .foregroundStyle(AIOTheme.textSecondary)
            }
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 5)
        .background(AIOTheme.card, in: Capsule())
        .overlay(Capsule().stroke(AIOTheme.border, lineWidth: 1))
    }
}

struct MetaPill: View {
    let text: String
    var icon: String? = nil

    var body: some View {
        HStack(spacing: 4) {
            if let icon {
                Image(systemName: icon)
                    .font(.system(size: 10, weight: .semibold))
                    .foregroundStyle(AIOTheme.accentBright)
            }
            Text(text)
                .font(.system(size: 11, weight: .medium))
                .monospacedDigit()
                .foregroundStyle(AIOTheme.textSecondary)
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 4)
        .background(Color.white.opacity(0.06), in: Capsule())
        .overlay(Capsule().stroke(AIOTheme.border, lineWidth: 1))
    }
}
