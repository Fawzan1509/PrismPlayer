import AppKit
import SwiftUI
import UniformTypeIdentifiers

struct ContentView: View {
    @ObservedObject var appState: AppState
    @ObservedObject var vm: PlayerViewModel

    var body: some View {
        ZStack {
            AIOTheme.background.ignoresSafeArea()

            if appState.isShowingPlayer {
                PlayerOverlayView(vm: vm)
            } else {
                netflixShell
            }

            if appState.showCommandPalette {
                QuickOpenPalette(appState: appState)
            }

            UpdatePromptPresenter(updater: appState.updater)

            // Global subtle toast / error banner while browsing
            if !appState.isShowingPlayer && !appState.showCommandPalette {
                VStack {
                    Spacer()
                    if let err = appState.bannerError {
                        HStack(spacing: 10) {
                            Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(AIOTheme.warning)
                            Text(err).font(.system(size: 12.5)).foregroundStyle(.white).lineLimit(3)
                            Button { appState.bannerError = nil } label: {
                                Image(systemName: "xmark.circle.fill").foregroundStyle(.white.opacity(0.75))
                            }.buttonStyle(.plain)
                        }
                        .padding(.horizontal, 14)
                        .padding(.vertical, 10)
                        .background(AIOTheme.danger.opacity(0.92), in: RoundedRectangle(cornerRadius: 8))
                        .overlay(RoundedRectangle(cornerRadius: 8).stroke(Color.white.opacity(0.18), lineWidth: 1))
                        .padding(20)
                    } else if let info = appState.bannerInfo {
                        HStack(spacing: 10) {
                            Image(systemName: "checkmark.circle.fill")
                                .font(.system(size: 13))
                                .foregroundStyle(AIOTheme.success)
                            Text(info).font(.system(size: 12.5, weight: .medium)).foregroundStyle(.white)
                            Button { appState.bannerInfo = nil } label: {
                                Image(systemName: "xmark").font(.caption).foregroundStyle(.white.opacity(0.75))
                            }.buttonStyle(.plain)
                        }
                        .padding(.horizontal, 16)
                        .padding(.vertical, 9)
                        .background(.ultraThinMaterial, in: Capsule())
                        .background(Color.black.opacity(0.55), in: Capsule())
                        .overlay(Capsule().stroke(Color.white.opacity(0.18), lineWidth: 1))
                        .padding(20)
                    }
                }
            }
        }
        .frame(minWidth: 1020, minHeight: 660)
        .environment(\.colorScheme, .dark)
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            vm.refreshClipboardCandidate()
        }
        .onDrop(of: [.fileURL, .url, .plainText], isTargeted: $appState.isDropTargeted) { providers in
            guard let provider = providers.first else { return false }
            if provider.hasItemConformingToTypeIdentifier(UTType.fileURL.identifier) {
                provider.loadItem(forTypeIdentifier: UTType.fileURL.identifier, options: nil) { item, _ in
                    if let data = item as? Data, let url = URL(dataRepresentation: data, relativeTo: nil) {
                        Task { @MainActor in appState.handleIncomingURL(url) }
                    } else if let url = item as? URL {
                        Task { @MainActor in appState.handleIncomingURL(url) }
                    }
                }
                return true
            }
            if provider.hasItemConformingToTypeIdentifier(UTType.url.identifier) {
                provider.loadItem(forTypeIdentifier: UTType.url.identifier, options: nil) { item, _ in
                    if let data = item as? Data, let url = URL(dataRepresentation: data, relativeTo: nil) {
                        Task { @MainActor in appState.handleIncomingURL(url) }
                    } else if let url = item as? URL {
                        Task { @MainActor in appState.handleIncomingURL(url) }
                    }
                }
                return true
            }
            if provider.hasItemConformingToTypeIdentifier(UTType.plainText.identifier) {
                provider.loadItem(forTypeIdentifier: UTType.plainText.identifier, options: nil) { item, _ in
                    let raw: String? = (item as? String) ?? (item as? Data).flatMap { String(data: $0, encoding: .utf8) }
                    if let raw = raw?.trimmingCharacters(in: .whitespacesAndNewlines),
                       let url = URL(string: raw) {
                        Task { @MainActor in appState.handleIncomingURL(url) }
                    }
                }
                return true
            }
            return false
        }
        .overlay {
            if appState.isDropTargeted {
                RoundedRectangle(cornerRadius: 14, style: .continuous)
                    .stroke(AIOTheme.accent, style: StrokeStyle(lineWidth: 2.5, dash: [8, 6]))
                    .background(AIOTheme.accent.opacity(0.08))
                    .overlay(
                        VStack(spacing: 8) {
                            Image(systemName: "play.square.stack")
                                .font(.system(size: 36, weight: .semibold))
                                .foregroundStyle(.white)
                            Text("Drop .mkv, .mp4, .m3u8, or magnet link to play")
                                .font(.system(size: 14, weight: .semibold))
                                .foregroundStyle(.white)
                        }
                    )
                    .padding(14)
                    .allowsHitTesting(false)
            }
        }
        .alert(
            "Open External Magnet Link?",
            isPresented: Binding(
                get: { appState.pendingExternalMagnet != nil },
                set: { if !$0 { appState.pendingExternalMagnet = nil } }
            )
        ) {
            Button("Cancel", role: .cancel) {
                appState.pendingExternalMagnet = nil
            }
            Button("Stream via TorrServer") {
                appState.confirmExternalMagnet()
            }
        } message: {
            Text("This will start P2P streaming using the bundled TorrServer sidecar:\n\((appState.pendingExternalMagnet ?? "").prefix(96))")
        }
        .focusable()
        .focusEffectDisabled()
        .onKeyPress(.space, phases: [.down, .up]) { press in
            guard !isEditingText, appState.isShowingPlayer, !appState.showCommandPalette else { return .ignored }
            if press.modifiers.contains(.shift) {
                if press.phase == .down {
                    vm.beginSpeedBoost2x()
                } else {
                    vm.endSpeedBoost2x()
                }
                return .handled
            }
            if press.phase == .down {
                vm.togglePlayPause()
                vm.hudModel.wakeHUD()
            }
            return .handled
        }
        .onKeyPress(.leftArrow) {
            guard !isEditingText, appState.isShowingPlayer, !appState.showCommandPalette else { return .ignored }
            let mods = NSApp.currentEvent?.modifierFlags ?? []
            vm.skip(by: mods.contains(.shift) ? -30 : -10)
            vm.hudModel.wakeHUD()
            return .handled
        }
        .onKeyPress(.rightArrow) {
            guard !isEditingText, appState.isShowingPlayer, !appState.showCommandPalette else { return .ignored }
            let mods = NSApp.currentEvent?.modifierFlags ?? []
            vm.skip(by: mods.contains(.shift) ? 30 : 10)
            vm.hudModel.wakeHUD()
            return .handled
        }
        .onKeyPress(.escape) {
            if appState.showCommandPalette {
                appState.showCommandPalette = false
                return .handled
            }
            if appState.isShowingPlayer {
                if vm.showSubtitleSheet {
                    vm.showSubtitleSheet = false
                } else if vm.showEpisodeDrawer {
                    vm.showEpisodeDrawer = false
                } else if vm.showStreamsDrawer {
                    vm.showStreamsDrawer = false
                } else if vm.hudModel.exitFullscreenIfActive() {
                    // Exits fullscreen without closing the player window.
                } else {
                    appState.closePlayerOverlay()
                }
                return .handled
            }
            if appState.selectedDetails != nil {
                appState.closeDetails()
                return .handled
            }
            return .ignored
        }
        .onKeyPress(.upArrow) {
            guard !isEditingText, appState.isShowingPlayer, !appState.showCommandPalette else { return .ignored }
            vm.adjustVolume(by: 0.05)
            vm.hudModel.wakeHUD()
            return .handled
        }
        .onKeyPress(.downArrow) {
            guard !isEditingText, appState.isShowingPlayer, !appState.showCommandPalette else { return .ignored }
            vm.adjustVolume(by: -0.05)
            vm.hudModel.wakeHUD()
            return .handled
        }
        .onKeyPress(.return) {
            guard !isEditingText, appState.isShowingPlayer, !appState.showCommandPalette, vm.activeSkipSegment != nil else { return .ignored }
            vm.skipActiveSegment()
            return .handled
        }
        .onKeyPress(characters: CharacterSet(charactersIn: "fF")) { _ in
            guard !isEditingText, appState.isShowingPlayer, !appState.showCommandPalette else { return .ignored }
            vm.hudModel.toggleFullscreen(style: vm.settings.fullscreenStyle)
            vm.hudModel.wakeHUD()
            return .handled
        }
        .onKeyPress(characters: CharacterSet(charactersIn: "aA")) { _ in
            guard !isEditingText, appState.isShowingPlayer, !appState.showCommandPalette else { return .ignored }
            vm.cycleAudioTrack()
            return .handled
        }
        .onKeyPress(characters: CharacterSet(charactersIn: "sS")) { _ in
            guard !isEditingText, appState.isShowingPlayer, !appState.showCommandPalette else { return .ignored }
            vm.cycleSubtitleTrack()
            return .handled
        }
        .onKeyPress(characters: CharacterSet(charactersIn: "gG")) { _ in
            guard !isEditingText, appState.isShowingPlayer, !appState.showCommandPalette else { return .ignored }
            vm.nudgeSubtitleOffset(byMs: -500)
            return .handled
        }
        .onKeyPress(characters: CharacterSet(charactersIn: "hH")) { _ in
            guard !isEditingText, appState.isShowingPlayer, !appState.showCommandPalette else { return .ignored }
            vm.nudgeSubtitleOffset(byMs: 500)
            return .handled
        }
        .onKeyPress(characters: CharacterSet(charactersIn: "[")) { _ in
            guard !isEditingText, appState.isShowingPlayer, !appState.showCommandPalette else { return .ignored }
            vm.adjustPlaybackRate(by: -0.1)
            return .handled
        }
        .onKeyPress(characters: CharacterSet(charactersIn: "]")) { _ in
            guard !isEditingText, appState.isShowingPlayer, !appState.showCommandPalette else { return .ignored }
            vm.adjustPlaybackRate(by: 0.1)
            return .handled
        }
        .onKeyPress(characters: CharacterSet(charactersIn: "iI")) { _ in
            guard !isEditingText, appState.isShowingPlayer, !appState.showCommandPalette else { return .ignored }
            vm.showStatsForNerds.toggle()
            return .handled
        }
        .onKeyPress(characters: CharacterSet(charactersIn: "pP")) { _ in
            guard !isEditingText, appState.isShowingPlayer, !appState.showCommandPalette else { return .ignored }
            vm.pipManager.toggle()
            return .handled
        }
        .onKeyPress(characters: CharacterSet(charactersIn: "zZcC")) { _ in
            guard !isEditingText, appState.isShowingPlayer, !appState.showCommandPalette else { return .ignored }
            vm.cycleAspectMode()
            return .handled
        }
        .onKeyPress(characters: CharacterSet(charactersIn: ",")) { _ in
            guard !isEditingText, appState.isShowingPlayer, !appState.showCommandPalette else { return .ignored }
            vm.stepFrame(by: -1)
            return .handled
        }
        .onKeyPress(characters: CharacterSet(charactersIn: ".")) { _ in
            guard !isEditingText, appState.isShowingPlayer, !appState.showCommandPalette else { return .ignored }
            vm.stepFrame(by: 1)
            return .handled
        }
        .onKeyPress(characters: CharacterSet(charactersIn: "lL")) { _ in
            guard !isEditingText, appState.isShowingPlayer, !appState.showCommandPalette else { return .ignored }
            vm.cycleABLoop()
            return .handled
        }
    }

    private var isEditingText: Bool {
        NSApp.keyWindow?.firstResponder is NSTextView
    }

    /// Netflix-style full-bleed canvas with floating translucent top navigation bar.
    private var netflixShell: some View {
        ZStack(alignment: .top) {
            // Main content canvas fills the entire window behind the translucent top nav
            Group {
                if let details = appState.selectedDetails {
                    DetailsView(appState: appState, details: details)
                } else if appState.isLoadingDetails {
                    VStack(spacing: 12) {
                        ProgressView().tint(AIOTheme.accent)
                        Text("Loading…").font(.system(size: 13)).foregroundStyle(AIOTheme.textSecondary)
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else {
                    switch appState.selectedTab {
                    case .home:
                        HomeView(appState: appState, vm: vm)
                    case .tvShows:
                        CategoryBrowseView(
                            appState: appState,
                            title: "TV Shows",
                            items: appState.popularSeries,
                            badgeLabel: "SERIES"
                        )
                    case .movies:
                        CategoryBrowseView(
                            appState: appState,
                            title: "Movies",
                            items: appState.popularMovies,
                            badgeLabel: "FILM"
                        )
                    case .anime:
                        CategoryBrowseView(
                            appState: appState,
                            title: "Anime",
                            items: appState.animeCatalog,
                            badgeLabel: "ANIME"
                        )
                    case .search:
                        SearchView(appState: appState)
                            .padding(.top, 64)
                    case .myList:
                        MyListView(appState: appState)
                            .padding(.top, 64)
                    case .liveTV:
                        LiveTVView(appState: appState)
                            .padding(.top, 64)
                    case .downloads:
                        DownloadsView(appState: appState)
                            .padding(.top, 64)
                    case .settings:
                        SettingsView(appState: appState)
                            .padding(.top, 64)
                    }
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(AIOTheme.background)

            // Netflix-style translucent top navigation bar
            netflixTopBar
        }
    }

    private var netflixTopBar: some View {
        HStack(spacing: 14) {
            // Traffic-light clearance for hiddenTitleBar window style
            Spacer().frame(width: 56)

            // Wordmark
            Button {
                appState.closeDetails()
                appState.selectedTab = .home
            } label: {
                Text("PRISM")
                    .font(.system(size: 21, weight: .black, design: .default))
                    .tracking(2.0)
                    .foregroundStyle(AIOTheme.accent)
                    .lineLimit(1)
                    .fixedSize(horizontal: true, vertical: false)
            }
            .buttonStyle(.plain)

            // Clean pill-grouped primary navigation tabs (locked to single line)
            HStack(spacing: 2) {
                ForEach(AppTab.topNavTabs) { tab in
                    let active = appState.selectedTab == tab && appState.selectedDetails == nil
                    Button {
                        appState.closeDetails()
                        appState.selectedTab = tab
                    } label: {
                        Text(tab.rawValue)
                            .font(.system(size: 12.5, weight: active ? .semibold : .medium))
                            .foregroundStyle(active ? .white : AIOTheme.textSecondary)
                            .lineLimit(1)
                            .fixedSize(horizontal: true, vertical: false)
                            .padding(.horizontal, 10)
                            .padding(.vertical, 5)
                            .background(
                                active ? Color.white.opacity(0.14) : Color.clear,
                                in: Capsule()
                            )
                            .contentShape(Capsule())
                    }
                    .buttonStyle(.plain)
                }
            }
            .padding(3)
            .fixedSize(horizontal: true, vertical: false)
            .layoutPriority(1)
            .background(.ultraThinMaterial, in: Capsule())
            .overlay(Capsule().stroke(AIOTheme.border, lineWidth: 1))

            Spacer()

            // Right utility cluster: Mini Player return, Search, Quick Open (Cmd+K), Proxy status, Settings
            HStack(spacing: 12) {
                if appState.isMiniPlayerOpen {
                    Button {
                        appState.expandFromMiniPlayer()
                    } label: {
                        HStack(spacing: 5) {
                            Image(systemName: "pip.exit").font(.system(size: 11, weight: .bold))
                            Text("Playing").font(.system(size: 11.5, weight: .semibold))
                        }
                        .foregroundStyle(.white)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 5)
                        .background(AIOTheme.accent, in: Capsule())
                    }
                    .buttonStyle(.plain)
                }

                Button {
                    appState.closeDetails()
                    appState.selectedTab = .search
                } label: {
                    Image(systemName: "magnifyingglass")
                        .font(.system(size: 15, weight: .semibold))
                        .foregroundStyle(appState.selectedTab == .search ? .white : AIOTheme.textSecondary)
                        .frame(width: 30, height: 30)
                }
                .buttonStyle(.plain)
                .help("Search Catalog")

                Button {
                    appState.showCommandPalette = true
                } label: {
                    HStack(spacing: 4) {
                        Image(systemName: "link")
                            .font(.system(size: 11, weight: .bold))
                        Text("⌘K")
                            .font(.system(size: 10.5, weight: .bold, design: .monospaced))
                    }
                    .foregroundStyle(AIOTheme.textSecondary)
                    .padding(.horizontal, 9)
                    .padding(.vertical, 5)
                    .background(Color.white.opacity(0.08), in: Capsule())
                    .overlay(Capsule().stroke(AIOTheme.border, lineWidth: 1))
                }
                .buttonStyle(.plain)
                .help("Quick Open URL / Magnet (⌘K)")

                ProxyStatusPill(
                    isReady: vm.health?.ok ?? false,
                    activeProviders: appState.activeProviderCount
                )

                Button {
                    appState.closeDetails()
                    appState.selectedTab = .settings
                } label: {
                    Image(systemName: "gearshape.fill")
                        .font(.system(size: 14, weight: .semibold))
                        .foregroundStyle(appState.selectedTab == .settings ? .white : AIOTheme.textSecondary)
                        .frame(width: 30, height: 30)
                        .background(
                            appState.selectedTab == .settings ? Color.white.opacity(0.14) : Color.clear,
                            in: Circle()
                        )
                }
                .buttonStyle(.plain)
                .help("Configuration & Addons")
            }
        }
        .padding(.horizontal, 22)
        .frame(height: 60)
        .background(
            LinearGradient(
                colors: [
                    Color.black.opacity(0.92),
                    Color.black.opacity(0.68),
                    Color.black.opacity(0.0),
                ],
                startPoint: .top,
                endPoint: .bottom
            )
        )
    }
}
