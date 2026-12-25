import Foundation
import MkvPlayerCore

struct HealthResponse: Decodable {
    let ok: Bool
    let ffmpegAvailable: Bool
    let ffprobeAvailable: Bool
    let doviToolAvailable: Bool
    let doviRpuAvailable: Bool?
    let ffmpegVersion: String?
    let ffmpegPath: String?
    let ffprobePath: String?
    let doviToolPath: String?
    let activeSessions: Int
    let statePath: String?

    enum CodingKeys: String, CodingKey {
        case ok
        case ffmpegAvailable = "ffmpeg_available"
        case ffprobeAvailable = "ffprobe_available"
        case doviToolAvailable = "dovi_tool_available"
        case doviRpuAvailable = "dovi_rpu_available"
        case ffmpegVersion = "ffmpeg_version"
        case ffmpegPath = "ffmpeg_path"
        case ffprobePath = "ffprobe_path"
        case doviToolPath = "dovi_tool_path"
        case activeSessions = "active_sessions"
        case statePath = "state_path"
    }
}

struct ProxyErrorBody: Decodable {
    let code: String
    let message: String
}

struct ChapterInfo: Decodable, Identifiable, Equatable {
    let id: Int64
    let title: String
    let startSeconds: Double
    let endSeconds: Double

    enum CodingKeys: String, CodingKey {
        case id
        case title
        case startSeconds = "start_seconds"
        case endSeconds = "end_seconds"
    }
}

struct RingStats: Decodable {
    let bufferedSegments: Int
    let initBytes: Int
    let totalBytes: Int
    let ramBufferedSeconds: Double?
    let startupTargetSeconds: Double?
    let preloadPercent: Double?
    let highestRequestedSeg: Int
    let highestCommittedSeg: Int?
    let pacingPauses: Int
    let evictedSegments: Int
    let committedSegments: Int
    let endlistReceived: Bool
    let fullWaits: Int?
    let emptyWaits: Int?
    let overflowEvictions: Int?

    enum CodingKeys: String, CodingKey {
        case bufferedSegments = "buffered_segments"
        case initBytes = "init_bytes"
        case totalBytes = "total_bytes"
        case ramBufferedSeconds = "ram_buffered_seconds"
        case startupTargetSeconds = "startup_target_seconds"
        case preloadPercent = "preload_percent"
        case highestRequestedSeg = "highest_requested_seg"
        case highestCommittedSeg = "highest_committed_seg"
        case pacingPauses = "pacing_pauses"
        case evictedSegments = "evicted_segments"
        case committedSegments = "committed_segments"
        case endlistReceived = "endlist_received"
        case fullWaits = "full_waits"
        case emptyWaits = "empty_waits"
        case overflowEvictions = "overflow_evictions"
    }
}

struct SessionResponse: Decodable {
    let sessionId: String
    let generation: Int
    let playlistUrl: String
    let stablePlaylistUrl: String
    let seekOffsetSeconds: Double
    let selectedAudioStreamIndex: Int?
    let nightMode: Bool
    let dvP7Convert: Bool
    let audioOffsetMs: Int?
    let playbackMode: String?
    let reusedBuffer: Bool?
    let doviRpuAvailable: Bool?
    let requiredBps: Double?
    let targetBps: Double?
    let probe: ProbeReport
    let ffmpegCommand: String
    let ringStats: RingStats?

    enum CodingKeys: String, CodingKey {
        case sessionId = "session_id"
        case generation
        case playlistUrl = "playlist_url"
        case stablePlaylistUrl = "stable_playlist_url"
        case seekOffsetSeconds = "seek_offset_seconds"
        case selectedAudioStreamIndex = "selected_audio_stream_index"
        case nightMode = "night_mode"
        case dvP7Convert = "dv_p7_convert"
        case audioOffsetMs = "audio_offset_ms"
        case playbackMode = "playback_mode"
        case reusedBuffer = "reused_buffer"
        case doviRpuAvailable = "dovi_rpu_available"
        case requiredBps = "required_bps"
        case targetBps = "target_bps"
        case probe
        case ffmpegCommand = "ffmpeg_command"
        case ringStats = "ring_stats"
    }
}

struct SessionHealthResponse: Decodable {
    let alive: Bool
    let error: String?
    let failureKind: String?
    let playbackMode: String
    let seekOffsetSeconds: Double
    let ringStats: RingStats?
    let preloadPercent: Double?
    let upstreamSpeedBps: Double?

    enum CodingKeys: String, CodingKey {
        case alive, error
        case failureKind = "failure_kind"
        case playbackMode = "playback_mode"
        case seekOffsetSeconds = "seek_offset_seconds"
        case ringStats = "ring_stats"
        case preloadPercent = "preload_percent"
        case upstreamSpeedBps = "upstream_speed_bps"
    }
}

