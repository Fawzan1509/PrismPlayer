import Foundation

enum ProxyClientError: LocalizedError {
    case proxyUnavailable(String)
    case serverError(String)
    case invalidURL

    var errorDescription: String? {
        switch self {
        case .proxyUnavailable(let msg): return msg
        case .serverError(let msg): return msg
        case .invalidURL: return "Invalid URL."
        }
    }
}

final class ProxyClient {
    let baseURL: URL
    private let urlSession: URLSession
    private var managedProcess: Process?

    init(port: Int = 11480) {
        self.baseURL = URL(string: "http://127.0.0.1:\(port)")!
        let config = URLSessionConfiguration.default
        config.timeoutIntervalForRequest = 75
        config.timeoutIntervalForResource = 120
        self.urlSession = URLSession(configuration: config)
    }

    func ensureRunning() async throws -> HealthResponse {
        if let health = try? await fetchHealth() {
            return health
        }
        if let binaryURL = findProxyBinary() {
            try startManagedProxy(binaryURL: binaryURL)
            for _ in 0..<30 {
                try await Task.sleep(nanoseconds: 150_000_000)
                if let health = try? await fetchHealth() {
                    return health
                }
            }
            stopManagedProxy()
            throw ProxyClientError.proxyUnavailable(
                "Started mkv-remux-proxy at \(binaryURL.path), but it did not become ready."
            )
        }
        throw ProxyClientError.proxyUnavailable(
            "Local remux proxy is not running on \(baseURL.absoluteString). Start it with `cargo run --release` inside `proxy/`."
        )
    }

    func proxiedStreamURL(for upstream: String, headers: [String: String]) -> URL? {
        var comps = URLComponents(url: baseURL.appendingPathComponent("hls-proxy"), resolvingAgainstBaseURL: false)
        var items = [URLQueryItem(name: "url", value: upstream)]
        if !headers.isEmpty,
           let data = try? JSONSerialization.data(withJSONObject: headers),
           let json = String(data: data, encoding: .utf8) {
            items.append(URLQueryItem(name: "headers", value: json))
        }
        comps?.queryItems = items
        return comps?.url
    }

    // MARK: - Core Remux Proxy

    func fetchHealth() async throws -> HealthResponse {
        try await get("health")
    }

    func fetchSessionStats(sessionId: String, buffering: Bool = false) async -> SessionStatsResponse? {
        let url = urlWithQuery("session/stats", items: [
            URLQueryItem(name: "session_id", value: sessionId),
            URLQueryItem(name: "buffering", value: buffering ? "true" : "false"),
        ])
        return try? await getURL(url)
    }

    func fetchSessionHealth(sessionId: String) async -> SessionHealthResponse? {
        try? await get("session/\(sessionId)/health")
    }

    func fetchDiagnostics() async -> BackendDiagnosticsResponse? {
        try? await get("diagnostics")
    }

    func createSession(
        streamURL: String,
        headers: [String: String] = [:],
        audioStreamIndex: Int? = nil,
        seekSeconds: Double = 0,
        dvP7Convert: Bool = false,
        audioFallback: String? = nil,
        nightMode: Bool? = nil,
        audioOffsetMs: Int? = nil,
        preferredAudioLang: String? = nil
    ) async throws -> SessionResponse {
        let body = CreateSessionRequest(
            url: streamURL,
            headers: headers,
            audioStreamIndex: audioStreamIndex,
            seekSeconds: seekSeconds,
            dvP7Convert: dvP7Convert,
            audioFallback: audioFallback,
            nightMode: nightMode,
            audioOffsetMs: audioOffsetMs,
            preferredAudioLang: preferredAudioLang
        )
        return try await sendJSON("session", method: "POST", body: body)
    }

    func seek(
        sessionId: String,
        positionSeconds: Double,
        audioStreamIndex: Int? = nil,
        dvP7Convert: Bool? = nil,
        nightMode: Bool? = nil,
        audioOffsetMs: Int? = nil
    ) async throws -> SessionResponse {
        let body = SeekRequest(
            positionSeconds: positionSeconds,
            audioStreamIndex: audioStreamIndex,
            dvP7Convert: dvP7Convert,
            nightMode: nightMode,
            audioOffsetMs: audioOffsetMs
        )
        return try await sendJSON("session/\(sessionId)/seek", method: "POST", body: body)
    }

