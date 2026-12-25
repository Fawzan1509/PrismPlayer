import AVFoundation
import MkvPlayerCore
import SwiftUI

struct RingBufferStatsSnapshot: Decodable {
    let bufferedSegments: Int
    let bufferRamBytes: Int
    let bufferRamLimitBytes: Int
    let ramBufferedSeconds: Double?
    let remuxPacingState: String
    let memoryPressure: Bool?
    let avplayerSegmentIndex: Int
    let ffmpegLatestSegmentIndex: Int?
    let fullWaits: Int?
    let emptyWaits: Int?
    let overflowEvictions: Int?

    enum CodingKeys: String, CodingKey {
        case bufferedSegments = "buffered_segments"
        case bufferRamBytes = "buffer_ram_bytes"
        case bufferRamLimitBytes = "buffer_ram_limit_bytes"
        case ramBufferedSeconds = "ram_buffered_seconds"
        case remuxPacingState = "remux_pacing_state"
        case memoryPressure = "memory_pressure"
        case avplayerSegmentIndex = "avplayer_segment_index"
        case ffmpegLatestSegmentIndex = "ffmpeg_latest_segment_index"
        case fullWaits = "full_waits"
        case emptyWaits = "empty_waits"
        case overflowEvictions = "overflow_evictions"
    }
}

struct SessionStatsResponse: Decodable {
    let sessionId: String
    let playbackMode: String
    let activeHardwareProfile: String
    let videoCodec: String?
    let hdrFormat: String?
    let width: Int?
    let height: Int?
    let fps: String?
    let audioCodec: String?
    let audioChannels: Int?
    let audioMode: String?
    let estimatedBitrateBps: Double?
    let targetSpeedBps: Double?
    let ringBuffer: RingBufferStatsSnapshot?
    let p2p: P2PStatsResponse?
    let upstreamSpeedBps: Double?
    let speedSource: String?

    enum CodingKeys: String, CodingKey {
        case sessionId = "session_id"
        case playbackMode = "playback_mode"
        case activeHardwareProfile = "active_hardware_profile"
        case videoCodec = "video_codec"
        case hdrFormat = "hdr_format"
        case width, height, fps
        case audioCodec = "audio_codec"
        case audioChannels = "audio_channels"
        case audioMode = "audio_mode"
        case estimatedBitrateBps = "estimated_bitrate_bps"
        case targetSpeedBps = "target_speed_bps"
        case ringBuffer = "ring_buffer"
        case p2p
        case upstreamSpeedBps = "upstream_speed_bps"
        case speedSource = "speed_source"
    }
}

enum StatsCorner: Int, CaseIterable {
    case topLeft = 0
    case topRight = 1
    case bottomLeft = 2

    mutating func cycle() {
        self = StatsCorner(rawValue: (rawValue + 1) % Self.allCases.count) ?? .topLeft
    }

    var alignment: Alignment {
        switch self {
        case .topLeft: return .topLeading
        case .topRight: return .topTrailing
        case .bottomLeft: return .bottomLeading
        }
    }
}

/// Strictly isolated telemetry view model. Polls `GET /session/stats` at 1 Hz
/// ONLY while the Stats for Nerds overlay is visible, and cancels immediately when
/// toggled off or when playback closes.
@MainActor
final class StatsForNerdsModel: ObservableObject {
    @Published var stats: SessionStatsResponse?
    @Published var speedHistoryMBps: [Double] = []
    @Published var speedSource: String = ""
    @Published var displayInfo: LiveDisplayInfo = HardwareMonitor.currentDisplayInfo()
    @Published var forwardBufferSec: Double = 0
    @Published var observedBitrateMbps: Double = 0
    @Published var indicatedBitrateMbps: Double = 0
    @Published var stalls: Int = 0
    @Published var droppedFrames: Int = 0
    @Published var startupTimeSec: Double = 0
    @Published var failingSegmentURIs: [String] = []
    @Published var corner: StatsCorner = .topLeft
    @Published var copiedBadge: Bool = false
    @Published var lastReconnectReason: String?

