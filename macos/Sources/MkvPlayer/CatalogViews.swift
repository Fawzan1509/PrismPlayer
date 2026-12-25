import SwiftUI

private func matchPercentText(for rating: String?) -> String? {
    guard let rating, let val = Double(rating.trimmingCharacters(in: .whitespacesAndNewlines)), val > 0 else {
        return nil
    }
    let pct = min(99, max(60, Int((val * 10).rounded())))
    return "\(pct)% Match"
}

struct HomeView: View {
    @ObservedObject var appState: AppState
    @ObservedObject var vm: PlayerViewModel

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 28) {
                // Full-bleed Netflix Hero Billboard
                if let hero = appState.heroItem {
                    netflixHeroBillboard(hero)
                } else if appState.isLoadingHome {
                    Rectangle()
                        .fill(AIOTheme.card)
                        .frame(height: 440)
                }

                VStack(alignment: .leading, spacing: 28) {
                    // Compact Quick Open / Paste & Play bar
                    HStack(spacing: 10) {
                        Button {
                            appState.showCommandPalette = true
                        } label: {
                            HStack(spacing: 8) {
                                Image(systemName: "bolt.fill")
                                    .font(.system(size: 11, weight: .bold))
                                    .foregroundStyle(AIOTheme.accent)
                                Text("Quick open .mkv, .m3u8, Debrid HTTPS, or magnet link…")
                                    .font(.system(size: 12.5))
                                    .foregroundStyle(AIOTheme.textSecondary)
                                Spacer()
                                Text("⌘K")
                                    .font(.system(size: 10, weight: .bold, design: .monospaced))
                                    .foregroundStyle(AIOTheme.textTertiary)
                                    .padding(.horizontal, 6)
                                    .padding(.vertical, 2)
                                    .background(Color.white.opacity(0.08), in: RoundedRectangle(cornerRadius: 4))
                            }
                            .padding(.horizontal, 14)
                            .padding(.vertical, 9)
                            .aioCard(cornerRadius: AIOTheme.radiusMD)
                        }
                        .buttonStyle(.plain)

                        if let clip = vm.clipboardCandidateURL {
                            Button {
                                appState.playQuickURL(clip)
                            } label: {
                                HStack(spacing: 6) {
                                    Image(systemName: "doc.on.clipboard")
                                    Text("Paste & Play")
                                }
                                .font(.system(size: 12, weight: .semibold))
                                .foregroundStyle(.white)
                                .padding(.horizontal, 14)
                                .padding(.vertical, 9)
                                .background(AIOTheme.accent, in: RoundedRectangle(cornerRadius: AIOTheme.radiusMD, style: .continuous))
                            }
                            .buttonStyle(.plain)
                        }
                    }

                    let orderedShelves = appState.settings.homeShelves.filter(\.visible).sorted { $0.order < $1.order }
                    if orderedShelves.isEmpty {
                        homeShelfView(for: "continue_watching")
                        homeShelfView(for: "up_next")
                        homeShelfView(for: "my_list")
                        homeShelfView(for: "trending_movies")
                        homeShelfView(for: "trending_series")
                        homeShelfView(for: "anime")
                        homeShelfView(for: "live_tv")
                    } else {
                        ForEach(orderedShelves) { shelf in
                            homeShelfView(for: shelf.id)
                        }
                    }
                }
                .padding(.horizontal, 36)
                .padding(.bottom, 40)
            }
        }
        .ignoresSafeArea(edges: .top)
    }

    private func netflixHeroBillboard(_ item: CatalogItem) -> some View {
        ZStack(alignment: .bottomLeading) {
            Group {
                if let bg = item.background ?? item.poster, let url = URL(string: bg) {
                    DownsampledImage(url: url, maxPointDimension: 1000) {
                        AIOTheme.card
                    }
                } else {
                    AIOTheme.card
                }
            }
            .frame(height: 460)
            .frame(maxWidth: .infinity)
            .clipped()

            // Left vignette for text legibility
            LinearGradient(
                colors: [
                    AIOTheme.background.opacity(0.95),
                    AIOTheme.background.opacity(0.62),
                    AIOTheme.background.opacity(0.12),
                ],
                startPoint: .leading,
                endPoint: .trailing
            )

            // Bottom seamless fade into #141414 canvas
            LinearGradient(
                colors: [
                    AIOTheme.background,
                    AIOTheme.background.opacity(0.55),
                    .clear,
                ],
                startPoint: .bottom,
                endPoint: .center
            )

            // Top vignette for floating top nav bar
            LinearGradient(
                colors: [Color.black.opacity(0.65), .clear],
                startPoint: .top,
                endPoint: .center
            )

            VStack(alignment: .leading, spacing: 14) {
                HStack(spacing: 8) {
                    Text("P")
                        .font(.system(size: 16, weight: .black))
                        .foregroundStyle(AIOTheme.accent)
                    Text(item.type == "series" ? "S E R I E S" : "F I L M")
                        .font(.system(size: 11, weight: .bold))
                        .tracking(2.5)
                        .foregroundStyle(Color.white.opacity(0.85))
                }

                Text(item.name)
                    .font(.system(size: 42, weight: .black))
                    .foregroundStyle(.white)
                    .lineLimit(2)
                    .shadow(color: .black.opacity(0.6), radius: 8, y: 2)
                    .frame(maxWidth: 620, alignment: .leading)

                HStack(spacing: 10) {
                    if let match = matchPercentText(for: item.rating) {
                        Text(match)
                            .font(.system(size: 13.5, weight: .bold))
                            .foregroundStyle(AIOTheme.matchGreen)
                    }
                    if let y = item.year {
                        Text(y)
                            .font(.system(size: 13, weight: .medium))
                            .foregroundStyle(AIOTheme.textSecondary)
                    }
                    Text("4K")
                        .font(.system(size: 10, weight: .bold))
                        .foregroundStyle(Color.white.opacity(0.9))
                        .padding(.horizontal, 5)
                        .padding(.vertical, 1.5)
                        .overlay(RoundedRectangle(cornerRadius: 3).stroke(Color.white.opacity(0.45), lineWidth: 1))
                    Text("Dolby Vision")
                        .font(.system(size: 10, weight: .bold))
                        .foregroundStyle(Color.white.opacity(0.9))
                        .padding(.horizontal, 6)
                        .padding(.vertical, 1.5)
                        .overlay(RoundedRectangle(cornerRadius: 3).stroke(Color.white.opacity(0.45), lineWidth: 1))
                    Text("Atmos")
                        .font(.system(size: 10, weight: .bold))
                        .foregroundStyle(Color.white.opacity(0.9))
                        .padding(.horizontal, 5)
                        .padding(.vertical, 1.5)
                        .overlay(RoundedRectangle(cornerRadius: 3).stroke(Color.white.opacity(0.45), lineWidth: 1))
                }

                if let desc = item.description, !desc.isEmpty {
                    Text(desc)
                        .font(.system(size: 14, weight: .regular))
                        .foregroundStyle(Color.white.opacity(0.88))
                        .lineLimit(3)
                        .shadow(color: .black.opacity(0.7), radius: 4, y: 1)
                        .frame(maxWidth: 540, alignment: .leading)
                }

                HStack(spacing: 12) {
                    // Solid white Netflix Play button (Instant Play when enabled, else opens Details)
                    Button {
                        if appState.settings.instantPlay {
                            appState.playInstantItem(item)
                        } else {
                            appState.openDetails(type: item.type, id: item.id)
                        }
                    } label: {
                        HStack(spacing: 8) {
                            Image(systemName: "play.fill").font(.system(size: 14, weight: .bold))
                            Text(appState.settings.instantPlay ? "Instant Play" : "Play").font(.system(size: 15, weight: .bold))
                        }
                        .foregroundStyle(.black)
                        .padding(.horizontal, 24)
                        .padding(.vertical, 10)
                        .background(Color.white, in: RoundedRectangle(cornerRadius: 4, style: .continuous))
                    }
                    .buttonStyle(.plain)

                    // Translucent gray Netflix More Info button
                    Button {
                        appState.openDetails(type: item.type, id: item.id)
                    } label: {
                        HStack(spacing: 8) {
                            Image(systemName: "info.circle").font(.system(size: 15, weight: .semibold))
                            Text("More Info").font(.system(size: 15, weight: .semibold))
                        }
                        .foregroundStyle(.white)
                        .padding(.horizontal, 22)
                        .padding(.vertical, 10)
                        .background(Color.white.opacity(0.24), in: RoundedRectangle(cornerRadius: 4, style: .continuous))
                    }
                    .buttonStyle(.plain)

                    // Circular Netflix My List toggle
                    Button {
                        appState.toggleMyList(
                            imdbId: item.id,
                            type: item.type,
                            name: item.name,
                            poster: item.poster,
                            background: item.background,
                            year: item.year
                        )
                    } label: {
                        Image(systemName: appState.isSavedInMyList(item.id) ? "checkmark" : "plus")
                            .font(.system(size: 15, weight: .bold))
                            .foregroundStyle(.white)
                            .frame(width: 40, height: 40)
                            .background(Color.black.opacity(0.45), in: Circle())
                            .overlay(Circle().stroke(Color.white.opacity(0.65), lineWidth: 1.5))
                    }
                    .buttonStyle(.plain)
                    .help(appState.isSavedInMyList(item.id) ? "Remove from My List" : "Add to My List")
                }
                .padding(.top, 4)
            }
            .padding(.horizontal, 36)
            .padding(.bottom, 34)
        }
        .frame(height: 460)
    }

    @ViewBuilder
    private func homeShelfView(for shelfId: String) -> some View {
        switch shelfId {
        case "continue_watching":
            if !appState.continueWatching.isEmpty {
                shelfHeader("Continue Watching")
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 14) {
                        ForEach(appState.continueWatching) { item in
                            ContinueCard(
                                item: item,
                                isDownloaded: appState.findLocalDownload(imdbId: item.imdbId, season: item.season, episode: item.episode) != nil
                            ) {
                                appState.playContinueWatching(item)
                            } onRemove: {
                                Task {
                                    try? await appState.proxy.removeContinueWatching(key: item.key)
                                    appState.continueWatching.removeAll { $0.key == item.key }
                                }
                            }
                        }
                    }
                    .padding(.vertical, 4)
                }
            }
        case "up_next":
            if !appState.upNextItems.isEmpty {
                shelfHeader("New Episodes")
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 14) {
                        ForEach(appState.upNextItems) { ep in
                            PosterCard(
                                title: "\(ep.seriesName) • S\(ep.season)E\(ep.episode)",
                                subtitle: ep.episodeTitle,
                                posterURL: ep.poster,
                                badgeCount: 1,
                                isHovered: appState.hoveredPosterId == "up_\(ep.id)",
                                onHover: { appState.hoveredPosterId = $0 ? "up_\(ep.id)" : nil }
                            ) {
                                appState.openDetails(type: "series", id: ep.imdbId)
                            }
                        }
                    }
                    .padding(.vertical, 6)
                }
            }
        case "my_list":
            if !appState.myList.isEmpty {
                shelfHeader("My List")
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 14) {
                        ForEach(appState.myList) { saved in
                            PosterCard(
                                title: saved.name,
                                subtitle: saved.year ?? saved.type.capitalized,
                                posterURL: saved.poster,
                                badgeCount: appState.upNextBadges[saved.imdbId] ?? 0,
                                isHovered: appState.hoveredPosterId == "ml_\(saved.id)",
                                onHover: { appState.hoveredPosterId = $0 ? "ml_\(saved.id)" : nil }
                            ) {
                                appState.openDetails(type: saved.type, id: saved.imdbId)
                            }
                        }
                    }
                    .padding(.vertical, 6)
                }
            }
        case "trending_movies":
            shelfHeader("Top 10 Movies Today")
            if appState.popularMovies.isEmpty && appState.isLoadingHome {
                PosterSkeletonRow()
            } else {
                top10Row(Array(appState.popularMovies.prefix(10)), prefix: "topmv")
                if appState.popularMovies.count > 10 {
                    shelfHeader("Trending Movies")
                    posterRow(Array(appState.popularMovies.dropFirst(10)), prefix: "mv")
                }
            }
        case "trending_series":
            shelfHeader("Top 10 TV Shows Today")
            if appState.popularSeries.isEmpty && appState.isLoadingHome {
                PosterSkeletonRow()
            } else {
                top10Row(Array(appState.popularSeries.prefix(10)), prefix: "topsr")
                if appState.popularSeries.count > 10 {
                    shelfHeader("Popular TV Shows")
                    posterRow(Array(appState.popularSeries.dropFirst(10)), prefix: "sr")
                }
            }
        case "anime":
            if !appState.animeCatalog.isEmpty {
                shelfHeader("Anime")
                posterRow(appState.animeCatalog, prefix: "an")
            }
        case "live_tv":
            if !appState.iptvChannels.isEmpty {
                shelfHeader("Live TV Channels")
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 12) {
                        ForEach(appState.iptvChannels.prefix(16)) { ch in
                            Button {
                                appState.playIptvChannel(ch)
                            } label: {
                                VStack(alignment: .leading, spacing: 4) {
                                    HStack(spacing: 5) {
                                        Circle().fill(AIOTheme.accent).frame(width: 6, height: 6)
                                        Text("LIVE")
                                            .font(.system(size: 9.5, weight: .bold))
                                            .foregroundStyle(AIOTheme.accent)
                                    }
                                    Text(ch.name)
                                        .font(.system(size: 13, weight: .semibold))
                                        .foregroundStyle(AIOTheme.textPrimary)
                                        .lineLimit(1)
                                    Text(ch.group)
                                        .font(.system(size: 11))
                                        .foregroundStyle(AIOTheme.textTertiary)
                                        .lineLimit(1)
                                }
                                .frame(width: 184, alignment: .leading)
                                .padding(12)
                                .aioCard()
                            }
                            .buttonStyle(.plain)
                        }
                    }
                    .padding(.vertical, 4)
                }
            }
        default:
            EmptyView()
        }
    }

    private func top10Row(_ items: [CatalogItem], prefix: String) -> some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 18) {
                ForEach(Array(items.enumerated()), id: \.element.id) { idx, item in
                    let hid = "\(prefix)_\(item.id)"
                    Top10PosterCard(
                        rank: idx + 1,
                        item: item,
                        isHovered: appState.hoveredPosterId == hid,
                        onHover: { appState.hoveredPosterId = $0 ? hid : nil },
                        onTap: {
                            appState.openDetails(type: item.type, id: item.id)
                        }
                    )
                }
            }
            .padding(.vertical, 8)
            .padding(.horizontal, 4)
        }
    }

    private func posterRow(_ items: [CatalogItem], prefix: String) -> some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 14) {
                ForEach(items) { item in
                    let hid = "\(prefix)_\(item.id)"
                    PosterCard(
                        title: item.name,
                        subtitle: [item.year, item.rating.map { "★ \($0)" }].compactMap { $0 }.joined(separator: " • "),
                        posterURL: item.poster,
                        isHovered: appState.hoveredPosterId == hid,
                        onHover: { appState.hoveredPosterId = $0 ? hid : nil }
                    ) {
                        appState.openDetails(type: item.type, id: item.id)
                    }
                }
            }
            .padding(.vertical, 6)
            .padding(.horizontal, 4)
        }
    }

    private func shelfHeader(_ title: String) -> some View {
        Text(title)
            .font(.system(size: 18, weight: .bold))
            .foregroundStyle(AIOTheme.textPrimary)
    }
}

