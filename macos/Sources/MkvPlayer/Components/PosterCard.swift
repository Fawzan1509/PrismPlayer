import SwiftUI

struct PosterCard: View {
    let title: String
    let subtitle: String
    let posterURL: String?
    var badgeCount: Int = 0
    var width: CGFloat = 154
    var isHovered: Bool = false
    var onHover: ((Bool) -> Void)? = nil
    let onTap: () -> Void

    private var height: CGFloat { width * 1.48 }

    var body: some View {
        Button(action: onTap) {
            VStack(alignment: .leading, spacing: 7) {
                ZStack(alignment: .bottomLeading) {
                    Group {
                        if let posterURL, let url = URL(string: posterURL) {
                            DownsampledImage(url: url, maxPointDimension: max(width, height)) {
                                AIOTheme.elevated
                            }
                        } else {
                            AIOTheme.elevated
                                .overlay(
                                    Image(systemName: "film")
                                        .font(.title3)
                                        .foregroundStyle(AIOTheme.textTertiary)
                                )
                        }
                    }
                    .frame(width: width, height: height)
                    .clipShape(RoundedRectangle(cornerRadius: AIOTheme.radiusSM, style: .continuous))
                    .overlay(
                        RoundedRectangle(cornerRadius: AIOTheme.radiusSM, style: .continuous)
                            .stroke(isHovered ? Color.white.opacity(0.75) : AIOTheme.border, lineWidth: isHovered ? 1.5 : 0.8)
                    )
                    .shadow(color: isHovered ? Color.black.opacity(0.75) : .clear, radius: 14, y: 6)

                    // Netflix-style "NEW EPISODE" red bottom ribbon badge
                    if badgeCount > 0 {
                        HStack {
                            Spacer()
                            Text(badgeCount == 1 ? "NEW EPISODE" : "\(badgeCount) NEW EPISODES")
                                .font(.system(size: 9.5, weight: .heavy))
                                .tracking(0.5)
                                .foregroundStyle(.white)
                                .padding(.horizontal, 8)
                                .padding(.vertical, 3)
                                .background(AIOTheme.accent, in: RoundedRectangle(cornerRadius: 3, style: .continuous))
                            Spacer()
                        }
                        .padding(.bottom, 8)
                    }
                }
                .scaleEffect(isHovered ? 1.06 : 1.0)
                .animation(.easeOut(duration: 0.16), value: isHovered)

                VStack(alignment: .leading, spacing: 2) {
                    Text(title)
                        .font(.system(size: 12.5, weight: .semibold))
                        .foregroundStyle(isHovered ? .white : AIOTheme.textPrimary)
                        .lineLimit(1)
                    if !subtitle.isEmpty {
                        Text(subtitle)
                            .font(.system(size: 11, weight: .regular))
                            .monospacedDigit()
                            .foregroundStyle(AIOTheme.textTertiary)
                            .lineLimit(1)
                    }
                }
            }
            .frame(width: width, alignment: .leading)
        }
        .buttonStyle(.plain)
        .zIndex(isHovered ? 10 : 0)
        .onHover { hovering in
            onHover?(hovering)
        }
    }
}

/// Iconic Netflix Top 10 ranked poster card with bold oversized rank numeral beside the artwork.
struct Top10PosterCard: View {
    let rank: Int
    let item: CatalogItem
    var isHovered: Bool = false
    var onHover: ((Bool) -> Void)? = nil
    let onTap: () -> Void

    var body: some View {
        Button(action: onTap) {
            HStack(alignment: .bottom, spacing: -14) {
                Text("\(rank)")
                    .font(.system(size: 96, weight: .black, design: .rounded))
                    .foregroundStyle(
                        LinearGradient(
                            colors: [Color.white.opacity(0.32), Color.white.opacity(0.10)],
                            startPoint: .top,
                            endPoint: .bottom
                        )
                    )
                    .shadow(color: .black.opacity(0.85), radius: 2, x: 2, y: 2)
                    .frame(width: rank >= 10 ? 84 : 58, alignment: .trailing)
                    .offset(y: 12)

                Group {
                    if let posterURL = item.poster, let url = URL(string: posterURL) {
                        DownsampledImage(url: url, maxPointDimension: 186) {
                            AIOTheme.elevated
                        }
                    } else {
                        AIOTheme.elevated
                    }
                }
                .frame(width: 126, height: 186)
                .clipShape(RoundedRectangle(cornerRadius: AIOTheme.radiusSM, style: .continuous))
                .overlay(
                    RoundedRectangle(cornerRadius: AIOTheme.radiusSM, style: .continuous)
                        .stroke(isHovered ? Color.white.opacity(0.8) : AIOTheme.border, lineWidth: isHovered ? 1.5 : 0.8)
                )
                .shadow(color: isHovered ? Color.black.opacity(0.8) : .black.opacity(0.35), radius: isHovered ? 14 : 6, y: 4)
            }
            .scaleEffect(isHovered ? 1.05 : 1.0)
            .animation(.easeOut(duration: 0.16), value: isHovered)
        }
        .buttonStyle(.plain)
        .zIndex(isHovered ? 10 : 0)
        .onHover { hovering in
            onHover?(hovering)
        }
    }
}

