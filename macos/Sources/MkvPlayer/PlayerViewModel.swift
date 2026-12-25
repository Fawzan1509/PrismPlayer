import AppKit
import AVFoundation
import Combine
import Foundation
import MkvPlayerCore
import SwiftUI
import UniformTypeIdentifiers

/// Lightweight isolated clock updated at 4 Hz (`0.25s`) so the scrubber and time labels
/// redraw independently without invalidating the `AVPlayerView` layer tree.
@MainActor
final class PlaybackClock: ObservableObject {
    @Published var currentTime: Double = 0
    @Published var duration: Double = 0
    @Published var isScrubbing: Bool = false
    @Published var scrubValue: Double = 0
}

@MainActor
final class PlayerViewModel: ObservableObject {
    @Published var urlInput: String = ""
    @Published var clipboardCandidateURL: String?
    @Published var isLoading: Bool = false
    @Published var isSeeking: Bool = false
    @Published var statusMessage: String?
    @Published var errorMessage: String?

    @Published var health: HealthResponse?
    @Published var session: SessionResponse?
    @Published var context: PlaybackContext = .direct()
    @Published var isPlaying: Bool = false {
        didSet {
            if isPlaying != oldValue {
                hudModel.setPlaying(isPlaying)
            }
        }
    }
    @Published var isMuted: Bool = false
    @Published var volume: Float = 1.0

    @Published var currentTime: Double = 0
    @Published var duration: Double = 0
    @Published var isScrubbing: Bool = false
    @Published var scrubValue: Double = 0

    // Tracks & subtitles
    @Published var selectedAudioIndex: Int?
    @Published var selectedSubtitleID: String = "off" // "off" | "embedded:<idx>" | "addon:<id>" | "external"
    @Published var addonSubtitles: [AddonSubtitle] = []
    @Published var activeSubtitleText: String?
    @Published var activeSubtitleLine: ActiveSubtitleLine?
    @Published var externalSubtitleName: String?
    @Published var isNotchSafe: Bool = UserDefaults.standard.bool(forKey: "com.prismplayer.notchSafe") {
        didSet { UserDefaults.standard.set(isNotchSafe, forKey: "com.prismplayer.notchSafe") }
    }
    @Published var isLoadingSubtitle: Bool = false
    @Published var subtitleOffsetMs: Double = 0
    @Published var audioOffsetMs: Int = 0
    @Published var subtitleFontSize: Double = 21
    @Published var subtitleBgOpacity: Double = 0.65
    @Published var subtitleBottomOffset: Double = UserDefaults.standard.object(forKey: "com.prismplayer.subBottomOffset") as? Double ?? 114 {
        didSet {
            UserDefaults.standard.set(subtitleBottomOffset, forKey: "com.prismplayer.subBottomOffset")
        }
    }

    // Skip segments & chapters & episode drawer & polish
    @Published var skipSegments: [SkipSegment] = []
    @Published var activeSkipSegment: SkipSegment?
    @Published var showNextEpisodePrompt: Bool = false
    @Published var showEpisodeDrawer: Bool = false {
        didSet { syncOverlayOpenToHUD() }
    }
    @Published var showSubtitleSheet: Bool = false {
        didSet { syncOverlayOpenToHUD() }
    }
    @Published var showStreamsDrawer: Bool = false {
        didSet { syncOverlayOpenToHUD() }
    }
    @Published var showStatsForNerds: Bool = false {
        didSet {
            if showStatsForNerds {
                statsModel.start(
                    proxy: proxy,
                    sessionId: session?.sessionId,
                    player: player,
                    isBufferingProvider: { [weak self] in
                        guard let self else { return false }
                        return self.isLoading || self.player.timeControlStatus == .waitingToPlayAtSpecifiedRate
                    },
                    directPlayerProvider: { [weak self] in
                        self?.isPlayerFetchingRemoteDirectly ?? false
                    }
                )
            } else {
                statsModel.stop()
            }
        }
    }
    @Published var showWarningsPopover: Bool = false {
        didSet { syncOverlayOpenToHUD() }
    }
    @Published var showAudioPopover: Bool = false {
        didSet { syncOverlayOpenToHUD() }
    }
    @Published var hudToast: String?
    @Published var memoryPressureCritical: Bool = false
    @Published var memoryPressureNoticeDismissed: Bool = false
    @Published var playbackRate: Float = 1.0
    @Published var abLoopA: Double?
    @Published var abLoopB: Double?
    @Published var isHoveringControls: Bool = true
    @Published var chapters: [ChapterInfo] = []
    @Published var nightMode: Bool = false
    @Published var aspectMode: VideoAspectMode = .fit
    @Published var nextFailoverCandidate: StreamCandidate?
    @Published var p2pStats: TorrServerStats?
    let p2pTelemetry = P2PTelemetryModel()
    /// Isolated startup preload progress state (kept out of `@Published` VM fields
    /// so 8 Hz progress ticks never re-render `PlayerOverlayView` or `AVPlayerView`).
    let startupProgress = StartupProgressModel()
    let playbackClock = PlaybackClock()
    let metricsTracker = AVMetricsTracker()
    let statsModel = StatsForNerdsModel()
    let hudModel = PlayerHUDVisibilityModel()
    private var preBoostPlaybackRate: Float?
    @Published var bitrateWarning: String?

    // Settings mirror
    @Published var settings = AppSettings()

    // Callbacks into AppState
    var onRequestPlayEpisode: ((EpisodeInfo, PlaybackContext) -> Void)?
    var onRequestPlayFallback: ((StreamCandidate, PlaybackContext) -> Void)?
    var onRequestClose: (() -> Void)?
    var onRequestMiniPlayer: (() -> Void)?
    var onSettingsChanged: ((AppSettings) -> Void)?
    /// True while the main player overlay or mini player is on screen.
    var isPlayerSurfaceActive: (() -> Bool)?

    let player = AVQueuePlayer()
    private var wasPlayingBeforeScrub = false
    private var queuedNextEpisodeItem: AVPlayerItem?
    @Published var liveDisplaySupportsEDR: Bool = true
    let nowPlaying = NowPlayingManager()
    let pipManager = PiPManager()
    let audioMonitor = AudioRouteMonitor()
    private let displayRefreshManager = DisplayRefreshRateManager()
    private let proxy: ProxyClient
    private var timeObserver: Any?
    private var cancellables = Set<AnyCancellable>()
    private var itemCancellables = Set<AnyCancellable>()
    private var subtitleCues: [SubtitleCue] = []
    private var subtitleManuallySelected = false
    private var autoSubtitleApplied = false
    private var addonSubtitleSearchPending = false
    private var seekOffsetSeconds: Double = 0
    private var autoSkippedIDs = Set<String>()
    private var lastProgressSaveAt: Double = -999
    private var lastScrobblePercent: Double = -1
    private var currentSourceURL: String = ""
    private var attemptedFallbackURLs = Set<String>()
    private var launchGate = PlaybackLaunchGate()
    private var playbackTask: Task<Void, Never>?
    private var metadataTasks: [Task<Void, Never>] = []
    private var p2pPollTask: Task<Void, Never>?
    private var pendingSeekTask: Task<Void, Never>?
    private var activeSeekTask: Task<Void, Never>?
    private var sessionHealthTask: Task<Void, Never>?
    private var nextEpisodePrewarmTask: Task<Void, Never>?
    private var prewarmedTorrentActive = false
    private var recoveryRetriesUsed: Int = 0
    private var recoveryInFlight = false
    private var recoveryTask: Task<Void, Never>?
    private var stallDebounceTask: Task<Void, Never>?
    private var healthyPlayingSince: Date?
    @Published var lastReconnectReason: String?
    private var belowRequiredSince: Date?
    private var streamingActivity: NSObjectProtocol?
    private var pausedByAirPodsDisconnectAt: Date?
    private var wasPlayingBeforeAirPodsDisconnect = false
    private var autoResumeTask: Task<Void, Never>?
    private var audioRouteResyncTask: Task<Void, Never>?

    var isHDRContent: Bool {
        guard let dr = session?.probe.video?.dynamicRange else { return false }
        return dr == .dolbyVision || dr == .hdr10 || dr == .hlg
    }

    private let sleepAssertion = SleepAssertionController()
    private var autoFailoverUsedForLaunch: Bool = false

    private func updateStreamingPowerState(isActivePlaying: Bool, isBuffering: Bool) {
        // Prevent display sleep ONLY while actively playing video (false when paused/stopped).
        if player.preventsDisplaySleepDuringVideoPlayback != isActivePlaying {
            player.preventsDisplaySleepDuringVideoPlayback = isActivePlaying
        }
        sleepAssertion.setActive(isActivePlaying)
        // Hold App Nap prevention token ONLY while a remux or P2P session is live and active.
        let needsActivity = (session?.playbackMode != "direct" && session != nil || p2pTelemetry.isActiveP2P)
            && (isActivePlaying || isBuffering)
        if needsActivity && streamingActivity == nil {
            streamingActivity = ProcessInfo.processInfo.beginActivity(
                options: .userInitiatedAllowingIdleSystemSleep,
                reason: "PrismPlayer active media streaming"
            )
        } else if !needsActivity, let token = streamingActivity {
            ProcessInfo.processInfo.endActivity(token)
            streamingActivity = nil
        }
    }

    init(proxy: ProxyClient = ProxyClient()) {
        self.proxy = proxy
        player.automaticallyWaitsToMinimizeStalling = true
        player.preventsDisplaySleepDuringVideoPlayback = false
        player.volume = volume
        setupPlayerObservers()
        setupNowPlayingCommands()
        refreshClipboardCandidate()
        audioMonitor.onRouteChange = { [weak self] old, new in
            self?.handleAudioRouteChange(from: old, to: new)
        }
        audioMonitor.onLowBattery = { [weak self] message in
            self?.showHudToast(message)
        }
        audioMonitor.start()
        hudModel.playbackSnapshotProvider = { [weak self] in
            guard let self else { return (0, 1.0) }
            let cur = self.playbackClock.currentTime > 0 ? self.playbackClock.currentTime : self.currentTime
            let dur = self.playbackClock.duration > 0 ? self.playbackClock.duration : self.duration
            return (max(0, dur - cur), self.playbackRate)
        }
    }

    func applySettings(_ newSettings: AppSettings) {
        settings = newSettings
        subtitleFontSize = newSettings.subtitleFontSize
        subtitleBgOpacity = newSettings.subtitleBgOpacity
        nightMode = newSettings.nightMode
        if let mode = VideoAspectMode(rawValue: newSettings.videoAspectMode) {
            aspectMode = mode
        }
        applyBufferSettings(newSettings)
        applySpatialAudioToCurrentItem()
    }

    /// Computes a healthy `AVPlayerItem.preferredForwardBufferDuration` (45–60s baseline,
    /// safely capped within 75% of the active RAM ring capacity when bitrate is known).
    private func effectiveForwardBufferDuration() -> Double {
        let userFloor = Double(max(45, settings.avplayerForwardBufferSec))
        let capBytes = Double(max(128, settings.ramBufferLimitMb)) * 1024.0 * 1024.0
        if let reqBps = session?.requiredBps, reqBps > 0 {
            let ringSeconds = (capBytes * 0.75) / reqBps
            return min(userFloor, max(30.0, ringSeconds.rounded(.down)))
        }
        return userFloor
    }

    /// Applies buffer settings immediately, including the active `AVPlayerItem`.
    func applyBufferSettings(_ newSettings: AppSettings) {
        settings.ramBufferLimitMb = newSettings.ramBufferLimitMb
        settings.ramRewindPercent = newSettings.ramRewindPercent
        settings.avplayerForwardBufferSec = newSettings.avplayerForwardBufferSec
        settings.prebufferWhilePaused = newSettings.prebufferWhilePaused
        guard let item = player.currentItem else { return }
        let target = effectiveForwardBufferDuration()
        if item.preferredForwardBufferDuration != target {
            item.preferredForwardBufferDuration = target
        }
    }

    private func setupNowPlayingCommands() {
        nowPlaying.onPlay = { [weak self] in
            self?.clearAutoResumeState()
            self?.player.play()
        }
        nowPlaying.onPause = { [weak self] in
            self?.clearAutoResumeState()
            self?.player.pause()
        }
        nowPlaying.onToggle = { [weak self] in self?.togglePlayPause() }
        nowPlaying.onSkipForward = { [weak self] in self?.skip(by: 10) }
        nowPlaying.onSkipBackward = { [weak self] in self?.skip(by: -10) }
        nowPlaying.onSeek = { [weak self] target in self?.commitSeek(to: target) }
    }

