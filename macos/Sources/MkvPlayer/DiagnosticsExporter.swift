import AppKit
import AVFoundation
import Foundation

struct MetricsEventRecord: Sendable {
    let timestamp: String
    let kind: String
    let detail: String
}

/// Subscribes to native macOS 15+ `AVMetrics` async streams (`AVMetricPlayerItemStallEvent`,
/// `AVMetricHLSPlaylistRequestEvent`, `AVMetricHLSMediaSegmentRequestEvent`, `AVMetricPlayerItemSeekEvent`)
/// on a background task, falling back to `AVPlayerItemAccessLog` / `ErrorLog` on older macOS.
@MainActor
final class AVMetricsTracker: ObservableObject {
    @Published var stallCount: Int = 0
    @Published var lastPlaylistLatencyMs: Double?
    @Published var lastSegmentLatencyMs: Double?
    @Published var lastSeekDurationMs: Double?
    @Published var usingNativeAVMetrics: Bool = false
    private(set) var recentEvents: [MetricsEventRecord] = []

    private var metricsTask: Task<Void, Never>?
    private let maxEvents = 24

    func attach(to item: AVPlayerItem) {
        detach()
        if #available(macOS 15.0, *) {
            usingNativeAVMetrics = true
            metricsTask = Task.detached(priority: .utility) { [weak self, weak item] in
                guard let item else { return }
                let stream = item.metrics(
                    forType: AVMetricEvent.self
                )
                var lastSeekStart: Date?
                do {
                    for try await event in stream {
                        if Task.isCancelled { return }
                        let now = Self.formatTime()
                        if event is AVMetricPlayerItemStallEvent {
                            let rec = MetricsEventRecord(timestamp: now, kind: "stall", detail: "Playback stalled")
                            await self?.applyEvent(rec, isStall: true, playlistMs: nil, segmentMs: nil, seekMs: nil)
                        } else if let pl = event as? AVMetricHLSPlaylistRequestEvent {
                            let ms = pl.mediaResourceRequestEvent.flatMap { Self.durationMs($0) }
                            let d = ms.map { String(format: "%.0f ms", $0) } ?? "ok"
                            let rec = MetricsEventRecord(timestamp: now, kind: "hls_playlist", detail: d)
                            await self?.applyEvent(rec, isStall: false, playlistMs: ms, segmentMs: nil, seekMs: nil)
                        } else if let seg = event as? AVMetricHLSMediaSegmentRequestEvent {
                            let ms = seg.mediaResourceRequestEvent.flatMap { Self.durationMs($0) }
                            let d = ms.map { String(format: "%.0f ms", $0) } ?? "ok"
                            let rec = MetricsEventRecord(timestamp: now, kind: "hls_segment", detail: d)
                            await self?.applyEvent(rec, isStall: false, playlistMs: nil, segmentMs: ms, seekMs: nil)
                        } else if let seekDone = event as? AVMetricPlayerItemSeekDidCompleteEvent {
                            let ms = lastSeekStart.map { max(0, seekDone.date.timeIntervalSince($0) * 1000.0) }
                            lastSeekStart = nil
                            let inBuf = seekDone.didSeekInBuffer ? "in-buffer" : "remote"
                            let detail = ms.map { String(format: "%.0f ms (%@)", $0, inBuf) } ?? inBuf
                            let rec = MetricsEventRecord(timestamp: now, kind: "seek", detail: detail)
                            await self?.applyEvent(rec, isStall: false, playlistMs: nil, segmentMs: nil, seekMs: ms)
                        } else if let seek = event as? AVMetricPlayerItemSeekEvent {
                            lastSeekStart = seek.date
                            let rec = MetricsEventRecord(timestamp: now, kind: "seek_start", detail: "Seek started")
                            await self?.applyEvent(rec, isStall: false, playlistMs: nil, segmentMs: nil, seekMs: nil)
                        }
                    }
                } catch {
                    // Metric stream ended or cancelled cleanly.
                }
            }
        } else {
            usingNativeAVMetrics = false
        }
    }

    private func applyEvent(
        _ entry: MetricsEventRecord,
        isStall: Bool,
        playlistMs: Double?,
        segmentMs: Double?,
        seekMs: Double?
    ) {
        if isStall { stallCount += 1 }
        if let playlistMs { lastPlaylistLatencyMs = playlistMs }
        if let segmentMs { lastSegmentLatencyMs = segmentMs }
        if let seekMs { lastSeekDurationMs = seekMs }
        record(entry)
    }

    func detach() {
        metricsTask?.cancel()
        metricsTask = nil
    }

    func reset() {
        detach()
        stallCount = 0
        lastPlaylistLatencyMs = nil
        lastSegmentLatencyMs = nil
        lastSeekDurationMs = nil
        recentEvents.removeAll()
    }

    private func record(_ entry: MetricsEventRecord) {
        if recentEvents.count >= maxEvents {
            recentEvents.removeFirst()
        }
        recentEvents.append(entry)
    }

    @available(macOS 15.0, *)
    private nonisolated static func durationMs(_ req: AVMetricMediaResourceRequestEvent) -> Double? {
        max(0, req.responseEndTime.timeIntervalSince(req.requestStartTime) * 1000.0)
    }

    private nonisolated static func formatTime() -> String {
        let f = ISO8601DateFormatter()
        return f.string(from: Date())
    }
}