struct BackendDiagnosticsResponse: Decodable {
    let app: String
    let version: String
    let arch: String
    let os: String
    let ffmpegVersion: String?
    let doviRpuAvailable: Bool
    let doviToolAvailable: Bool
    let activeSessions: Int
    let hardwareProfile: String?
    let playbackMode: String?
    let dynamicRange: String?
    let dvProfile: Int?
    let lastFfmpegCommand: String?
    let ringStats: RingStats?
    let torrserverState: String
    let torrserverPort: Int?
    let torrserverRunning: Bool
    let torrserverBinarySource: String?
    let p2pSpeed: String?
    let p2pSeeders: Int?
    let p2pPeers: Int?
    let p2pPreloadPercent: Double?
    let p2pHealth: String?
    let recentErrors: [String]?

    enum CodingKeys: String, CodingKey {
        case app, version, arch, os
        case ffmpegVersion = "ffmpeg_version"
        case doviRpuAvailable = "dovi_rpu_available"
        case doviToolAvailable = "dovi_tool_available"
        case activeSessions = "active_sessions"
        case hardwareProfile = "hardware_profile"
        case playbackMode = "playback_mode"
        case dynamicRange = "dynamic_range"
        case dvProfile = "dv_profile"
        case lastFfmpegCommand = "last_ffmpeg_command"
        case ringStats = "ring_stats"
        case torrserverState = "torrserver_state"
        case torrserverPort = "torrserver_port"
        case torrserverRunning = "torrserver_running"
        case torrserverBinarySource = "torrserver_binary_source"
        case p2pSpeed = "p2p_speed"
        case p2pSeeders = "p2p_seeders"
        case p2pPeers = "p2p_peers"
        case p2pPreloadPercent = "p2p_preload_percent"
        case p2pHealth = "p2p_health"
        case recentErrors = "recent_errors"
    }
}

struct ProbeReport: Decodable {
    let url: String
    let formatName: String?
    let durationSeconds: Double?
    let sizeBytes: UInt64?
    let bitRate: UInt64?
    let video: VideoStreamInfo?
    let audioStreams: [AudioStreamInfo]
    let subtitleStreams: [SubtitleStreamInfo]
    let chapters: [ChapterInfo]
    let warnings: [String]

    enum CodingKeys: String, CodingKey {
        case url
        case formatName = "format_name"
        case durationSeconds = "duration_seconds"
        case sizeBytes = "size_bytes"
        case bitRate = "bit_rate"
        case video
        case audioStreams = "audio_streams"
        case subtitleStreams = "subtitle_streams"
        case chapters
        case warnings
    }
}

struct VideoStreamInfo: Decodable {
    let streamIndex: Int
    let codec: String
    let profile: String?
    let codecTag: String?
    let width: Int
    let height: Int
    let pixFmt: String?
    let frameRate: String?
    let colorSpace: String?
    let colorTransfer: String?
    let colorPrimaries: String?
    let dynamicRange: DynamicRange
    let dolbyVision: DolbyVisionInfo?
    let remuxStrategy: VideoRemuxStrategy

    enum CodingKeys: String, CodingKey {
        case streamIndex = "stream_index"
        case codec
        case profile
        case codecTag = "codec_tag"
        case width
        case height
        case pixFmt = "pix_fmt"
        case frameRate = "frame_rate"
        case colorSpace = "color_space"
        case colorTransfer = "color_transfer"
        case colorPrimaries = "color_primaries"
        case dynamicRange = "dynamic_range"
        case dolbyVision = "dolby_vision"
        case remuxStrategy = "remux_strategy"
    }

    var resolutionBadge: String {
        if width >= 3800 || height >= 2000 { return "4K" }
        if width >= 2500 || height >= 1400 { return "1440p" }
        if width >= 1900 || height >= 1000 { return "1080p" }
        if height > 0 { return "\(height)p" }
        return codec.uppercased()
    }

    var dynamicRangeBadge: String {
        switch dynamicRange {
        case .dolbyVision:
            if let dv = dolbyVision {
                if dv.profile == 7 && remuxStrategy.mode == "copy_dv_p7_strip_hdr10" {
                    return "DV P7 → HDR10"
                }
                if dv.profile == 7 && remuxStrategy.mode == "copy_dv_p7_convert_p81" {
                    return "DV P7 → P8.1"
                }
                return "DV P\(dv.profile).\(dv.blCompatId)"
            }
            return "Dolby Vision"
        case .hdr10:
            return "HDR10"
        case .hlg:
            return "HLG"
        case .sdr:
            return "SDR"
        }
    }
}

