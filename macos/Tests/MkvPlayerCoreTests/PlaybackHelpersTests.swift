import Testing
@testable import MkvPlayerCore

@Suite("PlaybackHelpers")
struct PlaybackHelpersTests {
    @Test func subtitleOffsetMathAndClamping() {
        #expect(abs(PlaybackHelpers.shiftedSubtitleLookupTime(playbackTime: 10.0, offsetMs: 500) - 9.5) < 0.0001)
        #expect(abs(PlaybackHelpers.shiftedSubtitleLookupTime(playbackTime: 10.0, offsetMs: -500) - 10.5) < 0.0001)
        #expect(abs(PlaybackHelpers.shiftedSubtitleLookupTime(playbackTime: 10.0, offsetMs: 0) - 10.0) < 0.0001)
        #expect(PlaybackHelpers.clampSubtitleOffset(ms: 999_999) == 30_000)
        #expect(PlaybackHelpers.clampSubtitleOffset(ms: -999_999) == -30_000)
    }

    @Test func perSeriesTrackPreferenceLookup() {
        let prefs: [String: SeriesTrackPreference] = [
            "tt1234567": SeriesTrackPreference(audioLang: "jpn", subtitleLang: "eng"),
            "tt9999999": SeriesTrackPreference(audioLang: nil, subtitleLang: "off"),
        ]
        // Series episode uses saved Japanese audio + English subs
        #expect(
            PlaybackHelpers.effectiveAudioLanguage(seriesId: "tt1234567", isSeries: true, seriesPrefs: prefs, defaultLang: "eng") == "jpn"
        )
        #expect(
            PlaybackHelpers.effectiveSubtitleLanguage(seriesId: "tt1234567", isSeries: true, seriesPrefs: prefs) == "eng"
        )
        // Movie ignores series prefs even if ID matches
        #expect(
            PlaybackHelpers.effectiveAudioLanguage(seriesId: "tt1234567", isSeries: false, seriesPrefs: prefs, defaultLang: "eng") == "eng"
        )
        #expect(
            PlaybackHelpers.effectiveSubtitleLanguage(seriesId: "tt1234567", isSeries: false, seriesPrefs: prefs) == nil
        )
        // Explicit "off" subtitle preference is respected; missing audio falls back to default
        #expect(
            PlaybackHelpers.effectiveAudioLanguage(seriesId: "tt9999999", isSeries: true, seriesPrefs: prefs, defaultLang: "eng") == "eng"
        )
        #expect(
            PlaybackHelpers.effectiveSubtitleLanguage(seriesId: "tt9999999", isSeries: true, seriesPrefs: prefs) == "off"
        )
    }

    @Test func subtitleLuminanceHDRvsSDR() {
        #expect(PlaybackHelpers.subtitleLuminance(isHDR: false, hdrBrightness: 0.75) == 1.0)
        #expect(PlaybackHelpers.subtitleLuminance(isHDR: true, hdrBrightness: 0.75) == 0.75)
        #expect(PlaybackHelpers.subtitleLuminance(isHDR: true, hdrBrightness: 0.1) == 0.4)
        #expect(PlaybackHelpers.subtitleLuminance(isHDR: true, hdrBrightness: 1.5) == 1.0)
    }

    @Test func presignedURLRedaction() {
        let raw = "Error opening 'https://acct.r2.cloudflarestorage.com/movie.mkv?X-Amz-Signature=deadbeef&Policy=secret': TLS error"
        let clean = PlaybackHelpers.sanitizePresignedURLs(raw)
        #expect(clean.contains("https://acct.r2.cloudflarestorage.com/movie.mkv?[…]"))
        #expect(!clean.contains("deadbeef"))
        #expect(!clean.contains("secret"))
    }

    @Test func edrHeadroomMapping() {
        #expect(PlaybackHelpers.displaySupportsEDR(currentEDR: 1.0, potentialEDR: 1.0) == false)
        #expect(PlaybackHelpers.displaySupportsEDR(currentEDR: 1.0, potentialEDR: 16.0) == true)
        #expect(PlaybackHelpers.displaySupportsEDR(currentEDR: 2.0, potentialEDR: 1.0) == true)
        #expect(PlaybackHelpers.displaySupportsEDR(currentEDR: 1.05, potentialEDR: 1.05) == false)
    }

    @Test func abLoopStateMachine() {
        let s1 = PlaybackHelpers.advanceABLoop(pointA: nil, pointB: nil, currentTime: 12.0)
        #expect(s1.a == 12.0 && s1.b == nil)

        let s2 = PlaybackHelpers.advanceABLoop(pointA: s1.a, pointB: s1.b, currentTime: 25.0)
        #expect(s2.a == 12.0 && s2.b == 25.0)

        let s3 = PlaybackHelpers.advanceABLoop(pointA: s2.a, pointB: s2.b, currentTime: 30.0)
        #expect(s3.a == nil && s3.b == nil)

        // Setting B <= A clears cleanly
        let bad = PlaybackHelpers.advanceABLoop(pointA: 12.0, pointB: nil, currentTime: 12.1)
        #expect(bad.a == nil && bad.b == nil)
    }

    @Test func streamFilenameBadgeParser() {
        let badges = PlaybackHelpers.parseStreamBadges(
            from: "Movie.2026.2160p.WEB-DL.DV.HDR10+.DDP5.1.Atmos.62.4 Mbps.HEVC-GROUP"
        )
        #expect(badges.contains("4K"))
        #expect(badges.contains("DV"))
        #expect(badges.contains("HDR10+"))
        #expect(badges.contains("Atmos"))
        #expect(badges.contains("62.4 Mbps"))
    }
}