    var hasActiveSession: Bool { session != nil || (context.isHlsDirect && !currentSourceURL.isEmpty) }

    /// True only when AVPlayer itself fetches a remote URL (not the 127.0.0.1 proxy).
    /// Used to decide whether `observedBitrate` is genuine upstream throughput.
    var isPlayerFetchingRemoteDirectly: Bool {
        if let session {
            guard session.playbackMode == "direct" else { return false }
            let lc = session.playlistUrl.lowercased()
            return (lc.hasPrefix("http://") || lc.hasPrefix("https://"))
                && !lc.contains("127.0.0.1") && !lc.contains("localhost")
        }
        if context.isHlsDirect && context.headers.isEmpty {
            let lc = currentSourceURL.lowercased()
            return lc.hasPrefix("http://") || lc.hasPrefix("https://")
        }
        return false
    }

    var activeAudioTrack: AudioStreamInfo? {
        guard let session else { return nil }
        if let idx = selectedAudioIndex {
            return session.probe.audioStreams.first { $0.streamIndex == idx }
        }
        return session.probe.audioStreams.first
    }

    var canConvertDvP7: Bool {
        guard let session, let dv = session.probe.video?.dolbyVision else { return false }
        return dv.profile == 7 && (health?.doviToolAvailable ?? false)
    }

    func refreshClipboardCandidate() {
        guard let raw = NSPasteboard.general.string(forType: .string)?.trimmingCharacters(in: .whitespacesAndNewlines),
              isStreamableURL(raw)
        else {
            clipboardCandidateURL = nil
            return
        }
        clipboardCandidateURL = raw != currentSourceURL ? raw : nil
    }

    func pasteAndPlayFromClipboard() {
        guard let raw = NSPasteboard.general.string(forType: .string)?.trimmingCharacters(in: .whitespacesAndNewlines),
              isStreamableURL(raw)
        else {
            errorMessage = "Clipboard does not contain a valid http:// or https:// stream URL."
            return
        }
        urlInput = raw
        clipboardCandidateURL = nil
        startStream(raw, context: .direct(title: URL(string: raw)?.lastPathComponent ?? "Stream", isHls: raw.lowercased().contains(".m3u8")))
    }