enum DynamicRange: String, Decodable {
    case dolbyVision = "dolby_vision"
    case hdr10
    case hlg
    case sdr
}

struct DolbyVisionInfo: Decodable {
    let profile: Int
    let level: Int?
    let blCompatId: Int
    let rpuPresent: Bool
    let elPresent: Bool
    let blPresent: Bool

    enum CodingKeys: String, CodingKey {
        case profile
        case level
        case blCompatId = "bl_compat_id"
        case rpuPresent = "rpu_present"
        case elPresent = "el_present"
        case blPresent = "bl_present"
    }
}

struct VideoRemuxStrategy: Decodable {
    let mode: String
    let tag: String?
    let note: String
}

struct AudioStreamInfo: Decodable, Identifiable {
    let streamIndex: Int
    let audioOrder: Int
    let codec: String
    let profile: String?
    let channels: Int
    let channelLayout: String?
    let sampleRate: Int?
    let bitRate: UInt64?
    let language: String?
    let title: String?
    let isDefault: Bool
    let isAtmos: Bool
    let action: String
    let displayName: String

    var id: Int { streamIndex }

    enum CodingKeys: String, CodingKey {
        case streamIndex = "stream_index"
        case audioOrder = "audio_order"
        case codec
        case profile
        case channels
        case channelLayout = "channel_layout"
        case sampleRate = "sample_rate"
        case bitRate = "bit_rate"
        case language
        case title
        case isDefault = "is_default"
        case isAtmos = "is_atmos"
        case action
        case displayName = "display_name"
    }

    var badgeText: String {
        switch codec {
        case "eac3": return isAtmos ? "E-AC-3 Atmos" : "E-AC-3"
        case "ac3": return "AC-3"
        case "truehd": return "TrueHD → E-AC-3"
        case "dts", "dca": return "DTS → E-AC-3"
        case "aac": return "AAC"
        default:
            return action == "transcode_eac3" ? "\(codec.uppercased()) → E-AC-3" : codec.uppercased()
        }
    }
}

struct SubtitleStreamInfo: Decodable, Identifiable {
    let streamIndex: Int
    let codec: String
    let language: String?
    let title: String?
    let isDefault: Bool
    let isForced: Bool
    let isTextBased: Bool
    let displayName: String

    var id: Int { streamIndex }

    enum CodingKeys: String, CodingKey {
        case streamIndex = "stream_index"
        case codec
        case language
        case title
        case isDefault = "is_default"
        case isForced = "is_forced"
        case isTextBased = "is_text_based"
        case displayName = "display_name"
    }
}

struct AddonSubtitle: Decodable, Identifiable {
    let id: String
    let addonName: String
    let lang: String
    let url: String
    let format: String

    enum CodingKeys: String, CodingKey {
        case id
        case addonName = "addon_name"
        case lang
        case url
        case format
    }
}

struct CreateSessionRequest: Encodable {
    let url: String
    let headers: [String: String]
    let audioStreamIndex: Int?
    let seekSeconds: Double
    let dvP7Convert: Bool
    let audioFallback: String?
    let nightMode: Bool?
    let audioOffsetMs: Int?
    let preferredAudioLang: String?

    enum CodingKeys: String, CodingKey {
        case url
        case headers
        case audioStreamIndex = "audio_stream_index"
        case seekSeconds = "seek_seconds"
        case dvP7Convert = "dv_p7_convert"
        case audioFallback = "audio_fallback"
        case nightMode = "night_mode"
        case audioOffsetMs = "audio_offset_ms"
        case preferredAudioLang = "preferred_audio_lang"
    }
}

struct SeekRequest: Encodable {
    let positionSeconds: Double
    let audioStreamIndex: Int?
    let dvP7Convert: Bool?
    let nightMode: Bool?
    let audioOffsetMs: Int?

    enum CodingKeys: String, CodingKey {
        case positionSeconds = "position_seconds"
        case audioStreamIndex = "audio_stream_index"
        case dvP7Convert = "dv_p7_convert"
        case nightMode = "night_mode"
        case audioOffsetMs = "audio_offset_ms"
    }
}

// --- VyseTV Streaming Client Models ---

struct HomeShelfConfig: Codable, Identifiable, Equatable {
    let id: String
    var title: String
    var visible: Bool
    var order: Int
}

struct AudioOutputPreset: Codable, Equatable {
    var audioOffsetMs: Int = 0
    var nightMode: Bool = false
    var spatialAudioMode: String = "multichannel"

    enum CodingKeys: String, CodingKey {
        case audioOffsetMs = "audio_offset_ms"
        case nightMode = "night_mode"
        case spatialAudioMode = "spatial_audio_mode"
    }
}

