import Foundation

/// Per-series remembered audio and subtitle language preferences.
public struct SeriesTrackPreference: Codable, Equatable, Sendable {
    public var audioLang: String?
    public var subtitleLang: String?

    public init(audioLang: String? = nil, subtitleLang: String? = nil) {
        self.audioLang = audioLang
        self.subtitleLang = subtitleLang
    }

    enum CodingKeys: String, CodingKey {
        case audioLang = "audio_lang"
        case subtitleLang = "subtitle_lang"
    }
}

/// Pure, unit-testable playback helpers shared between `MkvPlayer` and `MkvPlayerCoreTests`.
public enum PlaybackHelpers {
    public static let minSubtitleOffsetMs: Double = -30_000
    public static let maxSubtitleOffsetMs: Double = 30_000

    /// Returns the preferred audio language for the current item, checking per-series memory first
    /// for series episodes without overriding movie defaults.
    public static func effectiveAudioLanguage(
        seriesId: String?,
        isSeries: Bool,
        seriesPrefs: [String: SeriesTrackPreference],
        defaultLang: String
    ) -> String {
        if isSeries,
           let sid = seriesId?.trimmingCharacters(in: .whitespacesAndNewlines),
           !sid.isEmpty,
           let saved = seriesPrefs[sid]?.audioLang?.trimmingCharacters(in: .whitespacesAndNewlines),
           !saved.isEmpty {
            return saved
        }
        return defaultLang
    }

    /// Returns the remembered subtitle language (or `"off"`) for a series episode, if any.
    public static func effectiveSubtitleLanguage(
        seriesId: String?,
        isSeries: Bool,
        seriesPrefs: [String: SeriesTrackPreference]
    ) -> String? {
        guard isSeries,
              let sid = seriesId?.trimmingCharacters(in: .whitespacesAndNewlines),
              !sid.isEmpty,
              let saved = seriesPrefs[sid]?.subtitleLang?.trimmingCharacters(in: .whitespacesAndNewlines),
              !saved.isEmpty else {
            return nil
        }
        return saved
    }

    /// Clamps a live subtitle sync offset in milliseconds to `[-30s, +30s]`.
    public static func clampSubtitleOffset(ms: Double) -> Double {
        min(max(ms, minSubtitleOffsetMs), maxSubtitleOffsetMs)
    }

    /// Computes the cue lookup timestamp given playback time and subtitle offset (ms).
    /// Positive offsets delay subtitles, so they subtract from the lookup time.
    public static func shiftedSubtitleLookupTime(playbackTime: Double, offsetMs: Double) -> Double {
        playbackTime - (clampSubtitleOffset(ms: offsetMs) / 1000.0)
    }

    /// Computes subtitle foreground luminance (`0.4...1.0`): dimmed light gray in HDR/DV so
    /// pure `#FFFFFF` doesn't sear Mini-LED/OLED HDR displays, full white in SDR.
    public static func subtitleLuminance(isHDR: Bool, hdrBrightness: Double) -> Double {
        guard isHDR else { return 1.0 }
        return min(max(hdrBrightness, 0.4), 1.0)
    }

    /// Strips query strings from any `http://` or `https://` URLs so presigned R2/S3 tokens
    /// are never leaked into error banners or diagnostic bundles.
    public static func sanitizePresignedURLs(_ raw: String) -> String {
        guard let regex = try? NSRegularExpression(pattern: #"https?://[^\s'"\)\]>]+\?[^\s'"\)\]>]+"#) else {
            return raw
        }
        let range = NSRange(raw.startIndex..., in: raw)
        var result = raw
        for match in regex.matches(in: raw, range: range).reversed() {
            guard let swiftRange = Range(match.range, in: result) else { continue }
            let token = String(result[swiftRange])
            if let qIdx = token.firstIndex(of: "?") {
                result.replaceSubrange(swiftRange, with: String(token[..<qIdx]) + "?[…]")
            }
        }
        return result
    }

    /// True when a display's current or potential EDR headroom supports true HDR/Dolby Vision output.
    public static func displaySupportsEDR(currentEDR: Double, potentialEDR: Double) -> Bool {
        currentEDR > 1.05 || potentialEDR > 1.05
    }

    /// Lightweight A-B loop state transition helper (`none -> A -> A+B -> cleared`).
    public static func advanceABLoop(
        pointA: Double?,
        pointB: Double?,
        currentTime: Double
    ) -> (a: Double?, b: Double?, label: String) {
        let t = max(0, currentTime)
        if pointA == nil {
            return (t, nil, "Loop A set")
        } else if pointB == nil, let a = pointA {
            if t > a + 0.5 {
                return (a, t, "Loop A–B active")
            } else {
                return (nil, nil, "Loop cleared")
            }
        } else {
            return (nil, nil, "Loop cleared")
        }
    }

    /// Extracts concise, scannable badge pills from a messy release/torrent title.
    public static func parseStreamBadges(from title: String) -> [String] {
        let lc = title.lowercased()
        var badges: [String] = []
        if lc.contains("2160p") || lc.contains("4k") || lc.contains("uhd") {
            badges.append("4K")
        } else if lc.contains("1080p") {
            badges.append("1080p")
        } else if lc.contains("720p") {
            badges.append("720p")
        }
        if lc.contains("dovi") || lc.contains("dolby vision") || lc.contains(".dv.") || lc.contains(" dv ") {
            badges.append("DV")
        }
        if lc.contains("hdr10+") || lc.contains("hdr10plus") {
            badges.append("HDR10+")
        } else if lc.contains("hdr10") || lc.contains("hdr") {
            badges.append("HDR10")
        }
        if lc.contains("atmos") || lc.contains("joc") {
            badges.append("Atmos")
        } else if lc.contains("truehd") {
            badges.append("TrueHD")
        } else if lc.contains("eac3") || lc.contains("dd+") || lc.contains("ddp") {
            badges.append("DD+")
        }
        if let mbpsRange = title.range(of: #"\b\d+(?:\.\d+)?\s*Mbps\b"#, options: [.regularExpression, .caseInsensitive]) {
            badges.append(String(title[mbpsRange]).replacingOccurrences(of: "mbps", with: "Mbps", options: .caseInsensitive))
        }
        return badges
    }
}