/// Netflix-style 16:9 Continue Watching card with bold red progress bar and centered play overlay.
struct ContinueCard: View {
    let item: WatchProgress
    var isDownloaded: Bool = false
    let onResume: () -> Void
    let onRemove: () -> Void

    var body: some View {
        Button(action: onResume) {
            VStack(alignment: .leading, spacing: 7) {
                ZStack {
                    Group {
                        if let p = item.poster, let url = URL(string: p) {
                            DownsampledImage(url: url, maxPointDimension: 240) {
                                AIOTheme.elevated
                            }
                        } else {
                            AIOTheme.elevated
                        }
                    }
                    .frame(width: 240, height: 135)
                    .clipped()

                    // Subtle dark scrim + centered Netflix play circle
                    Color.black.opacity(0.28)
                    ZStack {
                        Circle()
                            .fill(Color.black.opacity(0.65))
                            .frame(width: 40, height: 40)
                            .overlay(Circle().stroke(Color.white.opacity(0.85), lineWidth: 1.5))
                        Image(systemName: "play.fill")
                            .font(.system(size: 14, weight: .bold))
                            .foregroundStyle(.white)
                            .offset(x: 1)
                    }

                    if isDownloaded {
                        VStack {
                            HStack {
                                Spacer()
                                Label("Downloaded", systemImage: "arrow.down.circle.fill")
                                    .font(.system(size: 9.5, weight: .bold))
                                    .foregroundStyle(.white)
                                    .padding(.horizontal, 6)
                                    .padding(.vertical, 3)
                                    .background(Color.green.opacity(0.85), in: Capsule())
                            }
                            .padding(6)
                            Spacer()
                        }
                    }

                    // Iconic Netflix Red progress bar
                    GeometryReader { geo in
                        VStack {
                            Spacer()
                            ZStack(alignment: .leading) {
                                Rectangle().fill(Color.white.opacity(0.28)).frame(height: 3.5)
                                Rectangle()
                                    .fill(AIOTheme.accent)
                                    .frame(width: geo.size.width * item.progressRatio, height: 3.5)
                            }
                        }
                    }
                }
                .frame(width: 240, height: 135)
                .clipShape(RoundedRectangle(cornerRadius: AIOTheme.radiusSM, style: .continuous))
                .overlay(
                    RoundedRectangle(cornerRadius: AIOTheme.radiusSM, style: .continuous)
                        .stroke(AIOTheme.border, lineWidth: 0.8)
                )

                HStack(spacing: 6) {
                    VStack(alignment: .leading, spacing: 1) {
                        Text(item.title)
                            .font(.system(size: 12.5, weight: .semibold))
                            .foregroundStyle(AIOTheme.textPrimary)
                            .lineLimit(1)
                        let pct = Int(item.progressRatio * 100)
                        if let s = item.season, let e = item.episode {
                            Text("S\(s)E\(e) • \(pct)%")
                                .font(.system(size: 11).monospacedDigit())
                                .foregroundStyle(AIOTheme.textTertiary)
                        } else {
                            Text("\(pct)% watched")
                                .font(.system(size: 11).monospacedDigit())
                                .foregroundStyle(AIOTheme.textTertiary)
                        }
                    }
                    Spacer()
                    Button(action: onRemove) {
                        Image(systemName: "xmark")
                            .font(.system(size: 10, weight: .semibold))
                            .foregroundStyle(AIOTheme.textTertiary)
                            .padding(4)
                    }
                    .buttonStyle(.plain)
                }
            }
            .frame(width: 240)
        }
        .buttonStyle(.plain)
    }
}
