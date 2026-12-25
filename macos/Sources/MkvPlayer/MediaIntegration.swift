import AppKit
import AVFoundation
import AVKit
import IOKit.pwr_mgt
import MediaPlayer
import SwiftUI

/// Explicit `IOPMAssertion` guard keeping the display awake strictly while video is actively playing.
final class SleepAssertionController {
    private var assertionID: IOPMAssertionID = 0
    private var isHeld = false

    func setActive(_ active: Bool) {
        if active {
            guard !isHeld else { return }
            var id: IOPMAssertionID = 0
            let reason = "PrismPlayer active video playback" as CFString
            let status = IOPMAssertionCreateWithName(
                kIOPMAssertionTypePreventUserIdleDisplaySleep as CFString,
                IOPMAssertionLevel(kIOPMAssertionLevelOn),
                reason,
                &id
            )
            if status == kIOReturnSuccess {
                assertionID = id
                isHeld = true
            }
        } else {
            release()
        }
    }

    func release() {
        guard isHeld else { return }
        IOPMAssertionRelease(assertionID)
        assertionID = 0
        isHeld = false
    }

    deinit {
        release()
    }
}

/// Wires macOS Media Keys, Control Center, and Lock Screen via MPNowPlayingInfoCenter
/// and MPRemoteCommandCenter.
@MainActor
final class NowPlayingManager {
    private var commandsInstalled = false
    private var currentArtworkURL: String?
    private var currentArtwork: MPMediaItemArtwork?

    var onPlay: (() -> Void)?
    var onPause: (() -> Void)?
    var onToggle: (() -> Void)?
    var onSkipForward: (() -> Void)?
    var onSkipBackward: (() -> Void)?
    var onSeek: ((Double) -> Void)?

    func installCommandsIfNeeded() {
        guard !commandsInstalled else { return }
        commandsInstalled = true
        let center = MPRemoteCommandCenter.shared()

        center.playCommand.isEnabled = true
        center.playCommand.addTarget { [weak self] _ in
            Task { @MainActor in self?.onPlay?() }
            return .success
        }
        center.pauseCommand.isEnabled = true
        center.pauseCommand.addTarget { [weak self] _ in
            Task { @MainActor in self?.onPause?() }
            return .success
        }
        center.togglePlayPauseCommand.isEnabled = true
        center.togglePlayPauseCommand.addTarget { [weak self] _ in
            Task { @MainActor in self?.onToggle?() }
            return .success
        }
        center.skipForwardCommand.isEnabled = true
        center.skipForwardCommand.preferredIntervals = [10]
        center.skipForwardCommand.addTarget { [weak self] _ in
            Task { @MainActor in self?.onSkipForward?() }
            return .success
        }
        center.skipBackwardCommand.isEnabled = true
        center.skipBackwardCommand.preferredIntervals = [10]
        center.skipBackwardCommand.addTarget { [weak self] _ in
            Task { @MainActor in self?.onSkipBackward?() }
            return .success
        }
        center.changePlaybackPositionCommand.isEnabled = true
        center.changePlaybackPositionCommand.addTarget { [weak self] event in
            guard let pos = event as? MPChangePlaybackPositionCommandEvent else { return .commandFailed }
            let target = pos.positionTime
            Task { @MainActor in self?.onSeek?(target) }
            return .success
        }
    }

    func update(title: String, subtitle: String?, artworkURL: String?, elapsed: Double, duration: Double, isPlaying: Bool) {
        installCommandsIfNeeded()
        var info: [String: Any] = [
            MPMediaItemPropertyTitle: title,
            MPNowPlayingInfoPropertyElapsedPlaybackTime: elapsed,
            MPNowPlayingInfoPropertyPlaybackRate: isPlaying ? 1.0 : 0.0,
        ]
        if let subtitle, !subtitle.isEmpty {
            info[MPMediaItemPropertyArtist] = subtitle
        }
        if duration > 0 {
            info[MPMediaItemPropertyPlaybackDuration] = duration
        }
        if let artwork = currentArtwork {
            info[MPMediaItemPropertyArtwork] = artwork
        }
        MPNowPlayingInfoCenter.default().nowPlayingInfo = info

        if let artworkURL, artworkURL != currentArtworkURL, let url = URL(string: artworkURL) {
            currentArtworkURL = artworkURL
            Task {
                if let (data, _) = try? await URLSession.shared.data(from: url),
                   let image = NSImage(data: data) {
                    self.currentArtwork = MPMediaItemArtwork(boundsSize: image.size) { _ in image }
                }
            }
        }
    }

    func clear() {
        currentArtworkURL = nil
        currentArtwork = nil
        MPNowPlayingInfoCenter.default().nowPlayingInfo = nil
    }
}

/// Native macOS AirPlay route picker (AVRoutePickerView).
struct AirPlayPickerView: NSViewRepresentable {
    let player: AVPlayer

    func makeNSView(context: Context) -> AVRoutePickerView {
        let picker = AVRoutePickerView()
        picker.player = player
        picker.isRoutePickerButtonBordered = false
        picker.setRoutePickerButtonColor(.white, for: .normal)
        picker.setRoutePickerButtonColor(.systemPurple, for: .active)
        return picker
    }

    func updateNSView(_ nsView: AVRoutePickerView, context: Context) {
        nsView.player = player
    }
}

/// Manages native macOS Picture-in-Picture (`AVPictureInPictureController`) with KVO readiness tracking.
@MainActor
final class PiPManager: NSObject, ObservableObject, AVPictureInPictureControllerDelegate {
    @Published var isPossible: Bool = false
    @Published var isActive: Bool = false

    private var pipController: AVPictureInPictureController?
    private var possibleObservation: NSKeyValueObservation?
    private weak var attachedLayer: AVPlayerLayer?

    func attach(to playerLayer: AVPlayerLayer?) {
        guard let playerLayer, attachedLayer !== playerLayer else { return }
        guard AVPictureInPictureController.isPictureInPictureSupported() else {
            isPossible = false
            return
        }
        attachedLayer = playerLayer
        possibleObservation?.invalidate()
        pipController = AVPictureInPictureController(playerLayer: playerLayer)
        pipController?.delegate = self
        possibleObservation = pipController?.observe(\.isPictureInPicturePossible, options: [.initial, .new]) { [weak self] ctrl, _ in
            Task { @MainActor in
                self?.isPossible = ctrl.isPictureInPicturePossible
            }
        }
    }

    func toggle() {
        guard let pipController else { return }
        if pipController.isPictureInPictureActive {
            pipController.stopPictureInPicture()
        } else if pipController.isPictureInPicturePossible {
            pipController.startPictureInPicture()
        }
    }

    func detach() {
        if pipController?.isPictureInPictureActive == true {
            pipController?.stopPictureInPicture()
        }
        possibleObservation?.invalidate()
        possibleObservation = nil
        pipController = nil
        attachedLayer = nil
        isPossible = false
        isActive = false
    }

    nonisolated func pictureInPictureControllerDidStartPictureInPicture(_ pictureInPictureController: AVPictureInPictureController) {
        Task { @MainActor in self.isActive = true }
    }

    nonisolated func pictureInPictureControllerDidStopPictureInPicture(_ pictureInPictureController: AVPictureInPictureController) {
        Task { @MainActor in self.isActive = false }
    }
}