// MARK: - Netflix Category Browse View (TV Shows / Movies / Anime)

struct CategoryBrowseView: View {
    @ObservedObject var appState: AppState
    let title: String
    let items: [CatalogItem]
    let badgeLabel: String

    private let columns = [GridItem(.adaptive(minimum: 152, maximum: 180), spacing: 16)]

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 26) {
                if let featured = items.first {
                    ZStack(alignment: .bottomLeading) {
                        Group {
                            if let bg = featured.background ?? featured.poster, let url = URL(string: bg) {
                                DownsampledImage(url: url, maxPointDimension: 900) {
                                    AIOTheme.card
                                }
                            } else {
                                AIOTheme.card
                            }
                        }
                        .frame(height: 360)
                        .frame(maxWidth: .infinity)
                        .clipped()

                        LinearGradient(
                            colors: [AIOTheme.background.opacity(0.95), AIOTheme.background.opacity(0.45), .clear],
                            startPoint: .leading,
                            endPoint: .trailing
                        )
                        LinearGradient(
                            colors: [AIOTheme.background, AIOTheme.background.opacity(0.35), .clear],
                            startPoint: .bottom,
                            endPoint: .center
                        )

                        VStack(alignment: .leading, spacing: 12) {
                            HStack(spacing: 8) {
                                Text("P").font(.system(size: 15, weight: .black)).foregroundStyle(AIOTheme.accent)
                                Text(badgeLabel)
                                    .font(.system(size: 11, weight: .bold))
                                    .tracking(2.2)
                                    .foregroundStyle(Color.white.opacity(0.85))
                            }
                            Text(featured.name)
                                .font(.system(size: 36, weight: .black))
                                .foregroundStyle(.white)
                                .lineLimit(2)
                                .frame(maxWidth: 560, alignment: .leading)

                            if let desc = featured.description, !desc.isEmpty {
                                Text(desc)
                                    .font(.system(size: 13.5))
                                    .foregroundStyle(Color.white.opacity(0.85))
                                    .lineLimit(2)
                                    .frame(maxWidth: 520, alignment: .leading)
                            }

                            HStack(spacing: 12) {
                                Button {
                                    appState.openDetails(type: featured.type, id: featured.id)
                                } label: {
                                    HStack(spacing: 8) {
                                        Image(systemName: "play.fill").font(.system(size: 13, weight: .bold))
                                        Text("Play").font(.system(size: 14, weight: .bold))
                                    }
                                    .foregroundStyle(.black)
                                    .padding(.horizontal, 22)
                                    .padding(.vertical, 9)
                                    .background(Color.white, in: RoundedRectangle(cornerRadius: 4, style: .continuous))
                                }
                                .buttonStyle(.plain)

                                Button {
                                    appState.openDetails(type: featured.type, id: featured.id)
                                } label: {
                                    HStack(spacing: 7) {
                                        Image(systemName: "info.circle").font(.system(size: 14, weight: .semibold))
                                        Text("More Info").font(.system(size: 14, weight: .semibold))
                                    }
                                    .foregroundStyle(.white)
                                    .padding(.horizontal, 20)
                                    .padding(.vertical, 9)
                                    .background(Color.white.opacity(0.24), in: RoundedRectangle(cornerRadius: 4, style: .continuous))
                                }
                                .buttonStyle(.plain)
                            }
                        }
                        .padding(.horizontal, 36)
                        .padding(.bottom, 28)
                    }
                    .frame(height: 360)
                }

                VStack(alignment: .leading, spacing: 18) {
                    Text(title)
                        .font(.system(size: 22, weight: .bold))
                        .foregroundStyle(AIOTheme.textPrimary)

                    if items.isEmpty {
                        PosterSkeletonRow()
                    } else {
                        LazyVGrid(columns: columns, spacing: 20) {
                            ForEach(items) { item in
                                let hid = "cat_\(title)_\(item.id)"
                                PosterCard(
                                    title: item.name,
                                    subtitle: [item.year, item.rating.map { "★ \($0)" }].compactMap { $0 }.joined(separator: " • "),
                                    posterURL: item.poster,
                                    isHovered: appState.hoveredPosterId == hid,
                                    onHover: { appState.hoveredPosterId = $0 ? hid : nil }
                                ) {
                                    appState.openDetails(type: item.type, id: item.id)
                                }
                            }
                        }
                    }
                }
                .padding(.horizontal, 36)
                .padding(.bottom, 40)
            }
        }
        .ignoresSafeArea(edges: .top)
    }
}

