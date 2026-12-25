import AppKit
import Foundation
import SwiftUI

private enum DownloadPreparationError: LocalizedError {
    case noStream

    var errorDescription: String? {
        "No downloadable stream was found."
    }
}

enum AppTab: String, CaseIterable, Identifiable {
    case home = "Home"
    case tvShows = "TV Shows"
    case movies = "Movies"
    case anime = "Anime"
    case myList = "My List"
    case liveTV = "Live TV"
    case downloads = "Downloads"
    case search = "Search"
    case settings = "Settings"

    var id: String { rawValue }

    /// Primary horizontal tabs displayed in the Netflix-style top navigation bar.
    static let topNavTabs: [AppTab] = [.home, .tvShows, .movies, .anime, .myList, .liveTV, .downloads]

    var icon: String {
        switch self {
        case .home: return "house.fill"
        case .tvShows: return "tv.fill"
        case .movies: return "film.fill"
        case .anime: return "sparkles"
        case .myList: return "plus"
        case .liveTV: return "dot.radiowaves.left.and.right"
        case .downloads: return "arrow.down.circle.fill"
        case .search: return "magnifyingglass"
        case .settings: return "gearshape.fill"
        }
    }
}

enum SearchTypeTab: String, CaseIterable, Identifiable {
    case all = "All"
    case movies = "Movies"
    case series = "Series"
    case anime = "Anime"
    var id: String { rawValue }
}

enum StreamSortMode: String, CaseIterable, Identifiable {
    case bestMatch = "best_match"
    case fastestP2P = "fastest_p2p"
    case resolution = "resolution"
    case size = "size"
    case provider = "provider"

    var id: String { rawValue }
    var label: String {
        switch self {
        case .bestMatch: return "Best Match"
        case .fastestP2P: return "Fastest P2P"
        case .resolution: return "Resolution"
        case .size: return "Size"
        case .provider: return "Provider"
        }
    }
}

enum SettingsTab: String, CaseIterable, Identifiable {
    case providers = "Sources"
    case debrid = "Debrid & Servers"
    case playback = "Playback"
    case formatting = "Formatting"
    case sync = "Sync & Home"
    case updates = "Updates"

    var id: String { rawValue }
    var icon: String {
        switch self {
        case .providers: return "puzzlepiece.extension"
        case .debrid: return "key"
        case .playback: return "play.rectangle"
        case .formatting: return "slider.horizontal.3"
        case .sync: return "arrow.triangle.2.circlepath"
        case .updates: return "arrow.down.circle"
        }
    }
}

struct StreamFormattingConfig: Codable, Equatable {
    var showResolution: Bool = true
    var showHDR: Bool = true
    var showAudio: Bool = true
    var showSize: Bool = true
    var showCachedBadge: Bool = true
    var showProvider: Bool = true
    var showLanguages: Bool = true
    var defaultMaxSizeGB: Double = 0
    var defaultSort: String = StreamSortMode.bestMatch.rawValue

    private static let storageKey = "com.prismplayer.streamFormatting"

    static func load() -> StreamFormattingConfig {
        guard let data = UserDefaults.standard.data(forKey: storageKey),
              let decoded = try? JSONDecoder().decode(StreamFormattingConfig.self, from: data)
        else {
            return StreamFormattingConfig()
        }
        return decoded
    }

    func save() {
        if let data = try? JSONEncoder().encode(self) {
            UserDefaults.standard.set(data, forKey: Self.storageKey)
        }
    }
}

@MainActor
final class AppState: ObservableObject {
    @Published var selectedTab: AppTab = .home
    @Published var selectedSettingsTab: SettingsTab = .providers
    @Published var isShowingPlayer: Bool = false
    @Published var isMiniPlayerOpen: Bool = false
    @Published var bannerError: String?
    @Published var bannerInfo: String?

    // Command palette (Cmd+K) & external drop / URL confirmation
    @Published var showCommandPalette: Bool = false
    @Published var commandInput: String = ""
    @Published var pendingExternalMagnet: String?
    @Published var isDropTargeted: Bool = false
    @Published var downloadsStorage: DownloadsStorageResponse?

    // Hover state (kept off @State for CLT compatibility)
    @Published var hoveredPosterId: String?
    @Published var hoveredStreamId: String?

    // Home / Catalog
    @Published var popularMovies: [CatalogItem] = []
    @Published var popularSeries: [CatalogItem] = []
    @Published var animeCatalog: [CatalogItem] = []
    @Published var upNextItems: [UpNextItem] = []
    @Published var upNextBadges: [String: Int] = [:]
    @Published var myList: [SavedItem] = []
    @Published var continueWatching: [WatchProgress] = []
    @Published var isLoadingHome: Bool = false

    // Search
    @Published var searchQuery: String = ""
    @Published var searchTypeTab: SearchTypeTab = .all
    @Published var searchMovies: [CatalogItem] = []
    @Published var searchSeries: [CatalogItem] = []
    @Published var searchAnime: [CatalogItem] = []
    @Published var isSearching: Bool = false
    private var searchDebounceTask: Task<Void, Never>?

    // Details & Streams
    @Published var selectedDetails: MediaDetails?
    @Published var isLoadingDetails: Bool = false
    @Published var selectedSeason: Int = 1
    @Published var selectedEpisode: EpisodeInfo?
    @Published var availableStreams: [StreamCandidate] = []
    @Published var hiddenStreamsByProfile: [HiddenStream] = []
    @Published var hiddenByProfileCount: Int = 0
    @Published var activeHardwareProfileName: String = ""
    @Published var showHiddenStreamsByProfile: Bool = false
    @Published var hardwareCatalog: HardwareCatalogResponse?
    private var launchGeneration: Int = 0
    @Published var duplicatesHidden: Int = 0
    @Published var streamErrors: [String] = []
    @Published var isLoadingStreams: Bool = false
    @Published var connectorTestStatus: [String: (ok: Bool, text: String)] = [:]

    // Stream filter chips & sort
    @Published var filter4KOnly: Bool = false
    @Published var filter1080pOnly: Bool = false
    @Published var filterDVOnly: Bool = false
    @Published var filterHDR10Only: Bool = false
    @Published var filterAtmosOnly: Bool = false
    @Published var filterCachedOnly: Bool = false
    @Published var filterLanguage: String = "All"
    @Published var filterMaxSizeGB: Double = 0
    @Published var streamSortMode: StreamSortMode = .bestMatch
    @Published var formatting: StreamFormattingConfig = .load() {
        didSet { formatting.save() }
    }

    // Sync status
    @Published var syncStatus: SyncStatusResponse?

    // Live TV / IPTV
    @Published var iptvPlaylists: [IptvPlaylist] = []
    @Published var selectedPlaylistId: String?
    @Published var iptvChannels: [IptvChannel] = []
    @Published var iptvFilter: String = ""
    @Published var iptvGroupFilter: String = "All"
    @Published var newIptvName: String = ""
    @Published var newIptvUrl: String = ""
    @Published var isLoadingIptv: Bool = false

    // Downloads
    @Published var downloads: [DownloadRecord] = []
    @Published var downloadBatchProgress: String? = nil
    @Published var isShowingDownloadPicker: Bool = false
    @Published var downloadPickerStreams: [StreamCandidate] = []
    private var downloadsPollTask: Task<Void, Never>?
    private var downloadBatchTask: Task<Void, Never>?
    private var detailsPrewarmTask: Task<Void, Never>?

    // Settings / Addons / Plugins / Providers
    @Published var settings = AppSettings()
    @Published var ramBufferInputText: String = "1024"
    @Published var torrCacheInputText: String = "256"
    @Published var ramBufferInputError: String?
    @Published var torrCacheInputError: String?
    @Published var addons: [StremioAddon] = []
    @Published var pluginRepos: [PluginRepo] = []
    @Published var providers: [ProviderConfig] = []
    @Published var newAddonUrl: String = ""
    @Published var newRepoUrl: String = ""
    @Published var isSavingSettings: Bool = false
    @Published var sourceUrlInput: String = ""
    @Published var isAddingSource: Bool = false
    @Published var sourceInstallMessage: (ok: Bool, text: String)?
    @Published var expandedRepoIds: Set<String> = []
    @Published var expandedConnectorIds: Set<String> = []
    @Published var showPriorityEditor: Bool = false
    @Published var torrServerStatus: TorrServerStatus?
    @Published var showTorrServerLogs: Bool = false
    @Published var isRestartingTorrServer: Bool = false
    @Published var repoDiagnostics: [String: RepoDiagnosticReport] = [:]
    @Published var pluginDiagnostics: [String: PluginDiagnostic] = [:]
    @Published var testingRepoIds: Set<String> = []
    @Published var testingPluginKeys: Set<String> = []
    @Published var testLookupId: String = "tt0133093"
    @Published var repoInstallError: String?
    @Published var showPluginLogsSheet: Bool = false
    @Published var activeLogTitle: String = ""
    @Published var activeLogSummary: String = ""
    @Published var activeLogLines: [String] = []
    @Published var activeLogError: String?