struct AudioOutputPresets: Codable, Equatable {
    var airpods: AudioOutputPreset = AudioOutputPreset()
    var speakers: AudioOutputPreset = AudioOutputPreset()
}

struct AppSettings: Codable {
    var dohEnabled: Bool = false
    var dohUrl: String = "https://cloudflare-dns.com/dns-query"
    var autoSkipIntro: Bool = false
    var autoSkipRecap: Bool = false
    var autoSkipOutro: Bool = false
    var tmdbApiKey: String = ""
    var realDebridApiKey: String = ""
    var alldebridApiKey: String = ""
    var premiumizeApiKey: String = ""
    var debridlinkApiKey: String = ""
    var torboxApiKey: String = ""
    var jellyfinUrl: String = ""
    var jellyfinToken: String = ""
    var embyUrl: String = ""
    var embyToken: String = ""
    var plexUrl: String = ""
    var plexToken: String = ""
    var torrserverEnabled: Bool = true
    var torrserverCustomPathEnabled: Bool = false
    var torrserverPath: String = ""
    var torrserverPort: Int = 8090
    var torrserverPrestart: Bool = false
    var torrserverIdleSleepSecs: Int = 300
    var torrserverCacheMb: Int = 512
    var torrserverPreloadCache: Int = 25
    var torrserverConnectionsLimit: Int = 100
    var torrserverForceEncrypt: Bool = false
    var audioFallback: String = "eac3" // "eac3" | "alac"
    var spatialAudioMode: String = "multichannel" // "multichannel" | "all" | "off"
    var pauseOnAirpodsDisconnect: Bool = true
    var autoResumeAirpods: Bool = false
    var audioOutputPresets: AudioOutputPresets = AudioOutputPresets()
    var subtitleFontSize: Double = 21.0
    var subtitleBgOpacity: Double = 0.65
    var subtitleHdrBrightness: Double = 0.75
    var seriesTrackPrefs: [String: SeriesTrackPreference] = [:]
    var downloadDir: String = ""
    var traktClientId: String = ""
    var traktAccessToken: String = ""
    var traktRefreshToken: String = ""
    var anilistAccessToken: String = ""
    var autoFailover: Bool = true
    var nightMode: Bool = false
    var matchFrameRate: Bool = false
    var videoAspectMode: String = "fit"
    var fullscreenStyle: String = "native"
    var parentalFilter: Bool = false
    var homeShelves: [HomeShelfConfig] = []
    var hardwareProfileId: String = "auto"
    var hardwareStrictCodec: Bool = true
    var hardwareAllow4kSdr: Bool = false
    var hardwareAllow4kRemux: Bool = true
    var hardwareAdaptDisplay: Bool = true
    var hideUnsupportedStreams: Bool = true
    var preferredAudioLang: String = "eng"
    var originalAudioPreferredSubs: Bool = true
    var defaultSubtitleMode: String = "forced"
    var qualityPriority: String = "balanced"
    var instantPlay: Bool = false
    var ramBufferLimitMb: Int = 1024
    var ramRewindPercent: Int = 15
    var avplayerForwardBufferSec: Int = 90
    var prebufferWhilePaused: Bool = true
    var allowInsecureTlsFallback: Bool = false

