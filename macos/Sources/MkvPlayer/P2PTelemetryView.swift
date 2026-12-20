import AVFoundation
import Foundation
import SwiftUI

struct P2PStatsResponse: Decodable {
    let active: Bool
    let hash: String?
    let rawDownloadSpeedBps: Double?
    let downloadSpeedBps: Double?
    let uploadSpeedBps: Double?
    let speedFormatted: String?
    let connectedSeeders: Int?
    let activePeers: Int?
    let totalPeers: Int?
    let pendingPeers: Int?
    let preloadedBytes: UInt64?
    let preloadSize: UInt64?
    let preloadPercent: Double?
    let torrentSize: UInt64?
    let stateString: String?
    let health: String?

    enum CodingKeys: String, CodingKey {
        case active, hash, health
        case rawDownloadSpeedBps = "raw_download_speed_bps"
        case downloadSpeedBps = "download_speed_bps"
        case uploadSpeedBps = "upload_speed_bps"
        case speedFormatted = "speed_formatted"
        case connectedSeeders = "connected_seeders"
        case activePeers = "active_peers"
        case totalPeers = "total_peers"
        case pendingPeers = "pending_peers"
        case preloadedBytes = "preloaded_bytes"
        case preloadSize = "preload_size"
        case preloadPercent = "preload_percent"
        case torrentSize = "torrent_size"
        case stateString = "state_string"
    }

    var displaySpeed: String {
        if let s = speedFormatted, !s.isEmpty { return s }
        let bps = downloadSpeedBps ?? 0
        let mb = bps / (1024.0 * 1024.0)
        return mb >= 1.0 ? String(format: "%.1f MB/s", mb) : String(format: "%.0f KB/s", max(0, bps / 1024.0))
    }

    var bufferingLine: String {
        let seeds = connectedSeeders ?? 0
        let peers = activePeers ?? 0
        let preload = Int((preloadPercent ?? 100).rounded())
        if seeds == 0 && (downloadSpeedBps ?? 0) <= 0 {
            let stage = (stateString?.isEmpty == false) ? stateString! : "Finding peers…"
            return "\(stage)  •  \(peers) peers"
        }
        return "\(displaySpeed)  •  \(seeds) seeders (\(peers) peers)  •  Preload \(preload)%"
    }

    var compactLine: String {
        "\(displaySpeed) • \(connectedSeeders ?? 0)S / \(activePeers ?? 0)P"
    }
}

/// Isolated telemetry model that polls `/p2p/stats` every 1.0s ONLY while a P2P stream is active.
/// Keeping this separate from PlayerViewModel avoids invalidating AVPlayerView on every tick.
@MainActor
final class P2PTelemetryModel: ObservableObject {
    @Published var stats: P2PStatsResponse?
    @Published var isPinned: Bool = false
    @Published var stalledSeconds: Int = 0
    @Published var isActiveP2P: Bool = false

    private var pollTask: Task<Void, Never>?
    private var proxy: ProxyClient?

    func start(proxy: ProxyClient, rawURL: String, isBufferingProvider: @escaping () -> Bool) {
        stop()
        let lc = rawURL.lowercased()
        let isP2P = (lc.hasPrefix("http://127.0.0.1:") || lc.hasPrefix("http://localhost:"))
            && lc.contains("/stream")
            && lc.contains("link=")
        guard isP2P else { return }

        self.proxy = proxy
        self.isActiveP2P = true
        self.pollTask = Task { [weak self] in
            while !Task.isCancelled {
                guard let self, let proxy = self.proxy else { return }
                let buffering = isBufferingProvider()
                let resp = await proxy.fetchP2PStats(buffering: buffering)
                if Task.isCancelled { return }
                if let resp, resp.active {
                    self.stats = resp
                    if resp.health == "stalled" {
                        self.stalledSeconds += 1
                    } else {
                        self.stalledSeconds = 0
                    }
                } else {
                    self.stats = nil
                    self.stalledSeconds = 0
                }
                try? await Task.sleep(nanoseconds: 1_000_000_000)
            }
        }
    }

    func stop() {
        pollTask?.cancel()
        pollTask = nil
        proxy = nil
        isActiveP2P = false
        stats = nil
        stalledSeconds = 0
    }