// MARK: - Search View

struct SearchView: View {
    @ObservedObject var appState: AppState
    private let columns = [GridItem(.adaptive(minimum: 152, maximum: 180), spacing: 16)]

    var body: some View {
        VStack(spacing: 18) {
            VStack(spacing: 12) {
                HStack(spacing: 10) {
                    Image(systemName: "magnifyingglass")
                        .foregroundStyle(AIOTheme.accent)
                    TextField("Titles, genres, movies, TV shows, or anime…", text: $appState.searchQuery)
                        .textFieldStyle(.plain)
                        .font(.system(size: 15, weight: .medium))
                        .foregroundStyle(AIOTheme.textPrimary)
                        .onChange(of: appState.searchQuery) {
                            appState.scheduleDebouncedSearch()
                        }
                        .onSubmit {
                            Task { await appState.runSearch() }
                        }
                    if appState.isSearching {
                        ProgressView().controlSize(.small)
                    } else if !appState.searchQuery.isEmpty {
                        Button {
                            appState.searchQuery = ""
                            appState.searchMovies = []
                            appState.searchSeries = []
                            appState.searchAnime = []
                        } label: {
                            Image(systemName: "xmark.circle.fill").foregroundStyle(AIOTheme.textTertiary)
                        }
                        .buttonStyle(.plain)
                    }
                }
                .padding(.horizontal, 16)
                .padding(.vertical, 12)
                .frame(maxWidth: 640)
                .aioCard(highlighted: !appState.searchQuery.isEmpty, cornerRadius: AIOTheme.radiusMD)

                HStack(spacing: 6) {
                    ForEach(SearchTypeTab.allCases) { tab in
                        FilterChipButton(title: tab.rawValue, active: appState.searchTypeTab == tab) {
                            appState.searchTypeTab = tab
                        }
                    }
                }
            }
            .padding(.top, 20)
            .padding(.horizontal, 36)

            ScrollView {
                let items = filteredSearchResults
                if !items.isEmpty {
                    LazyVGrid(columns: columns, spacing: 20) {
                        ForEach(items) { item in
                            let hid = "srch_\(item.type)_\(item.id)"
                            PosterCard(
                                title: item.name,
                                subtitle: [item.year, item.type.capitalized].compactMap { $0 }.joined(separator: " • "),
                                posterURL: item.poster,
                                isHovered: appState.hoveredPosterId == hid,
                                onHover: { appState.hoveredPosterId = $0 ? hid : nil }
                            ) {
                                appState.openDetails(type: item.type, id: item.id)
                            }
                        }
                    }
                    .padding(.horizontal, 36)
                    .padding(.bottom, 32)
                } else if !appState.isSearching {
                    VStack(spacing: 8) {
                        Image(systemName: "sparkle.magnifyingglass")
                            .font(.system(size: 36, weight: .ultraLight))
                            .foregroundStyle(AIOTheme.textTertiary)
                        Text(appState.searchQuery.isEmpty ? "Start typing to search catalogs instantly." : "No matching titles.")
                            .font(.system(size: 13))
                            .foregroundStyle(AIOTheme.textSecondary)
                    }
                    .padding(.top, 56)
                }
            }
        }
    }

