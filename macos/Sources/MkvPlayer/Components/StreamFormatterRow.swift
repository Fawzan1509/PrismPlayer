import MkvPlayerCore
import SwiftUI

/// Signature AIOStreams scannable horizontal stream formatter row.
struct StreamFormatterRow: View {
    let stream: StreamCandidate
    let formatting: StreamFormattingConfig
    let isHovered: Bool
    let onHover: (Bool) -> Void
    let onPlay: () -> Void
    let onDownload: () -> Void

    var body: some View {
        HStack(spacing: 12) {
            // Left play affordance
            ZStack {
                RoundedRectangle(cornerRadius: 8, style: .continuous)
                    .fill(isHovered ? AIOTheme.accent : AIOTheme.elevated)
                    .frame(width: 34, height: 34)
                Image(systemName: "play.fill")
                    .font(.system(size: 12, weight: .bold))
                    .foregroundStyle(isHovered ? .white : AIOTheme.textSecondary)
            }

            VStack(alignment: .leading, spacing: 6) {
                // Aligned pill row: [Plugin|Stremio|Debrid] [4K] [DV] [E-AC-3 Atmos] [18.4 GB] [Cached] [Provider]
                HStack(spacing: 6) {
                    BadgePill(
                        text: sourceTypeLabel(stream.providerKind),
                        background: Color.white.opacity(0.06),
                        border: AIOTheme.borderStrong,
                        foreground: AIOTheme.textPrimary
                    )
                    if formatting.showResolution {
                        BadgePill.resolution(stream.quality)
                    }
                    if formatting.showHDR, let hdr = stream.hdrTag {
                        BadgePill.hdr(hdr)
                    }
                    if formatting.showAudio, let audio = stream.audioTag {
                        BadgePill.audio(audio)
                    }
                    if formatting.showSize, let size = stream.sizeText {
                        BadgePill.size(size)
                    }
                    if formatting.showCachedBadge {
                        if stream.url != nil && !stream.isHls && (stream.providerKind == "debrid" || stream.title.localizedCaseInsensitiveContains("cached") || stream.title.contains("⚡")) {
                            BadgePill.cached("Cached")
                        } else if stream.url == nil && stream.infoHash != nil {
                            BadgePill(
                                text: "P2P",
                                background: Color.blue.opacity(0.18),
                                border: Color.blue.opacity(0.4),
                                foreground: Color.blue.opacity(0.95)
                            )
                        }
                    }
                    if stream.isHls {
                        BadgePill.hls()
                    }
                    if let seeders = stream.seeders, seeders > 0 {
                        BadgePill(
                            text: "\(seeders) S",
                            background: Color.white.opacity(0.06),
                            border: AIOTheme.border,
                            foreground: AIOTheme.textPrimary
                        )
                        .monospacedDigit()
                    }
                    if formatting.showProvider {
                        BadgePill(
                            text: stream.providerName,
                            background: Color.white.opacity(0.04),
                            border: AIOTheme.border,
                            foreground: AIOTheme.textSecondary
                        )
                    }
                    Spacer(minLength: 0)
                }

                // Quiet secondary release filename with hover tooltip
                HStack(spacing: 8) {
                    Text(stream.title.replacingOccurrences(of: "\n", with: " • "))
                        .font(.system(size: 11.5, weight: .regular, design: .monospaced))
                        .foregroundStyle(AIOTheme.textTertiary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .help(stream.title)

                    if formatting.showLanguages && !stream.languages.isEmpty {
                        Text(stream.languages.prefix(3).joined(separator: ", "))
                            .font(.system(size: 10.5, weight: .medium))
                            .foregroundStyle(AIOTheme.textTertiary)
                            .fixedSize()
                    }
                }
            }

            Spacer(minLength: 8)

            if stream.url != nil || stream.infoHash != nil {
                Button(action: onDownload) {
                    Image(systemName: "arrow.down.to.line")
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundStyle(AIOTheme.textSecondary)
                        .frame(width: 28, height: 28)
                        .background(Color.white.opacity(0.05), in: RoundedRectangle(cornerRadius: 7, style: .continuous))
                        .overlay(RoundedRectangle(cornerRadius: 7, style: .continuous).stroke(AIOTheme.border, lineWidth: 1))
                }
                .buttonStyle(.plain)
                .help("Download for offline viewing")
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .contentShape(Rectangle())
        .aioCard(highlighted: isHovered, cornerRadius: AIOTheme.radiusMD)
        .onHover(perform: onHover)
        .onTapGesture(perform: onPlay)
    }

    private func sourceTypeLabel(_ kind: String) -> String {
        switch kind {
        case "js_plugin", "plugin_repo": return "Plugin"
        case "stremio", "stremio_addon": return "Stremio"
        case "debrid": return "Debrid"
        case "p2p": return "P2P"
        case "media_server": return "Server"
        default: return "Source"
        }
    }
}