    var healthColor: Color {
        switch stats?.health {
        case "good": return AIOTheme.success
        case "low": return AIOTheme.warning
        case "stalled": return AIOTheme.danger
        default: return AIOTheme.textTertiary
        }
    }
}

/// Centered buffering pill shown below the loading spinner while a P2P stream preloads.
struct P2PBufferingPill: View {
    @ObservedObject var model: P2PTelemetryModel

    var body: some View {
        if model.isActiveP2P, let stats = model.stats {
            HStack(spacing: 7) {
                Circle().fill(model.healthColor).frame(width: 6, height: 6)
                Text(stats.bufferingLine)
                    .font(.system(size: 11.5, weight: .medium, design: .monospaced))
                    .foregroundStyle(.white.opacity(0.92))
                    .lineLimit(1)
            }
            .padding(.horizontal, 13)
            .padding(.vertical, 6)
            .background(.ultraThinMaterial, in: Capsule())
            .overlay(Capsule().stroke(AIOTheme.borderStrong, lineWidth: 1))
        }
    }
}

/// Top-right dark-glass P2P swarm pill. Click to pin/unpin on screen.
/// Shows inline "Switch Stream" button when stalled (0 B/s) for >6 seconds.
struct P2PHudPill: View {
    @ObservedObject var model: P2PTelemetryModel
    let controlsVisible: Bool
    var bitrateWarning: String? = nil
    let onSwitchStream: () -> Void

    var body: some View {
        if model.isActiveP2P, let stats = model.stats, (controlsVisible || model.isPinned || model.stalledSeconds > 6 || bitrateWarning != nil) {
            HStack(spacing: 6) {
                Button {
                    model.isPinned.toggle()
                } label: {
                    HStack(spacing: 6) {
                        Circle().fill(bitrateWarning != nil ? AIOTheme.warning : model.healthColor).frame(width: 6, height: 6)
                        Text(bitrateWarning ?? stats.compactLine)
                            .font(.system(size: 10.5, weight: .medium, design: .monospaced))
                            .foregroundStyle(bitrateWarning != nil ? AIOTheme.warning : .white.opacity(0.92))
                        if model.isPinned {
                            Image(systemName: "pin.fill")
                                .font(.system(size: 8.5))
                                .foregroundStyle(AIOTheme.accentBright)
                        }
                    }
                    .padding(.horizontal, 10)
                    .padding(.vertical, 5)
                    .background(.ultraThinMaterial, in: Capsule())
                    .overlay(Capsule().stroke(model.isPinned ? AIOTheme.accentBright.opacity(0.6) : (bitrateWarning != nil ? AIOTheme.warning.opacity(0.6) : AIOTheme.borderStrong), lineWidth: 1))
                }
                .buttonStyle(.plain)
                .help(model.isPinned ? "Unpin P2P speed readout" : "Pin P2P speed readout")

                if model.stalledSeconds > 6 || bitrateWarning != nil {
                    Button(action: onSwitchStream) {
                        Text("Switch Stream")
                            .font(.system(size: 10.5, weight: .semibold))
                            .foregroundStyle(.white)
                            .padding(.horizontal, 9)
                            .padding(.vertical, 5)
                            .background((model.stalledSeconds > 6 ? AIOTheme.danger : AIOTheme.warning).opacity(0.85), in: Capsule())
                    }
                    .buttonStyle(.plain)
                }
            }
        }
    }
}

/// Isolated "Stats for Nerds" technical overlay toggled via the `I` hotkey.
struct StatsForNerdsView: View {
    @ObservedObject var telemetry: P2PTelemetryModel
    @ObservedObject var metrics: AVMetricsTracker
    let player: AVPlayer
    let session: SessionResponse?
    let nightMode: Bool
    let audioOffsetMs: Int
    let playbackRate: Float
    let bitrateWarning: String?
    let onCopyDiagnostics: () -> Void

    private var forwardBufferSec: Double {
        guard let item = player.currentItem else { return 0 }
        let now = item.currentTime().seconds
        guard now.isFinite else { return 0 }
        for value in item.loadedTimeRanges {
            let range = value.timeRangeValue
            let start = range.start.seconds
            let end = start + range.duration.seconds
            if now >= start - 0.5 && now <= end {
                return max(0, end - now)
            }
        }
        return 0
    }