    // Shared proxy + player
    let proxy: ProxyClient
    let playerVM: PlayerViewModel
    let updater = AppUpdater()
    let miniPlayer = MiniPlayerController()
    private var memoryPressureGuard: MemoryPressureGuard?
    private var bufferUpdateTask: Task<Void, Never>?
    private var audioSettingsSaveTask: Task<Void, Never>?

    init() {
        let proxy = ProxyClient()
        self.proxy = proxy
        self.playerVM = PlayerViewModel(proxy: proxy)
        self.memoryPressureGuard = MemoryPressureGuard(proxy: proxy)
        let playerVMRef = self.playerVM
        self.memoryPressureGuard?.onCriticalChange = { [weak playerVMRef] critical in
            playerVMRef?.setMemoryPressureCritical(critical)
        }
        self.filterMaxSizeGB = formatting.defaultMaxSizeGB
        self.streamSortMode = StreamSortMode(rawValue: formatting.defaultSort) ?? .bestMatch

        playerVM.isPlayerSurfaceActive = { [weak self] in
            guard let self else { return false }
            return self.isShowingPlayer || self.isMiniPlayerOpen
        }
        playerVM.onRequestPlayEpisode = { [weak self] episode, detailsContext in
            guard let self, self.isShowingPlayer || self.isMiniPlayerOpen else { return }
            self.playEpisodeFromDrawer(episode: episode, currentContext: detailsContext)
        }
        playerVM.onRequestPlayFallback = { [weak self] fallback, currentContext in
            guard let self, self.isShowingPlayer || self.isMiniPlayerOpen, let url = fallback.url else { return }
            var ctx = currentContext
            ctx.isHlsDirect = fallback.isHls
            ctx.headers = fallback.headers
            self.launchPlayer(url: url, context: ctx, fromFailover: true)
        }
        playerVM.onRequestClose = { [weak self] in
            self?.closePlayerOverlay()
        }
        playerVM.onRequestMiniPlayer = { [weak self] in
            self?.detachToMiniPlayer()
        }
        playerVM.onSettingsChanged = { [weak self] updated in
            guard let self else { return }
            self.settings.spatialAudioMode = updated.spatialAudioMode
            self.settings.nightMode = updated.nightMode
            self.settings.pauseOnAirpodsDisconnect = updated.pauseOnAirpodsDisconnect
            self.settings.autoResumeAirpods = updated.autoResumeAirpods
            self.settings.audioOutputPresets = updated.audioOutputPresets
            self.persistAudioSettingsDebounced()
        }
        miniPlayer.onExpand = { [weak self] in
            self?.expandFromMiniPlayer()
        }

        Task {
            await bootstrap()
        }
    }

    var activeProviderCount: Int {
        providers.filter(\.enabled).count
    }

    var heroItem: CatalogItem? {
        popularMovies.first ?? popularSeries.first
    }

    var hasActiveStreamFilters: Bool {
        filter4KOnly || filter1080pOnly || filterDVOnly || filterHDR10Only
            || filterAtmosOnly || filterCachedOnly || filterLanguage != "All" || filterMaxSizeGB > 0
    }

    func bootstrap() async {
        do {
            let health = try await proxy.ensureRunning()
            playerVM.health = health
            memoryPressureGuard?.start()
            await loadSettingsAndProviders()
            playerVM.applySettings(settings)
            await loadHome()
            await loadIptvPlaylists()
            await refreshDownloads()
            startDownloadsPolling()
        } catch {
            bannerError = error.localizedDescription
        }
    }

    // MARK: - Command Palette (Cmd+K)

    func submitCommandPalette() {
        let q = commandInput.trimmingCharacters(in: .whitespacesAndNewlines)
        commandInput = ""
        showCommandPalette = false
        guard !q.isEmpty else { return }

        let lower = q.lowercased()
        if lower.hasPrefix("http://") || lower.hasPrefix("https://") || lower.hasPrefix("magnet:") || lower.hasPrefix("file://") {
            playQuickURL(q)
        } else {
            closeDetails()
            selectedTab = .search
            searchQuery = q
            Task { await runSearch() }
        }
    }

    // MARK: - Home & Debounced Search

    private static let catalogCachePrefix = "com.prismplayer.catalogCache"

    private func loadCachedCatalog(_ type: String) -> [CatalogItem] {
        guard let data = UserDefaults.standard.data(forKey: "\(Self.catalogCachePrefix).\(type)"),
              let items = try? JSONDecoder().decode([CatalogItem].self, from: data) else {
            return []
        }
        return items
    }

    private func saveCachedCatalog(_ type: String, _ items: [CatalogItem]) {
        guard !items.isEmpty, let data = try? JSONEncoder().encode(items) else { return }
        UserDefaults.standard.set(data, forKey: "\(Self.catalogCachePrefix).\(type)")
    }

    func loadHome() async {
        // Stale-while-revalidate: show cached catalogs immediately, then refresh from proxy.
        let cachedMovies = popularMovies.isEmpty ? loadCachedCatalog("movie") : popularMovies
        let cachedSeries = popularSeries.isEmpty ? loadCachedCatalog("series") : popularSeries
        let cachedAnime = animeCatalog.isEmpty ? loadCachedCatalog("anime") : animeCatalog
        if popularMovies.isEmpty, !cachedMovies.isEmpty { popularMovies = cachedMovies }
        if popularSeries.isEmpty, !cachedSeries.isEmpty { popularSeries = cachedSeries }
        if animeCatalog.isEmpty, !cachedAnime.isEmpty { animeCatalog = cachedAnime }
        isLoadingHome = popularMovies.isEmpty && popularSeries.isEmpty && animeCatalog.isEmpty
        defer { isLoadingHome = false }
        async let moviesTask = try? proxy.fetchCatalog(type: "movie", catalog: "top")
        async let seriesTask = try? proxy.fetchCatalog(type: "series", catalog: "top")
        async let animeTask = try? proxy.fetchCatalog(type: "anime", catalog: "top")
        async let listTask = try? proxy.fetchMyList()
        async let cwTask = try? proxy.fetchContinueWatching()
        async let upNextTask = proxy.fetchUpNext()
        async let syncTask = try? proxy.fetchSyncStatus()

        if let m = await moviesTask {
            popularMovies = Array(m.prefix(24))
            saveCachedCatalog("movie", popularMovies)
        }
        if let s = await seriesTask {
            popularSeries = Array(s.prefix(24))
            saveCachedCatalog("series", popularSeries)
        }
        if let a = await animeTask {
            animeCatalog = Array(a.prefix(24))
            saveCachedCatalog("anime", animeCatalog)
        }
        if let l = await listTask { myList = l }
        if let cw = await cwTask { continueWatching = cw }
        let un = await upNextTask
        upNextItems = un.items
        upNextBadges = un.badges
        syncStatus = await syncTask
    }

    func scheduleDebouncedSearch() {
        searchDebounceTask?.cancel()
        let q = searchQuery.trimmingCharacters(in: .whitespacesAndNewlines)
        guard q.count >= 2 else {
            if q.isEmpty {
                searchMovies = []
                searchSeries = []
                searchAnime = []
            }
            return
        }
        searchDebounceTask = Task {
            try? await Task.sleep(nanoseconds: 320_000_000)
            guard !Task.isCancelled else { return }
            await runSearch()
        }
    }

    func runSearch() async {
        let q = searchQuery.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !q.isEmpty else {
            searchMovies = []
            searchSeries = []
            searchAnime = []
            return
        }
        isSearching = true
        defer { isSearching = false }
        async let movies = try? proxy.fetchCatalog(type: "movie", catalog: "top", search: q)
        async let series = try? proxy.fetchCatalog(type: "series", catalog: "top", search: q)
        async let anime = try? proxy.fetchCatalog(type: "anime", catalog: "top", search: q)
        let moviesResult = await movies
        let seriesResult = await series
        let animeResult = await anime
        guard !Task.isCancelled else { return }
        searchMovies = moviesResult ?? []
        searchSeries = seriesResult ?? []
        searchAnime = animeResult ?? []
    }

    // MARK: - Details & Streams

    func openDetails(type: String, id: String) {
        detailsPrewarmTask?.cancel()
        selectedDetails = nil
        availableStreams = []
        streamErrors = []
        selectedEpisode = nil
        isLoadingDetails = true

        detailsPrewarmTask = Task { [weak self] in
            guard let self else { return }
            do {
                let details = try await self.proxy.fetchMeta(type: type, id: id)
                if Task.isCancelled { return }
                self.selectedDetails = details
                self.isLoadingDetails = false

                if details.type == "series", let firstSeason = details.seasons.first {
                    self.selectedSeason = firstSeason
                    if let firstEp = details.episodes.first(where: { $0.season == firstSeason }) {
                        self.selectedEpisode = firstEp
                        await self.loadStreams(type: "series", imdbId: details.id, season: firstEp.season, episode: firstEp.episode)
                    }
                } else {
                    await self.loadStreams(type: details.type, imdbId: details.id, season: nil, episode: nil)
                }
            } catch {
                if Task.isCancelled { return }
                self.isLoadingDetails = false
                self.bannerError = error.localizedDescription
            }
        }
    }