    private var filteredSearchResults: [CatalogItem] {
        switch appState.searchTypeTab {
        case .all:
            var seen = Set<String>()
            return (appState.searchMovies + appState.searchSeries + appState.searchAnime).filter { seen.insert($0.id).inserted }
        case .movies: return appState.searchMovies
        case .series: return appState.searchSeries
        case .anime: return appState.searchAnime
        }
    }
}

// MARK: - My List View

struct MyListView: View {
    @ObservedObject var appState: AppState
    private let columns = [GridItem(.adaptive(minimum: 152, maximum: 180), spacing: 16)]

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                HStack(spacing: 12) {
                    Text("My List")
                        .font(.system(size: 26, weight: .bold))
                        .foregroundStyle(AIOTheme.textPrimary)
                    MetaPill(text: "\(appState.myList.count) saved")
                    Spacer()
                }

                if appState.myList.isEmpty {
                    VStack(spacing: 10) {
                        Image(systemName: "plus.circle")
                            .font(.system(size: 40, weight: .ultraLight))
                            .foregroundStyle(AIOTheme.textTertiary)
                        Text("Add movies and TV shows to My List to track them and see New Episode badges.")
                            .font(.system(size: 13.5))
                            .foregroundStyle(AIOTheme.textSecondary)
                    }
                    .frame(maxWidth: .infinity)
                    .padding(.top, 64)
                } else {
                    LazyVGrid(columns: columns, spacing: 20) {
                        ForEach(appState.myList) { saved in
                            let hid = "my_\(saved.id)"
                            PosterCard(
                                title: saved.name,
                                subtitle: saved.year ?? saved.type.capitalized,
                                posterURL: saved.poster,
                                badgeCount: appState.upNextBadges[saved.imdbId] ?? 0,
                                isHovered: appState.hoveredPosterId == hid,
                                onHover: { appState.hoveredPosterId = $0 ? hid : nil }
                            ) {
                                appState.openDetails(type: saved.type, id: saved.imdbId)
                            }
                        }
                    }
                }
            }
            .padding(.top, 20)
            .padding(.horizontal, 36)
            .padding(.bottom, 36)
        }
    }
}

// MARK: - Netflix-Style Details View + Episodes + Stream Picker

private final class HeroTintModel: ObservableObject {
    @Published var color: Color = AIOTheme.background
}

