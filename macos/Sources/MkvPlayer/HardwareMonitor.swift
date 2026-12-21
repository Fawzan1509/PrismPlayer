import AppKit
import Foundation

struct LiveDisplayInfo: Sendable {
    let pixelWidth: Int
    let pixelHeight: Int
    let refreshHz: Int
    let currentEDR: Double
    let potentialEDR: Double
    let isHDRCapable: Bool
    let isNotched: Bool
    let name: String

    var maxRecommendedHeight: Int {
        if pixelHeight >= 1800 || pixelWidth >= 3000 { return 2160 }
        if pixelHeight >= 1400 || pixelWidth >= 2500 { return 1440 }
        return 1080
    }

    /// True when the active display can show EDR/HDR content (potential or current EDR > 1.05).
    var supportsHDR: Bool { isHDRCapable || currentEDR > 1.05 || potentialEDR > 1.05 }

    /// Short gate label used by the strict native filter / hidden-stream count.
    var displayGateLabel: String { supportsHDR ? "HDR/EDR Display" : "SDR Display" }
}

enum HardwareMonitor {
    /// Strict native HDR gate for the active display: SDR displays hide HDR/DV streams.
    @MainActor
    static func displaySupportsHDR(_ info: LiveDisplayInfo) -> Bool {
        info.supportsHDR
    }

    @MainActor
    static func currentDisplayInfo(for window: NSWindow? = nil) -> LiveDisplayInfo {
        let screen = window?.screen ?? NSApp.keyWindow?.screen ?? NSScreen.main ?? NSScreen.screens.first
        guard let screen else {
            return LiveDisplayInfo(
                pixelWidth: 2560,
                pixelHeight: 1600,
                refreshHz: 60,
                currentEDR: 1.0,
                potentialEDR: 1.0,
                isHDRCapable: false,
                isNotched: false,
                name: "Display"
            )
        }
        let scale = screen.backingScaleFactor
        let pw = Int((screen.frame.width * scale).rounded())
        let ph = Int((screen.frame.height * scale).rounded())
        let hz = screen.maximumFramesPerSecond
        let curEDR = Double(screen.maximumExtendedDynamicRangeColorComponentValue)
        let potEDR = Double(screen.maximumPotentialExtendedDynamicRangeColorComponentValue)
        let isNotched = screen.safeAreaInsets.top > 0
        return LiveDisplayInfo(
            pixelWidth: pw,
            pixelHeight: ph,
            refreshHz: hz,
            currentEDR: curEDR,
            potentialEDR: potEDR,
            isHDRCapable: potEDR > 1.05 || curEDR > 1.05,
            isNotched: isNotched,
            name: screen.localizedName
        )
    }
}