    func convertSubtitleInRAM(filename: String, content: String) async throws -> String {
        struct Req: Encodable {
            let filename: String
            let content: String
        }
        struct Resp: Decodable {
            let vtt: String
        }
        let resp: Resp = try await sendJSON("subtitles/convert", method: "POST", body: Req(filename: filename, content: content))
        return resp.vtt
    }

    func uploadSessionRamSubtitle(sessionId: String, filename: String, content: String) async throws -> URL {
        struct Req: Encodable {
            let filename: String
            let content: String
        }
        struct Resp: Decodable {
            let url: String
        }
        let resp: Resp = try await sendJSON("hls/\(sessionId)/subtitles/ram", method: "POST", body: Req(filename: filename, content: content))
        guard let url = URL(string: resp.url) else { throw ProxyClientError.invalidURL }
        return url
    }

    func fetchSubtitleVTT(sessionId: String, streamIndex: Int) async throws -> String {
        let url = baseURL.appendingPathComponent("hls/\(sessionId)/subtitles/\(streamIndex).vtt")
        let (data, response) = try await urlSession.data(from: url)
        try checkHTTP(data: data, response: response)
        return String(data: data, encoding: .utf8) ?? ""
    }

    func fetchExternalSubtitle(url rawURL: String) async throws -> String {
        let endpoint = urlWithQuery("subtitles/fetch", items: [URLQueryItem(name: "url", value: rawURL)])
        let (data, response) = try await urlSession.data(from: endpoint)
        try checkHTTP(data: data, response: response)
        return String(data: data, encoding: .utf8) ?? ""
    }

    func deleteSession(sessionId: String) async {
        var req = URLRequest(url: baseURL.appendingPathComponent("session/\(sessionId)"))
        req.httpMethod = "DELETE"
        _ = try? await urlSession.data(for: req)
    }

    func deleteSessionBlocking(sessionId: String) {
        var req = URLRequest(url: baseURL.appendingPathComponent("session/\(sessionId)"))
        req.httpMethod = "DELETE"
        req.timeoutInterval = 2
        let sem = DispatchSemaphore(value: 0)
        URLSession.shared.dataTask(with: req) { _, _, _ in sem.signal() }.resume()
        _ = sem.wait(timeout: .now() + 2)
    }

    // MARK: - Catalog, Meta, Streams, Skip Segments, Subtitles

    func fetchCatalog(type: String, catalog: String = "top", search: String? = nil) async throws -> [CatalogItem] {
        var items = [
            URLQueryItem(name: "type", value: type),
            URLQueryItem(name: "catalog", value: catalog),
        ]
        if let search, !search.isEmpty {
            items.append(URLQueryItem(name: "search", value: search))
        }
        return try await getURL(urlWithQuery("catalog", items: items))
    }

    func fetchMeta(type: String, id: String) async throws -> MediaDetails {
        try await get("meta/\(type)/\(id)")
    }

    func fetchHardwareCatalog() async -> HardwareCatalogResponse? {
        try? await get("hardware/profiles")
    }

    func fetchStreams(
        type: String,
        imdbId: String,
        season: Int? = nil,
        episode: Int? = nil,
        title: String? = nil,
        year: Int? = nil,
        displayMaxHeight: Int? = nil,
        displayHdr: Bool? = nil
    ) async throws -> StreamsResponse {
        var items = [
            URLQueryItem(name: "type", value: type),
            URLQueryItem(name: "id", value: imdbId),
        ]
        if let season { items.append(URLQueryItem(name: "season", value: "\(season)")) }
        if let episode { items.append(URLQueryItem(name: "episode", value: "\(episode)")) }
        if let title, !title.isEmpty { items.append(URLQueryItem(name: "title", value: title)) }
        if let year { items.append(URLQueryItem(name: "year", value: "\(year)")) }
        if let displayMaxHeight { items.append(URLQueryItem(name: "display_max_height", value: "\(displayMaxHeight)")) }
        if let displayHdr { items.append(URLQueryItem(name: "display_hdr", value: displayHdr ? "true" : "false")) }
        return try await getURL(urlWithQuery("streams", items: items))
    }