struct DetailsView: View {
    @ObservedObject var appState: AppState
    let details: MediaDetails
    @StateObject private var heroTint = HeroTintModel()

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 24) {
                // Full-bleed Netflix Details Hero
                ZStack(alignment: .bottomLeading) {
                    Group {
                        if let bg = details.background ?? details.poster, let url = URL(string: bg) {
                            DownsampledImage(url: url, maxPointDimension: 900) {
                                AIOTheme.card
                            }
                        } else {
                            AIOTheme.card
                        }
                    }
                    .frame(height: 380)
                    .frame(maxWidth: .infinity)
                    .clipped()
                    .task(id: details.poster ?? details.background) {
                        if let raw = details.poster ?? details.background, let url = URL(string: raw),
                           let sampled = await ImagePipeline.shared.dominantTintColor(for: url) {
                            withAnimation(.easeOut(duration: 0.35)) {
                                heroTint.color = sampled
                            }
                        } else {
                            heroTint.color = AIOTheme.background
                        }
                    }

                    LinearGradient(
                        colors: [heroTint.color.opacity(0.55), AIOTheme.background.opacity(0.45), .clear],
                        startPoint: .leading,
                        endPoint: .trailing
                    )
                    LinearGradient(
                        colors: [AIOTheme.background, heroTint.color.opacity(0.28), .clear],
                        startPoint: .bottom,
                        endPoint: .center
                    )

                    VStack(alignment: .leading, spacing: 14) {
                        Button {
                            appState.closeDetails()
                        } label: {
                            HStack(spacing: 5) {
                                Image(systemName: "chevron.left").font(.system(size: 11, weight: .bold))
                                Text("Back").font(.system(size: 12.5, weight: .semibold))
                            }
                            .foregroundStyle(.white)
                            .padding(.horizontal, 12)
                            .padding(.vertical, 6)
                            .background(Color.black.opacity(0.55), in: Capsule())
                            .overlay(Capsule().stroke(Color.white.opacity(0.28), lineWidth: 1))
                        }
                        .buttonStyle(.plain)

                        Spacer()

                        VStack(alignment: .leading, spacing: 10) {
                            Text(details.name)
                                .font(.system(size: 38, weight: .black))
                                .foregroundStyle(.white)
                                .shadow(color: .black.opacity(0.6), radius: 6, y: 2)

                            HStack(spacing: 10) {
                                if let match = matchPercentText(for: details.rating) {
                                    Text(match)
                                        .font(.system(size: 13.5, weight: .bold))
                                        .foregroundStyle(AIOTheme.matchGreen)
                                }
                                if let year = details.year {
                                    Text(year).font(.system(size: 13)).foregroundStyle(AIOTheme.textSecondary)
                                }
                                if let runtime = details.runtime {
                                    Text(runtime).font(.system(size: 13)).foregroundStyle(AIOTheme.textSecondary)
                                }
                                ForEach(details.genres.prefix(3), id: \.self) { g in
                                    MetaPill(text: g)
                                }
                            }

                            HStack(spacing: 12) {
                                if let localDl = appState.findLocalDownload(
                                    imdbId: details.id,
                                    season: details.type == "series" ? appState.selectedSeason : nil,
                                    episode: details.type == "series" ? appState.selectedEpisode?.episode : nil
                                ) {
                                    Button {
                                        appState.playLocalDownload(localDl)
                                    } label: {
                                        HStack(spacing: 7) {
                                            Image(systemName: "arrow.down.circle.fill").font(.system(size: 14, weight: .bold))
                                            Text("Play Downloaded").font(.system(size: 15, weight: .bold))
                                        }
                                        .foregroundStyle(.black)
                                        .padding(.horizontal, 22)
                                        .padding(.vertical, 10)
                                        .background(AIOTheme.matchGreen, in: RoundedRectangle(cornerRadius: 4, style: .continuous))
                                    }
                                    .buttonStyle(.plain)
                                } else if let firstPlayable = appState.filteredStreams.first(where: { $0.url != nil || $0.infoHash != nil }) {
                                    Button {
                                        appState.playStreamCandidate(firstPlayable)
                                    } label: {
                                        HStack(spacing: 8) {
                                            Image(systemName: "play.fill").font(.system(size: 14, weight: .bold))
                                            Text("Play").font(.system(size: 15, weight: .bold))
                                        }
                                        .foregroundStyle(.black)
                                        .padding(.horizontal, 26)
                                        .padding(.vertical, 10)
                                        .background(Color.white, in: RoundedRectangle(cornerRadius: 4, style: .continuous))
                                    }
                                    .buttonStyle(.plain)
                                }

                                HeroDownloadButton(appState: appState, details: details)

                                Button {
                                    appState.toggleMyList(details)
                                } label: {
                                    HStack(spacing: 6) {
                                        Image(systemName: appState.isSavedInMyList(details.id) ? "checkmark" : "plus")
                                            .font(.system(size: 13, weight: .bold))
                                        Text(appState.isSavedInMyList(details.id) ? "In My List" : "My List")
                                            .font(.system(size: 14, weight: .semibold))
                                    }
                                    .foregroundStyle(.white)
                                    .padding(.horizontal, 18)
                                    .padding(.vertical, 10)
                                    .background(Color.white.opacity(0.18), in: RoundedRectangle(cornerRadius: 4, style: .continuous))
                                    .overlay(RoundedRectangle(cornerRadius: 4).stroke(Color.white.opacity(0.32), lineWidth: 1))
                                }
                                .buttonStyle(.plain)
                            }
                            .padding(.top, 2)
                        }
                    }
                    .padding(.top, 70)
                    .padding(.horizontal, 36)
                    .padding(.bottom, 26)
                }
                .frame(height: 380)

                VStack(alignment: .leading, spacing: 24) {
                    if let desc = details.description, !desc.isEmpty {
                        Text(desc)
                            .font(.system(size: 14.5))
                            .foregroundStyle(Color.white.opacity(0.88))
                            .frame(maxWidth: 780, alignment: .leading)
                    }

                    if !details.cast.isEmpty {
                        HStack(alignment: .top, spacing: 6) {
                            Text("Cast:")
                                .font(.system(size: 12.5, weight: .semibold))
                                .foregroundStyle(AIOTheme.textTertiary)
                            Text(details.cast.prefix(8).joined(separator: ", "))
                                .font(.system(size: 12.5))
                                .foregroundStyle(AIOTheme.textSecondary)
                        }
                    }

                    // Netflix-style Episodes list
                    if details.type == "series" && !details.episodes.isEmpty {
                        VStack(alignment: .leading, spacing: 14) {
                            HStack {
                                Text("Episodes")
                                    .font(.system(size: 20, weight: .bold))
                                    .foregroundStyle(AIOTheme.textPrimary)
                                Spacer()
                                SeasonDownloadButton(
                                    appState: appState,
                                    details: details,
                                    season: appState.selectedSeason
                                )
                                ScrollView(.horizontal, showsIndicators: false) {
                                    HStack(spacing: 6) {
                                        ForEach(details.seasons, id: \.self) { season in
                                            FilterChipButton(title: "Season \(season)", active: appState.selectedSeason == season) {
                                                appState.selectedSeason = season
                                                if let first = details.episodes.first(where: { $0.season == season }) {
                                                    appState.selectEpisode(first)
                                                }
                                            }
                                        }
                                    }
                                }
                            }

                            let seasonEps = details.episodes.filter { $0.season == appState.selectedSeason }
                            VStack(spacing: 8) {
                                ForEach(seasonEps) { ep in
                                    let active = appState.selectedEpisode?.id == ep.id
                                    HStack(spacing: 12) {
                                        Button {
                                            appState.selectEpisode(ep)
                                        } label: {
                                            HStack(spacing: 16) {
                                                Text("\(ep.episode)")
                                                    .font(.system(size: 18, weight: .bold, design: .rounded))
                                                    .foregroundStyle(active ? AIOTheme.accent : AIOTheme.textTertiary)
                                                    .frame(width: 28, alignment: .center)

                                                ZStack {
                                                    RoundedRectangle(cornerRadius: 4, style: .continuous)
                                                        .fill(AIOTheme.elevated)
                                                        .frame(width: 120, height: 68)
                                                    if let thumb = ep.thumbnail, let url = URL(string: thumb) {
                                                        DownsampledImage(url: url, maxPointDimension: 120) {
                                                            AIOTheme.elevated
                                                        }
                                                        .frame(width: 120, height: 68)
                                                        .clipped()
                                                        .clipShape(RoundedRectangle(cornerRadius: 4, style: .continuous))
                                                    }
                                                    Circle()
                                                        .fill(Color.black.opacity(0.55))
                                                        .frame(width: 30, height: 30)
                                                        .overlay(
                                                            Image(systemName: "play.fill")
                                                                .font(.system(size: 11, weight: .bold))
                                                                .foregroundStyle(.white)
                                                        )
                                                }

                                                VStack(alignment: .leading, spacing: 4) {
                                                    Text(ep.title)
                                                        .font(.system(size: 14, weight: .semibold))
                                                        .foregroundStyle(.white)
                                                        .lineLimit(1)
                                                    if let ov = ep.overview, !ov.isEmpty {
                                                        Text(ov)
                                                            .font(.system(size: 12))
                                                            .foregroundStyle(AIOTheme.textSecondary)
                                                            .lineLimit(2)
                                                    }
                                                }
                                                Spacer()
                                            }
                                            .contentShape(Rectangle())
                                        }
                                        .buttonStyle(.plain)

                                        EpisodeDownloadButton(appState: appState, details: details, episode: ep)
                                    }
                                    .padding(12)
                                    .background(active ? AIOTheme.hover : AIOTheme.card, in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                                    .overlay(
                                        RoundedRectangle(cornerRadius: 6, style: .continuous)
                                            .stroke(active ? AIOTheme.accent : AIOTheme.border, lineWidth: active ? 1.5 : 1)
                                    )
                                }
                            }
                        }
                    }

                    // Integrated Stream Picker (AIOStreams pill-badge rows)
                    VStack(alignment: .leading, spacing: 12) {
                        HStack(spacing: 10) {
                            Text("Available Streams")
                                .font(.system(size: 18, weight: .bold))
                                .foregroundStyle(AIOTheme.textPrimary)
                            if let ep = appState.selectedEpisode {
                                MetaPill(text: "S\(ep.season)E\(ep.episode)")
                            }
                            if appState.isLoadingStreams {
                                ProgressView().controlSize(.small)
                            }
                            Spacer()
                            Button {
                                Task {
                                    await appState.loadStreams(
                                        type: details.type,
                                        imdbId: details.id,
                                        season: appState.selectedEpisode?.season,
                                        episode: appState.selectedEpisode?.episode
                                    )
                                }
                            } label: {
                                HStack(spacing: 5) {
                                    Image(systemName: "arrow.clockwise").font(.system(size: 11, weight: .semibold))
                                    Text("Refresh").font(.system(size: 12, weight: .medium))
                                }
                                .foregroundStyle(AIOTheme.textSecondary)
                                .padding(.horizontal, 10)
                                .padding(.vertical, 5)
                                .aioCard(cornerRadius: 6)
                            }
                            .buttonStyle(.plain)
                        }

                        FilterChipBar(appState: appState)

                        if !appState.streamErrors.isEmpty {
                            VStack(alignment: .leading, spacing: 3) {
                                ForEach(appState.streamErrors, id: \.self) { err in
                                    Text("• \(err)")
                                        .font(.system(size: 11))
                                        .foregroundStyle(AIOTheme.warning)
                                }
                            }
                        }

                        if appState.isLoadingStreams && appState.availableStreams.isEmpty {
                            StreamSkeletonList()
                        } else if appState.filteredStreams.isEmpty {
                            VStack(spacing: 8) {
                                Image(systemName: "tray")
                                    .font(.title2)
                                    .foregroundStyle(AIOTheme.textTertiary)
                                Text(appState.availableStreams.isEmpty
                                     ? "No streams found. Install a Stremio addon or JS plugin repo in Settings."
                                     : "No streams match your active filter chips.")
                                    .font(.system(size: 12.5))
                                    .foregroundStyle(AIOTheme.textSecondary)
                            }
                            .frame(maxWidth: .infinity)
                            .padding(.vertical, 28)
                            .aioCard()
                        } else {
                            LazyVStack(spacing: 8) {
                                ForEach(appState.filteredStreams) { stream in
                                    StreamFormatterRow(
                                        stream: stream,
                                        formatting: appState.formatting,
                                        isHovered: appState.hoveredStreamId == stream.id,
                                        onHover: { hovering in
                                            appState.hoveredStreamId = hovering ? stream.id : nil
                                        },
                                        onPlay: {
                                            appState.playStreamCandidate(stream)
                                        },
                                        onDownload: {
                                            appState.downloadStream(
                                                stream,
                                                details: details,
                                                episode: details.type == "series" ? appState.selectedEpisode : nil
                                            )
                                        }
                                    )
                                }
                            }
                        }

                        // Non-destructive escape hatch for streams filtered by MacBook Hardware Profile
                        if !appState.hiddenStreamsByProfile.isEmpty {
                            VStack(alignment: .leading, spacing: 8) {
                                Button {
                                    appState.showHiddenStreamsByProfile.toggle()
                                } label: {
                                    HStack(spacing: 8) {
                                        Image(systemName: appState.showHiddenStreamsByProfile ? "chevron.down" : "chevron.right")
                                            .font(.system(size: 10, weight: .bold))
                                        Text("\(appState.hiddenByProfileCount) hidden due to Mac hardware")
                                            .font(.system(size: 12, weight: .medium))
                                        Text(appState.showHiddenStreamsByProfile ? "Hide" : "• Show Hidden Streams")
                                            .font(.system(size: 12, weight: .semibold))
                                            .foregroundStyle(AIOTheme.accentBright)
                                        Spacer()
                                    }
                                    .foregroundStyle(AIOTheme.textSecondary)
                                    .padding(.horizontal, 12)
                                    .padding(.vertical, 9)
                                    .aioCard(cornerRadius: 8)
                                }
                                .buttonStyle(.plain)

                                if appState.showHiddenStreamsByProfile {
                                    LazyVStack(spacing: 6) {
                                        ForEach(appState.hiddenStreamsByProfile) { item in
                                            VStack(alignment: .leading, spacing: 4) {
                                                HStack(spacing: 5) {
                                                    ForEach(item.reasons, id: \.self) { reason in
                                                        Text(reason)
                                                            .font(.system(size: 9.5, weight: .bold))
                                                            .foregroundStyle(AIOTheme.warning)
                                                            .padding(.horizontal, 6)
                                                            .padding(.vertical, 2)
                                                            .background(AIOTheme.warning.opacity(0.14), in: Capsule())
                                                    }
                                                    Spacer()
                                                }
                                                .padding(.leading, 4)

                                                StreamFormatterRow(
                                                    stream: item.stream,
                                                    formatting: appState.formatting,
                                                    isHovered: appState.hoveredStreamId == item.stream.id,
                                                    onHover: { hovering in
                                                        appState.hoveredStreamId = hovering ? item.stream.id : nil
                                                    },
                                                    onPlay: {
                                                        appState.playStreamCandidate(item.stream)
                                                    },
                                                    onDownload: {
                                                        appState.downloadStream(
                                                            item.stream,
                                                            details: details,
                                                            episode: details.type == "series" ? appState.selectedEpisode : nil
                                                        )
                                                    }
                                                )
                                            }
                                            .opacity(0.86)
                                        }
                                    }
                                }
                            }
                            .padding(.top, 6)
                        }
                    }
                }
                .padding(.horizontal, 36)
                .padding(.bottom, 40)
            }
        }
        .ignoresSafeArea(edges: .top)
        .sheet(isPresented: $appState.isShowingDownloadPicker) {
            DownloadStreamPickerSheet(appState: appState, details: details)
        }
    }
}