    private var pollTask: Task<Void, Never>?
    private let maxSamples = 30

    func start(
        proxy: ProxyClient,
        sessionId: String?,
        player: AVPlayer,
        isBufferingProvider: @escaping () -> Bool,
        directPlayerProvider: @escaping () -> Bool
    ) {
        stop()
        speedHistoryMBps = []
        speedSource = ""
        pollTask = Task { [weak self, weak player] in
            while !Task.isCancelled {
                guard let self else { return }
                // Refresh local AVPlayer + NSScreen telemetry on the 1 Hz tick.
                self.displayInfo = HardwareMonitor.currentDisplayInfo()
                if let item = player?.currentItem {
                    self.forwardBufferSec = Self.computeForwardBuffer(item)
                    if let ev = item.accessLog()?.events.last {
                        self.observedBitrateMbps = max(0, ev.observedBitrate / 1_000_000.0)
                        self.indicatedBitrateMbps = max(0, ev.indicatedBitrate / 1_000_000.0)
                        self.stalls = ev.numberOfStalls
                        self.droppedFrames = ev.numberOfDroppedVideoFrames
                        self.startupTimeSec = max(0, ev.startupTime)
                    }
                    if let errEvents = item.errorLog()?.events, !errEvents.isEmpty {
                        let uris = errEvents.suffix(3).compactMap { ev -> String? in
                            let raw = ev.uri?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                            guard !raw.isEmpty else { return nil }
                            return PlaybackHelpers.sanitizePresignedURLs(raw)
                        }
                        if self.failingSegmentURIs != uris {
                            self.failingSegmentURIs = uris
                        }
                    } else if !self.failingSegmentURIs.isEmpty {
                        self.failingSegmentURIs = []
                    }
                }
                if let sid = sessionId, !sid.isEmpty {
                    let fetched = await proxy.fetchSessionStats(
                        sessionId: sid,
                        buffering: isBufferingProvider()
                    )
                    if Task.isCancelled { return }
                    self.stats = fetched
                }
                // Feed the sparkline only from real upstream throughput; never plot
                // loopback 127.0.0.1 observedBitrate for local/remux playback.
                let resolvedSource: String = {
                    if let src = self.stats?.speedSource, !src.isEmpty { return src }
                    return directPlayerProvider() ? "direct_player" : ""
                }()
                if self.speedSource != resolvedSource {
                    self.speedSource = resolvedSource
                }
                switch resolvedSource {
                case "p2p":
                    let bps = self.stats?.p2p?.downloadSpeedBps ?? self.stats?.upstreamSpeedBps ?? 0
                    self.appendSpeedSample(bps / (1024.0 * 1024.0))
                case "upstream_http":
                    let bps = self.stats?.upstreamSpeedBps ?? 0
                    self.appendSpeedSample(bps / (1024.0 * 1024.0))
                case "local_file":
                    if !self.speedHistoryMBps.isEmpty { self.speedHistoryMBps.removeAll() }
                case "direct_player":
                    if directPlayerProvider() {
                        let bps = self.observedBitrateMbps * 1_000_000.0 / 8.0
                        self.appendSpeedSample(bps / (1024.0 * 1024.0))
                    } else if !self.speedHistoryMBps.isEmpty {
                        self.speedHistoryMBps.removeAll()
                    }
                default:
                    if !self.speedHistoryMBps.isEmpty { self.speedHistoryMBps.removeAll() }
                }

                try? await Task.sleep(nanoseconds: 1_000_000_000)
            }
        }
    }

    func stop() {
        pollTask?.cancel()
        pollTask = nil
    }

    private func appendSpeedSample(_ mbps: Double) {
        if speedHistoryMBps.count >= maxSamples {
            speedHistoryMBps.removeFirst()
        }
        speedHistoryMBps.append(max(0, mbps))
    }