    func searchAddonSubtitles(type: String, imdbId: String, season: Int? = nil, episode: Int? = nil) async throws -> [AddonSubtitle] {
        var items = [
            URLQueryItem(name: "type", value: type),
            URLQueryItem(name: "id", value: imdbId),
        ]
        if let season { items.append(URLQueryItem(name: "season", value: "\(season)")) }
        if let episode { items.append(URLQueryItem(name: "episode", value: "\(episode)")) }
        return try await getURL(urlWithQuery("subtitles/search", items: items))
    }

    func fetchSkipSegments(imdbId: String, type: String, season: Int? = nil, episode: Int? = nil) async -> [SkipSegment] {
        var items = [
            URLQueryItem(name: "imdb_id", value: imdbId),
            URLQueryItem(name: "type", value: type),
        ]
        if let season { items.append(URLQueryItem(name: "season", value: "\(season)")) }
        if let episode { items.append(URLQueryItem(name: "episode", value: "\(episode)")) }
        return (try? await getURL(urlWithQuery("skip-segments", items: items))) ?? []
    }

    func resolveMagnet(
        magnet: String? = nil,
        infoHash: String? = nil,
        name: String? = nil,
        fileIdx: Int? = nil,
        sources: [String] = []
    ) async throws -> ResolvedDebridLink {
        struct Payload: Encodable {
            let magnet: String?
            let info_hash: String?
            let name: String?
            let file_idx: Int?
            let sources: [String]
        }
        return try await sendJSON(
            "resolve/magnet",
            method: "POST",
            body: Payload(magnet: magnet, info_hash: infoHash, name: name, file_idx: fileIdx, sources: sources)
        )
    }

    // MARK: - Addons, Plugin Repos, Providers, Settings

    func listAddons() async throws -> [StremioAddon] { try await get("addons") }

    func addAddon(url: String) async throws -> StremioAddon {
        try await sendJSON("addons", method: "POST", body: ["url": url])
    }

    func toggleAddon(id: String, enabled: Bool) async throws -> StremioAddon {
        try await sendJSON("addons/\(id)", method: "PATCH", body: ["enabled": enabled])
    }

    func deleteAddon(id: String) async throws {
        try await sendEmpty("addons/\(id)", method: "DELETE")
    }

    func listPluginRepos() async throws -> [PluginRepo] { try await get("plugin-repos") }

    func addPluginRepo(url: String) async throws -> PluginRepo {
        try await sendJSON("plugin-repos", method: "POST", body: ["url": url])
    }

    func togglePluginRepo(id: String, enabled: Bool) async throws -> PluginRepo {
        try await sendJSON("plugin-repos/\(id)", method: "PATCH", body: ["enabled": enabled])
    }

    func deletePluginRepo(id: String) async throws {
        try await sendEmpty("plugin-repos/\(id)", method: "DELETE")
    }

    func refreshPluginRepo(id: String) async throws -> PluginRepo {
        var req = URLRequest(url: baseURL.appendingPathComponent("plugin-repos/\(id)/refresh"))
        req.httpMethod = "POST"
        let (data, response) = try await urlSession.data(for: req)
        try checkHTTP(data: data, response: response)
        return try JSONDecoder().decode(PluginRepo.self, from: data)
    }

    func toggleSinglePlugin(repoId: String, pluginId: String, enabled: Bool) async throws -> PluginRepo {
        try await sendJSON("plugin-repos/\(repoId)/plugins/\(pluginId)", method: "PATCH", body: ["enabled": enabled])
    }

    func addSourceAuto(url: String) async throws -> AddSourceResponse {
        try await sendJSON("sources/add", method: "POST", body: ["url": url])
    }