private struct DownloadStreamPickerSheet: View {
    @ObservedObject var appState: AppState
    let details: MediaDetails

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack {
                VStack(alignment: .leading, spacing: 3) {
                    Text("Choose a stream to download")
                        .font(.system(size: 17, weight: .bold))
                        .foregroundStyle(AIOTheme.textPrimary)
                    Text(details.name)
                        .font(.system(size: 12.5))
                        .foregroundStyle(AIOTheme.textSecondary)
                }
                Spacer()
                Button("Cancel") { appState.isShowingDownloadPicker = false }
                    .buttonStyle(.bordered)
            }
            ScrollView {
                LazyVStack(spacing: 8) {
                    ForEach(appState.downloadPickerStreams) { stream in
                        StreamFormatterRow(
                            stream: stream,
                            formatting: appState.formatting,
                            isHovered: appState.hoveredStreamId == stream.id,
                            onHover: { hovering in
                                appState.hoveredStreamId = hovering ? stream.id : nil
                            },
                            onPlay: {
                                appState.downloadPickedStream(stream, details: details)
                            },
                            onDownload: {
                                appState.downloadPickedStream(stream, details: details)
                            }
                        )
                    }
                }
            }
            .frame(minHeight: 260, maxHeight: 420)
        }
        .padding(20)
        .frame(width: 640)
        .background(AIOTheme.background)
    }
}