enum DiagnosticsExporter {
    @MainActor
    static func buildAndCopy(
        proxy: ProxyClient,
        player: AVPlayer,
        metrics: AVMetricsTracker,
        reconnectReason: String? = nil
    ) async -> Bool {
        let backend = await proxy.fetchDiagnostics()
        let report = buildReportText(
            backend: backend,
            player: player,
            metrics: metrics,
            reconnectReason: reconnectReason
        )
        let redacted = redactSecrets(report)
        NSPasteboard.general.clearContents()
        return NSPasteboard.general.setString(redacted, forType: .string)
    }

    @MainActor
    static func saveRedactedReport(
        proxy: ProxyClient,
        player: AVPlayer,
        metrics: AVMetricsTracker,
        reconnectReason: String? = nil
    ) async -> URL? {
        let backend = await proxy.fetchDiagnostics()
        let report = buildReportText(
            backend: backend,
            player: player,
            metrics: metrics,
            reconnectReason: reconnectReason
        )
        let redacted = redactSecrets(report)

        let panel = NSSavePanel()
        panel.nameFieldStringValue = "prismplayer-diagnostics.txt"
        panel.canCreateDirectories = true
        panel.allowedContentTypes = [.plainText]
        guard panel.runModal() == .OK, let url = panel.url else {
            return nil
        }
        do {
            try redacted.data(using: .utf8)?.write(to: url, options: .atomic)
            return url
        } catch {
            return nil
        }
    }