    func testRepo(
        url: String,
        mediaType: String = "movie",
        id: String = "tt0133093",
        runPlugins: Bool = true
    ) async throws -> RepoDiagnosticReport {
        struct Payload: Encodable {
            let url: String
            let type: String
            let id: String
            let run_plugins: Bool
        }
        return try await sendJSON(
            "sources/test-repo",
            method: "POST",
            body: Payload(url: url, type: mediaType, id: id, run_plugins: runPlugins)
        )
    }

    func testPlugin(
        repoId: String,
        pluginId: String,
        mediaType: String = "movie",
        id: String = "tt0133093"
    ) async throws -> PluginDiagnostic {
        struct Payload: Encodable {
            let repo_id: String
            let plugin_id: String
            let type: String
            let id: String
        }
        return try await sendJSON(
            "sources/test-plugin",
            method: "POST",
            body: Payload(repo_id: repoId, plugin_id: pluginId, type: mediaType, id: id)
        )
    }

    func testConnector(kind: String, serverUrl: String = "", apiKey: String) async throws -> TestConnectorResponse {
        struct Payload: Encodable {
            let kind: String
            let server_url: String
            let api_key: String
        }
        return try await sendJSON("connectors/test", method: "POST", body: Payload(kind: kind, server_url: serverUrl, api_key: apiKey))
    }

    func listProviders() async throws -> [ProviderConfig] { try await get("providers") }

    func updateProviders(_ providers: [ProviderConfig]) async throws -> [ProviderConfig] {
        struct Body: Encodable { let providers: [ProviderConfig] }
        return try await sendJSON("providers/update", method: "POST", body: Body(providers: providers))
    }

    func fetchSettings() async throws -> AppSettings { try await get("settings") }

    func saveSettings(_ settings: AppSettings) async throws -> AppSettings {
        try await sendJSON("settings", method: "PUT", body: settings)
    }

    /// Live hot-reload of the RAM ring buffer / AVPlayer / TorrServer buffer settings.
    func updateBufferSettings(
        ramBufferLimitMb: Int,
        ramRewindPercent: Int,
        avplayerForwardBufferSec: Int,
        prebufferWhilePaused: Bool,
        torrserverCacheMb: Int
    ) async throws -> AppSettings {
        struct Payload: Encodable {
            let ram_buffer_limit_mb: Int
            let ram_rewind_percent: Int
            let avplayer_forward_buffer_sec: Int
            let prebuffer_while_paused: Bool
            let torrserver_cache_mb: Int
        }
        return try await sendJSON(
            "settings/buffer",
            method: "PUT",
            body: Payload(
                ram_buffer_limit_mb: ramBufferLimitMb,
                ram_rewind_percent: ramRewindPercent,
                avplayer_forward_buffer_sec: avplayerForwardBufferSec,
                prebuffer_while_paused: prebufferWhilePaused,
                torrserver_cache_mb: torrserverCacheMb
            )
        )
    }

    /// Notifies the Rust ring buffer about macOS memory pressure (pause/trim or resume).
    func notifyMemoryPressure(active: Bool) async {
        struct Payload: Encodable { let active: Bool }
        struct Ack: Decodable { let ok: Bool; let active: Bool }
        let _: Ack? = try? await sendJSON("internal/memory-pressure", method: "POST", body: Payload(active: active))
    }

    // MARK: - My List & Continue Watching

    func fetchMyList() async throws -> [SavedItem] { try await get("my-list") }

    func addToMyList(_ item: SavedItem) async throws -> [SavedItem] {
        try await sendJSON("my-list", method: "POST", body: item)
    }

    func removeFromMyList(imdbId: String) async throws {
        try await sendEmpty("my-list/\(imdbId)", method: "DELETE")
    }

    func fetchContinueWatching() async throws -> [WatchProgress] { try await get("continue-watching") }

    func saveContinueWatching(_ progress: WatchProgress) async {
        let _: WatchProgress? = try? await sendJSON("continue-watching", method: "POST", body: progress)
    }

    func removeContinueWatching(key: String) async throws {
        let enc = key.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? key
        try await sendEmpty("continue-watching/\(enc)", method: "DELETE")
    }

