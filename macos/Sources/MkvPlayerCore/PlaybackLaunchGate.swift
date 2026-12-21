import Foundation

/// Monotonic generation gate for playback launches.
/// Every `startStream` / Continue Watching launch takes a new generation.
/// `stop()`, `dismissPlayer()`, view disappearance, or a newer launch invalidates
/// older generations so stale async work can never attach audio or play.
public struct PlaybackLaunchGate: Sendable, Equatable {
    public private(set) var currentGeneration: Int

    public init(initialGeneration: Int = 0) {
        self.currentGeneration = initialGeneration
    }

    /// Starts a new launch generation and returns it.
    @discardableResult
    public mutating func beginLaunch() -> Int {
        currentGeneration += 1
        return currentGeneration
    }

    /// Invalidates every in-flight launch (stop / dismiss / disappear).
    public mutating func invalidate() {
        currentGeneration += 1
    }

    /// True only when the launch is still the newest one, the task is not cancelled,
    /// and the player surface (overlay or mini player) is still active.
    public func isCurrent(
        generation: Int,
        cancelled: Bool = false,
        overlayActive: Bool = true
    ) -> Bool {
        !cancelled && generation == currentGeneration && overlayActive
    }

    /// True when stale work must tear down its `AVPlayerItem` / proxy session.
    public func requiresTeardown(
        generation: Int,
        cancelled: Bool = false,
        overlayActive: Bool = true
    ) -> Bool {
        !isCurrent(generation: generation, cancelled: cancelled, overlayActive: overlayActive)
    }
}