private struct HeroDownloadButton: View {
    @ObservedObject var appState: AppState
    let details: MediaDetails

    var body: some View {
        if details.type == "series" {
            seriesMenu
        } else {
            movieButton
        }
    }

    private var seriesMenu: some View {
        Menu {
            Button {
                appState.downloadSeason(appState.selectedSeason, details: details)
            } label: {
                Label("Download Season \(appState.selectedSeason)", systemImage: "arrow.down.circle")
            }
            Button {
                appState.downloadSeries(details)
            } label: {
                Label("Download All Seasons", systemImage: "arrow.down.to.line")
            }
        } label: {
            HStack(spacing: 6) {
                Image(systemName: "arrow.down.circle").font(.system(size: 13, weight: .bold))
                Text("Download Series").font(.system(size: 14, weight: .semibold))
            }
            .foregroundStyle(.white)
            .padding(.horizontal, 16)
            .padding(.vertical, 9)
            .background(Color.white.opacity(0.18), in: RoundedRectangle(cornerRadius: 4, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 4).stroke(Color.white.opacity(0.32), lineWidth: 1))
        }
        .menuStyle(.borderlessButton)
        .fixedSize()
        .help("Download a season or all seasons")
    }

    @ViewBuilder
    private var movieButton: some View {
        let dl = appState.latestDownload(imdbId: details.id)
        if let dl, dl.status == "completed" {
            Button {
                appState.playLocalDownload(dl)
            } label: {
                HStack(spacing: 6) {
                    Image(systemName: "checkmark.circle.fill")
                        .font(.system(size: 13, weight: .bold))
                        .foregroundStyle(AIOTheme.matchGreen)
                    Text("Downloaded").font(.system(size: 14, weight: .semibold))
                }
                .foregroundStyle(.white)
                .padding(.horizontal, 14)
                .padding(.vertical, 9)
                .background(Color.white.opacity(0.16), in: RoundedRectangle(cornerRadius: 4, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 4).stroke(Color.white.opacity(0.3), lineWidth: 1))
            }
            .buttonStyle(.plain)
            .help("Play downloaded movie from disk")
        } else if let dl, dl.status == "downloading" {
            Button {
                appState.selectedTab = .downloads
            } label: {
                HStack(spacing: 6) {
                    ZStack {
                        Circle()
                            .stroke(Color.white.opacity(0.25), lineWidth: 2.5)
                            .frame(width: 16, height: 16)
                        Circle()
                            .trim(from: 0, to: max(0.02, min(dl.progress, 1.0)))
                            .stroke(AIOTheme.matchGreen, style: StrokeStyle(lineWidth: 2.5, lineCap: .round))
                            .rotationEffect(.degrees(-90))
                            .frame(width: 16, height: 16)
                    }
                    Text("\(Int((dl.progress * 100).rounded()))%")
                        .font(.system(size: 13, weight: .semibold).monospacedDigit())
                }
                .foregroundStyle(.white)
                .padding(.horizontal, 14)
                .padding(.vertical, 9)
                .background(Color.white.opacity(0.16), in: RoundedRectangle(cornerRadius: 4, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 4).stroke(Color.white.opacity(0.3), lineWidth: 1))
            }
            .buttonStyle(.plain)
            .help("Downloading — open Downloads")
        } else if let dl, dl.status == "queued" {
            Button {
                appState.selectedTab = .downloads
            } label: {
                HStack(spacing: 6) {
                    Image(systemName: "clock").font(.system(size: 12, weight: .bold))
                    Text("Queued").font(.system(size: 13, weight: .semibold))
                }
                .foregroundStyle(.white)
                .padding(.horizontal, 14)
                .padding(.vertical, 9)
                .background(Color.white.opacity(0.16), in: RoundedRectangle(cornerRadius: 4, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 4).stroke(Color.white.opacity(0.3), lineWidth: 1))
            }
            .buttonStyle(.plain)
            .help("Queued — open Downloads")
        } else if let dl, dl.status == "paused" {
            Button {
                appState.resumeDownload(dl.id)
            } label: {
                HStack(spacing: 6) {
                    Image(systemName: "play.fill").font(.system(size: 12, weight: .bold))
                    Text("Resume Download").font(.system(size: 14, weight: .semibold))
                }
                .foregroundStyle(.white)
                .padding(.horizontal, 14)
                .padding(.vertical, 9)
                .background(Color.white.opacity(0.18), in: RoundedRectangle(cornerRadius: 4, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 4).stroke(Color.white.opacity(0.32), lineWidth: 1))
            }
            .buttonStyle(.plain)
        } else {
            Button {
                appState.downloadSelected(details: details)
            } label: {
                HStack(spacing: 6) {
                    Image(systemName: "arrow.down.circle").font(.system(size: 13, weight: .bold))
                    Text(dl?.status == "failed" ? "Retry Download" : "Download")
                        .font(.system(size: 14, weight: .semibold))
                }
                .foregroundStyle(.white)
                .padding(.horizontal, 14)
                .padding(.vertical, 9)
                .background(Color.white.opacity(0.18), in: RoundedRectangle(cornerRadius: 4, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 4).stroke(Color.white.opacity(0.32), lineWidth: 1))
            }
            .buttonStyle(.plain)
            .help("Download movie")
        }
    }
}