    enum CodingKeys: String, CodingKey {
        case dohEnabled = "doh_enabled"
        case dohUrl = "doh_url"
        case autoSkipIntro = "auto_skip_intro"
        case autoSkipRecap = "auto_skip_recap"
        case autoSkipOutro = "auto_skip_outro"
        case tmdbApiKey = "tmdb_api_key"
        case realDebridApiKey = "real_debrid_api_key"
        case alldebridApiKey = "alldebrid_api_key"
        case premiumizeApiKey = "premiumize_api_key"
        case debridlinkApiKey = "debridlink_api_key"
        case torboxApiKey = "torbox_api_key"
        case jellyfinUrl = "jellyfin_url"
        case jellyfinToken = "jellyfin_token"
        case embyUrl = "emby_url"
        case embyToken = "emby_token"
        case plexUrl = "plex_url"
        case plexToken = "plex_token"
        case torrserverEnabled = "torrserver_enabled"
        case torrserverCustomPathEnabled = "torrserver_custom_path_enabled"
        case torrserverPath = "torrserver_path"
        case torrserverPort = "torrserver_port"
        case torrserverPrestart = "torrserver_prestart"
        case torrserverIdleSleepSecs = "torrserver_idle_sleep_secs"
        case torrserverCacheMb = "torrserver_cache_mb"
        case torrserverPreloadCache = "torrserver_preload_cache"
        case torrserverConnectionsLimit = "torrserver_connections_limit"
        case torrserverForceEncrypt = "torrserver_force_encrypt"
        case audioFallback = "audio_fallback"
        case spatialAudioMode = "spatial_audio_mode"
        case pauseOnAirpodsDisconnect = "pause_on_airpods_disconnect"
        case autoResumeAirpods = "auto_resume_airpods"
        case audioOutputPresets = "audio_output_presets"
        case subtitleFontSize = "subtitle_font_size"
        case subtitleBgOpacity = "subtitle_bg_opacity"
        case subtitleHdrBrightness = "subtitle_hdr_brightness"
        case seriesTrackPrefs = "series_track_prefs"
        case downloadDir = "download_dir"
        case traktClientId = "trakt_client_id"
        case traktAccessToken = "trakt_access_token"
        case traktRefreshToken = "trakt_refresh_token"
        case anilistAccessToken = "anilist_access_token"
        case autoFailover = "auto_failover"
        case nightMode = "night_mode"
        case matchFrameRate = "match_frame_rate"
        case videoAspectMode = "video_aspect_mode"
        case fullscreenStyle = "fullscreen_style"
        case parentalFilter = "parental_filter"
        case homeShelves = "home_shelves"
        case hardwareProfileId = "hardware_profile_id"
        case hardwareStrictCodec = "hardware_strict_codec"
        case hardwareAllow4kSdr = "hardware_allow_4k_sdr"
        case hardwareAllow4kRemux = "hardware_allow_4k_remux"
        case hardwareAdaptDisplay = "hardware_adapt_display"
        case hideUnsupportedStreams = "hide_unsupported_streams"
        case preferredAudioLang = "preferred_audio_lang"
        case originalAudioPreferredSubs = "original_audio_preferred_subs"
        case defaultSubtitleMode = "default_subtitle_mode"
        case qualityPriority = "quality_priority"
        case instantPlay = "instant_play"
        case ramBufferLimitMb = "ram_buffer_limit_mb"
        case ramRewindPercent = "ram_rewind_percent"
        case avplayerForwardBufferSec = "avplayer_forward_buffer_sec"
        case prebufferWhilePaused = "prebuffer_while_paused"
        case allowInsecureTlsFallback = "allow_insecure_tls_fallback"
    }
}

enum FullscreenStyle: String, CaseIterable, Identifiable {
    case native = "native"
    case borderless = "borderless"

    var id: String { rawValue }
    var label: String {
        switch self {
        case .native: return "Native macOS Fullscreen"
        case .borderless: return "Instant Borderless Fullscreen"
        }
    }
}

enum VideoAspectMode: String, CaseIterable, Identifiable {
    case fit = "fit"
    case fill = "fill"
    case zoom = "zoom"
    case ratio16x9 = "16:9"
    case ratio21x9 = "21:9"

    var id: String { rawValue }
    var label: String {
        switch self {
        case .fit: return "Fit"
        case .fill: return "Fill"
        case .zoom: return "Zoom"
        case .ratio16x9: return "16:9"
        case .ratio21x9: return "21:9"
        }
    }
}

struct UpNextItem: Decodable, Identifiable {
    let imdbId: String
    let seriesName: String
    let poster: String?
    let season: Int
    let episode: Int
    let episodeTitle: String
    let releasedAt: String?
    let releasedUnix: Int64?
    let isNewUnwatched: Bool

    var id: String { "\(imdbId):\(season):\(episode)" }

    enum CodingKeys: String, CodingKey {
        case imdbId = "imdb_id"
        case seriesName = "series_name"
        case poster, season, episode
        case episodeTitle = "episode_title"
        case releasedAt = "released_at"
        case releasedUnix = "released_unix"
        case isNewUnwatched = "is_new_unwatched"
    }
}

struct UpNextResponse: Decodable {
    let items: [UpNextItem]
    let badges: [String: Int]
}

struct SyncStatusResponse: Decodable {
    let traktConnected: Bool
    let anilistConnected: Bool
    let queuedCount: Int
    let watchedCount: Int

    enum CodingKeys: String, CodingKey {
        case traktConnected = "trakt_connected"
        case anilistConnected = "anilist_connected"
        case queuedCount = "queued_count"
        case watchedCount = "watched_count"
    }
}

struct TwoWaySyncResponse: Decodable {
    let pulledWatchlist: Int
    let pulledProgress: Int
    let flushedScrobbles: Int
    let errors: [String]

    enum CodingKeys: String, CodingKey {
        case pulledWatchlist = "pulled_watchlist"
        case pulledProgress = "pulled_progress"
        case flushedScrobbles = "flushed_scrobbles"
        case errors
    }
}

struct ScrobbleOutcome: Decodable {
    let markedWatchedLocal: Bool
    let sent: [String]
    let queued: [String]
    let queueLength: Int