    func closeDetails() {
        detailsPrewarmTask?.cancel()
        detailsPrewarmTask = nil
        selectedDetails = nil
        availableStreams = []
        streamErrors = []
    }

    func selectEpisode(_ ep: EpisodeInfo) {
        guard let details = selectedDetails else { return }
        selectedEpisode = ep
        selectedSeason = ep.season
        Task {
            await loadStreams(type: "series", imdbId: details.id, season: ep.season, episode: ep.episode)
        }
    }

    func loadStreams(type: String, imdbId: String, season: Int?, episode: Int?) async {
        isLoadingStreams = true
        streamErrors = []
        duplicatesHidden = 0
        defer { isLoadingStreams = false }
        let metaTitle = selectedDetails?.id == imdbId ? selectedDetails?.name : nil
        let metaYear: Int? = {
            guard selectedDetails?.id == imdbId, let yStr = selectedDetails?.year else { return nil }
            return Int(yStr.prefix(4))
        }()
        let displayOverride: (Int?, Bool?) = {
            guard settings.hardwareAdaptDisplay else { return (nil, nil) }
            let d = HardwareMonitor.currentDisplayInfo()
            return (d.maxRecommendedHeight, HardwareMonitor.displaySupportsHDR(d))
        }()
        do {
            let resp = try await proxy.fetchStreams(
                type: type,
                imdbId: imdbId,
                season: season,
                episode: episode,
                title: metaTitle,
                year: metaYear,
                displayMaxHeight: displayOverride.0,
                displayHdr: displayOverride.1
            )
            availableStreams = resp.streams
            hiddenStreamsByProfile = resp.hiddenStreams ?? []
            hiddenByProfileCount = resp.hiddenByProfile ?? hiddenStreamsByProfile.count
            activeHardwareProfileName = resp.activeProfileName ?? activeHardwareProfile?.name ?? "MacBook"
            showHiddenStreamsByProfile = false
            duplicatesHidden = resp.duplicatesHidden ?? 0
            streamErrors = resp.errors
        } catch {
            bannerError = error.localizedDescription
        }
    }

    var activeHardwareProfile: HardwareProfile? {
        guard let cat = hardwareCatalog else { return nil }
        if settings.hardwareProfileId == "auto" || settings.hardwareProfileId.isEmpty {
            return cat.detected
        }
        return cat.profiles.first(where: { $0.id == settings.hardwareProfileId }) ?? cat.detected
    }

    var availableLanguages: [String] {
        var set = Set<String>()
        for s in availableStreams {
            for l in s.languages { set.insert(l) }
        }
        return ["All"] + set.sorted()
    }

    var filteredStreams: [StreamCandidate] {
        let filtered = availableStreams.filter { s in
            if filter4KOnly && s.resolutionRank < 4 { return false }
            if filter1080pOnly && s.quality != "1080p" { return false }
            if filterDVOnly && !(s.hdrTag?.contains("DV") ?? false) { return false }
            if filterHDR10Only && !(s.hdrTag?.contains("HDR10") ?? false) { return false }
            if filterAtmosOnly && !(s.audioTag?.contains("Atmos") ?? false) { return false }
            if filterCachedOnly {
                let isCached = s.url != nil && (s.providerKind == "debrid" || s.title.localizedCaseInsensitiveContains("cached") || s.title.contains("⚡"))
                if !isCached { return false }
            }
            if filterLanguage != "All" && !s.languages.contains(filterLanguage) { return false }
            if filterMaxSizeGB > 0, let sz = s.sizeGb, sz > filterMaxSizeGB { return false }
            return true
        }
        switch streamSortMode {
        case .bestMatch:
            return filtered
        case .fastestP2P:
            return filtered.sorted { a, b in
                let score: (StreamCandidate) -> Double = { s in
                    if s.url != nil { return 10_000.0 + Double(s.resolutionRank * 10) }
                    let seeds = Double(s.seeders ?? 0)
                    let gb = max(s.sizeGb ?? 15.0, 1.0)
                    return (seeds / gb) * 10.0 + sqrt(seeds) * 3.0 + Double(s.resolutionRank * 2)
                }
                return score(a) > score(b)
            }
        case .resolution:
            return filtered.sorted {
                if $0.resolutionRank != $1.resolutionRank { return $0.resolutionRank > $1.resolutionRank }
                if $0.hdrRank != $1.hdrRank { return $0.hdrRank > $1.hdrRank }
                return $0.audioRank > $1.audioRank
            }
        case .size:
            return filtered.sorted { ($0.sizeGb ?? 0) > ($1.sizeGb ?? 0) }
        case .provider:
            return filtered.sorted { $0.providerName.localizedCaseInsensitiveCompare($1.providerName) == .orderedAscending }
        }
    }

    func resetStreamFilters() {
        filter4KOnly = false
        filter1080pOnly = false
        filterDVOnly = false
        filterHDR10Only = false
        filterAtmosOnly = false
        filterCachedOnly = false
        filterLanguage = "All"
        filterMaxSizeGB = 0
    }

    func isSavedInMyList(_ imdbId: String) -> Bool {
        myList.contains { $0.imdbId == imdbId }
    }

    func toggleMyList(imdbId: String, type: String, name: String, poster: String?, background: String?, year: String?) {
        Task {
            do {
                if isSavedInMyList(imdbId) {
                    try await proxy.removeFromMyList(imdbId: imdbId)
                    myList.removeAll { $0.imdbId == imdbId }
                } else {
                    let saved = SavedItem(
                        imdbId: imdbId,
                        type: type,
                        name: name,
                        poster: poster,
                        background: background,
                        year: year,
                        addedAt: 0
                    )
                    myList = try await proxy.addToMyList(saved)
                }
            } catch {
                bannerError = error.localizedDescription
            }
        }
    }

    func toggleMyList(_ details: MediaDetails) {
        toggleMyList(imdbId: details.id, type: details.type, name: details.name, poster: details.poster, background: details.background, year: details.year)
    }

    func moveHomeShelf(at index: Int, direction: Int) {
        let target = index + direction
        guard target >= 0 && target < settings.homeShelves.count else { return }
        settings.homeShelves.swapAt(index, target)
        for idx in settings.homeShelves.indices {
            settings.homeShelves[idx].order = idx
        }
    }

    func runTwoWaySync() async {
        bannerInfo = "Syncing Trakt / AniList…"
        do {
            let res = try await proxy.runTwoWaySync()
            syncStatus = try? await proxy.fetchSyncStatus()
            await loadHome()
            if res.errors.isEmpty {
                bannerInfo = "Synced: \(res.pulledWatchlist) watchlist, \(res.pulledProgress) progress, \(res.flushedScrobbles) queued."
            } else {
                bannerInfo = nil
                bannerError = res.errors.joined(separator: " | ")
            }
        } catch {
            bannerInfo = nil
            bannerError = error.localizedDescription
        }
    }

    // MARK: - Playback Launch

    func playStreamCandidate(_ candidate: StreamCandidate, resumeSeconds: Double = 0) {
        guard let details = selectedDetails else { return }
        // Use the server's hardware-filtered stream list for failover so local UI chips
        // (resolution/size/language filters) never drop a valid fallback stream.
        let fallbacks = availableStreams.filter { $0.id != candidate.id && ($0.url?.isEmpty == false) }
        let context = PlaybackContext(
            title: details.name,
            imdbId: details.id,
            mediaType: details.type,
            poster: details.poster,
            season: selectedEpisode?.season,
            episode: selectedEpisode?.episode,
            episodeTitle: selectedEpisode?.title,
            allEpisodes: details.episodes,
            isHlsDirect: candidate.isHls,
            headers: candidate.headers,
            initialSeekSeconds: resumeSeconds,
            fallbackCandidates: fallbacks
        )

        if let directURL = candidate.url, !directURL.isEmpty {
            launchPlayer(url: directURL, context: context)
            return
        }

        if let hash = candidate.infoHash, !hash.isEmpty {
            let gen = beginLaunchIntent()
            bannerInfo = "Resolving magnet via Debrid / TorrServer…"
            Task {
                do {
                    let resolved = try await proxy.resolveMagnet(
                        infoHash: hash,
                        name: details.name,
                        fileIdx: candidate.fileIdx,
                        sources: candidate.sources ?? []
                    )
                    guard isLaunchIntentCurrent(gen), !Task.isCancelled else {
                        if bannerInfo == "Resolving magnet via Debrid / TorrServer…" { bannerInfo = nil }
                        return
                    }
                    bannerInfo = nil
                    var ctx = context
                    ctx.isHlsDirect = resolved.url.lowercased().contains(".m3u8")
                    launchPlayer(url: resolved.url, context: ctx)
                } catch {
                    guard isLaunchIntentCurrent(gen) else { return }
                    bannerInfo = nil
                    bannerError = error.localizedDescription
                }
            }
        }
    }