    // MARK: - IPTV

    func listIptvPlaylists() async throws -> [IptvPlaylist] { try await get("iptv/playlists") }

    func addIptvPlaylist(name: String, url: String) async throws -> IptvPlaylist {
        try await sendJSON("iptv/playlists", method: "POST", body: ["name": name, "url": url])
    }

    func deleteIptvPlaylist(id: String) async throws {
        try await sendEmpty("iptv/playlists/\(id)", method: "DELETE")
    }

    func fetchIptvChannels(playlistId: String) async throws -> [IptvChannel] {
        try await getURL(urlWithQuery("iptv/channels", items: [URLQueryItem(name: "playlist_id", value: playlistId)]))
    }

    // MARK: - Downloads

    func listDownloads() async throws -> [DownloadRecord] { try await get("downloads") }
    func fetchDownloadsStorage() async -> DownloadsStorageResponse? {
        try? await get("downloads/storage")
    }

    func fetchUpNext() async -> UpNextResponse {
        (try? await get("up-next")) ?? UpNextResponse(items: [], badges: [:])
    }

    func fetchSyncStatus() async throws -> SyncStatusResponse {
        try await get("sync/status")
    }

    func sendScrobble(action: String, type: String, imdbId: String, title: String, season: Int?, episode: Int?, progressPercent: Double) async {
        struct Payload: Encodable {
            let action: String
            let type: String
            let imdb_id: String
            let title: String
            let season: Int?
            let episode: Int?
            let progress_percent: Double
        }
        let _: ScrobbleOutcome? = try? await sendJSON(
            "sync/scrobble",
            method: "POST",
            body: Payload(action: action, type: type, imdb_id: imdbId, title: title, season: season, episode: episode, progress_percent: progressPercent)
        )
    }

    func runTwoWaySync() async throws -> TwoWaySyncResponse {
        var req = URLRequest(url: baseURL.appendingPathComponent("sync/two-way"))
        req.httpMethod = "POST"
        let (data, response) = try await urlSession.data(for: req)
        try checkHTTP(data: data, response: response)
        return try JSONDecoder().decode(TwoWaySyncResponse.self, from: data)
    }

    func enqueueDownload(
        title: String,
        url: String,
        headers: [String: String],
        mode: String,
        imdbId: String? = nil,
        mediaType: String? = nil,
        season: Int? = nil,
        episode: Int? = nil,
        seriesId: String? = nil,
        seriesTitle: String? = nil,
        poster: String? = nil,
        year: Int? = nil,
        groupId: String? = nil
    ) async throws -> DownloadRecord {
        struct Body: Encodable {
            let title: String
            let url: String
            let headers: [String: String]
            let mode: String
            let imdb_id: String?
            let media_type: String?
            let season: Int?
            let episode: Int?
            let series_id: String?
            let series_title: String?
            let poster: String?
            let year: Int?
            let group_id: String?
        }
        return try await sendJSON(
            "downloads",
            method: "POST",
            body: Body(
                title: title,
                url: url,
                headers: headers,
                mode: mode,
                imdb_id: imdbId,
                media_type: mediaType,
                season: season,
                episode: episode,
                series_id: seriesId,
                series_title: seriesTitle,
                poster: poster,
                year: year,
                group_id: groupId
            )
        )
    }

    func pauseDownload(id: String) async throws {
        try await sendEmpty("downloads/\(id)/pause", method: "POST")
    }

    func resumeDownload(id: String) async throws -> DownloadRecord {
        var req = URLRequest(url: baseURL.appendingPathComponent("downloads/\(id)/resume"))
        req.httpMethod = "POST"
        let (data, response) = try await urlSession.data(for: req)
        try checkHTTP(data: data, response: response)
        return try JSONDecoder().decode(DownloadRecord.self, from: data)
    }

    func deleteDownload(id: String, removeFile: Bool = false) async throws {
        let url = urlWithQuery("downloads/\(id)", items: [URLQueryItem(name: "remove_file", value: removeFile ? "true" : "false")])
        var req = URLRequest(url: url)
        req.httpMethod = "DELETE"
        let (data, response) = try await urlSession.data(for: req)
        try checkHTTP(data: data, response: response)
    }