    func flashCopiedBadge() {
        copiedBadge = true
        Task { [weak self] in
            try? await Task.sleep(nanoseconds: 1_600_000_000)
            self?.copiedBadge = false
        }
    }

    private static func computeForwardBuffer(_ item: AVPlayerItem) -> Double {
        let now = item.currentTime().seconds
        guard now.isFinite else { return 0 }
        for val in item.loadedTimeRanges {
            let r = val.timeRangeValue
            let s = r.start.seconds
            let e = s + r.duration.seconds
            if now >= s - 0.5 && now <= e {
                return max(0, e - now)
            }
        }
        return 0
    }
}

/// Real-time 30-second throughput sparkline with dashed required-bitrate line.
private struct ThroughputSparkline: View {
    let samples: [Double]
    let requiredMBps: Double?

    var body: some View {
        Canvas { ctx, size in
            let maxVal = max(
                samples.max() ?? 1.0,
                (requiredMBps ?? 0.0) * 1.35,
                1.0
            )
            // Subtle horizontal guide lines
            var grid = Path()
            grid.move(to: CGPoint(x: 0, y: size.height * 0.5))
            grid.addLine(to: CGPoint(x: size.width, y: size.height * 0.5))
            ctx.stroke(grid, with: .color(.white.opacity(0.08)), lineWidth: 0.75)

            // Dashed required-bitrate reference line
            if let req = requiredMBps, req > 0 {
                let y = size.height * (1.0 - min(req / maxVal, 1.0))
                var ref = Path()
                ref.move(to: CGPoint(x: 0, y: y))
                ref.addLine(to: CGPoint(x: size.width, y: y))
                ctx.stroke(
                    ref,
                    with: .color(AIOTheme.warning.opacity(0.8)),
                    style: StrokeStyle(lineWidth: 1, dash: [4, 3])
                )
            }

            guard samples.count >= 2 else { return }
            let step = size.width / CGFloat(max(1, samples.count - 1))
            var line = Path()
            var fill = Path()
            for (idx, val) in samples.enumerated() {
                let x = CGFloat(idx) * step
                let y = size.height * (1.0 - min(max(val / maxVal, 0), 1.0))
                if idx == 0 {
                    line.move(to: CGPoint(x: x, y: y))
                    fill.move(to: CGPoint(x: x, y: size.height))
                    fill.addLine(to: CGPoint(x: x, y: y))
                } else {
                    line.addLine(to: CGPoint(x: x, y: y))
                    fill.addLine(to: CGPoint(x: x, y: y))
                }
            }
            fill.addLine(to: CGPoint(x: CGFloat(samples.count - 1) * step, y: size.height))
            fill.closeSubpath()
            ctx.fill(fill, with: .color(AIOTheme.accentBright.opacity(0.18)))
            ctx.stroke(line, with: .color(AIOTheme.accentBright), style: StrokeStyle(lineWidth: 1.5, lineJoin: .round))
        }
        .frame(height: 36)
        .background(Color.white.opacity(0.04), in: RoundedRectangle(cornerRadius: 6, style: .continuous))
    }
}

/// Compact frosted obsidian "Stats for Nerds" overlay card (toggled with `I`).
struct StatsForNerdsOverlayView: View {
    @ObservedObject var model: StatsForNerdsModel
    @ObservedObject var metrics: AVMetricsTracker
    @ObservedObject var audioMonitor: AudioRouteMonitor
    let session: SessionResponse?
    let nightMode: Bool
    let audioOffsetMs: Int
    let spatialAudioMode: String
    let onCopyDiagnostics: () -> Void
    let onClose: () -> Void

    private var isLocalFileSource: Bool {
        model.stats?.speedSource == "local_file" || model.speedSource == "local_file"
    }

    private var playbackMode: String {
        model.stats?.playbackMode ?? session?.playbackMode ?? "remux"
    }