    enum CodingKeys: String, CodingKey {
        case markedWatchedLocal = "marked_watched_local"
        case sent, queued
        case queueLength = "queue_length"
    }
}

struct StremioAddon: Codable, Identifiable {
    let id: String
    let manifestUrl: String
    let baseUrl: String
    let name: String
    let description: String
    let version: String
    let resources: [String]
    let types: [String]
    var enabled: Bool
    var order: Int

    enum CodingKeys: String, CodingKey {
        case id
        case manifestUrl = "manifest_url"
        case baseUrl = "base_url"
        case name
        case description
        case version
        case resources
        case types
        case enabled
        case order
    }
}

struct PluginEntry: Codable, Identifiable {
    let id: String
    let name: String
    let version: String
    let description: String
    let scriptUrl: String
    let mediaTypes: [String]
    var enabled: Bool
    var lastStatus: String?
    var lastError: String?
    var lastLogs: [String]?
    var lastRunUnix: UInt64?

    enum CodingKeys: String, CodingKey {
        case id, name, version, description, enabled
        case scriptUrl = "script_url"
        case mediaTypes = "media_types"
        case lastStatus = "last_status"
        case lastError = "last_error"
        case lastLogs = "last_logs"
        case lastRunUnix = "last_run_unix"
    }
}

struct PluginDiagnostic: Decodable, Identifiable {
    var id: String { pluginId }
    let pluginId: String
    let pluginName: String
    let scriptUrl: String
    let status: String
    let elapsedMs: UInt64
    let rawCount: Int
    let normalizedCount: Int
    let logs: [String]
    let error: String?
    let streams: [StreamCandidate]

    enum CodingKeys: String, CodingKey {
        case pluginId = "plugin_id"
        case pluginName = "plugin_name"
        case scriptUrl = "script_url"
        case status
        case elapsedMs = "elapsed_ms"
        case rawCount = "raw_count"
        case normalizedCount = "normalized_count"
        case logs, error, streams
    }
}

struct RepoDiagnosticReport: Decodable {
    let repoUrl: String
    let normalizedUrl: String
    let httpStatus: Int
    let repoName: String?
    let format: String?
    let pluginCount: Int
    let parseError: String?
    let plugins: [PluginDiagnostic]

    enum CodingKeys: String, CodingKey {
        case repoUrl = "repo_url"
        case normalizedUrl = "normalized_url"
        case httpStatus = "http_status"
        case repoName = "repo_name"
        case format
        case pluginCount = "plugin_count"
        case parseError = "parse_error"
        case plugins
    }
}

struct PluginRepo: Codable, Identifiable {
    let id: String
    let repoUrl: String
    let name: String
    let description: String
    var enabled: Bool
    var order: Int
    let format: String?
    let plugins: [PluginEntry]
    let lastStatus: String?
    let lastError: String?

    enum CodingKeys: String, CodingKey {
        case id
        case repoUrl = "repo_url"
        case name, description, enabled, order, format, plugins
        case lastStatus = "last_status"
        case lastError = "last_error"
    }
}

struct TestConnectorResponse: Decodable {
    let ok: Bool
    let message: String
}

struct TorrServerStatus: Decodable {
    let state: String
    let running: Bool
    let binaryFound: Bool
    let binaryPath: String?
    let binarySource: String?
    let port: Int?
    let url: String?
    let pid: Int?
    let activeHash: String?
    let lastError: String?
    let logs: [String]

    enum CodingKeys: String, CodingKey {
        case state, running, port, url, pid, logs
        case binaryFound = "binary_found"
        case binaryPath = "binary_path"
        case binarySource = "binary_source"
        case activeHash = "active_hash"
        case lastError = "last_error"
    }
}

struct TorrServerStats: Decodable {
    let hash: String
    let downloadSpeedBps: Double
    let activePeers: Int
    let totalPeers: Int
    let preloadPercent: Double
    let preloadedBytes: UInt64
    let preloadSize: UInt64
    let torrentSize: UInt64
    let stateString: String

    enum CodingKeys: String, CodingKey {
        case hash
        case downloadSpeedBps = "download_speed_bps"
        case activePeers = "active_peers"
        case totalPeers = "total_peers"
        case preloadPercent = "preload_percent"
        case preloadedBytes = "preloaded_bytes"
        case preloadSize = "preload_size"
        case torrentSize = "torrent_size"
        case stateString = "state_string"
    }

    var formattedPill: String {
        let speedMb = downloadSpeedBps / (1024.0 * 1024.0)
        let speedStr = speedMb >= 1.0
            ? String(format: "%.1f MB/s", speedMb)
            : String(format: "%.0f KB/s", downloadSpeedBps / 1024.0)
        if preloadSize > 0 && preloadPercent < 99.5 {
            return String(format: "%@ • %d peers • Preload %.0f%%", speedStr, activePeers, preloadPercent)
        }
        return "\(speedStr) • \(activePeers) peers"
    }
}