    func fetchTorrServerStatus() async throws -> TorrServerStatus {
        try await get("torrserver/status")
    }

    func fetchP2PStats(hash: String? = nil, buffering: Bool = false) async -> P2PStatsResponse? {
        var items: [URLQueryItem] = []
        if let hash, !hash.isEmpty {
            items.append(URLQueryItem(name: "hash", value: hash))
        }
        if buffering {
            items.append(URLQueryItem(name: "buffering", value: "true"))
        }
        let url = items.isEmpty ? baseURL.appendingPathComponent("p2p/stats") : urlWithQuery("p2p/stats", items: items)
        guard let (data, response) = try? await urlSession.data(from: url),
              let http = response as? HTTPURLResponse,
              (200..<300).contains(http.statusCode)
        else {
            return nil
        }
        return try? JSONDecoder().decode(P2PStatsResponse.self, from: data)
    }

    func dropActiveTorrent() async {
        try? await sendEmpty("torrserver/drop", method: "POST")
    }

    /// Kicks TorrServer piece fetching as soon as a P2P `/stream` URL is selected.
    func preloadTorrent(url rawURL: String) async {
        var req = URLRequest(url: baseURL.appendingPathComponent("p2p/preload"))
        req.httpMethod = "POST"
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = try? JSONEncoder().encode(["url": rawURL])
        _ = try? await urlSession.data(for: req)
    }

    func fetchTorrServerStats(hash: String? = nil) async -> TorrServerStats? {
        let items = hash.map { [URLQueryItem(name: "hash", value: $0)] } ?? []
        let url = items.isEmpty ? baseURL.appendingPathComponent("torrserver/stats") : urlWithQuery("torrserver/stats", items: items)
        guard let (data, response) = try? await urlSession.data(from: url),
              let http = response as? HTTPURLResponse,
              (200..<300).contains(http.statusCode),
              data != Data("null".utf8)
        else {
            return nil
        }
        return try? JSONDecoder().decode(TorrServerStats.self, from: data)
    }

    func startTorrServer() async throws -> TorrServerStatus {
        var req = URLRequest(url: baseURL.appendingPathComponent("torrserver/start"))
        req.httpMethod = "POST"
        let (data, response) = try await urlSession.data(for: req)
        try checkHTTP(data: data, response: response)
        return try JSONDecoder().decode(TorrServerStatus.self, from: data)
    }

    func restartTorrServer() async throws -> TorrServerStatus {
        var req = URLRequest(url: baseURL.appendingPathComponent("torrserver/restart"))
        req.httpMethod = "POST"
        let (data, response) = try await urlSession.data(for: req)
        try checkHTTP(data: data, response: response)
        return try JSONDecoder().decode(TorrServerStatus.self, from: data)
    }

    func stopTorrServer() async throws -> TorrServerStatus {
        var req = URLRequest(url: baseURL.appendingPathComponent("torrserver/stop"))
        req.httpMethod = "POST"
        let (data, response) = try await urlSession.data(for: req)
        try checkHTTP(data: data, response: response)
        return try JSONDecoder().decode(TorrServerStatus.self, from: data)
    }

    func shutdownInternalBlocking() {
        var req = URLRequest(url: baseURL.appendingPathComponent("internal/shutdown"))
        req.httpMethod = "POST"
        req.timeoutInterval = 2.5
        let sem = DispatchSemaphore(value: 0)
        URLSession.shared.dataTask(with: req) { _, _, _ in sem.signal() }.resume()
        _ = sem.wait(timeout: .now() + 2.5)
    }

    // MARK: - Process Management

    func stopManagedProxy() {
        shutdownInternalBlocking()
        guard let proc = managedProcess else { return }
        if proc.isRunning {
            proc.terminate()
            proc.waitUntilExit()
        }
        managedProcess = nil
    }