    private var lastAccessEvent: AVPlayerItemAccessLogEvent? {
        player.currentItem?.accessLog()?.events.last
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text("STATS FOR NERDS")
                    .font(.system(size: 10, weight: .bold, design: .monospaced))
                    .foregroundStyle(AIOTheme.accentBright)
                    .tracking(0.8)
                Spacer()
                Text("I to close")
                    .font(.system(size: 9.5, design: .monospaced))
                    .foregroundStyle(AIOTheme.textTertiary)
            }
            Divider().overlay(AIOTheme.border)

            if let v = session?.probe.video {
                statRow("Video", "\(v.codec.uppercased()) \(v.dynamicRangeBadge)  \(v.width)×\(v.height)  \(v.frameRate ?? "")")
            } else {
                statRow("Video", "Direct HLS (hardware decode)")
            }

            if let mode = session?.playbackMode {
                statRow("Mode", playbackModeLabel(mode))
            }

            if let aIdx = session?.selectedAudioStreamIndex,
               let a = session?.probe.audioStreams.first(where: { $0.streamIndex == aIdx }) {
                let mode = nightMode ? "DRC Night Mode" : (a.action == "copy" ? "Passthrough (-c:a copy)" : "Transcoded")
                statRow("Audio", "\(a.badgeText) \(a.channels)ch  ·  \(mode)")
            } else {
                statRow("Audio", nightMode ? "DRC Night Mode" : "Native passthrough")
            }

            statRow("Buffer", String(format: "%.1f s forward", forwardBufferSec))
            statRow("Sync / Rate", "\(audioOffsetMs >= 0 ? "+" : "")\(audioOffsetMs) ms  ·  \(String(format: "%.2gx", playbackRate))")

            if let ev = lastAccessEvent {
                let mbps = ev.observedBitrate / 1_000_000.0
                statRow("Bitrate", String(format: "%.1f Mbps  ·  Dropped: %d", mbps, ev.numberOfDroppedVideoFrames))
            }

            if let warn = bitrateWarning {
                statRow("Watchdog", warn)
            }

            if metrics.usingNativeAVMetrics {
                let pl = metrics.lastPlaylistLatencyMs.map { String(format: "%.0fms", $0) } ?? "—"
                let seg = metrics.lastSegmentLatencyMs.map { String(format: "%.0fms", $0) } ?? "—"
                statRow("AVMetrics", "Stalls: \(metrics.stallCount) · PL: \(pl) · Seg: \(seg)")
            }

            if telemetry.isActiveP2P, let s = telemetry.stats {
                Divider().overlay(AIOTheme.border)
                statRow("P2P Swarm", "\(s.displaySpeed)  ·  \(s.connectedSeeders ?? 0)S / \(s.activePeers ?? 0)P (\(s.totalPeers ?? 0) total)")
                statRow("Preload", String(format: "%.0f%%  ·  %@", s.preloadPercent ?? 100, s.stateString ?? ""))
            }

            Divider().overlay(AIOTheme.border)
            HStack {
                Button(action: onCopyDiagnostics) {
                    Label("Copy Diagnostics", systemImage: "doc.on.doc")
                        .font(.system(size: 10.5, weight: .semibold))
                        .foregroundStyle(.white)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 5)
                        .background(Color.white.opacity(0.12), in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                }
                .buttonStyle(.plain)
                Spacer()
            }
        }
        .padding(12)
        .frame(width: 310)
        .background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .background(Color.black.opacity(0.65), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).stroke(AIOTheme.borderStrong, lineWidth: 1))
    }

    private func playbackModeLabel(_ mode: String) -> String {
        switch mode {
        case "direct": return "Direct (ffmpeg skipped)"
        case "transcode": return "VideoToolbox (HW transcode)"
        default: return "Remux (-c:v copy fMP4)"
        }
    }

    private func statRow(_ label: String, _ value: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(label)
                .font(.system(size: 10, weight: .semibold, design: .monospaced))
                .foregroundStyle(AIOTheme.textTertiary)
                .frame(width: 72, alignment: .leading)
            Text(value)
                .font(.system(size: 10.5, weight: .medium, design: .monospaced))
                .foregroundStyle(.white)
                .lineLimit(1)
            Spacer(minLength: 0)
        }
    }
}