    func playEnteredURL() {
        let trimmed = urlInput.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            errorMessage = "Paste a stream URL (e.g. Stremio local server or Debrid HTTPS link)."
            return
        }
        startStream(trimmed, context: .direct(title: URL(string: trimmed)?.lastPathComponent ?? "Stream", isHls: trimmed.lowercased().contains(".m3u8")))
    }

    /// Monotonic generation of the current playback launch (used by tests/diagnostics).
    var playbackGeneration: Int { launchGate.currentGeneration }

    /// True only while the launch is newest, its task is not cancelled, and the player surface is active.
    private func isPlaybackStillWanted(generation: Int) -> Bool {
        let overlayActive = isPlayerSurfaceActive?() ?? true
        return launchGate.isCurrent(generation: generation, cancelled: Task.isCancelled, overlayActive: overlayActive)
    }

    private static let startupCushionFloorSeconds: Double = 8.0
    private static let startupCushionMaxWaitSeconds: Double = 14.0

    /// True for a TorrServer `/stream?link=...` URL (magnet/infoHash P2P playback).
    private static func isTorrServerP2PURL(_ rawURL: String) -> Bool {
        guard let url = URL(string: rawURL),
              url.host == "127.0.0.1" || url.host == "localhost",
              url.path == "/stream" || url.path.hasSuffix("/stream"),
              let comps = URLComponents(url: url, resolvingAgainstBaseURL: false),
              let items = comps.queryItems,
              items.contains(where: { $0.name == "link" && !($0.value ?? "").isEmpty })
        else { return false }
        return true
    }

    /// Holds `AVPlayer.play()` until the RAM ring has a small initial cushion (or the bounded
    /// startup wait expires) so slow first pieces don't start and immediately stall.
    private func waitForStartupCushion(sessionId: String, generation: Int) async {
        let deadline = Date().addingTimeInterval(Self.startupCushionMaxWaitSeconds)
        while !Task.isCancelled, Date() < deadline {
            guard isPlaybackStillWanted(generation: generation) else { return }
            if let health = await proxy.fetchSessionHealth(sessionId: sessionId) {
                guard isPlaybackStillWanted(generation: generation) else { return }
                if !health.alive { return }
                let buffered = health.ringStats?.ramBufferedSeconds ?? 0
                let percent = health.preloadPercent ?? health.ringStats?.preloadPercent ?? 0
                if buffered >= Self.startupCushionFloorSeconds || percent >= 99.0 { return }
            }
            try? await Task.sleep(nanoseconds: 120_000_000)
        }
    }

    /// Invalidates every pending playback task/probe/session resolve.
    private func cancelPendingPlaybackLaunch() {
        launchGate.invalidate()
        playbackTask?.cancel()
        playbackTask = nil
        metadataTasks.forEach { $0.cancel() }
        metadataTasks.removeAll()
        addonSubtitleSearchPending = false
    }

    private func isCurrentSeries() -> Bool {
        context.mediaType.lowercased() == "series" || context.season != nil
    }

    private func seriesPreferenceKey() -> String? {
        guard isCurrentSeries() else { return nil }
        let raw = context.imdbId?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return raw.isEmpty ? nil : raw
    }

    private func saveSeriesTrackPref(audioLang: String? = nil, subtitleLang: String? = nil) {
        guard let sid = seriesPreferenceKey() else { return }
        var pref = settings.seriesTrackPrefs[sid] ?? SeriesTrackPreference()
        if let audioLang, !audioLang.isEmpty { pref.audioLang = audioLang }
        if let subtitleLang, !subtitleLang.isEmpty { pref.subtitleLang = subtitleLang }
        settings.seriesTrackPrefs[sid] = pref
        onSettingsChanged?(settings)
    }

    private var isCurrentVideoHDR: Bool {
        guard liveDisplaySupportsEDR, let dr = session?.probe.video?.dynamicRange else { return false }
        return dr != .sdr
    }

    func refreshLiveEDRHeadroom(for window: NSWindow? = nil) {
        let info = HardwareMonitor.currentDisplayInfo(for: window)
        let supports = PlaybackHelpers.displaySupportsEDR(
            currentEDR: info.currentEDR,
            potentialEDR: info.potentialEDR
        )
        if supports != liveDisplaySupportsEDR {
            liveDisplaySupportsEDR = supports
            applySubtitleTextStyleRules()
        }
    }

    func enqueueNextEpisodeItem(url: URL) {
        clearQueuedNextEpisodeItem()
        let nextItem = AVPlayerItem(url: url)
        nextItem.preferredForwardBufferDuration = effectiveForwardBufferDuration()
        nextItem.allowedAudioSpatializationFormats = SpatialAudioMode.from(settings.spatialAudioMode).formats
        if player.canInsert(nextItem, after: player.currentItem) {
            player.insert(nextItem, after: player.currentItem)
            queuedNextEpisodeItem = nextItem
        }
    }

    func clearQueuedNextEpisodeItem() {
        if let queued = queuedNextEpisodeItem {
            player.remove(queued)
            queuedNextEpisodeItem = nil
        }
    }

    /// Light-gray luminance in HDR/Dolby Vision (default 0.75) so pure `#FFFFFF` doesn't sear HDR displays.
    var subtitleTextColor: Color {
        let lum = PlaybackHelpers.subtitleLuminance(isHDR: isCurrentVideoHDR, hdrBrightness: settings.subtitleHdrBrightness)
        return Color(red: lum, green: lum, blue: lum)
    }

    func applySubtitleTextStyleRules() {
        guard let item = player.currentItem else { return }
        let lum = Float(PlaybackHelpers.subtitleLuminance(isHDR: isCurrentVideoHDR, hdrBrightness: settings.subtitleHdrBrightness))
        let argb: [Float] = [1.0, lum, lum, lum]
        let attrs: [String: Any] = [
            kCMTextMarkupAttribute_ForegroundColorARGB as String: argb
        ]
        if let rule = AVTextStyleRule(textMarkupAttributes: attrs) {
            item.textStyleRules = [rule]
        }
    }

    private func applyPlaybackRateAndPitch(rate: Float, to item: AVPlayerItem?) {
        guard let item else { return }
        // At 1.0x leave audioTimePitchAlgorithm at default/varispeed so E-AC-3 passthrough is never disturbed.
        if abs(rate - 1.0) >= 0.001 {
            item.audioTimePitchAlgorithm = .spectral
        } else {
            item.audioTimePitchAlgorithm = .varispeed
        }
    }

    func startStream(_ rawURL: String, context: PlaybackContext = .direct(), dvP7Convert: Bool = false, fromFailover: Bool = false) {
        if !fromFailover {
            autoFailoverUsedForLaunch = false
        }
        let generation = launchGate.beginLaunch()
        playbackTask?.cancel()
        playbackTask = nil
        metadataTasks.forEach { $0.cancel() }
        metadataTasks.removeAll()
        // Tear down any previous item/session so a stale launch can never leave audio alive.
        player.pause()
        player.replaceCurrentItem(with: nil)
        itemCancellables.removeAll()
        if let oldID = session?.sessionId {
            session = nil
            Task { await proxy.deleteSession(sessionId: oldID) }
        }
        self.context = context
        self.currentSourceURL = rawURL
        errorMessage = nil
        isLoading = true
        clipboardCandidateURL = nil
        subtitleCues = []
        activeSubtitleText = nil
        externalSubtitleName = nil
        selectedAudioIndex = nil
        selectedSubtitleID = "off"
        subtitleManuallySelected = false
        autoSubtitleApplied = false
        addonSubtitleSearchPending = false
        subtitleOffsetMs = 0
        audioOffsetMs = currentOutputPreset.audioOffsetMs
        clearAutoResumeState()
        skipSegments = []
        activeSkipSegment = nil
        autoSkippedIDs.removeAll()
        addonSubtitles = []
        chapters = []
        showNextEpisodePrompt = false
        nextFailoverCandidate = nil
        lastProgressSaveAt = -999
        lastScrobblePercent = -1
        playbackRate = 1.0
        attemptedFallbackURLs.insert(rawURL)
        recoveryRetriesUsed = 0
        cancelStallDebounce()
        recoveryTask?.cancel()
        recoveryTask = nil
        recoveryInFlight = false
        healthyPlayingSince = nil
        lastReconnectReason = nil
        statsModel.lastReconnectReason = nil
        belowRequiredSince = nil
        bitrateWarning = nil
        cancelNextEpisodePrewarm()
        p2pTelemetry.start(proxy: proxy, rawURL: rawURL) { [weak self] in
            guard let self else { return false }
            return self.isLoading || self.player.timeControlStatus == .waitingToPlayAtSpecifiedRate
        }
        startupProgress.beginConnecting(
            proxy: proxy,
            player: player,
            generation: generation,
            speedProvider: { [weak self] in
                guard let self, self.p2pTelemetry.isActiveP2P else { return nil }
                return self.p2pTelemetry.stats?.downloadSpeedBps
            },
            peerProvider: { [weak self] in
                guard let self, self.p2pTelemetry.isActiveP2P,
                      let stats = self.p2pTelemetry.stats else { return nil }
                if let active = stats.activePeers, active > 0 { return active }
                if let seeders = stats.connectedSeeders, seeders > 0 { return seeders }
                return nil
            },
            canTryNextProvider: { [weak self] in
                self?.canTryNextStream ?? false
            },
            onTryNext: { [weak self] in
                self?.triggerManualFailover()
            }
        )

        if context.isHlsDirect {
            // Public HLS streams (no custom headers) go straight to AVPlayer for zero-overhead
            // native fMP4 / BYTERANGE / Dolby Vision / E-AC-3 Atmos playback.
            // Header-protected HLS streams route through our 127.0.0.1 proxy (which forwards Range/206).
            statusMessage = nil
            let targetURL: URL?
            if context.headers.isEmpty {
                targetURL = URL(string: rawURL)
            } else {
                targetURL = proxy.proxiedStreamURL(for: rawURL, headers: context.headers) ?? URL(string: rawURL)
            }
            guard let finalURL = targetURL else {
                isLoading = false
                statusMessage = nil
                startupProgress.cancelIfCurrent(generation: generation)
                errorMessage = "Invalid HLS URL."
                return
            }
            guard isPlaybackStillWanted(generation: generation) else { return }
            startupProgress.beginDirectHLS(generation: generation)
            session = nil
            seekOffsetSeconds = 0
            duration = 0
            currentTime = 0
            if playAVPlayerURL(finalURL, autoPlay: true, generation: generation) {
                statusMessage = nil
                isLoading = false
                loadMetadataExtras(for: context, generation: generation)
            } else {
                statusMessage = nil
                isLoading = false
                startupProgress.cancelIfCurrent(generation: generation)
            }
            return
        }

        statusMessage = nil
        playbackTask = Task { [weak self] in
            guard let self else { return }
            do {
                let h = try await self.proxy.ensureRunning()
                guard self.isPlaybackStillWanted(generation: generation) else {
                    if generation == self.launchGate.currentGeneration {
                        self.isLoading = false
                        self.statusMessage = nil
                        self.startupProgress.cancelIfCurrent(generation: generation)
                    }
                    return
                }
                self.health = h
                guard h.ffmpegAvailable && h.ffprobeAvailable else {
                    throw ProxyClientError.proxyUnavailable(
                        "ffmpeg/ffprobe are required. Install them with: brew install ffmpeg"
                    )
                }
                if Self.isTorrServerP2PURL(rawURL) {
                    await self.proxy.preloadTorrent(url: rawURL)
                    guard self.isPlaybackStillWanted(generation: generation) else {
                        if generation == self.launchGate.currentGeneration {
                            self.isLoading = false
                            self.statusMessage = nil
                            self.startupProgress.cancelIfCurrent(generation: generation)
                        }
                        return
                    }
                }

                let preferredAudio = PlaybackHelpers.effectiveAudioLanguage(
                    seriesId: self.context.imdbId,
                    isSeries: self.isCurrentSeries(),
                    seriesPrefs: self.settings.seriesTrackPrefs,
                    defaultLang: self.settings.preferredAudioLang
                )
                let newSession = try await self.proxy.createSession(
                    streamURL: rawURL,
                    headers: context.headers,
                    seekSeconds: context.initialSeekSeconds,
                    dvP7Convert: dvP7Convert,
                    audioFallback: self.settings.audioFallback,
                    nightMode: self.nightMode,
                    preferredAudioLang: preferredAudio
                )
                guard self.isPlaybackStillWanted(generation: generation) else {
                    // Stale launch (early exit / newer tap): delete the orphaned proxy session.
                    await self.proxy.deleteSession(sessionId: newSession.sessionId)
                    if generation == self.launchGate.currentGeneration {
                        self.isLoading = false
                        self.statusMessage = nil
                        self.startupProgress.cancelIfCurrent(generation: generation)
                    }
                    return
                }
                self.startupProgress.attachSession(newSession.sessionId, generation: generation)
                if (newSession.playbackMode ?? "remux") != "direct" {
                    await self.waitForStartupCushion(sessionId: newSession.sessionId, generation: generation)
                    guard self.isPlaybackStillWanted(generation: generation) else {
                        await self.proxy.deleteSession(sessionId: newSession.sessionId)
                        if generation == self.launchGate.currentGeneration {
                            self.isLoading = false
                            self.statusMessage = nil
                            self.startupProgress.cancelIfCurrent(generation: generation)
                        }
                        return
                    }
                }
                guard self.applySession(newSession, autoPlay: true, generation: generation) else {
                    if self.session?.sessionId == newSession.sessionId { self.session = nil }
                    await self.proxy.deleteSession(sessionId: newSession.sessionId)
                    if generation == self.launchGate.currentGeneration {
                        self.isLoading = false
                        self.statusMessage = nil
                        self.startupProgress.cancelIfCurrent(generation: generation)
                    }
                    return
                }
                self.statusMessage = nil
                self.isLoading = false
                self.loadMetadataExtras(for: context, generation: generation)
                self.sendScrobble(action: "start")
            } catch {
                guard generation == self.launchGate.currentGeneration else { return }
                self.isLoading = false
                self.statusMessage = nil
                self.startupProgress.cancelIfCurrent(generation: generation)
                self.handleStreamFailure(error.localizedDescription)
            }
        }
    }

    private func loadMetadataExtras(for ctx: PlaybackContext, generation: Int) {
        if let imdbId = ctx.imdbId, !imdbId.isEmpty {
            addonSubtitleSearchPending = true
            let skipTask = Task { [weak self] in
                guard let self else { return }
                let remote = await self.proxy.fetchSkipSegments(
                    imdbId: imdbId,
                    type: ctx.mediaType,
                    season: ctx.season,
                    episode: ctx.episode
                )
                guard self.isPlaybackStillWanted(generation: generation) else { return }
                if !remote.isEmpty {
                    self.skipSegments = remote
                } else if !self.chapters.isEmpty {
                    // Offline fallback: derive Skip Intro / Recap / Credits directly from MKV chapter titles.
                    self.skipSegments = Self.chaptersToSkipSegments(self.chapters)
                }
            }
            metadataTasks.append(skipTask)
            let subTask = Task { [weak self] in
                guard let self else { return }
                let fetched = (try? await self.proxy.searchAddonSubtitles(
                    type: ctx.mediaType,
                    imdbId: imdbId,
                    season: ctx.season,
                    episode: ctx.episode
                )) ?? []
                guard self.isPlaybackStillWanted(generation: generation) else { return }
                self.addonSubtitles = fetched
                self.addonSubtitleSearchPending = false
                self.applyDefaultSubtitleIfNeeded()
                // Note when MKV only ships bitmap PGS/VobSub subtitles and suggest external addon subs.
                if let subs = self.session?.probe.subtitleStreams,
                   !subs.isEmpty,
                   !subs.contains(where: \.isTextBased),
                   !self.addonSubtitles.isEmpty {
                    self.showHudToast("PGS/VobSub only — external subtitles loaded in menu")
                }
            }
            metadataTasks.append(subTask)
        } else {
            addonSubtitleSearchPending = false
            applyDefaultSubtitleIfNeeded()
            if !chapters.isEmpty {
                skipSegments = Self.chaptersToSkipSegments(chapters)
            }
        }
    }

    private static func chaptersToSkipSegments(_ chapters: [ChapterInfo]) -> [SkipSegment] {
        var out: [SkipSegment] = []
        for ch in chapters {
            guard ch.endSeconds > ch.startSeconds + 2.0 else { continue }
            let lc = ch.title.trimmingCharacters(in: .whitespaces).lowercased()
            let hasWord: (String) -> Bool = { w in
                lc == w || lc.hasPrefix("\(w) ") || lc.hasPrefix("\(w):") || lc.hasSuffix(" \(w)") || lc.contains(" \(w) ")
            }
            if hasWord("recap") || lc.contains("previously on") {
                out.append(SkipSegment(kind: "recap", label: "Skip Recap", startSeconds: ch.startSeconds, endSeconds: ch.endSeconds, source: "MKV Chapter"))
            } else if hasWord("op") || lc.contains("opening") || lc.contains("intro") {
                out.append(SkipSegment(kind: "intro", label: "Skip Intro", startSeconds: ch.startSeconds, endSeconds: ch.endSeconds, source: "MKV Chapter"))
            } else if hasWord("ed") || lc.contains("ending") || lc.contains("credits") || lc.contains("outro") {
                out.append(SkipSegment(kind: "credits", label: "Skip Credits", startSeconds: ch.startSeconds, endSeconds: ch.endSeconds, source: "MKV Chapter"))
            }
        }
        return out
    }

    func jumpToNextChapter() {
        guard !chapters.isEmpty else { return }
        let now = currentTime
        if let next = chapters.first(where: { $0.startSeconds > now + 1.0 }) {
            commitSeek(to: next.startSeconds)
            showHudToast("Chapter: \(next.title)")
        }
    }

    func jumpToPreviousChapter() {
        guard !chapters.isEmpty else { return }
        let now = currentTime
        if let prev = chapters.last(where: { $0.startSeconds < now - 2.5 }) {
            commitSeek(to: prev.startSeconds)
            showHudToast("Chapter: \(prev.title)")
        } else if let first = chapters.first {
            commitSeek(to: first.startSeconds)
            showHudToast("Chapter: \(first.title)")
        }
    }

    private func nextUntriedFallbackCandidate() -> StreamCandidate? {
        context.fallbackCandidates.first { cand in
            guard let u = cand.url, !u.isEmpty else { return false }
            return !attemptedFallbackURLs.contains(u)
        }
    }

    /// True while another ranked stream is available for the error banner action.
    var canTryNextStream: Bool {
        nextFailoverCandidate != nil || nextUntriedFallbackCandidate() != nil
    }

    var canRetryCurrentStream: Bool {
        !currentSourceURL.isEmpty
    }

    func retryCurrentStream() {
        let url = currentSourceURL
        guard !url.isEmpty else { return }
        let savedContext = context
        errorMessage = nil
        startStream(url, context: savedContext)
    }

    /// Strips query strings from HTTP(S) URLs so long presigned R2/S3 tokens aren't dumped in banners.
    static func sanitizeErrorDisplay(_ raw: String) -> String {
        PlaybackHelpers.sanitizePresignedURLs(raw)
    }

    private func handleStreamFailure(_ message: String) {
        startupProgress.cancelAll()
        let next = nextUntriedFallbackCandidate() ?? nextFailoverCandidate
        if let next {
            if settings.autoFailover && !autoFailoverUsedForLaunch {
                autoFailoverUsedForLaunch = true
                errorMessage = "Stream failed (\(Self.sanitizeErrorDisplay(message))). Switching to fallback: \(next.quality) \(next.providerName)…"
                onRequestPlayFallback?(next, context)
            } else {
                nextFailoverCandidate = next
                errorMessage = "Stream failed: \(Self.sanitizeErrorDisplay(message))"
                Task { await proxy.dropActiveTorrent() }
            }
        } else {
            nextFailoverCandidate = nil
            errorMessage = Self.sanitizeErrorDisplay(message)
            Task { await proxy.dropActiveTorrent() }
        }
    }

    func triggerManualFailover() {
        guard let next = nextFailoverCandidate ?? nextUntriedFallbackCandidate() else { return }
        nextFailoverCandidate = nil
        errorMessage = nil
        onRequestPlayFallback?(next, context)
    }

    func toggleNightMode() {
        nightMode.toggle()
        settings.nightMode = nightMode
        updateCurrentOutputPreset { $0.nightMode = nightMode }
        guard let currentSession = session else { return }
        let resumeAt = currentTime
        let wasPlaying = isPlaying || player.timeControlStatus == .playing
        isSeeking = true
        statusMessage = nightMode ? "Enabling Night Mode (DRC)…" : "Restoring original audio…"
        let gen = launchGate.currentGeneration

        Task {
            do {
                let updated = try await proxy.seek(
                    sessionId: currentSession.sessionId,
                    positionSeconds: resumeAt,
                    audioStreamIndex: selectedAudioIndex,
                    dvP7Convert: currentSession.dvP7Convert,
                    nightMode: nightMode,
                    audioOffsetMs: audioOffsetMs
                )
                guard self.isPlaybackStillWanted(generation: gen) else { return }
                self.applySession(updated, autoPlay: wasPlaying, generation: gen)
                self.statusMessage = nil
                self.isSeeking = false
            } catch {
                guard self.launchGate.currentGeneration == gen else { return }
                self.isSeeking = false
                self.statusMessage = nil
                self.errorMessage = error.localizedDescription
            }
        }
    }

    func setAudioOffsetMs(_ ms: Int) {
        let clamped = max(-500, min(500, ms))
        guard clamped != audioOffsetMs else { return }
        audioOffsetMs = clamped
        updateCurrentOutputPreset { $0.audioOffsetMs = clamped }
        guard let currentSession = session else { return }
        let resumeAt = currentTime
        let wasPlaying = isPlaying || player.timeControlStatus == .playing
        isSeeking = true
        statusMessage = clamped == 0 ? "Resetting audio sync…" : "Adjusting audio sync (\(clamped > 0 ? "+" : "")\(clamped) ms)…"
        let gen = launchGate.currentGeneration

        Task {
            do {
                let updated = try await proxy.seek(
                    sessionId: currentSession.sessionId,
                    positionSeconds: resumeAt,
                    audioStreamIndex: selectedAudioIndex,
                    dvP7Convert: currentSession.dvP7Convert,
                    nightMode: nightMode,
                    audioOffsetMs: clamped
                )
                guard self.isPlaybackStillWanted(generation: gen) else { return }
                self.applySession(updated, autoPlay: wasPlaying, generation: gen)
                self.statusMessage = nil
                self.isSeeking = false
            } catch {
                guard self.launchGate.currentGeneration == gen else { return }
                self.isSeeking = false
                self.statusMessage = nil
                self.errorMessage = error.localizedDescription
            }
        }
    }

    func setAspectMode(_ mode: VideoAspectMode) {
        guard aspectMode != mode else {
            showHudToast("Video Fit: \(mode.label)")
            return
        }
        aspectMode = mode
        showHudToast("Video Fit: \(mode.label)")
    }

    func cycleAspectMode() {
        let modes = VideoAspectMode.allCases
        let idx = modes.firstIndex(of: aspectMode) ?? 0
        setAspectMode(modes[(idx + 1) % modes.count])
    }

    func beginSpeedBoost2x() {
        guard preBoostPlaybackRate == nil, hasActiveSession, isPlaying else { return }
        preBoostPlaybackRate = playbackRate
        hudModel.isBoosted2x = true
        player.rate = 2.0
    }

    func endSpeedBoost2x() {
        guard let restore = preBoostPlaybackRate else {
            hudModel.isBoosted2x = false
            return
        }
        preBoostPlaybackRate = nil
        hudModel.isBoosted2x = false
        if isPlaying {
            player.rate = restore
        }
    }

    private func syncOverlayOpenToHUD() {
        hudModel.setOverlayOpen(
            showEpisodeDrawer || showSubtitleSheet || showStreamsDrawer || showWarningsPopover || showAudioPopover
        )
    }

    func toggleNotchSafe() {
        isNotchSafe.toggle()
        showHudToast(isNotchSafe ? "Notch-Safe Fullscreen: On" : "Full Display Mode")
    }

    func sendScrobble(action: String) {
        guard let imdbId = context.imdbId, duration > 30 else { return }
        let pct = min(max((currentTime / duration) * 100.0, 0), 100)
        if action == "pause" && abs(pct - lastScrobblePercent) < 0.5 { return }
        lastScrobblePercent = pct
        Task {
            await proxy.sendScrobble(
                action: action,
                type: context.mediaType,
                imdbId: imdbId,
                title: context.title,
                season: context.season,
                episode: context.episode,
                progressPercent: pct
            )
        }
    }

    func togglePlayPause() {
        guard hasActiveSession else { return }
        clearAutoResumeState()
        if player.timeControlStatus == .playing {
            player.pause()
            saveWatchProgress(force: true)
            sendScrobble(action: "pause")
        } else {
            player.play()
            sendScrobble(action: "start")
        }
    }

    // MARK: - Native macOS AirPods / Audio Output Integration

    var currentOutputPreset: AudioOutputPreset {
        audioMonitor.route.isWirelessHeadphones
            ? settings.audioOutputPresets.airpods
            : settings.audioOutputPresets.speakers
    }

    func setSpatialAudioMode(_ mode: SpatialAudioMode, persistPreset: Bool = true) {
        settings.spatialAudioMode = mode.rawValue
        applySpatialAudioToCurrentItem(mode)
        if persistPreset {
            updateCurrentOutputPreset { $0.spatialAudioMode = mode.rawValue }
        }
    }

    func setPauseOnAirpodsDisconnect(_ enabled: Bool) {
        settings.pauseOnAirpodsDisconnect = enabled
        onSettingsChanged?(settings)
    }

    func setAutoResumeAirpods(_ enabled: Bool) {
        settings.autoResumeAirpods = enabled
        if !enabled { clearAutoResumeState() }
        onSettingsChanged?(settings)
    }

    func setNightModeEnabled(_ enabled: Bool) {
        guard enabled != nightMode else { return }
        toggleNightMode()
    }

    private func applySpatialAudioToCurrentItem(_ mode: SpatialAudioMode? = nil) {
        let resolved = mode ?? SpatialAudioMode.from(settings.spatialAudioMode)
        if let item = player.currentItem {
            item.allowedAudioSpatializationFormats = resolved.formats
        }
    }

    private func updateCurrentOutputPreset(_ mutate: (inout AudioOutputPreset) -> Void) {
        if audioMonitor.route.isWirelessHeadphones {
            mutate(&settings.audioOutputPresets.airpods)
        } else {
            mutate(&settings.audioOutputPresets.speakers)
        }
        onSettingsChanged?(settings)
    }

    private func handleAudioRouteChange(from old: AudioOutputRoute, to new: AudioOutputRoute) {
        let wasWireless = old.isWirelessHeadphones
        let nowWireless = new.isWirelessHeadphones

        if wasWireless && !nowWireless {
            if settings.pauseOnAirpodsDisconnect,
               player.timeControlStatus == .playing || isPlaying {
                player.pause()
                isPlaying = false
                wasPlayingBeforeAirPodsDisconnect = true
                pausedByAirPodsDisconnectAt = Date()
                showHudToast(old.isAirPods ? "AirPods disconnected — Paused" : "Bluetooth audio disconnected — Paused")
                scheduleAutoResumeExpiry()
            }
        } else if !wasWireless && nowWireless {
            if settings.autoResumeAirpods,
               let pausedAt = pausedByAirPodsDisconnectAt,
               wasPlayingBeforeAirPodsDisconnect,
               Date().timeIntervalSince(pausedAt) <= 60,
               player.timeControlStatus != .playing {
                player.play()
                isPlaying = true
                sendScrobble(action: "start")
                showHudToast("Audio reconnected — Resumed")
            }
            clearAutoResumeState()
        }

        if wasWireless != nowWireless {
            applyOutputPreset(for: new)
        } else if old != new {
            showHudToast("Audio: \(new.badgeText(spatialMode: SpatialAudioMode.from(settings.spatialAudioMode)))")
        }

        if old != new {
            scheduleAudioRouteResync()
        }
    }

    /// Lightweight A/V re-sync after an audio output switch: re-seeks the existing
    /// `AVPlayerItem` at the current time without recreating the player view or
    /// changing the user's pause state.
    private func scheduleAudioRouteResync() {
        guard let item = player.currentItem else { return }
        audioRouteResyncTask?.cancel()
        let targetTime = player.currentTime()
        audioRouteResyncTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 180_000_000)
            guard !Task.isCancelled, let self else { return }
            guard self.player.currentItem === item, item.status == .readyToPlay else { return }
            guard !self.isScrubbing, !self.isSeeking else { return }
            let seconds = CMTimeGetSeconds(targetTime)
            guard seconds.isFinite, seconds >= 0, self.duration <= 0 || seconds <= self.duration + 1 else { return }
            // Seeking in place keeps the exact play/pause state and audio session.
            await self.player.seek(to: targetTime, toleranceBefore: .zero, toleranceAfter: .zero)
        }
    }

    var showMemoryPressureNotice: Bool {
        memoryPressureCritical && !memoryPressureNoticeDismissed
    }

    /// Called from `MemoryPressureGuard` on the main thread when macOS reports
    /// critical memory pressure. The notice clears automatically on recovery.
    func setMemoryPressureCritical(_ critical: Bool) {
        if critical {
            if !memoryPressureCritical {
                memoryPressureNoticeDismissed = false
            }
            memoryPressureCritical = true
        } else {
            memoryPressureCritical = false
            memoryPressureNoticeDismissed = false
        }
    }

    func dismissMemoryPressureNotice() {
        memoryPressureNoticeDismissed = true
    }

    private func applyOutputPreset(for route: AudioOutputRoute) {
        let preset = route.isWirelessHeadphones
            ? settings.audioOutputPresets.airpods
            : settings.audioOutputPresets.speakers
        let mode = SpatialAudioMode.from(preset.spatialAudioMode)
        settings.spatialAudioMode = mode.rawValue
        applySpatialAudioToCurrentItem(mode)
        audioOffsetMs = max(-500, min(500, preset.audioOffsetMs))
        if nightMode != preset.nightMode {
            // Night Mode is the only preset field that may need an ffmpeg toggle.
            toggleNightMode()
        }
    }

    private func scheduleAutoResumeExpiry() {
        autoResumeTask?.cancel()
        autoResumeTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 60_000_000_000)
            if Task.isCancelled { return }
            self?.clearAutoResumeState()
        }
    }

    private func clearAutoResumeState() {
        autoResumeTask?.cancel()
        autoResumeTask = nil
        pausedByAirPodsDisconnectAt = nil
        wasPlayingBeforeAirPodsDisconnect = false
    }

    func toggleMute() {
        isMuted.toggle()
        player.isMuted = isMuted
    }

    func setVolume(_ value: Float) {
        volume = min(max(value, 0), 1)
        player.volume = volume
        if volume > 0 && isMuted {
            isMuted = false
            player.isMuted = false
        }
    }

    func skip(by deltaSeconds: Double) {
        guard duration > 0 || !context.isHlsDirect else { return }
        let target = min(max(currentTime + deltaSeconds, 0), duration > 0 ? max(0, duration - 1) : currentTime + deltaSeconds)
        commitSeek(to: target)
    }

    func skipActiveSegment() {
        guard let seg = activeSkipSegment else { return }
        activeSkipSegment = nil
        commitSeek(to: seg.endSeconds)
    }

    /// Checks if `targetSeconds` is already buffered inside `AVPlayerItem.loadedTimeRanges`
    /// so we can seek instantaneously with zero backend / `ffmpeg` restart.
    private func isBufferedInAVPlayer(_ targetSeconds: Double) -> Bool {
        guard let item = player.currentItem else { return false }
        let localTarget = targetSeconds - seekOffsetSeconds
        guard localTarget >= -0.05 else { return false }
        for val in item.loadedTimeRanges {
            let range = val.timeRangeValue
            let start = range.start.seconds
            let end = start + range.duration.seconds
            if start.isFinite && end.isFinite && localTarget >= start - 0.1 && localTarget <= end - 0.25 {
                return true
            }
        }
        return false
    }

    func beginScrubbing() {
        wasPlayingBeforeScrub = isPlaying || player.timeControlStatus == .playing
        if wasPlayingBeforeScrub {
            player.pause()
        }
    }

    func scheduleDebouncedSeek(to targetSeconds: Double) {
        pendingSeekTask?.cancel()
        pendingSeekTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 220_000_000)
            guard !Task.isCancelled, let self else { return }
            if self.isBufferedInAVPlayer(targetSeconds) {
                let local = max(0, targetSeconds - self.seekOffsetSeconds)
                let cm = CMTime(seconds: local, preferredTimescale: 600)
                let afterTol: CMTime = (self.player.currentItem?.canPlayFastForward == true) ? .positiveInfinity : .zero
                await self.player.seek(to: cm, toleranceBefore: .zero, toleranceAfter: afterTol)
                return
            }
            self.commitSeek(to: targetSeconds, resumeOverride: self.wasPlayingBeforeScrub)
        }
    }

    func commitSeek(to targetSeconds: Double, resumeOverride: Bool? = nil) {
        pendingSeekTask?.cancel()
        pendingSeekTask = nil
        let clamped = max(0, duration > 0 ? min(targetSeconds, duration) : targetSeconds)
        let shouldResume = resumeOverride ?? (wasPlayingBeforeScrub || isPlaying || player.timeControlStatus == .playing)
        wasPlayingBeforeScrub = false

        if context.isHlsDirect || session == nil || session?.playbackMode == "direct" {
            let cm = CMTime(seconds: clamped, preferredTimescale: 600)
            let afterTol: CMTime = (player.currentItem?.canPlayFastForward == true) ? .positiveInfinity : .zero
            player.seek(to: cm, toleranceBefore: .zero, toleranceAfter: afterTol)
            if shouldResume { player.play() }
            currentTime = clamped
            isScrubbing = false
            return
        }

        // Fast path: target is already inside AVPlayer's loaded buffer (zero ffmpeg restart).
        if isBufferedInAVPlayer(clamped) {
            let local = max(0, clamped - seekOffsetSeconds)
            let cm = CMTime(seconds: local, preferredTimescale: 600)
            let afterTol: CMTime = (player.currentItem?.canPlayFastForward == true) ? .positiveInfinity : .zero
            player.seek(to: cm, toleranceBefore: .zero, toleranceAfter: afterTol)
            if shouldResume { player.play() }
            currentTime = clamped
            isScrubbing = false
            statusMessage = nil
            isSeeking = false
            return
        }

        guard let currentSession = session else { return }
        let wasPlaying = shouldResume

        // Cancel any previous in-flight seek so rapid scrubbing never overlaps ffmpeg spawns.
        activeSeekTask?.cancel()
        isSeeking = true
        isScrubbing = false
        statusMessage = "Seeking to \(formatTime(clamped))…"
        errorMessage = nil
        currentTime = clamped

        let gen = launchGate.currentGeneration
        activeSeekTask = Task { [weak self] in
            guard let self else { return }
            do {
                let updated = try await self.proxy.seek(
                    sessionId: currentSession.sessionId,
                    positionSeconds: clamped,
                    audioStreamIndex: self.selectedAudioIndex,
                    dvP7Convert: currentSession.dvP7Convert,
                    nightMode: self.nightMode,
                    audioOffsetMs: self.audioOffsetMs
                )
                if Task.isCancelled { return }
                guard self.isPlaybackStillWanted(generation: gen) else { return }
                if updated.reusedBuffer == true {
                    let local = max(0, clamped - updated.seekOffsetSeconds)
                    _ = await self.player.seek(
                        to: CMTime(seconds: local, preferredTimescale: 600),
                        toleranceBefore: .zero,
                        toleranceAfter: .zero
                    )
                    guard self.isPlaybackStillWanted(generation: gen) else { return }
                    self.session = updated
                } else {
                    self.applySession(updated, autoPlay: wasPlaying, generation: gen)
                }
                guard self.isPlaybackStillWanted(generation: gen) else { return }
                self.statusMessage = nil
                self.isSeeking = false
            } catch {
                if Task.isCancelled { return }
                guard self.launchGate.currentGeneration == gen else { return }
                self.isSeeking = false
                self.statusMessage = nil
                self.errorMessage = error.localizedDescription
            }
        }
    }

    func selectAudioTrack(_ streamIndex: Int) {
        guard let currentSession = session, streamIndex != selectedAudioIndex else { return }
        let resumeAt = currentTime
        let wasPlaying = isPlaying || player.timeControlStatus == .playing
        selectedAudioIndex = streamIndex
        if let lang = currentSession.probe.audioStreams.first(where: { $0.streamIndex == streamIndex })?.language {
            saveSeriesTrackPref(audioLang: lang)
        }
        isSeeking = true
        statusMessage = "Switching audio track…"
        errorMessage = nil
        let gen = launchGate.currentGeneration

        Task {
            do {
                let updated = try await proxy.seek(
                    sessionId: currentSession.sessionId,
                    positionSeconds: resumeAt,
                    audioStreamIndex: streamIndex,
                    dvP7Convert: currentSession.dvP7Convert
                )
                guard self.isPlaybackStillWanted(generation: gen) else { return }
                self.applySession(updated, autoPlay: wasPlaying, generation: gen)
                self.statusMessage = nil
                self.isSeeking = false
            } catch {
                guard self.launchGate.currentGeneration == gen else { return }
                self.isSeeking = false
                self.statusMessage = nil
                self.errorMessage = error.localizedDescription
            }
        }
    }

    func toggleDvP7Conversion() {
        guard let currentSession = session else { return }
        let nextValue = !currentSession.dvP7Convert
        let resumeAt = currentTime
        let wasPlaying = isPlaying || player.timeControlStatus == .playing
        isSeeking = true
        statusMessage = nextValue ? "Converting DV P7 → P8.1…" : "Switching to HDR10 base layer…"
        let gen = launchGate.currentGeneration

        Task {
            do {
                let updated = try await proxy.seek(
                    sessionId: currentSession.sessionId,
                    positionSeconds: resumeAt,
                    audioStreamIndex: selectedAudioIndex,
                    dvP7Convert: nextValue
                )
                guard self.isPlaybackStillWanted(generation: gen) else { return }
                self.applySession(updated, autoPlay: wasPlaying, generation: gen)
                self.statusMessage = nil
                self.isSeeking = false
            } catch {
                guard self.launchGate.currentGeneration == gen else { return }
                self.isSeeking = false
                self.statusMessage = nil
                self.errorMessage = error.localizedDescription
            }
        }
    }

    // MARK: - Subtitles

    func selectSubtitleOff() {
        subtitleManuallySelected = true
        autoSubtitleApplied = true
        selectedSubtitleID = "off"
        subtitleCues = []
        activeSubtitleText = nil
        saveSeriesTrackPref(subtitleLang: "off")
    }

    func selectEmbeddedSubtitle(_ stream: SubtitleStreamInfo) {
        subtitleManuallySelected = true
        autoSubtitleApplied = true
        if let lang = stream.language {
            saveSeriesTrackPref(subtitleLang: lang)
        }
        applyEmbeddedSubtitle(stream, manual: true)
    }

    func selectAddonSubtitle(_ sub: AddonSubtitle) {
        subtitleManuallySelected = true
        autoSubtitleApplied = true
        saveSeriesTrackPref(subtitleLang: sub.lang)
        applyAddonSubtitle(sub, manual: true)
    }

    private func applyEmbeddedSubtitle(_ stream: SubtitleStreamInfo, manual: Bool) {
        guard let currentSession = session else { return }
        guard stream.isTextBased else {
            NSLog("[Subtitles] Track %d uses image codec %@ and cannot be converted to WebVTT.", stream.streamIndex, stream.codec)
            showHudToast("Subtitle track is image-based")
            return
        }
        selectedSubtitleID = "embedded:\(stream.streamIndex)"
        isLoadingSubtitle = true
        activeSubtitleText = nil
        errorMessage = nil
        Task {
            do {
                let vtt = try await proxy.fetchSubtitleVTT(
                    sessionId: currentSession.sessionId,
                    streamIndex: stream.streamIndex
                )
                guard manual || !self.subtitleManuallySelected else {
                    self.isLoadingSubtitle = false
                    return
                }
                subtitleCues = SubtitleParser.parse(vtt)
                updateActiveSubtitle(at: currentTime)
                isLoadingSubtitle = false
            } catch {
                guard manual || !self.subtitleManuallySelected else {
                    self.isLoadingSubtitle = false
                    return
                }
                isLoadingSubtitle = false
                selectedSubtitleID = "off"
                // Subtitle extraction failure must never interrupt active playback.
                NSLog("[Subtitles] Failed to load embedded subtitle %d: %@", stream.streamIndex, error.localizedDescription)
                showHudToast("Subtitle track unavailable")
            }
        }
    }

    private func applyAddonSubtitle(_ sub: AddonSubtitle, manual: Bool) {
        selectedSubtitleID = "addon:\(sub.id)"
        isLoadingSubtitle = true
        activeSubtitleText = nil
        errorMessage = nil
        Task {
            do {
                let raw = try await proxy.fetchExternalSubtitle(url: sub.url)
                guard manual || !self.subtitleManuallySelected else {
                    self.isLoadingSubtitle = false
                    return
                }
                subtitleCues = SubtitleParser.parse(raw)
                updateActiveSubtitle(at: currentTime)
                isLoadingSubtitle = false
            } catch {
                guard manual || !self.subtitleManuallySelected else {
                    self.isLoadingSubtitle = false
                    return
                }
                isLoadingSubtitle = false
                selectedSubtitleID = "off"
                NSLog("[Subtitles] Failed to load add-on subtitle: %@", error.localizedDescription)
                showHudToast("Subtitle unavailable")
            }
        }
    }

    func loadExternalSubtitle() {
        let panel = NSOpenPanel()
        panel.title = "Choose Subtitle File (.srt or .vtt)"
        panel.allowsMultipleSelection = false
        panel.canChooseDirectories = false
        var types: [UTType] = [.plainText]
        if let srt = UTType(filenameExtension: "srt") { types.insert(srt, at: 0) }
        if let vtt = UTType(filenameExtension: "vtt") { types.insert(vtt, at: 0) }
        panel.allowedContentTypes = types

        guard panel.runModal() == .OK, let fileURL = panel.url else { return }
        do {
            let content = try String(contentsOf: fileURL, encoding: .utf8)
            subtitleCues = SubtitleParser.parse(content)
            externalSubtitleName = fileURL.lastPathComponent
            selectedSubtitleID = "external"
            subtitleManuallySelected = true
            autoSubtitleApplied = true
            updateActiveSubtitle(at: currentTime)
        } catch {
            errorMessage = "Could not read subtitle file: \(error.localizedDescription)"
        }
    }

    /// Applies Smart Auto-Play subtitle defaults once per playback unless the user picked a track manually.
    private func applyDefaultSubtitleIfNeeded() {
        guard !subtitleManuallySelected, !autoSubtitleApplied else { return }
        guard selectedSubtitleID == "off" else { return }

        let mode = settings.defaultSubtitleMode
        let pref = settings.preferredAudioLang
        let prefTrimmed = pref.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let hasPref = !prefTrimmed.isEmpty && prefTrimmed != "any"
        let selectedAudio = session?.probe.audioStreams.first { $0.streamIndex == selectedAudioIndex }
        let audioLang = selectedAudio?.language?.trimmingCharacters(in: .whitespacesAndNewlines)
        let hasAudioLang = !(audioLang ?? "").isEmpty
        let audioMatchesPref = hasPref && Self.languageMatches(audioLang, preferred: pref)
        let needsOriginalSubs = settings.originalAudioPreferredSubs && hasPref && hasAudioLang && !audioMatchesPref

        let embedded = (session?.probe.subtitleStreams ?? []).filter { $0.isTextBased }
        let addons = addonSubtitles

        // Per-series subtitle memory overrides global defaults without affecting movies.
        if let rememberedSub = PlaybackHelpers.effectiveSubtitleLanguage(
            seriesId: context.imdbId,
            isSeries: isCurrentSeries(),
            seriesPrefs: settings.seriesTrackPrefs
        ) {
            if rememberedSub.lowercased() == "off" {
                autoSubtitleApplied = true
                return
            }
            if let pick = embedded.first(where: { Self.languageMatches($0.language, preferred: rememberedSub) }) {
                autoSubtitleApplied = true
                applyEmbeddedSubtitle(pick, manual: false)
                return
            }
            if addonSubtitleSearchPending { return }
            if let pick = addons.first(where: { Self.languageMatches($0.lang, preferred: rememberedSub) }) {
                autoSubtitleApplied = true
                applyAddonSubtitle(pick, manual: false)
                return
            }
        }

        if mode == "off" && !needsOriginalSubs {
            autoSubtitleApplied = true
            return
        }

        // Forced-only: select a forced embedded track when one exists.
        if mode == "forced" {
            let forced = embedded.filter { $0.isForced }
            if let pick = forced.first(where: { Self.languageMatches($0.language, preferred: pref) }) ?? forced.first {
                autoSubtitleApplied = true
                applyEmbeddedSubtitle(pick, manual: false)
                return
            }
            if !needsOriginalSubs {
                autoSubtitleApplied = true
                return
            }
        }

        // Full subtitles or the original-audio rule: prefer the preferred-language subtitle.
        if mode == "full" || needsOriginalSubs {
            if let pick = embedded.first(where: { Self.languageMatches($0.language, preferred: pref) }) {
                autoSubtitleApplied = true
                applyEmbeddedSubtitle(pick, manual: false)
                return
            }
            if addonSubtitleSearchPending { return }
            if let pick = addons.first(where: { Self.languageMatches($0.lang, preferred: pref) }) {
                autoSubtitleApplied = true
                applyAddonSubtitle(pick, manual: false)
                return
            }
            if let pick = embedded.first(where: { $0.isDefault }) ?? embedded.first {
                autoSubtitleApplied = true
                applyEmbeddedSubtitle(pick, manual: false)
                return
            }
            if let pick = addons.first {
                autoSubtitleApplied = true
                applyAddonSubtitle(pick, manual: false)
                return
            }
            return
        }
        autoSubtitleApplied = true
    }

    private static func languageMatches(_ tag: String?, preferred: String) -> Bool {
        guard let tag else { return false }
        let pref = preferred.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let lang = tag.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !pref.isEmpty, pref != "any", !lang.isEmpty else { return false }
        return lang == pref || languageFamily(lang) == languageFamily(pref)
    }

    private static func languageFamily(_ tag: String) -> String {
        switch tag {
        case "en", "eng", "english": return "en"
        case "ja", "jpn", "jp", "japanese": return "ja"
        case "es", "spa", "spanish": return "es"
        case "fr", "fre", "fra", "french": return "fr"
        case "de", "ger", "deu", "german": return "de"
        case "hi", "hin", "hindi": return "hi"
        case "ar", "ara", "arabic": return "ar"
        case "pt", "por", "portuguese": return "pt"
        case "it", "ita", "italian": return "it"
        case "ko", "kor", "korean": return "ko"
        case "zh", "chi", "zho", "chinese": return "zh"
        case "ru", "rus", "russian": return "ru"
        case "tr", "tur", "turkish": return "tr"
        case "pl", "pol", "polish": return "pl"
        case "nl", "dut", "nld", "dutch": return "nl"
        case "sv", "swe", "swedish": return "sv"
        case "no", "nor", "nb", "nob", "norwegian": return "no"
        case "da", "dan", "danish": return "da"
        case "fi", "fin", "finnish": return "fi"
        case "cs", "cze", "ces", "czech": return "cs"
        case "el", "gre", "ell", "greek": return "el"
        case "he", "heb", "hebrew": return "he"
        case "th", "tha", "thai": return "th"
        case "vi", "vie", "vietnamese": return "vi"
        case "uk", "ukr", "ukrainian": return "uk"
        case "ro", "rum", "ron", "romanian": return "ro"
        case "hu", "hun", "hungarian": return "hu"
        default: return tag
        }
    }

    func cycleABLoop() {
        let next = PlaybackHelpers.advanceABLoop(pointA: abLoopA, pointB: abLoopB, currentTime: currentTime)
        abLoopA = next.a
        abLoopB = next.b
        showHudToast(next.label)
    }

    func stepFrame(by count: Int) {
        guard let item = player.currentItem else { return }
        if isPlaying || player.timeControlStatus == .playing {
            player.pause()
        }
        item.step(byCount: count)
        showHudToast(count > 0 ? "Frame +1" : "Frame −1")
    }

    /// Loads a dropped `.srt`, `.vtt`, or `.ass` subtitle strictly in RAM via the proxy
    /// (falling back to local parsing if the proxy isn't reachable). Zero temp disk files.
    func loadDroppedSubtitle(url: URL) {
        let ext = url.pathExtension.lowercased()
        guard ["srt", "vtt", "ass", "ssa"].contains(ext) else { return }
        let accessing = url.startAccessingSecurityScopedResource()
        defer { if accessing { url.stopAccessingSecurityScopedResource() } }
        guard let raw = (try? String(contentsOf: url, encoding: .utf8))
            ?? (try? String(contentsOf: url, encoding: .isoLatin1)) else {
            showHudToast("Could not read subtitle")
            return
        }
        let name = url.lastPathComponent
        isLoadingSubtitle = true
        Task {
            do {
                let vtt = try await proxy.convertSubtitleInRAM(filename: name, content: raw)
                subtitleCues = SubtitleParser.parse(vtt)
                externalSubtitleName = name
                selectedSubtitleID = "external"
                subtitleManuallySelected = true
                autoSubtitleApplied = true
                updateActiveSubtitle(at: currentTime)
                isLoadingSubtitle = false
                showHudToast("Loaded: \(name)")
            } catch {
                // Offline fallback: parse directly in memory.
                subtitleCues = SubtitleParser.parse(raw)
                externalSubtitleName = name
                selectedSubtitleID = "external"
                subtitleManuallySelected = true
                autoSubtitleApplied = true
                updateActiveSubtitle(at: currentTime)
                isLoadingSubtitle = false
                showHudToast("Loaded: \(name)")
            }
        }
    }

    func searchAddonSubtitlesNow() {
        guard let imdbId = context.imdbId, !imdbId.isEmpty else {
            showHudToast("No IMDB ID for subtitle search")
            return
        }
        isLoadingSubtitle = true
        Task {
            do {
                let found = try await proxy.searchAddonSubtitles(
                    type: context.mediaType,
                    imdbId: imdbId,
                    season: context.season,
                    episode: context.episode
                )
                addonSubtitles = found
                isLoadingSubtitle = false
                showHudToast(found.isEmpty ? "No addon subtitles found" : "Found \(found.count) subtitle tracks")
            } catch {
                isLoadingSubtitle = false
                showHudToast("Subtitle search failed")
            }
        }
    }

    func adjustSubtitleOffset(by deltaMs: Double) {
        subtitleOffsetMs = PlaybackHelpers.clampSubtitleOffset(ms: subtitleOffsetMs + deltaMs)
        updateActiveSubtitle(at: currentTime)
    }

    func resetSubtitleOffset() {
        subtitleOffsetMs = 0
        updateActiveSubtitle(at: currentTime)
        showHudToast("Subtitle Sync: 0 ms")
    }

    private func updateActiveSubtitle(at time: Double) {
        guard !subtitleCues.isEmpty else {
            if activeSubtitleText != nil { activeSubtitleText = nil }
            if activeSubtitleLine != nil { activeSubtitleLine = nil }
            return
        }
        // Positive offset delays subtitles; subtract from lookup time.
        let lookup = PlaybackHelpers.shiftedSubtitleLookupTime(playbackTime: time, offsetMs: subtitleOffsetMs)
        let line = SubtitleParser.activeLine(in: subtitleCues, at: lookup)
        if activeSubtitleLine != line {
            activeSubtitleLine = line
            activeSubtitleText = line?.text
        }
    }

    // MARK: - Teardown & Progress

    func stopAndClear() {
        // Invalidate first so no in-flight probe/session/AVPlayerItem prep can attach audio.
        cancelPendingPlaybackLaunch()
        startupProgress.cancelAll()
        isLoading = false
        isSeeking = false
        sendScrobble(action: "stop")
        saveWatchProgress(force: true)
        endSpeedBoost2x()
        hudModel.teardown()
        displayRefreshManager.restoreOriginalMode()
        pipManager.detach()
        nowPlaying.clear()
        attemptedFallbackURLs.removeAll()
        nextFailoverCandidate = nil
        player.pause()
        player.replaceCurrentItem(with: nil)
        itemCancellables.removeAll()
        subtitleCues = []
        activeSubtitleText = nil
        currentTime = 0
        duration = 0
        seekOffsetSeconds = 0
        chapters = []
        skipSegments = []
        activeSkipSegment = nil
        showNextEpisodePrompt = false
        abLoopA = nil
        abLoopB = nil
        clearQueuedNextEpisodeItem()
        showEpisodeDrawer = false
        showSubtitleSheet = false
        showStreamsDrawer = false
        showAudioPopover = false
        clearAutoResumeState()
        audioRouteResyncTask?.cancel()
        audioRouteResyncTask = nil
        statusMessage = nil
        currentSourceURL = ""
        p2pTelemetry.stop()
        p2pPollTask?.cancel()
        p2pPollTask = nil
        pendingSeekTask?.cancel()
        pendingSeekTask = nil
        activeSeekTask?.cancel()
        activeSeekTask = nil
        sessionHealthTask?.cancel()
        sessionHealthTask = nil
        cancelNextEpisodePrewarm()
        metricsTracker.reset()
        statsModel.stop()
        bitrateWarning = nil
        belowRequiredSince = nil
        recoveryRetriesUsed = 0
        cancelStallDebounce()
        recoveryTask?.cancel()
        recoveryTask = nil
        recoveryInFlight = false
        healthyPlayingSince = nil
        lastReconnectReason = nil
        statsModel.lastReconnectReason = nil
        p2pStats = nil
        playbackClock.currentTime = 0
        playbackClock.duration = 0
        playbackClock.isScrubbing = false
        playbackClock.scrubValue = 0
        updateStreamingPowerState(isActivePlaying: false, isBuffering: false)
        if let oldID = session?.sessionId {
            session = nil
            Task { await proxy.deleteSession(sessionId: oldID) }
        }
        // Backing out during resolve/preload (before a session exists) must still stop the swarm.
        Task { await proxy.dropActiveTorrent() }
    }

    /// Explicit dismiss used by the player overlay close / Esc path.
    func dismissPlayer() {
        stopAndClear()
    }

    /// Explicit stop alias for callers that only need to halt playback.
    func stop() {
        stopAndClear()
    }

    /// Called from PlayerOverlayView.onDisappear. Keeps audio alive only when the
    /// mini player took over; otherwise tears down any pending launch immediately.
    func handlePlayerViewDisappear() {
        if let active = isPlayerSurfaceActive, active() { return }
        stopAndClear()
    }

    func switchToFallbackStream(_ candidate: StreamCandidate) {
        let resumeAt = currentTime
        showStreamsDrawer = false
        var ctx = context
        ctx.initialSeekSeconds = resumeAt
        let gen = launchGate.currentGeneration
        if let oldID = session?.sessionId {
            session = nil
            Task {
                await proxy.deleteSession(sessionId: oldID)
                await proxy.dropActiveTorrent()
                guard self.launchGate.currentGeneration == gen,
                      (self.isPlayerSurfaceActive?() ?? true),
                      !Task.isCancelled else { return }
                self.onRequestPlayFallback?(candidate, ctx)
            }
        } else {
            Task {
                await proxy.dropActiveTorrent()
                guard self.launchGate.currentGeneration == gen,
                      (self.isPlayerSurfaceActive?() ?? true),
                      !Task.isCancelled else { return }
                self.onRequestPlayFallback?(candidate, ctx)
            }
        }
    }

    func showHudToast(_ text: String) {
        hudToast = text
        Task { [weak self] in
            try? await Task.sleep(nanoseconds: 1_400_000_000)
            if self?.hudToast == text {
                self?.hudToast = nil
            }
        }
    }

    func cycleAudioTrack() {
        // Fast path: zero-reload native HLS multi-audio switching via async loadMediaSelectionGroup.
        if let item = player.currentItem {
            Task { [weak self, weak item] in
                guard let self, let item else { return }
                if let group = try? await item.asset.loadMediaSelectionGroup(for: .audible),
                   group.options.count > 1 {
                    let current = item.currentMediaSelection.selectedMediaOption(in: group)
                    let curIdx = current.flatMap { group.options.firstIndex(of: $0) } ?? 0
                    let nextOpt = group.options[(curIdx + 1) % group.options.count]
                    item.select(nextOpt, in: group)
                    self.showHudToast("Audio: \(nextOpt.displayName) (instant)")
                    return
                }
                guard let tracks = self.session?.probe.audioStreams, !tracks.isEmpty else { return }
                let curIdx = tracks.firstIndex { $0.streamIndex == self.selectedAudioIndex } ?? 0
                let next = tracks[(curIdx + 1) % tracks.count]
                self.selectAudioTrack(next.streamIndex)
                self.showHudToast("Audio: \(next.displayName)")
            }
            return
        }
        guard let tracks = session?.probe.audioStreams, !tracks.isEmpty else { return }
        let curIdx = tracks.firstIndex { $0.streamIndex == selectedAudioIndex } ?? 0
        let next = tracks[(curIdx + 1) % tracks.count]
        selectAudioTrack(next.streamIndex)
        showHudToast("Audio: \(next.displayName)")
    }

    func cycleSubtitleTrack() {
        var ids: [String] = ["off"]
        if let embedded = session?.probe.subtitleStreams {
            for s in embedded where s.isTextBased {
                ids.append("embedded:\(s.streamIndex)")
            }
        }
        for s in addonSubtitles {
            ids.append("addon:\(s.id)")
        }
        guard ids.count > 1 else {
            showHudToast("Subtitles: None available")
            return
        }
        let curIdx = ids.firstIndex(of: selectedSubtitleID) ?? 0
        let nextID = ids[(curIdx + 1) % ids.count]
        if nextID == "off" {
            selectSubtitleOff()
            showHudToast("Subtitles: Off")
        } else if let idxStr = nextID.split(separator: ":").last,
                  nextID.hasPrefix("embedded:"),
                  let idx = Int(idxStr),
                  let track = session?.probe.subtitleStreams.first(where: { $0.streamIndex == idx }) {
            selectEmbeddedSubtitle(track)
            showHudToast("Subtitles: \(track.displayName)")
        } else if nextID.hasPrefix("addon:") {
            let aid = String(nextID.dropFirst("addon:".count))
            if let sub = addonSubtitles.first(where: { $0.id == aid }) {
                selectAddonSubtitle(sub)
                showHudToast("Subtitles: \(sub.lang.uppercased()) (\(sub.addonName))")
            }
        }
    }

    func nudgeSubtitleOffset(byMs delta: Double) {
        let next = max(-5000, min(5000, subtitleOffsetMs + delta))
        subtitleOffsetMs = next
        updateActiveSubtitle(at: currentTime)
        showHudToast(String(format: "Subtitle Sync: %@%.0f ms", next >= 0 ? "+" : "", next))
    }

    func adjustVolume(by delta: Float) {
        let next = max(0, min(1, volume + delta))
        if abs(next - 1.0) < 0.001 || abs(next - 0.5) < 0.001 || next == 0 {
            NSHapticFeedbackManager.defaultPerformer.perform(.alignment, performanceTime: .default)
        }
        volume = next
        isMuted = next == 0
        player.volume = next
        showHudToast("Volume \(Int((next * 100).rounded()))%")
    }

    func adjustPlaybackRate(by delta: Float) {
        let raw = max(0.5, min(2.0, playbackRate + delta))
        // Snap cleanly to 1.0x when close (subtle haptic detent).
        let snapped = abs(raw - 1.0) < 0.06 ? 1.0 : (raw * 10).rounded() / 10
        if snapped == 1.0 && playbackRate != 1.0 {
            NSHapticFeedbackManager.defaultPerformer.perform(.alignment, performanceTime: .default)
        }
        playbackRate = snapped
        applyPlaybackRateAndPitch(rate: snapped, to: player.currentItem)
        if isPlaying {
            player.rate = snapped
        }
        showHudToast(String(format: "Speed %.2gx", snapped))
    }

    private func startP2PStatsPollingIfNeeded(for rawURL: String) {
        p2pPollTask?.cancel()
        p2pStats = nil
        let lc = rawURL.lowercased()
        let isP2P = (lc.hasPrefix("http://127.0.0.1:") || lc.hasPrefix("http://localhost:"))
            && lc.contains("/stream")
            && lc.contains("link=")
        guard isP2P else { return }
        p2pPollTask = Task { [weak self] in
            while !Task.isCancelled {
                guard let self else { return }
                let fetched = await self.proxy.fetchTorrServerStats()
                if Task.isCancelled { return }
                self.p2pStats = fetched
                try? await Task.sleep(nanoseconds: 1_500_000_000)
            }
        }
    }

    func shutdownSync() {
        cancelPendingPlaybackLaunch()
        startupProgress.cancelAll()
        cancelStallDebounce()
        recoveryTask?.cancel()
        recoveryTask = nil
        recoveryInFlight = false
        isLoading = false
        isSeeking = false
        p2pTelemetry.stop()
        p2pPollTask?.cancel()
        p2pPollTask = nil
        sessionHealthTask?.cancel()
        sessionHealthTask = nil
        cancelNextEpisodePrewarm()
        metricsTracker.detach()
        statsModel.stop()
        updateStreamingPowerState(isActivePlaying: false, isBuffering: false)
        endSpeedBoost2x()
        hudModel.teardown()
        displayRefreshManager.restoreOriginalMode()
        player.pause()
        player.replaceCurrentItem(with: nil)
        if let obs = timeObserver {
            player.removeTimeObserver(obs)
            timeObserver = nil
        }
        if let oldID = session?.sessionId {
            proxy.deleteSessionBlocking(sessionId: oldID)
            session = nil
        }
        proxy.stopManagedProxy()
    }

    func formatTime(_ seconds: Double) -> String {
        guard seconds.isFinite && seconds >= 0 else { return "0:00" }
        let total = Int(seconds.rounded(.down))
        let h = total / 3600
        let m = (total % 3600) / 60
        let s = total % 60
        return h > 0 ? String(format: "%d:%02d:%02d", h, m, s) : String(format: "%d:%02d", m, s)
    }

    @discardableResult
    private func applySession(_ newSession: SessionResponse, autoPlay: Bool, generation: Int) -> Bool {
        // Never attach or start audio for a stale generation / closed player surface.
        guard isPlaybackStillWanted(generation: generation) else { return false }
        cancelStallDebounce()
        recoveryInFlight = false
        healthyPlayingSince = nil
        session = newSession
        selectedAudioIndex = newSession.selectedAudioStreamIndex
        seekOffsetSeconds = newSession.seekOffsetSeconds
        chapters = newSession.probe.chapters
        if let probedDuration = newSession.probe.durationSeconds {
            duration = probedDuration
            playbackClock.duration = probedDuration
        }
        currentTime = newSession.seekOffsetSeconds
        playbackClock.currentTime = newSession.seekOffsetSeconds
        if settings.matchFrameRate {
            displayRefreshManager.matchDisplay(toFrameRate: newSession.probe.video?.frameRate)
        }

        guard let playlistURL = URL(string: newSession.playlistUrl) else {
            errorMessage = "Proxy returned an invalid playlist URL."
            return false
        }
        guard playAVPlayerURL(playlistURL, autoPlay: autoPlay, generation: generation) else {
            return false
        }
        guard isPlaybackStillWanted(generation: generation) else {
            player.pause()
            player.replaceCurrentItem(with: nil)
            return false
        }
        startSessionHealthWatchdog(sessionId: newSession.sessionId)
        if showStatsForNerds {
            statsModel.start(
                proxy: proxy,
                sessionId: newSession.sessionId,
                player: player,
                isBufferingProvider: { [weak self] in
                    guard let self else { return false }
                    return self.isLoading || self.player.timeControlStatus == .waitingToPlayAtSpecifiedRate
                },
                directPlayerProvider: { [weak self] in
                    self?.isPlayerFetchingRemoteDirectly ?? false
                }
            )
        }
        return true
    }

    func copyDiagnostics() {
        Task { [weak self] in
            guard let self else { return }
            let ok = await DiagnosticsExporter.buildAndCopy(
                proxy: self.proxy,
                player: self.player,
                metrics: self.metricsTracker,
                reconnectReason: self.lastReconnectReason
            )
            self.showHudToast(ok ? "Copied diagnostics to clipboard" : "Failed to copy diagnostics")
        }
    }

    func cancelNextEpisodePrewarm() {
        nextEpisodePrewarmTask?.cancel()
        nextEpisodePrewarmTask = nil
        if prewarmedTorrentActive {
            prewarmedTorrentActive = false
            Task { await proxy.dropActiveTorrent() }
        }
    }

    private func startNextEpisodePrewarmIfNeeded() {
        guard nextEpisodePrewarmTask == nil,
              let nextEp = context.nextEpisode,
              let imdbId = context.imdbId,
              !imdbId.isEmpty
        else { return }
        nextEpisodePrewarmTask = Task { [weak self] in
            guard let self else { return }
            let resp = try? await self.proxy.fetchStreams(
                type: self.context.mediaType,
                imdbId: imdbId,
                season: nextEp.season,
                episode: nextEp.episode,
                title: self.context.title
            )
            if Task.isCancelled { return }
            guard let top = resp?.streams.first else { return }
            if top.url == nil, let hash = top.infoHash, !hash.isEmpty, self.settings.torrserverEnabled {
                let _ = try? await self.proxy.resolveMagnet(
                    infoHash: hash,
                    name: top.title,
                    fileIdx: top.fileIdx,
                    sources: top.sources ?? []
                )
                if Task.isCancelled {
                    await self.proxy.dropActiveTorrent()
                    return
                }
                self.prewarmedTorrentActive = true
            }
        }
    }

    private func startSessionHealthWatchdog(sessionId: String) {
        sessionHealthTask?.cancel()
        sessionHealthTask = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 3_000_000_000)
                guard let self, !Task.isCancelled else { return }
                guard self.session?.sessionId == sessionId,
                      self.session?.playbackMode != "direct",
                      !self.isSeeking,
                      !self.isLoading
                else { continue }

                if let h = await self.proxy.fetchSessionHealth(sessionId: sessionId), !h.alive {
                    let reason = h.error ?? h.failureKind ?? "ffmpeg exited unexpectedly"
                    self.scheduleRecovery(sessionId: sessionId, reason: reason, delayMs: 800)
                    return
                }
            }
        }
    }

    /// Single-flight debounced recovery entry point. All triggers (health
    /// watchdog, debounced stall, AVPlayerItem failure) funnel through here so a
    /// reconnect can never spawn duplicate ffmpeg processes or items.
    private func scheduleRecovery(sessionId: String, reason: String, delayMs: UInt64 = 800) {
        guard !recoveryInFlight else { return }
        guard session?.sessionId == sessionId else { return }
        guard recoveryRetriesUsed < 2 else {
            abandonSession(sessionId: sessionId)
            handleStreamFailure(reason)
            return
        }
        recoveryInFlight = true
        cancelStallDebounce()
        lastReconnectReason = reason
        statsModel.lastReconnectReason = reason
        NSLog("[Recovery] scheduled in %llu ms: %@", delayMs, reason)
        let gen = launchGate.currentGeneration
        recoveryTask?.cancel()
        recoveryTask = Task { [weak self] in
            guard let self else { return }
            if delayMs > 0 {
                try? await Task.sleep(nanoseconds: delayMs * 1_000_000)
            }
            if Task.isCancelled {
                self.recoveryInFlight = false
                return
            }
            await self.performRecovery(sessionId: sessionId, reason: reason, generation: gen)
        }
    }

    private func performRecovery(sessionId: String, reason: String, generation: Int) async {
        guard self.session?.sessionId == sessionId,
              self.isPlaybackStillWanted(generation: generation),
              !self.isSeeking,
              !self.isLoading
        else {
            self.recoveryInFlight = false
            return
        }
        guard recoveryRetriesUsed < 2 else {
            self.recoveryInFlight = false
            handleStreamFailure(reason)
            return
        }
        recoveryRetriesUsed += 1
        let attempt = recoveryRetriesUsed
        let resumeAt = currentTime
        let wasPlaying = isPlaying || player.timeControlStatus == .playing
        showHudToast("Reconnecting stream… (attempt \(attempt)/2)")
        NSLog("[Recovery] attempt %d/2 at %.2fs: %@", attempt, resumeAt, reason)

        do {
            let updated = try await proxy.seek(
                sessionId: sessionId,
                positionSeconds: resumeAt,
                audioStreamIndex: selectedAudioIndex,
                dvP7Convert: session?.dvP7Convert,
                nightMode: nightMode,
                audioOffsetMs: audioOffsetMs
            )
            guard self.isPlaybackStillWanted(generation: generation),
                  self.session?.sessionId == sessionId
            else {
                self.recoveryInFlight = false
                return
            }
            self.recoveryInFlight = false
            self.applySession(updated, autoPlay: wasPlaying, generation: generation)
        } catch {
            self.recoveryInFlight = false
            let detail = "\(reason) | recovery failed: \(error.localizedDescription)"
            if attempt < 2 {
                let backoffMs = UInt64(800 * attempt)
                try? await Task.sleep(nanoseconds: backoffMs * 1_000_000)
                if !Task.isCancelled {
                    scheduleRecovery(sessionId: sessionId, reason: detail, delayMs: 0)
                }
            } else {
                self.abandonSession(sessionId: sessionId)
                handleStreamFailure(detail)
            }
        }
    }

    /// Tears down a failed remux session so no ffmpeg child process or audio
    /// pipeline stays alive after reconnect retries are exhausted.
    private func abandonSession(sessionId: String) {
        if session?.sessionId == sessionId { session = nil }
        Task { await proxy.deleteSession(sessionId: sessionId) }
    }

    /// Handles AVPlayer item failures: for remux sessions, retry via the single-flight
    /// recovery path while attempts remain; otherwise surface the error.
    private func handleAVPlayerFailure(detail: String, generation: Int) {
        guard isPlaybackStillWanted(generation: generation) else { return }
        NSLog("[AVPlayer] failure: %@", detail)
        guard let currentSession = session, currentSession.playbackMode != "direct" else {
            if let directSession = session {
                abandonSession(sessionId: directSession.sessionId)
            }
            startupProgress.cancelAll()
            handleStreamFailure(detail)
            return
        }
        if recoveryRetriesUsed >= 2 {
            abandonSession(sessionId: currentSession.sessionId)
            startupProgress.cancelAll()
            handleStreamFailure(detail)
            return
        }
        errorMessage = nil
        scheduleRecovery(
            sessionId: currentSession.sessionId,
            reason: "AVPlayerItemFailedToPlayToEndTime: \(detail)",
            delayMs: 1000
        )
    }

    private func cancelStallDebounce() {
        stallDebounceTask?.cancel()
        stallDebounceTask = nil
    }

    /// Debounces brief AVPlayer buffering dips. Only after 12s of continuous
    /// waiting do we check the remux health; a live ffmpeg is left alone instead
    /// of tearing down a healthy session.
    private func beginStallDebounce(generation: Int) {
        guard stallDebounceTask == nil else { return }
        guard let currentSession = session, currentSession.playbackMode != "direct" else { return }
        let sessionId = currentSession.sessionId
        stallDebounceTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 12_000_000_000)
            guard let self, !Task.isCancelled else { return }
            await self.handleDebouncedStall(generation: generation, sessionId: sessionId)
        }
    }

    private func handleDebouncedStall(generation: Int, sessionId: String) async {
        stallDebounceTask = nil
        guard self.session?.sessionId == sessionId,
              self.isPlaybackStillWanted(generation: generation),
              !self.isSeeking,
              !self.isLoading,
              self.player.timeControlStatus == .waitingToPlayAtSpecifiedRate
        else { return }
        let health = await self.proxy.fetchSessionHealth(sessionId: sessionId)
        guard self.session?.sessionId == sessionId,
              self.isPlaybackStillWanted(generation: generation),
              self.player.timeControlStatus == .waitingToPlayAtSpecifiedRate
        else { return }
        if let health, !health.alive {
            let reason = health.error ?? health.failureKind ?? "ffmpeg exited unexpectedly"
            scheduleRecovery(
                sessionId: sessionId,
                reason: "buffer underrun after ffmpeg failure: \(reason)",
                delayMs: 600
            )
        } else {
            // Brief AVPlayer stall with a live remux: let AVPlayer's own buffer
            // recovery work; only re-check later if the stall continues.
            NSLog("[Stall] AVPlayer waiting 12s with remux alive — no reconnect")
            self.beginStallDebounce(generation: generation)
        }
    }

    private func updateSmartPauseAndBitrateWatchdog() {
        guard let item = player.currentItem else { return }

        // Smart pause buffering: keep feeding the RAM ring while paused only when the
        // user enabled "Pre-buffer in RAM while paused".
        let paused = player.timeControlStatus == .paused
        let shouldBufferWhilePaused = paused && settings.prebufferWhilePaused
        if item.canUseNetworkResourcesForLiveStreamingWhilePaused != shouldBufferWhilePaused {
            item.canUseNetworkResourcesForLiveStreamingWhilePaused = shouldBufferWhilePaused
        }

        // Live bitrate watchdog: uses the user's AVPlayer forward buffer as baseline and
        // escalates to at least 45s if live throughput stays below 1.2x required for >5s.
        let configuredForward = effectiveForwardBufferDuration()
        guard let reqBps = session?.requiredBps, reqBps > 0,
              let liveBps = p2pTelemetry.stats?.downloadSpeedBps,
              p2pTelemetry.isActiveP2P
        else {
            if bitrateWarning != nil { bitrateWarning = nil }
            if item.preferredForwardBufferDuration != configuredForward {
                item.preferredForwardBufferDuration = configuredForward
            }
            return
        }

        if liveBps < reqBps * 1.2 {
            let start = belowRequiredSince ?? Date()
            if belowRequiredSince == nil { belowRequiredSince = start }
            if Date().timeIntervalSince(start) > 5.0 {
                let reqMb = reqBps / (1024.0 * 1024.0)
                let gotMb = liveBps / (1024.0 * 1024.0)
                bitrateWarning = String(format: "Needs ~%.1f MB/s • Getting %.1f MB/s", reqMb, gotMb)
                let escalatedForward = max(configuredForward, 45.0)
                if item.preferredForwardBufferDuration != escalatedForward {
                    item.preferredForwardBufferDuration = escalatedForward
                }
            }
        } else {
            belowRequiredSince = nil
            if bitrateWarning != nil { bitrateWarning = nil }
            if item.preferredForwardBufferDuration != configuredForward {
                item.preferredForwardBufferDuration = configuredForward
            }
        }
    }

    @discardableResult
    private func playAVPlayerURL(_ url: URL, autoPlay: Bool, generation: Int) -> Bool {
        guard isPlaybackStillWanted(generation: generation) else { return false }
        itemCancellables.removeAll()
        let item = AVPlayerItem(url: url)
        item.preferredForwardBufferDuration = effectiveForwardBufferDuration()
        item.allowedAudioSpatializationFormats = SpatialAudioMode.from(settings.spatialAudioMode).formats
        applyPlaybackRateAndPitch(rate: playbackRate, to: item)
        let lum = Float(PlaybackHelpers.subtitleLuminance(isHDR: isCurrentVideoHDR, hdrBrightness: settings.subtitleHdrBrightness))
        if let rule = AVTextStyleRule(textMarkupAttributes: [kCMTextMarkupAttribute_ForegroundColorARGB as String: [Float]([1.0, lum, lum, lum])]) {
            item.textStyleRules = [rule]
        }

        item.publisher(for: \.status)
            .receive(on: DispatchQueue.main)
            .sink { [weak self, weak item] status in
                guard let self, let item else { return }
                guard self.isPlaybackStillWanted(generation: generation) else { return }
                switch status {
                case .readyToPlay:
                    let d = item.duration.seconds
                    if self.context.isHlsDirect && d.isFinite && d > 0 {
                        self.duration = d
                    }
                case .failed:
                    let baseErr = item.error as NSError?
                    let logComment = item.errorLog()?.events.last?.errorComment
                    let detailParts = [
                        baseErr?.localizedDescription,
                        baseErr?.localizedFailureReason,
                        logComment,
                    ]
                    .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
                    .filter { !$0.isEmpty }
                    let detail = detailParts.isEmpty ? "AVPlayer failed to load the HLS stream." : detailParts.joined(separator: " — ")
                    let codeNote = baseErr.map { " (\($0.domain) \($0.code))" } ?? ""
                    self.handleAVPlayerFailure(detail: detail + codeNote, generation: generation)
                default:
                    break
                }
            }
            .store(in: &itemCancellables)

        // Mid-stream segment/HTTP failure: log the exact reason and use the same
        // debounced single-flight recovery path as the health watchdog.
        NotificationCenter.default.publisher(for: .AVPlayerItemFailedToPlayToEndTime, object: item)
            .receive(on: DispatchQueue.main)
            .sink { [weak self, weak item] note in
                guard let self, let item else { return }
                guard self.isPlaybackStillWanted(generation: generation) else { return }
                let err = note.userInfo?[AVPlayerItemFailedToPlayToEndTimeErrorKey] as? NSError
                let logComment = item.errorLog()?.events.last?.errorComment
                let parts = [
                    err?.localizedDescription,
                    err.map { "(\($0.domain) \($0.code))" },
                    logComment,
                ]
                .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
                .filter { !$0.isEmpty }
                let detail = parts.isEmpty ? "Playback failed mid-stream (HTTP/segment error)" : parts.joined(separator: " — ")
                self.handleAVPlayerFailure(detail: detail, generation: generation)
            }
            .store(in: &itemCancellables)

        // Final gate before attaching the item to AVPlayer.
        guard isPlaybackStillWanted(generation: generation) else {
            itemCancellables.removeAll()
            return false
        }
        player.replaceCurrentItem(with: item)
        metricsTracker.attach(to: item)
        if autoPlay {
            // Final gate before play(): abort if the launch went stale.
            guard isPlaybackStillWanted(generation: generation) else {
                player.pause()
                player.replaceCurrentItem(with: nil)
                itemCancellables.removeAll()
                return false
            }
            player.play()
        }
        return true
    }

    private func setupPlayerObservers() {
        player.publisher(for: \.timeControlStatus)
            .receive(on: DispatchQueue.main)
            .sink { [weak self] status in
                guard let self else { return }
                let playing = (status == .playing)
                let waiting = (status == .waitingToPlayAtSpecifiedRate)
                self.isPlaying = playing
                self.updateStreamingPowerState(isActivePlaying: playing, isBuffering: waiting || self.isLoading)
                if waiting {
                    let reason = self.player.reasonForWaitingToPlay?.rawValue ?? "unknown"
                    let ev = self.player.currentItem?.accessLog()?.events.last
                    let stalls = ev?.numberOfStalls ?? 0
                    let dropped = ev?.numberOfDroppedVideoFrames ?? 0
                    NSLog("[AVPlayer] waiting reason=%@ t=%.2fs stalls=%d dropped=%d", reason, self.currentTime, stalls, dropped)
                    self.healthyPlayingSince = nil
                    self.beginStallDebounce(generation: self.launchGate.currentGeneration)
                } else {
                    self.cancelStallDebounce()
                    if playing {
                        self.startupProgress.finishIfCurrent(generation: self.launchGate.currentGeneration)
                        if self.healthyPlayingSince == nil { self.healthyPlayingSince = Date() }
                        if let since = self.healthyPlayingSince,
                           Date().timeIntervalSince(since) >= 120,
                           self.recoveryRetriesUsed > 0 {
                            self.recoveryRetriesUsed = 0
                        }
                    } else {
                        self.healthyPlayingSince = nil
                    }
                }
            }
            .store(in: &cancellables)

        let interval = CMTime(seconds: 0.25, preferredTimescale: 600)
        timeObserver = player.addPeriodicTimeObserver(forInterval: interval, queue: .main) { [weak self] time in
            MainActor.assumeIsolated {
                guard let self else { return }
                let localSeconds = time.seconds.isFinite ? max(0, time.seconds) : 0
                let absolute = self.seekOffsetSeconds + localSeconds
                if !self.playbackClock.isScrubbing && !self.isScrubbing && !self.isSeeking {
                    self.playbackClock.currentTime = absolute
                    self.currentTime = absolute
                }
                if self.playbackClock.duration != self.duration {
                    self.playbackClock.duration = self.duration
                }
                self.updateActiveSubtitle(at: absolute)
                self.evaluateSkipSegments(at: absolute)
                self.evaluateNextEpisodePrompt(at: absolute)
                if let a = self.abLoopA, let b = self.abLoopB, b > a, absolute >= b, !self.isSeeking {
                    self.commitSeek(to: a)
                }
                self.updateSmartPauseAndBitrateWatchdog()
                self.saveWatchProgress(force: false)
                if self.hasActiveSession {
                    let sub = self.context.season != nil && self.context.episode != nil
                        ? "S\(self.context.season!)E\(self.context.episode!) · \(self.context.episodeTitle ?? "")"
                        : self.session?.probe.video?.dynamicRangeBadge
                    self.nowPlaying.update(
                        title: self.context.title,
                        subtitle: sub,
                        artworkURL: self.context.poster,
                        elapsed: absolute,
                        duration: self.duration,
                        isPlaying: self.isPlaying
                    )
                }
            }
        }
    }

    private func evaluateSkipSegments(at time: Double) {
        guard !skipSegments.isEmpty else {
            activeSkipSegment = nil
            return
        }
        if let match = skipSegments.first(where: { time >= $0.startSeconds && time < ($0.endSeconds - 1.0) }) {
            let shouldAuto =
                (match.kind == "intro" && settings.autoSkipIntro) ||
                (match.kind == "recap" && settings.autoSkipRecap) ||
                ((match.kind == "outro" || match.kind == "credits") && settings.autoSkipOutro)
            if shouldAuto && !autoSkippedIDs.contains(match.id) && !isSeeking {
                autoSkippedIDs.insert(match.id)
                activeSkipSegment = nil
                commitSeek(to: match.endSeconds)
                return
            }
            if activeSkipSegment != match {
                activeSkipSegment = match
            }
        } else if activeSkipSegment != nil {
            activeSkipSegment = nil
        }
    }

    private func evaluateNextEpisodePrompt(at time: Double) {
        guard duration > 60, context.nextEpisode != nil else {
            if showNextEpisodePrompt { showNextEpisodePrompt = false }
            return
        }
        let nearEnd = (duration - time) <= 35
        if nearEnd != showNextEpisodePrompt {
            showNextEpisodePrompt = nearEnd
            if nearEnd {
                startNextEpisodePrewarmIfNeeded()
            } else {
                cancelNextEpisodePrewarm()
            }
        }
    }

    private func saveWatchProgress(force: Bool) {
        guard let imdbId = context.imdbId, duration > 30, currentTime > 10 else { return }
        if !force && abs(currentTime - lastProgressSaveAt) < 12 { return }
        lastProgressSaveAt = currentTime

        let key = (context.season != nil && context.episode != nil)
            ? "\(imdbId):\(context.season!):\(context.episode!)"
            : imdbId
        let progress = WatchProgress(
            key: key,
            imdbId: imdbId,
            type: context.mediaType,
            title: context.title,
            episodeTitle: context.episodeTitle,
            poster: context.poster,
            season: context.season,
            episode: context.episode,
            positionSeconds: currentTime,
            durationSeconds: duration,
            streamUrl: currentSourceURL.isEmpty ? nil : currentSourceURL,
            updatedAt: 0
        )
        Task {
            await proxy.saveContinueWatching(progress)
        }
    }

    private func isStreamableURL(_ raw: String) -> Bool {
        let lower = raw.lowercased()
        return lower.hasPrefix("http://") || lower.hasPrefix("https://") || lower.hasPrefix("file://")
    }
}
