import AppKit
import CoreGraphics
import Foundation

/// Matches macOS display refresh rate to the video's frame rate (e.g. 23.976 / 24 / 25 / 29.97 / 30 / 50 / 60 fps)
/// using CoreGraphics display modes, and automatically restores the original display mode when playback stops.
@MainActor
final class DisplayRefreshRateManager {
    private var activeDisplayID: CGDirectDisplayID?
    private var originalMode: CGDisplayMode?

    /// Parses ffmpeg frame rate strings such as "23.976", "24000/1001", "24", "29.97", "60".
    static func parseFPS(_ raw: String?) -> Double? {
        guard let raw = raw?.trimmingCharacters(in: .whitespacesAndNewlines), !raw.isEmpty else {
            return nil
        }
        if let slash = raw.firstIndex(of: "/") {
            let numStr = String(raw[..<slash])
            let denStr = String(raw[raw.index(after: slash)...])
            if let num = Double(numStr), let den = Double(denStr), den > 0 {
                let fps = num / den
                return (fps >= 15 && fps <= 120) ? fps : nil
            }
            return nil
        }
        if let val = Double(raw), val >= 15, val <= 120 {
            return val
        }
        return nil
    }

    /// Switches the active window's display to the closest integer-multiple refresh rate mode at the same resolution.
    func matchDisplay(toFrameRate fpsString: String?) {
        guard let fps = Self.parseFPS(fpsString) else { return }

        let displayID = currentWindowDisplayID() ?? CGMainDisplayID()
        guard let currentMode = CGDisplayCopyDisplayMode(displayID) else { return }

        // Remember the very first original mode before any switch.
        if originalMode == nil {
            originalMode = currentMode
            activeDisplayID = displayID
        }

        let currentW = currentMode.pixelWidth
        let currentH = currentMode.pixelHeight
        let options: CFDictionary = [kCGDisplayShowDuplicateLowResolutionModes: kCFBooleanTrue] as CFDictionary
        guard let modes = CGDisplayCopyAllDisplayModes(displayID, options) as? [CGDisplayMode] else {
            return
        }

        // Candidate modes must preserve exact pixel dimensions and IO flags.
        let sameRes = modes.filter {
            $0.pixelWidth == currentW &&
            $0.pixelHeight == currentH &&
            $0.refreshRate > 0 &&
            $0.isUsableForDesktopGUI()
        }

        // Find the mode whose refresh rate is closest to 1x, 2x, 3x, 4x, or 5x the video FPS.
        var bestMode: CGDisplayMode?
        var bestScore = Double.greatestFiniteMagnitude
        for mode in sameRes {
            let hz = mode.refreshRate
            for mult in [1.0, 2.0, 3.0, 4.0, 5.0] {
                let target = fps * mult
                let diff = abs(hz - target)
                // Prefer exact / near-exact cadence matches (within 0.3 Hz), favoring lower multiplier (e.g. 24Hz/48Hz/60Hz).
                if diff < 0.35 {
                    let score = diff + (mult * 0.01)
                    if score < bestScore {
                        bestScore = score
                        bestMode = mode
                    }
                }
            }
        }

        guard let targetMode = bestMode,
              abs(targetMode.refreshRate - currentMode.refreshRate) > 0.2 else {
            return
        }

        var config: CGDisplayConfigRef?
        if CGBeginDisplayConfiguration(&config) == .success {
            CGConfigureDisplayWithDisplayMode(config, displayID, targetMode, nil)
            CGCompleteDisplayConfiguration(config, .forAppOnly)
        }
    }

    /// Restores the original macOS display refresh rate if we previously changed it.
    func restoreOriginalMode() {
        guard let displayID = activeDisplayID, let orig = originalMode else { return }
        activeDisplayID = nil
        originalMode = nil
        var config: CGDisplayConfigRef?
        if CGBeginDisplayConfiguration(&config) == .success {
            CGConfigureDisplayWithDisplayMode(config, displayID, orig, nil)
            CGCompleteDisplayConfiguration(config, .forAppOnly)
        }
    }

    private func currentWindowDisplayID() -> CGDirectDisplayID? {
        guard let screen = NSApp.keyWindow?.screen ?? NSScreen.main,
              let num = screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber else {
            return nil
        }
        return CGDirectDisplayID(num.uint32Value)
    }
}