    func playQuickURL(_ raw: String) {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }

        if trimmed.lowercased().hasPrefix("magnet:") {
            let gen = beginLaunchIntent()
            bannerInfo = "Resolving magnet link…"
            Task {
                do {
                    let resolved = try await proxy.resolveMagnet(magnet: trimmed)
                    guard isLaunchIntentCurrent(gen), !Task.isCancelled else {
                        if bannerInfo == "Resolving magnet link…" { bannerInfo = nil }
                        return
                    }
                    bannerInfo = nil
                    let isHls = resolved.url.lowercased().contains(".m3u8")
                    launchPlayer(url: resolved.url, context: .direct(title: resolved.filename ?? "Magnet Stream", isHls: isHls))
                } catch {
                    guard isLaunchIntentCurrent(gen) else { return }
                    bannerInfo = nil
                    bannerError = error.localizedDescription
                }
            }
            return
        }

        let isHls = trimmed.lowercased().contains(".m3u8")
        launchPlayer(url: trimmed, context: .direct(title: URL(string: trimmed)?.lastPathComponent ?? "Direct Stream", isHls: isHls))
    }

    func findLocalDownload(imdbId: String?, season: Int? = nil, episode: Int? = nil) -> DownloadRecord? {
        guard let imdbId = imdbId?.trimmingCharacters(in: .whitespacesAndNewlines), !imdbId.isEmpty else {
            return nil
        }
        return downloads.first { dl in
            dl.status == "completed"
                && dl.imdbId == imdbId
                && dl.season == season
                && dl.episode == episode
                && FileManager.default.fileExists(atPath: dl.outputPath)
        }
    }

    func handleIncomingURL(_ url: URL) {
        if url.isFileURL {
            let ext = url.pathExtension.lowercased()
            let allowed = ["mkv", "mp4", "mov", "m4v", "m3u8"]
            guard allowed.contains(ext) else {
                bannerError = "Unsupported file type: .\(ext)"
                return
            }
            let isHls = ext == "m3u8"
            launchPlayer(url: url.absoluteString, context: .direct(title: url.lastPathComponent, isHls: isHls))
            return
        }

        let scheme = url.scheme?.lowercased() ?? ""
        if scheme == "magnet" {
            pendingExternalMagnet = url.absoluteString
            return
        }

        if scheme == "prismplayer" {
            let host = url.host?.lowercased() ?? ""
            let comps = URLComponents(url: url, resolvingAgainstBaseURL: false)
            let q = { (name: String) -> String? in
                comps?.queryItems?.first(where: { $0.name == name })?.value
            }
            if host == "play", let target = q("url"), !target.isEmpty {
                if target.lowercased().hasPrefix("magnet:") {
                    pendingExternalMagnet = target
                } else {
                    playQuickURL(target)
                }
            } else if host == "open", let id = q("id"), !id.isEmpty {
                let mediaType = q("type") ?? "movie"
                openDetails(type: mediaType, id: id)
            }
        }
    }

    func confirmExternalMagnet() {
        guard let magnet = pendingExternalMagnet else { return }
        pendingExternalMagnet = nil
        playQuickURL(magnet)
    }

    func playInstantItem(_ item: CatalogItem) {
        if let local = findLocalDownload(imdbId: item.id, season: nil, episode: nil) {
            playLocalDownload(local)
            return
        }
        let gen = beginLaunchIntent()
        bannerInfo = "Finding best stream for \(item.name)…"
        Task {
            do {
                let live = HardwareMonitor.currentDisplayInfo()
                let resp = try await proxy.fetchStreams(
                    type: item.type,
                    imdbId: item.id,
                    title: item.name,
                    year: item.year.flatMap { Int($0.prefix(4)) },
                    displayMaxHeight: settings.hardwareAdaptDisplay ? live.maxRecommendedHeight : nil,
                    displayHdr: settings.hardwareAdaptDisplay ? HardwareMonitor.displaySupportsHDR(live) : nil
                )
                guard isLaunchIntentCurrent(gen), !Task.isCancelled else {
                    if bannerInfo?.hasPrefix("Finding best stream") == true { bannerInfo = nil }
                    return
                }
                bannerInfo = nil
                guard !resp.streams.isEmpty else {
                    openDetails(type: item.type, id: item.id)
                    return
                }
                let recIdx = resp.recommendedStreamIndex.flatMap { $0 < resp.streams.count ? $0 : nil } ?? 0
                let best = resp.streams[recIdx]
                var ctx = PlaybackContext(
                    title: item.name,
                    imdbId: item.id,
                    mediaType: item.type,
                    poster: item.poster,
                    season: nil,
                    episode: nil,
                    episodeTitle: nil,
                    allEpisodes: [],
                    isHlsDirect: best.isHls,
                    headers: best.headers,
                    initialSeekSeconds: 0,
                    fallbackCandidates: resp.streams
                )
                if let u = best.url, !u.isEmpty {
                    launchPlayer(url: u, context: ctx)
                } else if let hash = best.infoHash, !hash.isEmpty {
                    let resolved = try await proxy.resolveMagnet(
                        infoHash: hash,
                        fileIdx: best.fileIdx,
                        sources: best.sources ?? []
                    )
                    guard isLaunchIntentCurrent(gen), !Task.isCancelled else { return }
                    ctx.isHlsDirect = resolved.url.lowercased().contains(".m3u8")
                    launchPlayer(url: resolved.url, context: ctx)
                } else {
                    openDetails(type: item.type, id: item.id)
                }
            } catch {
                guard isLaunchIntentCurrent(gen) else { return }
                bannerInfo = nil
                bannerError = error.localizedDescription
            }
        }
    }

    func playContinueWatching(_ item: WatchProgress) {
        if let local = findLocalDownload(imdbId: item.imdbId, season: item.season, episode: item.episode) {
            let ctx = PlaybackContext(
                title: item.title,
                imdbId: item.imdbId,
                mediaType: item.type,
                poster: item.poster,
                season: item.season,
                episode: item.episode,
                episodeTitle: item.episodeTitle,
                allEpisodes: [],
                isHlsDirect: false,
                headers: [:],
                initialSeekSeconds: item.positionSeconds
            )
            launchPlayer(url: URL(fileURLWithPath: local.outputPath).absoluteString, context: ctx)
            return
        }
        if let url = item.streamUrl, !url.isEmpty {
            let ctx = PlaybackContext(
                title: item.title,
                imdbId: item.imdbId,
                mediaType: item.type,
                poster: item.poster,
                season: item.season,
                episode: item.episode,
                episodeTitle: item.episodeTitle,
                allEpisodes: [],
                isHlsDirect: url.lowercased().contains(".m3u8"),
                headers: [:],
                initialSeekSeconds: item.positionSeconds
            )
            launchPlayer(url: url, context: ctx)
        } else {
            openDetails(type: item.type, id: item.imdbId)
        }
    }

    func playIptvChannel(_ channel: IptvChannel) {
        let ctx = PlaybackContext.direct(title: channel.name, isHls: true, headers: channel.headers)
        launchPlayer(url: channel.url, context: ctx)
    }

    func playLocalDownload(_ dl: DownloadRecord) {
        let fileURL = URL(fileURLWithPath: dl.outputPath).absoluteString
        launchPlayer(url: fileURL, context: .direct(title: dl.title, isHls: false))
    }

    private func playEpisodeFromDrawer(episode: EpisodeInfo, currentContext: PlaybackContext) {
        guard let imdbId = currentContext.imdbId else { return }
        selectedEpisode = episode
        selectedSeason = episode.season
        let gen = beginLaunchIntent()
        bannerInfo = "Finding streams for S\(episode.season)E\(episode.episode)…"
        Task {
            do {
                let resp = try await proxy.fetchStreams(type: "series", imdbId: imdbId, season: episode.season, episode: episode.episode)
                guard isLaunchIntentCurrent(gen), !Task.isCancelled else {
                    if bannerInfo?.hasPrefix("Finding streams for") == true { bannerInfo = nil }
                    return
                }
                bannerInfo = nil
                guard let first = resp.streams.first(where: { $0.url != nil }) else {
                    bannerError = "No directly playable streams found for S\(episode.season)E\(episode.episode)."
                    return
                }
                var ctx = currentContext
                ctx.season = episode.season
                ctx.episode = episode.episode
                ctx.episodeTitle = episode.title
                ctx.isHlsDirect = first.isHls
                ctx.headers = first.headers
                ctx.initialSeekSeconds = 0
                ctx.fallbackCandidates = resp.streams.filter { $0.id != first.id && ($0.url?.isEmpty == false) }
                launchPlayer(url: first.url!, context: ctx)
            } catch {
                guard isLaunchIntentCurrent(gen) else { return }
                bannerInfo = nil
                bannerError = error.localizedDescription
            }
        }
    }

    /// Invalidates pending async launch work (magnet resolve, Instant Play, episode drawer).
    @discardableResult
    private func beginLaunchIntent() -> Int {
        launchGeneration += 1
        return launchGeneration
    }

    private func isLaunchIntentCurrent(_ gen: Int) -> Bool {
        gen == launchGeneration
    }

    private func launchPlayer(url: String, context: PlaybackContext, fromFailover: Bool = false) {
        // Ignore duplicate taps on the same entry while its session is still starting.
        if isShowingPlayer && playerVM.isLoading && playerVM.urlInput == url {
            return
        }
        launchGeneration += 1
        miniPlayer.close()
        isMiniPlayerOpen = false
        isShowingPlayer = true
        playerVM.urlInput = url
        playerVM.startStream(url, context: context, fromFailover: fromFailover)
    }

    func closePlayerOverlay() {
        launchGeneration += 1
        playerVM.dismissPlayer()
        miniPlayer.close()
        isMiniPlayerOpen = false
        isShowingPlayer = false
        Task {
            if let cw = try? await proxy.fetchContinueWatching() {
                continueWatching = cw
            }
        }
    }

    func detachToMiniPlayer() {
        isShowingPlayer = false
        isMiniPlayerOpen = true
        miniPlayer.show(playerVM: playerVM)
    }

    func expandFromMiniPlayer() {
        miniPlayer.close()
        isMiniPlayerOpen = false
        isShowingPlayer = true
    }

    // MARK: - IPTV

    func loadIptvPlaylists() async {
        if let list = try? await proxy.listIptvPlaylists() {
            iptvPlaylists = list
            if selectedPlaylistId == nil, let first = list.first {
                selectedPlaylistId = first.id
                await loadIptvChannels(playlistId: first.id)
            }
        }
    }

    func addIptvPlaylist() async {
        let name = newIptvName.trimmingCharacters(in: .whitespacesAndNewlines)
        let url = newIptvUrl.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty, !url.isEmpty else { return }
        isLoadingIptv = true
        defer { isLoadingIptv = false }
        do {
            let pl = try await proxy.addIptvPlaylist(name: name, url: url)
            iptvPlaylists.append(pl)
            newIptvName = ""
            newIptvUrl = ""
            selectedPlaylistId = pl.id
            await loadIptvChannels(playlistId: pl.id)
        } catch {
            bannerError = error.localizedDescription
        }
    }

    func deleteIptvPlaylist(_ id: String) async {
        try? await proxy.deleteIptvPlaylist(id: id)
        iptvPlaylists.removeAll { $0.id == id }
        if selectedPlaylistId == id {
            selectedPlaylistId = iptvPlaylists.first?.id
            iptvChannels = []
        }
    }

    func loadIptvChannels(playlistId: String) async {
        isLoadingIptv = true
        selectedPlaylistId = playlistId
        defer { isLoadingIptv = false }
        do {
            iptvChannels = try await proxy.fetchIptvChannels(playlistId: playlistId)
            iptvGroupFilter = "All"
        } catch {
            bannerError = error.localizedDescription
        }
    }

    var iptvGroups: [String] {
        ["All"] + Set(iptvChannels.map(\.group)).sorted()
    }

    var filteredIptvChannels: [IptvChannel] {
        let q = iptvFilter.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return iptvChannels.filter { ch in
            let groupOk = iptvGroupFilter == "All" || ch.group == iptvGroupFilter
            let qOk = q.isEmpty || ch.name.lowercased().contains(q) || ch.group.lowercased().contains(q)
            return groupOk && qOk
        }
    }

    // MARK: - Downloads

    /// Newest active/completed download record for a movie or a specific series episode.
    func latestDownload(imdbId: String?, season: Int? = nil, episode: Int? = nil) -> DownloadRecord? {
        guard let imdbId = imdbId?.trimmingCharacters(in: .whitespacesAndNewlines), !imdbId.isEmpty else {
            return nil
        }
        let matches = downloads.filter { dl in
            dl.imdbId == imdbId && dl.season == season && dl.episode == episode
        }
        return matches.first(where: { ["queued", "downloading", "paused", "completed"].contains($0.status) }) ?? matches.first
    }

    private func downloadableStreams(from streams: [StreamCandidate]) -> [StreamCandidate] {
        streams.filter { stream in
            let hasURL = !(stream.url ?? "").trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            let hasHash = !(stream.infoHash ?? "").trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            return hasURL || hasHash
        }
    }

    private func bestDownloadableStream(from streams: [StreamCandidate]) -> StreamCandidate? {
        downloadableStreams(from: streams).first
    }

    private func releaseYear(_ year: String?) -> Int? {
        Self.releaseYear(year)
    }

    private nonisolated static func releaseYear(_ year: String?) -> Int? {
        guard let year else { return nil }
        return Int(year.prefix(4))
    }

    private nonisolated static func isHlsURL(_ url: String) -> Bool {
        URL(string: url)?.path.lowercased().hasSuffix(".m3u8") ?? false
    }

    private nonisolated static func downloadGroupID(seriesID: String, season: Int) -> String {
        "\(seriesID):s\(season)"
    }

    private nonisolated static func buildDownloadTitle(details: MediaDetails, episode: EpisodeInfo?, quality: String) -> String {
        let q = quality.trimmingCharacters(in: .whitespacesAndNewlines)
        let qualitySuffix = q.isEmpty ? "" : " [\(q)]"
        if let ep = episode {
            let code = String(format: "S%02dE%02d", ep.season, ep.episode)
            return "\(details.name) \(code) - \(ep.title)\(qualitySuffix)"
        }
        return "\(details.name)\(qualitySuffix)"
    }

    private func resolveDownloadSource(
        stream: StreamCandidate,
        details: MediaDetails
    ) async throws -> (url: String, mode: String, headers: [String: String]) {
        try await Self.resolveDownloadSource(proxy: proxy, stream: stream, detailsName: details.name)
    }

    private nonisolated static func resolveDownloadSource(
        proxy: ProxyClient,
        stream: StreamCandidate,
        detailsName: String
    ) async throws -> (url: String, mode: String, headers: [String: String]) {
        if let raw = stream.url?.trimmingCharacters(in: .whitespacesAndNewlines), !raw.isEmpty {
            return (raw, stream.isHls ? "hls" : "direct", stream.headers)
        }
        if let hash = stream.infoHash?.trimmingCharacters(in: .whitespacesAndNewlines), !hash.isEmpty {
            let resolved = try await proxy.resolveMagnet(
                infoHash: hash,
                name: detailsName,
                fileIdx: stream.fileIdx,
                sources: stream.sources ?? []
            )
            let mode = (stream.isHls || isHlsURL(resolved.url)) ? "hls" : "direct"
            return (resolved.url, mode, stream.headers)
        }
        throw DownloadPreparationError.noStream
    }

    private nonisolated static func pickDownloadableStream(from streams: [StreamCandidate]) -> StreamCandidate? {
        streams.first(where: { !($0.url ?? "").isEmpty })
            ?? streams.first(where: { !($0.infoHash ?? "").isEmpty })
    }

    @discardableResult
    private func enqueueResolvedDownload(
        stream: StreamCandidate,
        details: MediaDetails,
        episode: EpisodeInfo?,
        announce: Bool,
        refresh: Bool
    ) async -> DownloadRecord? {
        let season = episode?.season
        let episodeNumber = episode?.episode
        if let existing = latestDownload(imdbId: details.id, season: season, episode: episodeNumber),
           ["queued", "downloading", "paused", "completed"].contains(existing.status) {
            if announce {
                bannerInfo = existing.status == "completed"
                    ? "Already downloaded: \(existing.title)"
                    : "Already in Downloads: \(existing.title)"
            }
            return existing
        }
        do {
            let source = try await resolveDownloadSource(stream: stream, details: details)
            let title = Self.buildDownloadTitle(details: details, episode: episode, quality: stream.quality)
            let isEpisode = episode != nil
            let record = try await proxy.enqueueDownload(
                title: title,
                url: source.url,
                headers: source.headers,
                mode: source.mode,
                imdbId: details.id,
                mediaType: isEpisode ? "episode" : "movie",
                season: season,
                episode: episodeNumber,
                seriesId: isEpisode ? details.id : nil,
                seriesTitle: isEpisode ? details.name : nil,
                poster: details.poster,
                year: releaseYear(details.year),
                groupId: isEpisode ? Self.downloadGroupID(seriesID: details.id, season: season ?? 0) : nil
            )
            if refresh {
                await refreshDownloads()
            } else {
                downloads.insert(record, at: 0)
            }
            if announce {
                bannerInfo = "Added '\(title)' to Downloads"
            }
            return record
        } catch {
            if announce {
                bannerError = error.localizedDescription
            }
            return nil
        }
    }

    /// Download a chosen stream for a movie or the selected/current episode.
    func downloadStream(_ stream: StreamCandidate, details: MediaDetails, episode: EpisodeInfo? = nil) {
        Task {
            _ = await enqueueResolvedDownload(
                stream: stream,
                details: details,
                episode: episode,
                announce: true,
                refresh: true
            )
        }
    }

    /// Confirm a stream from the quick movie download sheet.
    func downloadPickedStream(_ stream: StreamCandidate, details: MediaDetails) {
        isShowingDownloadPicker = false
        downloadStream(stream, details: details)
    }

    /// Hero Download button: use the top hardware-profile-matched stream, or ask the
    /// user to pick when several valid streams exist for a movie.
    func downloadSelected(details: MediaDetails) {
        let episode = details.type == "series" ? selectedEpisode : nil
        let valid = downloadableStreams(from: filteredStreams)
        if valid.isEmpty {
            if details.type == "series", let episode {
                downloadEpisode(episode, details: details)
                return
            }
            bannerError = "No downloadable stream found. Refresh streams and try again."
            return
        }
        if valid.count == 1 || details.type == "series" {
            downloadStream(valid[0], details: details, episode: episode)
            return
        }
        downloadPickerStreams = valid
        isShowingDownloadPicker = true
    }

    private struct PreparedEpisodeDownload {
        let stream: StreamCandidate
        let url: String
        let mode: String
        let headers: [String: String]
    }

    /// Off-main-actor episode resolution: fetch streams (Hardware Profile filtered),
    /// pick the best downloadable source, and resolve P2P/Debrid links.
    private nonisolated static func prepareEpisodeDownload(
        proxy: ProxyClient,
        details: MediaDetails,
        episode: EpisodeInfo,
        year: Int?,
        displayMaxHeight: Int?,
        displayHdr: Bool?
    ) async -> PreparedEpisodeDownload? {
        do {
            let resp = try await proxy.fetchStreams(
                type: "series",
                imdbId: details.id,
                season: episode.season,
                episode: episode.episode,
                title: details.name,
                year: year,
                displayMaxHeight: displayMaxHeight,
                displayHdr: displayHdr
            )
            guard let stream = pickDownloadableStream(from: resp.streams) else { return nil }
            let source = try await resolveDownloadSource(
                proxy: proxy,
                stream: stream,
                detailsName: details.name
            )
            return PreparedEpisodeDownload(stream: stream, url: source.url, mode: source.mode, headers: source.headers)
        } catch {
            return nil
        }
    }

    /// Fetch streams for one episode and download the best available source.
    func downloadEpisode(_ episode: EpisodeInfo, details: MediaDetails) {
        let season = episode.season
        let episodeNumber = episode.episode
        if let existing = latestDownload(imdbId: details.id, season: season, episode: episodeNumber),
           ["queued", "downloading", "paused", "completed"].contains(existing.status) {
            bannerInfo = existing.status == "completed"
                ? "Already downloaded: \(existing.title)"
                : "Already in Downloads: \(existing.title)"
            return
        }
        let code = String(format: "S%02dE%02d", season, episodeNumber)
        Task {
            bannerInfo = "Finding downloadable stream for \(code)…"
            do {
                let resp = try await proxy.fetchStreams(
                    type: "series",
                    imdbId: details.id,
                    season: season,
                    episode: episodeNumber,
                    title: details.name,
                    year: releaseYear(details.year)
                )
                guard let stream = bestDownloadableStream(from: resp.streams) else {
                    bannerInfo = nil
                    bannerError = "No downloadable stream found for \(code)."
                    return
                }
                bannerInfo = nil
                _ = await enqueueResolvedDownload(
                    stream: stream,
                    details: details,
                    episode: episode,
                    announce: true,
                    refresh: true
                )
            } catch {
                bannerInfo = nil
                bannerError = error.localizedDescription
            }
        }
    }

    /// Queue every episode in one season.
    func downloadSeason(_ season: Int, details: MediaDetails) {
        let episodes = details.episodes.filter { $0.season == season }
        guard !episodes.isEmpty else {
            bannerError = "Season \(season) has no episodes to download."
            return
        }
        startDownloadBatch(details: details, episodes: episodes, batchLabel: "Season \(season)", successLabel: "Season \(season)")
    }

    /// Queue every episode in every season of a series.
    func downloadSeries(_ details: MediaDetails) {
        guard !details.episodes.isEmpty else {
            bannerError = "This series has no episodes to download."
            return
        }
        startDownloadBatch(details: details, episodes: details.episodes, batchLabel: "Series", successLabel: details.name)
    }

    private func startDownloadBatch(
        details: MediaDetails,
        episodes: [EpisodeInfo],
        batchLabel: String,
        successLabel: String
    ) {
        guard downloadBatchProgress == nil else {
            bannerInfo = "A download batch is already running."
            return
        }
        let ordered = episodes.sorted {
            if $0.season != $1.season { return $0.season < $1.season }
            return $0.episode < $1.episode
        }
        let existingKeys = Set(downloads.compactMap { dl -> String? in
            guard dl.imdbId == details.id,
                  ["queued", "downloading", "paused", "completed"].contains(dl.status),
                  let s = dl.season, let e = dl.episode else { return nil }
            return "\(s)-\(e)"
        })
        let proxy = self.proxy
        let displayOverride: (Int?, Bool?) = {
            guard settings.hardwareAdaptDisplay else { return (nil, nil) }
            let d = HardwareMonitor.currentDisplayInfo()
            return (d.maxRecommendedHeight, HardwareMonitor.displaySupportsHDR(d))
        }()
        let year = releaseYear(details.year)
        let total = ordered.count
        downloadBatchProgress = "\(batchLabel): 0/\(total)"

        downloadBatchTask = Task { [weak self] in
            guard let self else { return }
            var queued = 0
            var skipped = 0
            var unavailable = 0
            for (index, episode) in ordered.enumerated() {
                if Task.isCancelled { break }
                let code = String(format: "S%02dE%02d", episode.season, episode.episode)
                self.downloadBatchProgress = "\(batchLabel): \(index + 1)/\(total) • \(code)"
                if existingKeys.contains("\(episode.season)-\(episode.episode)") {
                    skipped += 1
                    continue
                }
                let prepared = await Task.detached(priority: .utility) {
                    await AppState.prepareEpisodeDownload(
                        proxy: proxy,
                        details: details,
                        episode: episode,
                        year: year,
                        displayMaxHeight: displayOverride.0,
                        displayHdr: displayOverride.1
                    )
                }.value
                if Task.isCancelled { break }
                guard let prepared else {
                    unavailable += 1
                    continue
                }
                do {
                    let title = AppState.buildDownloadTitle(
                        details: details,
                        episode: episode,
                        quality: prepared.stream.quality
                    )
                    _ = try await proxy.enqueueDownload(
                        title: title,
                        url: prepared.url,
                        headers: prepared.headers,
                        mode: prepared.mode,
                        imdbId: details.id,
                        mediaType: "episode",
                        season: episode.season,
                        episode: episode.episode,
                        seriesId: details.id,
                        seriesTitle: details.name,
                        poster: details.poster,
                        year: year,
                        groupId: AppState.downloadGroupID(seriesID: details.id, season: episode.season)
                    )
                    queued += 1
                } catch {
                    unavailable += 1
                }
            }
            self.downloadBatchProgress = nil
            self.downloadBatchTask = nil
            if Task.isCancelled {
                self.bannerInfo = "Stopped remaining downloads."
                await self.refreshDownloads()
                return
            }
            let summary: String
            if queued > 0 && skipped == 0 && unavailable == 0 {
                summary = "Queued \(queued) episodes for \(successLabel)"
            } else {
                var parts: [String] = []
                if queued > 0 { parts.append("\(queued) queued") }
                if skipped > 0 { parts.append("\(skipped) already in Downloads") }
                if unavailable > 0 { parts.append("\(unavailable) unavailable") }
                if parts.isEmpty { parts.append("No new episodes were queued for \(successLabel)") }
                summary = parts.joined(separator: ", ")
            }
            if queued > 0 || skipped > 0 {
                self.bannerInfo = summary
            } else {
                self.bannerError = summary
            }
            await self.refreshDownloads()
        }
    }

    func enqueueDownload(
        title: String,
        url: String,
        headers: [String: String],
        mode: String,
        imdbId: String? = nil,
        mediaType: String? = nil,
        season: Int? = nil,
        episode: Int? = nil
    ) {
        Task {
            do {
                _ = try await proxy.enqueueDownload(
                    title: title,
                    url: url,
                    headers: headers,
                    mode: mode,
                    imdbId: imdbId,
                    mediaType: mediaType,
                    season: season,
                    episode: episode
                )
                bannerInfo = "Added '\(title)' to Downloads"
                await refreshDownloads()
            } catch {
                bannerError = error.localizedDescription
            }
        }
    }

    func refreshDownloads() async {
        if let list = try? await proxy.listDownloads() {
            downloads = list
        }
        downloadsStorage = await proxy.fetchDownloadsStorage()
    }

    func pauseDownload(_ id: String) {
        Task {
            try? await proxy.pauseDownload(id: id)
            await refreshDownloads()
        }
    }

    func resumeDownload(_ id: String) {
        Task {
            _ = try? await proxy.resumeDownload(id: id)
            await refreshDownloads()
        }
    }

    func deleteDownload(_ id: String, removeFile: Bool) {
        Task {
            try? await proxy.deleteDownload(id: id, removeFile: removeFile)
            await refreshDownloads()
        }
    }

    /// Pause every queued/downloading item in a season or series group.
    func pauseDownloadGroup(_ items: [DownloadRecord]) {
        let ids = items
            .filter { $0.status == "queued" || $0.status == "downloading" }
            .map(\.id)
        guard !ids.isEmpty else { return }
        Task {
            for id in ids {
                try? await proxy.pauseDownload(id: id)
            }
            await refreshDownloads()
        }
    }

    /// Cancel the active batch resolver and delete all queued/paused/downloading items in a group.
    func cancelDownloadGroup(_ items: [DownloadRecord]) {
        downloadBatchTask?.cancel()
        let ids = items
            .filter { $0.status != "completed" && $0.status != "failed" }
            .map(\.id)
        guard !ids.isEmpty else { return }
        Task {
            for id in ids {
                try? await proxy.deleteDownload(id: id, removeFile: true)
            }
            await refreshDownloads()
        }
    }

    private func startDownloadsPolling() {
        downloadsPollTask?.cancel()
        downloadsPollTask = Task {
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 2_000_000_000)
                if selectedTab == .downloads || downloads.contains(where: { $0.status == "downloading" || $0.status == "queued" }) {
                    await refreshDownloads()
                }
            }
        }
    }

    // MARK: - Settings, Addons, Plugins, Providers

    func loadSettingsAndProviders() async {
        if var s = try? await proxy.fetchSettings() {
            // Hydrate Debrid & Media Server API keys from macOS Keychain when present.
            if let k = KeychainHelper.load(account: "real_debrid_api_key"), !k.isEmpty { s.realDebridApiKey = k }
            if let k = KeychainHelper.load(account: "alldebrid_api_key"), !k.isEmpty { s.alldebridApiKey = k }
            if let k = KeychainHelper.load(account: "premiumize_api_key"), !k.isEmpty { s.premiumizeApiKey = k }
            if let k = KeychainHelper.load(account: "debridlink_api_key"), !k.isEmpty { s.debridlinkApiKey = k }
            if let k = KeychainHelper.load(account: "torbox_api_key"), !k.isEmpty { s.torboxApiKey = k }
            if let k = KeychainHelper.load(account: "jellyfin_token"), !k.isEmpty { s.jellyfinToken = k }
            if let k = KeychainHelper.load(account: "emby_token"), !k.isEmpty { s.embyToken = k }
            if let k = KeychainHelper.load(account: "plex_token"), !k.isEmpty { s.plexToken = k }
            if let k = KeychainHelper.load(account: "tmdb_api_key"), !k.isEmpty { s.tmdbApiKey = k }
            if let k = KeychainHelper.load(account: "anilist_access_token"), !k.isEmpty { s.anilistAccessToken = k }
            if let k = KeychainHelper.load(account: "trakt_access_token"), !k.isEmpty { s.traktAccessToken = k }
            if let k = KeychainHelper.load(account: "trakt_refresh_token"), !k.isEmpty { s.traktRefreshToken = k }
            settings = s
            ramBufferInputText = "\(s.ramBufferLimitMb)"
            torrCacheInputText = "\(s.torrserverCacheMb)"
        }
        if let a = try? await proxy.listAddons() { addons = a }
        if let r = try? await proxy.listPluginRepos() { pluginRepos = r }
        if let p = try? await proxy.listProviders() { providers = p }
        if let hw = await proxy.fetchHardwareCatalog() { hardwareCatalog = hw }
        if let ts = try? await proxy.fetchTorrServerStatus() { torrServerStatus = ts }
        if settings.torrserverEnabled && settings.torrserverPrestart && torrServerStatus?.running == false {
            Task { await startTorrServer() }
        }
    }

    func refreshTorrServerStatus() async {
        if let ts = try? await proxy.fetchTorrServerStatus() {
            torrServerStatus = ts
        }
    }

    // MARK: - Memory & RAM Buffer (live hot-reload)

    var totalPhysicalMemoryMB: Double {
        Double(ProcessInfo.processInfo.physicalMemory) / (1024.0 * 1024.0)
    }

    /// Safe recommended HLS RAM ring for this Mac (16 GB -> 1024 MB).
    func recommendedRamBufferMb() -> Int {
        let totalGB = totalPhysicalMemoryMB / 1024.0
        if totalGB >= 32 { return 2048 }
        if totalGB >= 16 { return 1024 }
        if totalGB >= 8 { return 512 }
        return 256
    }

    /// Pushes buffer settings live to Rust rings / active AVPlayerItem / TorrServer.
    func pushBufferSettingsLive() {
        playerVM.applyBufferSettings(settings)
        bufferUpdateTask?.cancel()
        bufferUpdateTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 180_000_000)
            guard let self, !Task.isCancelled else { return }
            _ = try? await self.proxy.updateBufferSettings(
                ramBufferLimitMb: self.settings.ramBufferLimitMb,
                ramRewindPercent: self.settings.ramRewindPercent,
                avplayerForwardBufferSec: self.settings.avplayerForwardBufferSec,
                prebufferWhilePaused: self.settings.prebufferWhilePaused,
                torrserverCacheMb: self.settings.torrserverCacheMb
            )
        }
    }

    /// Persists per-output AirPods/Bluetooth vs. Speakers/Wired presets and audio
    /// settings to `state.json` without showing a settings-saved banner.
    func persistAudioSettingsDebounced() {
        audioSettingsSaveTask?.cancel()
        audioSettingsSaveTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 350_000_000)
            guard let self, !Task.isCancelled else { return }
            guard let saved = try? await self.proxy.saveSettings(self.settings) else { return }
            self.settings.spatialAudioMode = saved.spatialAudioMode
            self.settings.nightMode = saved.nightMode
            self.settings.pauseOnAirpodsDisconnect = saved.pauseOnAirpodsDisconnect
            self.settings.autoResumeAirpods = saved.autoResumeAirpods
            self.settings.audioOutputPresets = saved.audioOutputPresets
        }
    }

    func resetBufferSettingsToRecommended() {
        settings.ramBufferLimitMb = recommendedRamBufferMb()
        settings.ramRewindPercent = 15
        settings.avplayerForwardBufferSec = 90
        settings.torrserverCacheMb = 512
        settings.prebufferWhilePaused = true
        ramBufferInputText = "\(settings.ramBufferLimitMb)"
        torrCacheInputText = "\(settings.torrserverCacheMb)"
        ramBufferInputError = nil
        torrCacheInputError = nil
        pushBufferSettingsLive()
    }

    func copyDiagnostics() {
        Task {
            let ok = await DiagnosticsExporter.buildAndCopy(
                proxy: proxy,
                player: playerVM.player,
                metrics: playerVM.metricsTracker
            )
            if ok {
                bannerInfo = "Copied diagnostics to clipboard (secrets redacted)."
            } else {
                bannerError = "Could not copy diagnostics to clipboard."
            }
        }
    }

    func exportDiagnostics() {
        Task {
            if let saved = await DiagnosticsExporter.saveRedactedReport(
                proxy: proxy,
                player: playerVM.player,
                metrics: playerVM.metricsTracker
            ) {
                bannerInfo = "Exported redacted report to \(saved.lastPathComponent)."
            }
        }
    }

    func startTorrServer() async {
        isRestartingTorrServer = true
        defer { isRestartingTorrServer = false }
        do {
            torrServerStatus = try await proxy.startTorrServer()
        } catch {
            bannerError = error.localizedDescription
            await refreshTorrServerStatus()
        }
    }

    func restartTorrServer() async {
        isRestartingTorrServer = true
        defer { isRestartingTorrServer = false }
        do {
            torrServerStatus = try await proxy.restartTorrServer()
            bannerInfo = "TorrServer restarted."
        } catch {
            bannerError = error.localizedDescription
            await refreshTorrServerStatus()
        }
    }

    func saveSettings() async {
        isSavingSettings = true
        defer { isSavingSettings = false }
        do {
            // Persist secrets in macOS Keychain as well as sending to local proxy runtime.
            KeychainHelper.save(account: "real_debrid_api_key", secret: settings.realDebridApiKey)
            KeychainHelper.save(account: "alldebrid_api_key", secret: settings.alldebridApiKey)
            KeychainHelper.save(account: "premiumize_api_key", secret: settings.premiumizeApiKey)
            KeychainHelper.save(account: "debridlink_api_key", secret: settings.debridlinkApiKey)
            KeychainHelper.save(account: "torbox_api_key", secret: settings.torboxApiKey)
            KeychainHelper.save(account: "jellyfin_token", secret: settings.jellyfinToken)
            KeychainHelper.save(account: "emby_token", secret: settings.embyToken)
            KeychainHelper.save(account: "plex_token", secret: settings.plexToken)
            KeychainHelper.save(account: "tmdb_api_key", secret: settings.tmdbApiKey)
            KeychainHelper.save(account: "anilist_access_token", secret: settings.anilistAccessToken)
            KeychainHelper.save(account: "trakt_access_token", secret: settings.traktAccessToken)
            KeychainHelper.save(account: "trakt_refresh_token", secret: settings.traktRefreshToken)

            settings = try await proxy.saveSettings(settings)
            playerVM.applySettings(settings)
            providers = try await proxy.listProviders()
            bannerInfo = "Settings saved (API keys stored in macOS Keychain)."
        } catch {
            bannerError = error.localizedDescription
        }
    }

    func refreshPluginRepo(_ id: String) async {
        do {
            _ = try await proxy.refreshPluginRepo(id: id)
            await loadSettingsAndProviders()
            bannerInfo = "Plugin repository refreshed."
        } catch {
            bannerError = error.localizedDescription
        }
    }

    func toggleSinglePlugin(repoId: String, plugin: PluginEntry) async {
        _ = try? await proxy.toggleSinglePlugin(repoId: repoId, pluginId: plugin.id, enabled: !plugin.enabled)
        await loadSettingsAndProviders()
    }

    func testConnector(kind: String, serverUrl: String = "", apiKey: String) async {
        connectorTestStatus[kind] = (true, "Testing…")
        do {
            let res = try await proxy.testConnector(kind: kind, serverUrl: serverUrl, apiKey: apiKey)
            connectorTestStatus[kind] = (res.ok, res.message)
        } catch {
            connectorTestStatus[kind] = (false, error.localizedDescription)
        }
    }

    func addAddon() async {
        let url = newAddonUrl.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !url.isEmpty else { return }
        do {
            _ = try await proxy.addAddon(url: url)
            newAddonUrl = ""
            await loadSettingsAndProviders()
            bannerInfo = "Stremio addon installed."
        } catch {
            bannerError = error.localizedDescription
        }
    }

    func toggleAddon(_ addon: StremioAddon) async {
        _ = try? await proxy.toggleAddon(id: addon.id, enabled: !addon.enabled)
        await loadSettingsAndProviders()
    }

    func deleteAddon(_ id: String) async {
        try? await proxy.deleteAddon(id: id)
        await loadSettingsAndProviders()
    }

    func addSourceAuto() async {
        let url = sourceUrlInput.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !url.isEmpty else { return }
        isAddingSource = true
        sourceInstallMessage = nil
        repoInstallError = nil
        defer { isAddingSource = false }
        do {
            let res = try await proxy.addSourceAuto(url: url)
            sourceUrlInput = ""
            if let repo = res.repo {
                expandedRepoIds.insert(repo.id)
            }
            await loadSettingsAndProviders()
            sourceInstallMessage = (true, res.message)
            bannerInfo = res.message
        } catch {
            sourceInstallMessage = (false, error.localizedDescription)
            repoInstallError = error.localizedDescription
        }
    }

    func toggleExpandedRepo(_ id: String) {
        if expandedRepoIds.contains(id) {
            expandedRepoIds.remove(id)
        } else {
            expandedRepoIds.insert(id)
        }
    }

    func toggleExpandedConnector(_ id: String) {
        if expandedConnectorIds.contains(id) {
            expandedConnectorIds.remove(id)
        } else {
            expandedConnectorIds.insert(id)
        }
    }

    func addPluginRepo() async {
        let url = newRepoUrl.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !url.isEmpty else { return }
        repoInstallError = nil
        do {
            let repo = try await proxy.addPluginRepo(url: url)
            newRepoUrl = ""
            await loadSettingsAndProviders()
            bannerInfo = "Installed '\(repo.name)' (\(repo.plugins.count) plugins)."
        } catch {
            repoInstallError = error.localizedDescription
            bannerError = error.localizedDescription
        }
    }

    func runRepoDiagnostic(_ repo: PluginRepo) async {
        testingRepoIds.insert(repo.id)
        defer { testingRepoIds.remove(repo.id) }
        let sampleId = testLookupId.trimmingCharacters(in: .whitespacesAndNewlines)
        let lookup = sampleId.isEmpty ? "tt0133093" : sampleId
        do {
            let report = try await proxy.testRepo(url: repo.repoUrl, mediaType: "movie", id: lookup, runPlugins: true)
            repoDiagnostics[repo.id] = report
            for diag in report.plugins {
                pluginDiagnostics["\(repo.id):\(diag.pluginId)"] = diag
            }
            await loadSettingsAndProviders()
            if let err = report.parseError {
                bannerError = "\(repo.name): \(err)"
            } else {
                let total = report.plugins.reduce(0) { $0 + $1.normalizedCount }
                bannerInfo = "\(repo.name): tested \(report.plugins.count) plugin(s), \(total) stream(s) found."
            }
        } catch {
            bannerError = error.localizedDescription
        }
    }

    func runPluginDiagnostic(repoId: String, plugin: PluginEntry) async {
        let key = "\(repoId):\(plugin.id)"
        testingPluginKeys.insert(key)
        defer { testingPluginKeys.remove(key) }
        let sampleId = testLookupId.trimmingCharacters(in: .whitespacesAndNewlines)
        let lookup = sampleId.isEmpty ? "tt0133093" : sampleId
        do {
            let diag = try await proxy.testPlugin(repoId: repoId, pluginId: plugin.id, mediaType: "movie", id: lookup)
            pluginDiagnostics[key] = diag
            await loadSettingsAndProviders()
        } catch {
            bannerError = error.localizedDescription
        }
    }

    func openPluginLogs(repoId: String, plugin: PluginEntry) {
        let key = "\(repoId):\(plugin.id)"
        let diag = pluginDiagnostics[key]
        activeLogTitle = plugin.name
        if let d = diag {
            activeLogSummary = "\(pluginStatusLabel(d.status)) • \(d.elapsedMs) ms • \(d.rawCount) raw → \(d.normalizedCount) normalized"
            activeLogLines = d.logs
            activeLogError = d.error
        } else {
            let status = plugin.lastStatus ?? (plugin.enabled ? "ready" : "off")
            activeLogSummary = pluginStatusLabel(status)
            activeLogLines = plugin.lastLogs ?? []
            activeLogError = plugin.lastError
        }
        showPluginLogsSheet = true
    }

    func pluginStatusLabel(_ status: String) -> String {
        switch status.lowercased() {
        case "ready": return "Ready"
        case "zero_streams": return "0 Streams"
        case "js_error": return "JS Runtime Error"
        case "timeout": return "Timeout"
        case "fetch_error": return "Fetch Error"
        case "error": return "Parse Error"
        case "slow": return "Slow"
        default: return status.capitalized
        }
    }

    func togglePluginRepo(_ repo: PluginRepo) async {
        _ = try? await proxy.togglePluginRepo(id: repo.id, enabled: !repo.enabled)
        await loadSettingsAndProviders()
    }

    func deletePluginRepo(_ id: String) async {
        try? await proxy.deletePluginRepo(id: id)
        await loadSettingsAndProviders()
    }

    func moveProvider(at index: Int, direction: Int) async {
        let target = index + direction
        guard target >= 0 && target < providers.count else { return }
        providers.swapAt(index, target)
        if let updated = try? await proxy.updateProviders(providers) {
            providers = updated
        }
    }

    func toggleProvider(id: String) async {
        guard let idx = providers.firstIndex(where: { $0.id == id }) else { return }
        providers[idx].enabled.toggle()
        if let updated = try? await proxy.updateProviders(providers) {
            providers = updated
        }
        await loadSettingsAndProviders()
    }

    func shutdownSync() {
        searchDebounceTask?.cancel()
        downloadsPollTask?.cancel()
        bufferUpdateTask?.cancel()
        bufferUpdateTask = nil
        memoryPressureGuard?.stop()
        miniPlayer.close()
        playerVM.shutdownSync()
    }
}