    private var requiredMBps: Double? {
        if let bps = model.stats?.estimatedBitrateBps ?? session?.requiredBps, bps > 0 {
            return bps / (1024.0 * 1024.0)
        }
        if model.indicatedBitrateMbps > 0 {
            return (model.indicatedBitrateMbps * 1_000_000.0 / 8.0) / (1024.0 * 1024.0)
        }
        return nil
    }

    private var bufferColor: Color {
        if model.forwardBufferSec < 5 { return AIOTheme.danger }
        if model.forwardBufferSec < 15 { return AIOTheme.warning }
        return AIOTheme.success
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            // Header
            HStack(spacing: 6) {
                Text("STATS FOR NERDS")
                    .font(.system(size: 10, weight: .bold, design: .monospaced))
                    .foregroundStyle(AIOTheme.accentBright)
                    .tracking(0.8)
                Spacer()
                Button {
                    onCopyDiagnostics()
                    model.flashCopiedBadge()
                } label: {
                    Text(model.copiedBadge ? "Copied" : "Copy")
                        .font(.system(size: 9.5, weight: .semibold))
                        .foregroundStyle(model.copiedBadge ? AIOTheme.success : .white.opacity(0.88))
                        .padding(.horizontal, 7)
                        .padding(.vertical, 3)
                        .background(Color.white.opacity(0.1), in: Capsule())
                }
                .buttonStyle(.plain)
                .help("Copy redacted diagnostics bundle")

                Button {
                    model.corner.cycle()
                } label: {
                    Image(systemName: "arrow.up.left.and.down.right.magnifyingglass")
                        .font(.system(size: 9.5, weight: .semibold))
                        .foregroundStyle(.white.opacity(0.75))
                        .frame(width: 20, height: 20)
                        .background(Color.white.opacity(0.08), in: Circle())
                }
                .buttonStyle(.plain)
                .help("Move overlay corner")

                Button(action: onClose) {
                    Image(systemName: "xmark")
                        .font(.system(size: 9.5, weight: .bold))
                        .foregroundStyle(.white.opacity(0.75))
                        .frame(width: 20, height: 20)
                        .background(Color.white.opacity(0.08), in: Circle())
                }
                .buttonStyle(.plain)
                .help("Close (I)")
            }

            Divider().overlay(AIOTheme.border)

            // 1. Video & Display
            HStack(spacing: 6) {
                modeBadge(playbackMode)
                if let hw = model.stats?.activeHardwareProfile, !hw.isEmpty {
                    Text(hw)
                        .font(.system(size: 9.5, weight: .medium))
                        .foregroundStyle(AIOTheme.textSecondary)
                        .lineLimit(1)
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(Color.white.opacity(0.07), in: Capsule())
                }
            }

            if let vCodec = model.stats?.videoCodec ?? session?.probe.video?.codec {
                let hdr = model.stats?.hdrFormat ?? session?.probe.video?.dynamicRangeBadge ?? "SDR"
                let w = model.stats?.width ?? session?.probe.video?.width ?? 0
                let h = model.stats?.height ?? session?.probe.video?.height ?? 0
                let fps = model.stats?.fps ?? session?.probe.video?.frameRate ?? ""
                row("Video", "\(vCodec.uppercased()) • \(hdr)  \(w)×\(h)\(fps.isEmpty ? "" : " @ \(fps)")")
            } else {
                row("Video", "Direct HLS (hardware decode)")
            }
            row(
                "Display",
                String(
                    format: "%d Hz  •  EDR %.1f× / %.1f×",
                    model.displayInfo.refreshHz,
                    model.displayInfo.currentEDR,
                    model.displayInfo.potentialEDR
                )
            )

            // 2. Audio
            let aCodec = (model.stats?.audioCodec ?? session?.probe.audioStreams.first?.codec ?? "native").uppercased()
            let aModeLabel: String = {
                if nightMode || model.stats?.audioMode == "night_mode" { return "Night Mode" }
                if model.stats?.audioMode == "transcoded" { return "Transcoded" }
                return "Passthrough"
            }()
            let syncSuffix = audioOffsetMs == 0 ? "" : "  (\(audioOffsetMs > 0 ? "+" : "")\(audioOffsetMs) ms)"
            row("Audio", "\(aCodec) • \(aModeLabel)\(syncSuffix)")
            row("Output", audioMonitor.route.badgeText(spatialMode: SpatialAudioMode.from(spatialAudioMode)))
            if audioMonitor.route.isAirPods, let battery = audioMonitor.battery {
                row("Battery", battery.summary)
            }

            Divider().overlay(AIOTheme.border)

            // 3. Bitrate, Throughput & Playback Health
            let bitrateStr: String = {
                if model.indicatedBitrateMbps > 0 {
                    let mbs = (model.indicatedBitrateMbps * 1_000_000.0 / 8.0) / (1024.0 * 1024.0)
                    return String(format: "%.1f Mbps (%.1f MB/s)", model.indicatedBitrateMbps, mbs)
                }
                if let req = requiredMBps {
                    let mbps = (req * 1024.0 * 1024.0 * 8.0) / 1_000_000.0
                    return String(format: "%.1f Mbps (%.1f MB/s)", mbps, req)
                }
                return "—"
            }()
            row("Bitrate", bitrateStr)

            if isLocalFileSource {
                row("Speed", "Local Disk")
                HStack(spacing: 6) {
                    Image(systemName: "internaldrive")
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(AIOTheme.accentBright)
                    Text("Local Disk • No network transfer")
                        .font(.system(size: 10.5, weight: .medium, design: .monospaced))
                        .foregroundStyle(AIOTheme.textSecondary)
                    Spacer()
                }
                .padding(.horizontal, 8)
                .frame(height: 36)
                .background(Color.white.opacity(0.04), in: RoundedRectangle(cornerRadius: 6, style: .continuous))
            } else {
                if let liveMBps = model.speedHistoryMBps.last {
                    let liveMbps = (liveMBps * 1024.0 * 1024.0 * 8.0) / 1_000_000.0
                    row("Speed", String(format: "%.1f MB/s (%.1f Mbps)", liveMBps, liveMbps))
                } else {
                    row("Speed", "—")
                }
                ThroughputSparkline(samples: model.speedHistoryMBps, requiredMBps: requiredMBps)
            }

            // Forward Buffer Bar
            HStack(spacing: 8) {
                Text("Buffer")
                    .font(.system(size: 10, weight: .semibold, design: .monospaced))
                    .foregroundStyle(AIOTheme.textTertiary)
                    .frame(width: 58, alignment: .leading)
                GeometryReader { geo in
                    ZStack(alignment: .leading) {
                        Capsule().fill(Color.white.opacity(0.1))
                        Capsule()
                            .fill(bufferColor)
                            .frame(width: geo.size.width * min(max(model.forwardBufferSec / 30.0, 0), 1))
                    }
                }
                .frame(height: 6)
                Text(String(format: "%.1fs", model.forwardBufferSec))
                    .font(.system(size: 10, weight: .semibold, design: .monospaced))
                    .monospacedDigit()
                    .foregroundStyle(bufferColor)
                    .frame(width: 38, alignment: .trailing)
            }

            let segStr = metrics.lastSegmentLatencyMs.map { String(format: "%.0fms", $0) } ?? "—"
            let startStr = model.startupTimeSec > 0 ? String(format: "%.2fs", model.startupTimeSec) : "—"
            row("Health", "Stalls \(model.stalls) · Drop \(model.droppedFrames) · Start \(startStr) · Seg \(segStr)")
            if let reason = model.lastReconnectReason, !reason.isEmpty {
                row("Recover", String(reason.prefix(110)))
            }

            // 4. P2P Swarm & RAM Ring Buffer (auto-shown when applicable)
            if let p2p = model.stats?.p2p, p2p.active {
                Divider().overlay(AIOTheme.border)
                let upMB = (p2p.uploadSpeedBps ?? 0) / (1024.0 * 1024.0)
                row("Swarm", "↓ \(p2p.displaySpeed)  •  ↑ \(String(format: "%.1f", upMB)) MB/s")
                row("Peers", "\(p2p.connectedSeeders ?? 0) seeders • \(p2p.activePeers ?? 0) / \(p2p.totalPeers ?? 0) total")
                let preBytesMB = Double(p2p.preloadedBytes ?? 0) / (1024.0 * 1024.0)
                let preSizeMB = Double(p2p.preloadSize ?? 0) / (1024.0 * 1024.0)
                row("Preload", String(format: "%.0f%% (%.0f/%.0f MB) • %@", p2p.preloadPercent ?? 100, preBytesMB, preSizeMB, p2p.stateString ?? "working"))
            }

            if let ring = model.stats?.ringBuffer {
                let usedMB = Double(ring.bufferRamBytes) / (1024.0 * 1024.0)
                let capMB = Double(ring.bufferRamLimitBytes) / (1024.0 * 1024.0)
                let pacing: String = {
                    if ring.memoryPressure == true { return "Memory pressure" }
                    switch ring.remuxPacingState {
                    case "paused_ahead": return "Paused ahead"
                    case "complete": return "Complete"
                    default: return "Filling"
                    }
                }()
                let minutes = (ring.ramBufferedSeconds ?? 0) / 60.0
                row(
                    "RAM Ring",
                    String(format: "%d seg (%.1f min) • %.0f/%.0f MB • %@", ring.bufferedSegments, minutes, usedMB, capMB, pacing)
                )
                row(
                    "Ring I/O",
                    String(
                        format: "Full %d · Empty %d · Drop %d",
                        ring.fullWaits ?? 0,
                        ring.emptyWaits ?? 0,
                        ring.overflowEvictions ?? 0
                    )
                )
            }
            if !model.failingSegmentURIs.isEmpty {
                Divider().overlay(AIOTheme.border)
                VStack(alignment: .leading, spacing: 2) {
                    Text("ErrorLog URIs")
                        .font(.system(size: 9.5, weight: .semibold, design: .monospaced))
                        .foregroundStyle(AIOTheme.danger)
                    ForEach(model.failingSegmentURIs, id: \.self) { uri in
                        Text(uri)
                            .font(.system(size: 9.5, design: .monospaced))
                            .foregroundStyle(AIOTheme.textSecondary)
                            .lineLimit(1)
                            .truncationMode(.middle)
                    }
                }
            }
        }
        .padding(12)
        .frame(width: 356)
        .background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .background(Color.black.opacity(0.72), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(AIOTheme.borderStrong, lineWidth: 1))
        .onAppear { audioMonitor.refreshBatteryForPopover() }
    }

    private func modeBadge(_ mode: String) -> some View {
        let (label, color): (String, Color) = {
            switch mode {
            case "direct": return ("Direct Play", AIOTheme.success)
            case "transcode": return ("VideoToolbox", AIOTheme.warning)
            default: return ("Remux", AIOTheme.accentBright)
            }
        }()
        return Text(label)
            .font(.system(size: 9.5, weight: .bold))
            .foregroundStyle(color)
            .padding(.horizontal, 7)
            .padding(.vertical, 2)
            .background(color.opacity(0.16), in: Capsule())
    }

    private func row(_ label: String, _ value: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(label)
                .font(.system(size: 10, weight: .semibold, design: .monospaced))
                .foregroundStyle(AIOTheme.textTertiary)
                .frame(width: 58, alignment: .leading)
            Text(value)
                .font(.system(size: 10.5, weight: .medium, design: .monospaced))
                .monospacedDigit()
                .foregroundStyle(.white.opacity(0.95))
                .lineLimit(1)
            Spacer(minLength: 0)
        }
    }
}