private struct SeasonDownloadButton: View {
    @ObservedObject var appState: AppState
    let details: MediaDetails
    let season: Int

    var body: some View {
        if let progress = appState.downloadBatchProgress {
            HStack(spacing: 6) {
                ProgressView().controlSize(.small)
                Text(progress)
                    .font(.system(size: 11.5, weight: .medium))
                    .lineLimit(1)
            }
            .foregroundStyle(AIOTheme.textSecondary)
            .padding(.horizontal, 10)
            .padding(.vertical, 5)
            .aioCard(cornerRadius: 6)
            .help("Preparing season downloads")
        } else {
            Button {
                appState.downloadSeason(season, details: details)
            } label: {
                HStack(spacing: 5) {
                    Image(systemName: "arrow.down.circle").font(.system(size: 11, weight: .semibold))
                    Text("Download S\(season)").font(.system(size: 12, weight: .medium))
                }
                .foregroundStyle(AIOTheme.textSecondary)
                .padding(.horizontal, 10)
                .padding(.vertical, 5)
                .aioCard(cornerRadius: 6)
            }
            .buttonStyle(.plain)
            .help("Download every episode in Season \(season)")
        }
    }
}

private struct EpisodeDownloadButton: View {
    @ObservedObject var appState: AppState
    let details: MediaDetails
    let episode: EpisodeInfo

    var body: some View {
        let dl = appState.latestDownload(
            imdbId: details.id,
            season: episode.season,
            episode: episode.episode
        )
        Group {
            if let dl {
                if dl.status == "completed" {
                    Button {
                        if let local = appState.findLocalDownload(
                            imdbId: details.id,
                            season: episode.season,
                            episode: episode.episode
                        ) {
                            appState.playLocalDownload(local)
                        }
                    } label: {
                        Image(systemName: "checkmark.circle.fill")
                            .font(.system(size: 17, weight: .semibold))
                            .foregroundStyle(AIOTheme.matchGreen)
                            .frame(width: 32, height: 32)
                    }
                    .buttonStyle(.plain)
                    .help("Play downloaded episode")
                } else if dl.status == "downloading" || dl.status == "queued" {
                    VStack(spacing: 3) {
                        ProgressView(value: dl.status == "queued" ? 0 : max(0.02, min(dl.progress, 1.0)))
                            .progressViewStyle(.linear)
                            .frame(width: 44)
                        Text(dl.status == "queued" ? "Queued" : "\(Int((dl.progress * 100).rounded()))%")
                            .font(.system(size: 9.5, weight: .medium).monospacedDigit())
                            .foregroundStyle(AIOTheme.textTertiary)
                    }
                    .frame(width: 52)
                    .help(dl.status == "queued" ? "Queued for download" : "Downloading episode")
                } else if dl.status == "paused" {
                    Button {
                        appState.resumeDownload(dl.id)
                    } label: {
                        icon("play.fill")
                    }
                    .buttonStyle(.plain)
                    .help("Resume episode download")
                } else {
                    Button {
                        appState.downloadEpisode(episode, details: details)
                    } label: {
                        icon("arrow.down.to.line")
                    }
                    .buttonStyle(.plain)
                    .help("Retry episode download")
                }
            } else {
                Button {
                    appState.downloadEpisode(episode, details: details)
                } label: {
                    icon("arrow.down.to.line")
                }
                .buttonStyle(.plain)
                .help("Download episode")
            }
        }
    }

    private func icon(_ name: String) -> some View {
        Image(systemName: name)
            .font(.system(size: 12, weight: .semibold))
            .foregroundStyle(AIOTheme.textSecondary)
            .frame(width: 30, height: 30)
            .background(Color.white.opacity(0.05), in: RoundedRectangle(cornerRadius: 7, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 7, style: .continuous).stroke(AIOTheme.border, lineWidth: 1))
    }
}