struct AddSourceResponse: Decodable {
    let kind: String
    let addon: StremioAddon?
    let repo: PluginRepo?
    let message: String
}

struct ProviderConfig: Codable, Identifiable, Equatable {
    let id: String
    let name: String
    let kind: String
    var enabled: Bool
    var order: Int
}

struct StreamCandidate: Decodable, Identifiable {
    let providerId: String
    let providerName: String
    let providerKind: String
    let title: String
    let name: String
    let url: String?
    let infoHash: String?
    let fileIdx: Int?
    let seeders: Int?
    let sources: [String]?
    let headers: [String: String]
    let quality: String
    let hdrTag: String?
    let audioTag: String?
    let sizeText: String?
    let sizeGb: Double?
    let languages: [String]
    let isHls: Bool
    let resolutionRank: Int
    let hdrRank: Int
    let audioRank: Int
    let providerOrder: Int

    var id: String {
        "\(providerId)|\(url ?? infoHash ?? "")|\(title)"
    }

    enum CodingKeys: String, CodingKey {
        case providerId = "provider_id"
        case providerName = "provider_name"
        case providerKind = "provider_kind"
        case title, name, url, headers, quality, languages
        case infoHash = "info_hash"
        case fileIdx = "file_idx"
        case seeders, sources
        case hdrTag = "hdr_tag"
        case audioTag = "audio_tag"
        case sizeText = "size_text"
        case sizeGb = "size_gb"
        case isHls = "is_hls"
        case resolutionRank = "resolution_rank"
        case hdrRank = "hdr_rank"
        case audioRank = "audio_rank"
        case providerOrder = "provider_order"
    }
}

struct HardwareProfile: Decodable, Identifiable, Equatable {
    let id: String
    let group: String
    let name: String
    let chip: String
    let panelSummary: String
    let nativeWidth: Int
    let nativeHeight: Int
    let refreshHz: Int
    let hwAv1: Bool
    let trueHdrXdr: Bool
    let maxNativeTier: String
    let allowRemuxDefault: Bool
    let estimatedBandwidthSaved: String

    enum CodingKeys: String, CodingKey {
        case id, group, name, chip
        case panelSummary = "panel_summary"
        case nativeWidth = "native_width"
        case nativeHeight = "native_height"
        case refreshHz = "refresh_hz"
        case hwAv1 = "hw_av1"
        case trueHdrXdr = "true_hdr_xdr"
        case maxNativeTier = "max_native_tier"
        case allowRemuxDefault = "allow_remux_default"
        case estimatedBandwidthSaved = "estimated_bandwidth_saved"
    }
}

struct HardwareCatalogResponse: Decodable {
    let detected: HardwareProfile
    let profiles: [HardwareProfile]
}

struct HiddenStream: Decodable, Identifiable {
    let stream: StreamCandidate
    let reasons: [String]
    var id: String { stream.id }
}

struct StreamsResponse: Decodable {
    let streams: [StreamCandidate]
    let hiddenStreams: [HiddenStream]?
    let hiddenByProfile: Int?
    let activeProfileName: String?
    let recommendedStreamIndex: Int?
    let duplicatesHidden: Int?
    let errors: [String]

    enum CodingKeys: String, CodingKey {
        case streams
        case hiddenStreams = "hidden_streams"
        case hiddenByProfile = "hidden_by_profile"
        case activeProfileName = "active_profile_name"
        case recommendedStreamIndex = "recommended_stream_index"
        case duplicatesHidden = "duplicates_hidden"
        case errors
    }
}

struct CatalogItem: Codable, Identifiable, Hashable {
    let id: String
    let type: String
    let name: String
    let poster: String?
    let background: String?
    let year: String?
    let rating: String?
    let description: String?
}

struct EpisodeInfo: Decodable, Identifiable, Hashable {
    let id: String
    let title: String
    let season: Int
    let episode: Int
    let overview: String?
    let thumbnail: String?
    let released: String?
}

struct MediaDetails: Decodable, Identifiable {
    let id: String
    let type: String
    let name: String
    let poster: String?
    let background: String?
    let year: String?
    let runtime: String?
    let rating: String?
    let description: String?
    let genres: [String]
    let cast: [String]
    let director: [String]
    let episodes: [EpisodeInfo]

    var seasons: [Int] {
        Array(Set(episodes.map(\.season))).sorted()
    }
}

struct SavedItem: Codable, Identifiable {
    let imdbId: String
    let type: String
    let name: String
    let poster: String?
    let background: String?
    let year: String?
    let addedAt: UInt64