    @MainActor
    private static func buildReportText(
        backend: BackendDiagnosticsResponse?,
        player: AVPlayer,
        metrics: AVMetricsTracker,
        reconnectReason: String? = nil
    ) -> String {
        var lines: [String] = []
        let osVer = ProcessInfo.processInfo.operatingSystemVersionString
        let appVer = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "dev"
        lines.append("=== PrismPlayer Diagnostics ===")
        lines.append("macOS: \(osVer)")
        lines.append("App Version: \(appVer)")
        if let b = backend {
            lines.append("Backend: v\(b.version) (\(b.os)/\(b.arch))")
            if let hp = b.hardwareProfile, !hp.isEmpty {
                lines.append("Hardware Profile: \(hp)")
            }
            lines.append("ffmpeg: \(b.ffmpegVersion ?? "unknown")")
            lines.append("dovi_rpu_bsf: \(b.doviRpuAvailable)  |  dovi_tool: \(b.doviToolAvailable)")
            lines.append("Active Sessions: \(b.activeSessions)")
            lines.append("Playback Mode: \(b.playbackMode ?? "none")")
            lines.append("Dynamic Range: \(b.dynamicRange ?? "n/a")  |  DV Profile: \(b.dvProfile.map(String.init) ?? "n/a")")
            if let cmd = b.lastFfmpegCommand {
                lines.append("Last ffmpeg cmd: \(cmd)")
            }
            if let r = b.ringStats {
                let mb = Double(r.totalBytes) / (1024.0 * 1024.0)
                lines.append(String(format: "Ring Buffer: %d segs | %.1f MB | req=%d committed=%d | full_waits=%d empty_waits=%d overflow_evictions=%d | pauses=%d evicted=%d | endlist=%@",
                                    r.bufferedSegments, mb, r.highestRequestedSeg, r.highestCommittedSeg ?? 0,
                                    r.fullWaits ?? 0, r.emptyWaits ?? 0, r.overflowEvictions ?? 0,
                                    r.pacingPauses, r.evictedSegments, r.endlistReceived ? "true" : "false"))
            }
            lines.append("TorrServer: state=\(b.torrserverState) running=\(b.torrserverRunning) port=\(b.torrserverPort.map(String.init) ?? "none") source=\(b.torrserverBinarySource ?? "none")")
            if let spd = b.p2pSpeed {
                lines.append("P2P: \(spd) | \(b.p2pSeeders ?? 0)S/\(b.p2pPeers ?? 0)P | preload=\(Int((b.p2pPreloadPercent ?? 0).rounded()))% | health=\(b.p2pHealth ?? "n/a")")
            }
            if let errs = b.recentErrors, !errs.isEmpty {
                lines.append("Recent Backend Errors (\(errs.count)):")
                for e in errs {
                    lines.append("  \(e)")
                }
            }
        } else {
            lines.append("Backend: unreachable")
        }

        // AVPlayer AccessLog & ErrorLog summary
        if let item = player.currentItem {
            if let ev = item.accessLog()?.events.last {
                let mbps = ev.observedBitrate / 1_000_000.0
                lines.append(String(format: "AVPlayer AccessLog: bitrate=%.2f Mbps stalls=%d dropped=%d indicated=%.2f Mbps",
                                    mbps, ev.numberOfStalls, ev.numberOfDroppedVideoFrames, ev.indicatedBitrate / 1_000_000.0))
            }
            if let errEvents = item.errorLog()?.events, !errEvents.isEmpty {
                lines.append("AVPlayer ErrorLog (last \(min(5, errEvents.count))):")
                for e in errEvents.suffix(5) {
                    lines.append("  [\(e.errorStatusCode)] \(e.errorDomain): \(e.errorComment ?? "")")
                }
            }
        }

        lines.append("Last reconnect reason: \(reconnectReason ?? "none")")
        lines.append("AVMetrics (native=\(metrics.usingNativeAVMetrics)): stalls=\(metrics.stallCount) pl_ms=\(metrics.lastPlaylistLatencyMs.map { String(format: "%.0f", $0) } ?? "n/a") seg_ms=\(metrics.lastSegmentLatencyMs.map { String(format: "%.0f", $0) } ?? "n/a")")
        for ev in metrics.recentEvents.suffix(10) {
            lines.append("  \(ev.timestamp) [\(ev.kind)] \(ev.detail)")
        }
        return lines.joined(separator: "\n")
    }

    static func redactSecrets(_ input: String) -> String {
        var out = input
        // Redact internal HLS ring PUT token paths
        if let regex = try? NSRegularExpression(pattern: "/internal/hls/[^/\\s]+/g/[0-9]+/[^/\\s]+/") {
            let range = NSRange(out.startIndex..<out.endIndex, in: out)
            out = regex.stringByReplacingMatches(in: out, range: range, withTemplate: "/internal/hls/[SID]/g/[GEN]/[REDACTED]/")
        }
        // Redact Authorization headers
        if let authRegex = try? NSRegularExpression(pattern: "(?i)(authorization\\s*:\\s*)(bearer\\s+|basic\\s+)?[^\\r\\n,;]+") {
            let range = NSRange(out.startIndex..<out.endIndex, in: out)
            out = authRegex.stringByReplacingMatches(in: out, range: range, withTemplate: "$1[REDACTED]")
        }
        // Redact sensitive query/kv params
        if let kvRegex = try? NSRegularExpression(pattern: "(?i)\\b(api_key|apikey|token|access_token|refresh_token|client_secret|auth|cookie|sig|signature|password|pass|hdnea|x-amz-signature)=([^&\\s\"',;)]+)") {
            let range = NSRange(out.startIndex..<out.endIndex, in: out)
            out = kvRegex.stringByReplacingMatches(in: out, range: range, withTemplate: "$1=[REDACTED]")
        }
        // Strip remaining presigned URL query parameters
        if let urlRegex = try? NSRegularExpression(pattern: "https?://[^\\s'\"\\)\\]>]+\\?[^\\s'\"\\)\\]>]+") {
            let range = NSRange(out.startIndex..<out.endIndex, in: out)
            for match in urlRegex.matches(in: out, range: range).reversed() {
                guard let swiftRange = Range(match.range, in: out) else { continue }
                let token = String(out[swiftRange])
                if let qIdx = token.firstIndex(of: "?") {
                    out.replaceSubrange(swiftRange, with: String(token[..<qIdx]) + "?[…]")
                }
            }
        }
        return out
    }
}
