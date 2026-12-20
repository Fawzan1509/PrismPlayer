import SwiftUI

/// Cmd+K quick-open command palette for URLs, magnet links, and instant navigation.
struct QuickOpenPalette: View {
    @ObservedObject var appState: AppState
    @FocusState private var isInputFocused: Bool

    var body: some View {
        ZStack {
            Color.black.opacity(0.62)
                .ignoresSafeArea()
                .onTapGesture {
                    appState.showCommandPalette = false
                }

            VStack(spacing: 0) {
                HStack(spacing: 10) {
                    Image(systemName: "command")
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(AIOTheme.accentBright)
                    TextField("Paste .mkv / .m3u8 / magnet URL, or type a title to search…", text: $appState.commandInput)
                        .textFieldStyle(.plain)
                        .font(.system(size: 14, weight: .medium))
                        .foregroundStyle(AIOTheme.textPrimary)
                        .focused($isInputFocused)
                        .onSubmit {
                            appState.submitCommandPalette()
                        }
                    Button {
                        appState.showCommandPalette = false
                    } label: {
                        Text("ESC")
                            .font(.system(size: 10, weight: .bold, design: .monospaced))
                            .foregroundStyle(AIOTheme.textTertiary)
                            .padding(.horizontal, 6)
                            .padding(.vertical, 3)
                            .background(Color.white.opacity(0.06), in: RoundedRectangle(cornerRadius: 4))
                    }
                    .buttonStyle(.plain)
                }
                .padding(14)

                Divider().overlay(AIOTheme.border)

                VStack(alignment: .leading, spacing: 2) {
                    if !appState.commandInput.trimmingCharacters(in: .whitespaces).isEmpty {
                        let q = appState.commandInput.trimmingCharacters(in: .whitespaces)
                        let isLink = q.lowercased().hasPrefix("http://") || q.lowercased().hasPrefix("https://") || q.lowercased().hasPrefix("magnet:") || q.lowercased().hasPrefix("file://")
                        paletteAction(
                            icon: isLink ? "play.fill" : "magnifyingglass",
                            title: isLink ? "Open Stream Directly" : "Search Catalog for \"\(q)\"",
                            hint: "↩"
                        ) {
                            appState.submitCommandPalette()
                        }
                    }

                    if let clip = appState.playerVM.clipboardCandidateURL {
                        paletteAction(icon: "doc.on.clipboard", title: "Play Clipboard URL", hint: "⌘V") {
                            appState.showCommandPalette = false
                            appState.playQuickURL(clip)
                        }
                    }

                    paletteAction(icon: "house", title: "Go to Home", hint: nil) {
                        appState.showCommandPalette = false
                        appState.closeDetails()
                        appState.selectedTab = .home
                    }
                    paletteAction(icon: "bookmark", title: "Go to My List", hint: nil) {
                        appState.showCommandPalette = false
                        appState.closeDetails()
                        appState.selectedTab = .myList
                    }
                    paletteAction(icon: "tv", title: "Go to Live TV", hint: nil) {
                        appState.showCommandPalette = false
                        appState.closeDetails()
                        appState.selectedTab = .liveTV
                    }
                    paletteAction(icon: "gearshape", title: "Open Settings & Providers", hint: nil) {
                        appState.showCommandPalette = false
                        appState.closeDetails()
                        appState.selectedTab = .settings
                    }
                }
                .padding(8)
            }
            .frame(width: 560)
            .background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: AIOTheme.radiusLG, style: .continuous))
            .background(AIOTheme.card.opacity(0.86), in: RoundedRectangle(cornerRadius: AIOTheme.radiusLG, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: AIOTheme.radiusLG, style: .continuous)
                    .stroke(AIOTheme.borderStrong, lineWidth: 1)
            )
            .shadow(color: .black.opacity(0.65), radius: 32, y: 12)
            .padding(.bottom, 120)
            .onAppear {
                isInputFocused = true
            }
        }
    }

    private func paletteAction(icon: String, title: String, hint: String?, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 10) {
                Image(systemName: icon)
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(AIOTheme.accentBright)
                    .frame(width: 22)
                Text(title)
                    .font(.system(size: 13, weight: .medium))
                    .foregroundStyle(AIOTheme.textPrimary)
                    .lineLimit(1)
                Spacer()
                if let hint {
                    Text(hint)
                        .font(.system(size: 10, weight: .semibold, design: .monospaced))
                        .foregroundStyle(AIOTheme.textTertiary)
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(Color.white.opacity(0.06), in: RoundedRectangle(cornerRadius: 4))
                }
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 8)
            .contentShape(Rectangle())
            .background(Color.clear, in: RoundedRectangle(cornerRadius: 7))
        }
        .buttonStyle(.plain)
    }
}