    var id: String { imdbId }

    enum CodingKeys: String, CodingKey {
        case imdbId = "imdb_id"
        case type, name, poster, background, year
        case addedAt = "added_at"
    }
}

struct WatchProgress: Codable, Identifiable {
    let key: String
    let imdbId: String
    let type: String
    let title: String
    let episodeTitle: String?
    let poster: String?
    let season: Int?
    let episode: Int?
    let positionSeconds: Double
    let durationSeconds: Double
    let streamUrl: String?
    let updatedAt: UInt64

    var id: String { key }

    var progressRatio: Double {
        guard durationSeconds > 0 else { return 0 }
        return min(max(positionSeconds / durationSeconds, 0), 1)
    }

    enum CodingKeys: String, CodingKey {
        case key
        case imdbId = "imdb_id"
        case type, title, poster, season, episode
        case episodeTitle = "episode_title"
        case positionSeconds = "position_seconds"
        case durationSeconds = "duration_seconds"
        case streamUrl = "stream_url"
        case updatedAt = "updated_at"
    }
}

struct SkipSegment: Decodable, Identifiable, Equatable {
    let kind: String
    let label: String
    let startSeconds: Double
    let endSeconds: Double
    let source: String

    var id: String { "\(kind)-\(startSeconds)-\(endSeconds)" }

    enum CodingKeys: String, CodingKey {
        case kind, label, source
        case startSeconds = "start_seconds"
        case endSeconds = "end_seconds"
    }
}

struct ResolvedDebridLink: Decodable {
    let provider: String
    let url: String
    let filename: String?
}

struct IptvPlaylist: Codable, Identifiable {
    let id: String
    let name: String
    let url: String
    let channelCount: Int

    enum CodingKeys: String, CodingKey {
        case id, name, url
        case channelCount = "channel_count"
    }
}

struct IptvChannel: Decodable, Identifiable {
    let id: String
    let name: String
    let url: String
    let group: String
    let logo: String?
    let headers: [String: String]
}

struct DownloadRecord: Codable, Identifiable {
    let id: String
    let title: String
    let url: String
    let headers: [String: String]
    let mode: String
    let outputPath: String
    let subtitlePaths: [String]
    let status: String
    let downloadedBytes: UInt64
    let totalBytes: UInt64?
    let progress: Double
    let error: String?
    let imdbId: String?
    let mediaType: String?
    let season: Int?
    let episode: Int?
    let seriesId: String?
    let seriesTitle: String?
    let poster: String?
    let year: Int?
    let groupId: String?
    let createdAt: UInt64

    enum CodingKeys: String, CodingKey {
        case id, title, url, headers, mode, status, progress, error, season, episode
        case outputPath = "output_path"
        case subtitlePaths = "subtitle_paths"
        case downloadedBytes = "downloaded_bytes"
        case totalBytes = "total_bytes"
        case imdbId = "imdb_id"
        case mediaType = "media_type"
        case seriesId = "series_id"
        case seriesTitle = "series_title"
        case poster, year
        case groupId = "group_id"
        case createdAt = "created_at"
    }
}

struct DownloadsStorageResponse: Decodable {
    let downloadDir: String
    let usedBytes: UInt64
    let completedCount: Int
    let activeCount: Int

    enum CodingKeys: String, CodingKey {
        case downloadDir = "download_dir"
        case usedBytes = "used_bytes"
        case completedCount = "completed_count"
        case activeCount = "active_count"
    }
}

struct PlaybackContext {
    var title: String
    var imdbId: String?
    var mediaType: String // "movie" | "series" | "live"
    var poster: String?
    var season: Int?
    var episode: Int?
    var episodeTitle: String?
    var allEpisodes: [EpisodeInfo]
    var isHlsDirect: Bool
    var headers: [String: String]
    var initialSeekSeconds: Double
    var fallbackCandidates: [StreamCandidate] = []

    static func direct(title: String = "Direct Stream", isHls: Bool = false, headers: [String: String] = [:]) -> PlaybackContext {
        PlaybackContext(
            title: title,
            imdbId: nil,
            mediaType: isHls ? "live" : "movie",
            poster: nil,
            season: nil,
            episode: nil,
            episodeTitle: nil,
            allEpisodes: [],
            isHlsDirect: isHls,
            headers: headers,
            initialSeekSeconds: 0
        )
    }

    var nextEpisode: EpisodeInfo? {
        guard let season, let episode, !allEpisodes.isEmpty else { return nil }
        guard let idx = allEpisodes.firstIndex(where: { $0.season == season && $0.episode == episode }) else {
            return nil
        }
        let next = idx + 1
        return next < allEpisodes.count ? allEpisodes[next] : nil
    }
}