    private func startManagedProxy(binaryURL: URL) throws {
        let proc = Process()
        proc.executableURL = binaryURL
        let parentPid = ProcessInfo.processInfo.processIdentifier
        if let port = baseURL.port {
            proc.arguments = ["--port", "\(port)", "--parent-pid", "\(parentPid)"]
        } else {
            proc.arguments = ["--parent-pid", "\(parentPid)"]
        }
        var env = ProcessInfo.processInfo.environment
        if env["TORRSERVER_BIN"] == nil,
           let resURL = Bundle.main.resourceURL {
            let bundled = resURL.appendingPathComponent("TorrServer")
            if FileManager.default.isExecutableFile(atPath: bundled.path) {
                env["TORRSERVER_BIN"] = bundled.path
            }
        }
        proc.environment = env
        proc.standardOutput = FileHandle.nullDevice
        proc.standardError = FileHandle.standardError
        try proc.run()
        self.managedProcess = proc
    }

    private func findProxyBinary() -> URL? {
        let fm = FileManager.default
        if let envPath = ProcessInfo.processInfo.environment["MKV_PROXY_BIN"],
           fm.isExecutableFile(atPath: envPath) {
            return URL(fileURLWithPath: envPath)
        }
        let execDir = Bundle.main.executableURL?.deletingLastPathComponent()
        let cwd = URL(fileURLWithPath: fm.currentDirectoryPath)
        let repoRoot = cwd.lastPathComponent == "macos" ? cwd.deletingLastPathComponent() : cwd

        var candidates: [URL] = [
            repoRoot.appendingPathComponent("proxy/target/release/mkv-remux-proxy"),
            repoRoot.appendingPathComponent("proxy/target/debug/mkv-remux-proxy"),
        ]
        if let execDir {
            candidates.append(execDir.appendingPathComponent("mkv-remux-proxy"))
            let buildParent = execDir
                .deletingLastPathComponent()
                .deletingLastPathComponent()
                .deletingLastPathComponent()
                .deletingLastPathComponent()
            candidates.append(buildParent.appendingPathComponent("proxy/target/release/mkv-remux-proxy"))
            candidates.append(buildParent.appendingPathComponent("proxy/target/debug/mkv-remux-proxy"))
        }
        return candidates.first { fm.isExecutableFile(atPath: $0.path) }
    }

    // MARK: - HTTP Helpers

    private func urlWithQuery(_ path: String, items: [URLQueryItem]) -> URL {
        var comps = URLComponents(url: baseURL.appendingPathComponent(path), resolvingAgainstBaseURL: false)!
        comps.queryItems = items
        return comps.url!
    }

    private func get<T: Decodable>(_ path: String) async throws -> T {
        try await getURL(baseURL.appendingPathComponent(path))
    }

    private func getURL<T: Decodable>(_ url: URL) async throws -> T {
        let (data, response) = try await urlSession.data(from: url)
        try checkHTTP(data: data, response: response)
        return try JSONDecoder().decode(T.self, from: data)
    }

    private func sendJSON<B: Encodable, T: Decodable>(_ path: String, method: String, body: B) async throws -> T {
        var req = URLRequest(url: baseURL.appendingPathComponent(path))
        req.httpMethod = method
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = try JSONEncoder().encode(body)
        let (data, response) = try await urlSession.data(for: req)
        try checkHTTP(data: data, response: response)
        return try JSONDecoder().decode(T.self, from: data)
    }

    private func sendEmpty(_ path: String, method: String) async throws {
        var req = URLRequest(url: baseURL.appendingPathComponent(path))
        req.httpMethod = method
        let (data, response) = try await urlSession.data(for: req)
        try checkHTTP(data: data, response: response)
    }

    private func checkHTTP(data: Data, response: URLResponse) throws {
        guard let http = response as? HTTPURLResponse else { return }
        guard (200..<300).contains(http.statusCode) else {
            if let decoded = try? JSONDecoder().decode(ProxyErrorBody.self, from: data) {
                throw ProxyClientError.serverError(decoded.message)
            }
            let raw = String(data: data, encoding: .utf8) ?? "HTTP \(http.statusCode)"
            throw ProxyClientError.serverError(raw)
        }
    }
}
