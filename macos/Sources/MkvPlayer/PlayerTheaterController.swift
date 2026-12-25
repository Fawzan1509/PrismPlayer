import AppKit
import IOKit.ps
import SwiftUI

/// Strictly isolated HUD, cursor, window-chrome, fullscreen, and theater-mode state model.
/// Kept separate from `PlayerViewRepresentable` so 2.5s auto-hide fades, mouse-tracking wakes,
/// and 30s whisper clock updates NEVER re-render `AVPlayerView` / `AVPlayerLayer`.
@MainActor
final class PlayerHUDVisibilityModel: ObservableObject {
    @Published private(set) var isHUDVisible: Bool = true
    @Published private(set) var isFullscreen: Bool = false
    @Published private(set) var isBorderlessFullscreen: Bool = false
    @Published var isHoveringHUD: Bool = false {
        didSet {
            guard isHoveringHUD != oldValue else { return }
            if isHoveringHUD {
                cancelHideTimer()
                showHUDImmediately()
            } else {
                scheduleHideTimerIfNeeded()
            }
        }
    }
    @Published var isBoosted2x: Bool = false
    @Published private(set) var infoWhisper: String = ""

    /// Callback supplied by `PlayerViewModel` so the 30s whisper timer reads live remaining time & rate
    /// without subscribing the HUD model to 4 Hz clock ticks.
    var playbackSnapshotProvider: (() -> (remainingSeconds: Double, rate: Float))?

    private weak var window: NSWindow?
    private var isActive: Bool = false
    private var isPlaying: Bool = false
    private var isScrubbing: Bool = false
    private var hasOpenOverlay: Bool = false
    private var savedFrame: NSRect?
    private var savedStyleMask: NSWindow.StyleMask?
    private var savedBackgroundColor: NSColor?
    private var savedTitlebarTransparent: Bool?

    private var hideTimer: Timer?
    private var whisperTimer: Timer?
    private var windowObservers: [NSObjectProtocol] = []

    private let inactivityDelay: TimeInterval = 2.5
    private let whisperFormatter: DateFormatter = {
        let df = DateFormatter()
        df.locale = .autoupdatingCurrent
        df.timeStyle = .short
        df.dateStyle = .none
        return df
    }()

    func attach(window: NSWindow?) {
        guard let window else { return }
        if self.window === window {
            configureTheaterWindow(window)
            return
        }
        detachObservers()
        self.window = window
        isActive = true
        savedBackgroundColor = window.backgroundColor
        savedTitlebarTransparent = window.titlebarAppearsTransparent
        configureTheaterWindow(window)
        isFullscreen = isBorderlessFullscreen || window.styleMask.contains(.fullScreen)
        applyTrafficLightsVisibility(visible: !isFullscreen && isHUDVisible)
        installObservers(for: window)
        refreshInfoWhisper()
        startWhisperTimerIfNeeded()
        scheduleHideTimerIfNeeded()
    }

    private func configureTheaterWindow(_ window: NSWindow) {
        if window.backgroundColor != .black {
            window.backgroundColor = .black
        }
        if !window.titlebarAppearsTransparent {
            window.titlebarAppearsTransparent = true
        }
        if !window.styleMask.contains(.fullSizeContentView) {
            window.styleMask.insert(.fullSizeContentView)
        }
    }

    func setPlaying(_ playing: Bool) {
        guard playing != isPlaying else { return }
        isPlaying = playing
        if playing {
            scheduleHideTimerIfNeeded()
        } else {
            cancelHideTimer()
            showHUDImmediately()
        }
    }

    func setScrubbing(_ scrubbing: Bool) {
        guard scrubbing != isScrubbing else { return }
        isScrubbing = scrubbing
        if scrubbing {
            cancelHideTimer()
            showHUDImmediately()
        } else {
            scheduleHideTimerIfNeeded()
        }
    }

    func setOverlayOpen(_ open: Bool) {
        guard open != hasOpenOverlay else { return }
        hasOpenOverlay = open
        if open {
            cancelHideTimer()
            showHUDImmediately()
        } else {
            scheduleHideTimerIfNeeded()
        }
    }

    func wakeHUD() {
        guard isActive else { return }
        showHUDImmediately()
        if isFullscreen {
            refreshInfoWhisper()
            startWhisperTimerIfNeeded()
        }
        scheduleHideTimerIfNeeded()
    }

    /// Used when user clicks empty video while paused to hide/show controls cleanly.
    func toggleHUDManually() {
        if isHUDVisible {
            hideHUDNow(hideCursor: false)
        } else {
            wakeHUD()
        }
    }

    func toggleFullscreen(style: String) {
        guard let window = window ?? NSApp.keyWindow else { return }
        if self.window !== window {
            attach(window: window)
        }
        if isBorderlessFullscreen {
            exitBorderlessFullscreen(window: window)
            return
        }
        if window.styleMask.contains(.fullScreen) {
            window.toggleFullScreen(nil)
            return
        }
        if style == FullscreenStyle.borderless.rawValue {
            enterBorderlessFullscreen(window: window)
        } else {
            window.toggleFullScreen(nil)
        }
    }

    @discardableResult
    func exitFullscreenIfActive() -> Bool {
        if isBorderlessFullscreen, let window = window ?? NSApp.keyWindow {
            exitBorderlessFullscreen(window: window)
            return true
        }
        if let window = window ?? NSApp.keyWindow, window.styleMask.contains(.fullScreen) {
            window.toggleFullScreen(nil)
            return true
        }
        return false
    }

    func teardown() {
        isActive = false
        cancelHideTimer()
        stopWhisperTimer()
        isBoosted2x = false
        isHoveringHUD = false
        isScrubbing = false
        hasOpenOverlay = false
        ensureCursorVisible()
        if let window {
            if isBorderlessFullscreen {
                exitBorderlessFullscreen(window: window)
            }
            applyTrafficLightsVisibility(visible: !window.styleMask.contains(.fullScreen))
            if let bg = savedBackgroundColor {
                window.backgroundColor = bg
            }
            if let transparent = savedTitlebarTransparent {
                window.titlebarAppearsTransparent = transparent
            }
        }
        detachObservers()
        isHUDVisible = true
        window = nil
    }

    // MARK: - Borderless Fullscreen

    private func enterBorderlessFullscreen(window: NSWindow) {
        guard !isBorderlessFullscreen else { return }
        guard let screen = window.screen ?? NSScreen.main ?? NSScreen.screens.first else {
            window.toggleFullScreen(nil)
            return
        }
        savedFrame = window.frame
        savedStyleMask = window.styleMask
        isBorderlessFullscreen = true
        isFullscreen = true

        window.styleMask = [.borderless, .fullSizeContentView]
        window.backgroundColor = .black
        window.setFrame(screen.frame, display: true)
        window.makeKeyAndOrderFront(nil)
        NSApp.presentationOptions = [.autoHideDock, .autoHideMenuBar]

        applyTrafficLightsVisibility(visible: false)
        refreshInfoWhisper()
        startWhisperTimerIfNeeded()
        scheduleHideTimerIfNeeded()
    }

    private func exitBorderlessFullscreen(window: NSWindow) {
        guard isBorderlessFullscreen else { return }
        isBorderlessFullscreen = false
        isFullscreen = window.styleMask.contains(.fullScreen)
        NSApp.presentationOptions = []

        if let mask = savedStyleMask {
            window.styleMask = mask
        } else {
            window.styleMask = [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView]
        }
        window.titlebarAppearsTransparent = true
        window.backgroundColor = .black
        if let frame = savedFrame {
            window.setFrame(frame, display: true)
        }
        window.makeKeyAndOrderFront(nil)
        savedFrame = nil
        savedStyleMask = nil

        ensureCursorVisible()
        stopWhisperTimer()
        showHUDImmediately()
        applyTrafficLightsVisibility(visible: true)
        scheduleHideTimerIfNeeded()
    }

    // MARK: - Timers & Cursor Safety

    private func showHUDImmediately() {
        if !isHUDVisible {
            withAnimation(.easeOut(duration: 0.16)) {
                isHUDVisible = true
            }
        }
        if !isFullscreen {
            applyTrafficLightsVisibility(visible: true)
        }
        ensureCursorVisible()
    }

    private func hideHUDNow(hideCursor: Bool) {
        if isHUDVisible {
            withAnimation(.easeOut(duration: 0.16)) {
                isHUDVisible = false
            }
        }
        applyTrafficLightsVisibility(visible: false)
        stopWhisperTimer()
        if hideCursor, let window, window.isKeyWindow, window.isMainWindow {
            NSCursor.setHiddenUntilMouseMoves(true)
        }
    }

    private func scheduleHideTimerIfNeeded() {
        cancelHideTimer()
        guard isActive,
              isPlaying,
              !isHoveringHUD,
              !isScrubbing,
              !hasOpenOverlay,
              !isBoosted2x else {
            return
        }
        hideTimer = Timer.scheduledTimer(withTimeInterval: inactivityDelay, repeats: false) { [weak self] _ in
            Task { @MainActor [weak self] in
                guard let self else { return }
                guard self.isActive,
                      self.isPlaying,
                      !self.isHoveringHUD,
                      !self.isScrubbing,
                      !self.hasOpenOverlay,
                      !self.isBoosted2x else {
                    return
                }
                self.hideHUDNow(hideCursor: true)
            }
        }
    }

    private func cancelHideTimer() {
        hideTimer?.invalidate()
        hideTimer = nil
    }

    private func ensureCursorVisible() {
        NSCursor.setHiddenUntilMouseMoves(false)
    }

    private func applyTrafficLightsVisibility(visible: Bool) {
        guard let window else { return }
        let target: CGFloat = visible ? 1.0 : 0.0
        for type: NSWindow.ButtonType in [.closeButton, .miniaturizeButton, .zoomButton] {
            guard let btn = window.standardWindowButton(type) else { continue }
            if abs(btn.alphaValue - target) > 0.01 {
                NSAnimationContext.runAnimationGroup { ctx in
                    ctx.duration = 0.16
                    btn.animator().alphaValue = target
                }
            }
        }
    }

    // MARK: - Fullscreen Info Whisper (Clock, Movie Finish Time, Battery)

    private func startWhisperTimerIfNeeded() {
        guard isFullscreen, isHUDVisible, whisperTimer == nil else { return }
        whisperTimer = Timer.scheduledTimer(withTimeInterval: 30.0, repeats: true) { [weak self] _ in
            Task { @MainActor [weak self] in
                guard let self, self.isFullscreen, self.isHUDVisible else {
                    self?.stopWhisperTimer()
                    return
                }
                self.refreshInfoWhisper()
            }
        }
    }

    private func stopWhisperTimer() {
        whisperTimer?.invalidate()
        whisperTimer = nil
    }

    func refreshInfoWhisper() {
        let now = Date()
        var parts: [String] = [whisperFormatter.string(from: now)]

        if let snap = playbackSnapshotProvider?(),
           snap.remainingSeconds.isFinite,
           snap.remainingSeconds > 10 {
            let effRate = max(0.5, Double(snap.rate > 0 ? snap.rate : 1.0))
            let finish = now.addingTimeInterval(snap.remainingSeconds / effRate)
            parts.append("Ends \(whisperFormatter.string(from: finish))")
        }

        if let battery = Self.readMacBookBatteryStatus() {
            parts.append(battery)
        }
        infoWhisper = parts.joined(separator: "  •  ")
    }

    private static func readMacBookBatteryStatus() -> String? {
        guard let info = IOPSCopyPowerSourcesInfo()?.takeRetainedValue(),
              let list = IOPSCopyPowerSourcesList(info)?.takeRetainedValue() as? [CFTypeRef],
              !list.isEmpty else {
            return nil
        }
        for ps in list {
            guard let desc = IOPSGetPowerSourceDescription(info, ps)?.takeUnretainedValue() as? [String: Any] else {
                continue
            }
            guard let type = desc[kIOPSTypeKey] as? String, type == kIOPSInternalBatteryType else {
                continue
            }
            guard let cur = desc[kIOPSCurrentCapacityKey] as? Int,
                  let maxCap = desc[kIOPSMaxCapacityKey] as? Int,
                  maxCap > 0 else {
                continue
            }
            let pct = Int(((Double(cur) / Double(maxCap)) * 100.0).rounded())
            let charging = (desc[kIOPSIsChargingKey] as? Bool) == true
                || (desc[kIOPSPowerSourceStateKey] as? String) == kIOPSACPowerValue
            return charging ? "⚡ \(pct)%" : "\(pct)%"
        }
        return nil
    }

    // MARK: - Window Notifications

    private var onDisplayChanged: ((NSWindow?) -> Void)?

    func setDisplayChangeHandler(_ handler: @escaping (NSWindow?) -> Void) {
        onDisplayChanged = handler
        handler(window)
    }

    private func installObservers(for window: NSWindow) {
        let nc = NotificationCenter.default
        windowObservers.append(
            nc.addObserver(forName: NSWindow.didChangeScreenNotification, object: window, queue: .main) { [weak self, weak window] _ in
                Task { @MainActor [weak self, weak window] in
                    self?.onDisplayChanged?(window)
                }
            }
        )
        windowObservers.append(
            nc.addObserver(forName: NSApplication.didChangeScreenParametersNotification, object: nil, queue: .main) { [weak self] _ in
                Task { @MainActor [weak self] in
                    self?.onDisplayChanged?(self?.window)
                }
            }
        )
        windowObservers.append(
            nc.addObserver(forName: NSWindow.didEnterFullScreenNotification, object: window, queue: .main) { [weak self] _ in
                Task { @MainActor [weak self] in
                    guard let self else { return }
                    self.isFullscreen = true
                    self.applyTrafficLightsVisibility(visible: false)
                    self.refreshInfoWhisper()
                    self.startWhisperTimerIfNeeded()
                    self.scheduleHideTimerIfNeeded()
                }
            }
        )
        windowObservers.append(
            nc.addObserver(forName: NSWindow.didExitFullScreenNotification, object: window, queue: .main) { [weak self] _ in
                Task { @MainActor [weak self] in
                    guard let self else { return }
                    self.isFullscreen = false
                    self.stopWhisperTimer()
                    self.ensureCursorVisible()
                    self.showHUDImmediately()
                    self.applyTrafficLightsVisibility(visible: true)
                    self.scheduleHideTimerIfNeeded()
                }
            }
        )
        windowObservers.append(
            nc.addObserver(forName: NSWindow.didResignKeyNotification, object: window, queue: .main) { [weak self] _ in
                Task { @MainActor [weak self] in
                    guard let self else { return }
                    self.cancelHideTimer()
                    self.ensureCursorVisible()
                    self.showHUDImmediately()
                }
            }
        )
    }

    private func detachObservers() {
        let nc = NotificationCenter.default
        for tok in windowObservers {
            nc.removeObserver(tok)
        }
        windowObservers.removeAll()
    }

    deinit {
        hideTimer?.invalidate()
        whisperTimer?.invalidate()
        let nc = NotificationCenter.default
        for tok in windowObservers {
            nc.removeObserver(tok)
        }
    }
}

/// Attaches the hosting `NSWindow` cleanly to `PlayerHUDVisibilityModel` and applies true-black
/// cinema chrome without touching `AVPlayerView`.
struct PlayerWindowConfigurator: NSViewRepresentable {
    let hudModel: PlayerHUDVisibilityModel

    func makeNSView(context: Context) -> WindowAttachView {
        let v = WindowAttachView()
        v.onWindow = { [weak hudModel] win in
            Task { @MainActor in
                hudModel?.attach(window: win)
            }
        }
        return v
    }

    func updateNSView(_ nsView: WindowAttachView, context: Context) {
        if let win = nsView.window {
            Task { @MainActor in
                hudModel.attach(window: win)
            }
        }
    }

    final class WindowAttachView: NSView {
        var onWindow: ((NSWindow?) -> Void)?

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            onWindow?(window)
        }
    }
}

/// Transparent AppKit interaction & mouse-tracking overlay placed above `AVPlayerView` and below
/// HUD chrome. Completely isolated from `AVPlayerLayer` so tracking, click disambiguation,
/// hold-to-2× speed, and trackpad pinch-to-zoom never invalidate video rendering.
struct PlayerInteractionOverlay: NSViewRepresentable {
    let hudModel: PlayerHUDVisibilityModel
    let isPlaying: () -> Bool
    let onSingleClick: () -> Void
    let onDoubleClick: () -> Void
    let onPinchZoom: (VideoAspectMode) -> Void
    let onBeginBoost2x: () -> Void
    let onEndBoost2x: () -> Void

    func makeNSView(context: Context) -> InteractionNSView {
        let v = InteractionNSView()
        v.hudModel = hudModel
        v.isPlayingProvider = isPlaying
        v.onSingleClick = onSingleClick
        v.onDoubleClick = onDoubleClick
        v.onPinchZoom = onPinchZoom
        v.onBeginBoost2x = onBeginBoost2x
        v.onEndBoost2x = onEndBoost2x
        return v
    }

    func updateNSView(_ nsView: InteractionNSView, context: Context) {
        nsView.hudModel = hudModel
        nsView.isPlayingProvider = isPlaying
        nsView.onSingleClick = onSingleClick
        nsView.onDoubleClick = onDoubleClick
        nsView.onPinchZoom = onPinchZoom
        nsView.onBeginBoost2x = onBeginBoost2x
        nsView.onEndBoost2x = onEndBoost2x
    }

    final class InteractionNSView: NSView {
        weak var hudModel: PlayerHUDVisibilityModel?
        var isPlayingProvider: (() -> Bool)?
        var onSingleClick: (() -> Void)?
        var onDoubleClick: (() -> Void)?
        var onPinchZoom: ((VideoAspectMode) -> Void)?
        var onBeginBoost2x: (() -> Void)?
        var onEndBoost2x: (() -> Void)?

        private var trackingArea: NSTrackingArea?
        private var lastMousePoint: NSPoint?
        private var pendingSingleClickWork: DispatchWorkItem?
        private var holdBoostWork: DispatchWorkItem?
        private var isBoosting = false
        private var cumulativeMagnification: CGFloat = 0
        private var pinchLatched = false

        override init(frame frameRect: NSRect) {
            super.init(frame: frameRect)
            let pinch = NSMagnificationGestureRecognizer(target: self, action: #selector(handlePinch(_:)))
            addGestureRecognizer(pinch)
        }

        required init?(coder: NSCoder) {
            super.init(coder: coder)
            let pinch = NSMagnificationGestureRecognizer(target: self, action: #selector(handlePinch(_:)))
            addGestureRecognizer(pinch)
        }

        override func updateTrackingAreas() {
            super.updateTrackingAreas()
            if let existing = trackingArea {
                removeTrackingArea(existing)
            }
            let opts: NSTrackingArea.Options = [
                .mouseMoved,
                .mouseEnteredAndExited,
                .activeInKeyWindow,
                .inVisibleRect,
            ]
            let area = NSTrackingArea(rect: bounds, options: opts, owner: self, userInfo: nil)
            addTrackingArea(area)
            trackingArea = area
        }

        override func mouseMoved(with event: NSEvent) {
            let pt = convert(event.locationInWindow, from: nil)
            if let last = lastMousePoint {
                let delta = hypot(pt.x - last.x, pt.y - last.y)
                if delta < 3.0 {
                    return
                }
            }
            lastMousePoint = pt
            let hud = hudModel
            Task { @MainActor in
                hud?.wakeHUD()
            }
        }

        override func mouseEntered(with event: NSEvent) {
            lastMousePoint = convert(event.locationInWindow, from: nil)
            let hud = hudModel
            Task { @MainActor in
                hud?.wakeHUD()
            }
        }

        override func mouseExited(with event: NSEvent) {
            lastMousePoint = nil
        }

        override func mouseDown(with event: NSEvent) {
            pendingSingleClickWork?.cancel()
            pendingSingleClickWork = nil
            holdBoostWork?.cancel()
            holdBoostWork = nil

            if event.clickCount == 2 {
                // Double-click toggles fullscreen cleanly without double-toggling play/pause.
                let cb = onDoubleClick
                let hud = hudModel
                Task { @MainActor in
                    cb?()
                    hud?.wakeHUD()
                }
                return
            }

            if event.clickCount == 1 {
                let work = DispatchWorkItem { [weak self] in
                    guard let self else { return }
                    self.isBoosting = true
                    let begin = self.onBeginBoost2x
                    Task { @MainActor in
                        begin?()
                    }
                }
                holdBoostWork = work
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.35, execute: work)
            }
        }

        override func mouseUp(with event: NSEvent) {
            holdBoostWork?.cancel()
            holdBoostWork = nil

            if isBoosting {
                isBoosting = false
                let end = onEndBoost2x
                Task { @MainActor in
                    end?()
                }
                return
            }

            if event.clickCount == 1 {
                let work = DispatchWorkItem { [weak self] in
                    guard let self else { return }
                    let playing = self.isPlayingProvider?() ?? false
                    let hud = self.hudModel
                    let single = self.onSingleClick
                    Task { @MainActor in
                        if !playing, let hud, !hud.isHUDVisible {
                            hud.wakeHUD()
                        } else {
                            single?()
                            hud?.wakeHUD()
                        }
                    }
                }
                pendingSingleClickWork = work
                DispatchQueue.main.asyncAfter(deadline: .now() + NSEvent.doubleClickInterval, execute: work)
            }
        }

        override func rightMouseDown(with event: NSEvent) {
            // Preserve SwiftUI context menu on the player surface.
            super.rightMouseDown(with: event)
        }

        @objc private func handlePinch(_ recognizer: NSMagnificationGestureRecognizer) {
            switch recognizer.state {
            case .began:
                cumulativeMagnification = 0
                pinchLatched = false
            case .changed:
                guard !pinchLatched else { return }
                cumulativeMagnification += recognizer.magnification
                recognizer.magnification = 0
                if cumulativeMagnification > 0.18 {
                    pinchLatched = true
                    let cb = onPinchZoom
                    Task { @MainActor in cb?(.fill) }
                } else if cumulativeMagnification < -0.18 {
                    pinchLatched = true
                    let cb = onPinchZoom
                    Task { @MainActor in cb?(.fit) }
                }
            default:
                cumulativeMagnification = 0
                pinchLatched = false
            }
        }

        deinit {
            pendingSingleClickWork?.cancel()
            holdBoostWork?.cancel()
        }
    }
}

/// Low-contrast fullscreen clock, finish time, and MacBook battery readout bound strictly
/// to `PlayerHUDVisibilityModel` so it vanishes cleanly with all other controls.
struct PlayerFullscreenWhisperView: View {
    @ObservedObject var hudModel: PlayerHUDVisibilityModel

    var body: some View {
        if hudModel.isFullscreen && !hudModel.infoWhisper.isEmpty {
            Text(hudModel.infoWhisper)
                .font(.system(size: 11, weight: .medium, design: .monospaced))
                .foregroundStyle(Color.white.opacity(0.62))
                .padding(.horizontal, 10)
                .padding(.vertical, 4)
                .background(Color.black.opacity(0.32), in: Capsule())
                .allowsHitTesting(false)
        }
    }
}

/// Translucent top-center `2×` pill shown strictly while hold-to-2× speed boost is active.
struct SpeedBoost2xPill: View {
    @ObservedObject var hudModel: PlayerHUDVisibilityModel

    var body: some View {
        if hudModel.isBoosted2x {
            VStack {
                HStack(spacing: 6) {
                    Image(systemName: "forward.fill")
                        .font(.system(size: 11, weight: .bold))
                    Text("2×")
                        .font(.system(size: 13, weight: .bold, design: .monospaced))
                }
                .foregroundStyle(.white)
                .padding(.horizontal, 14)
                .padding(.vertical, 6)
                .background(.ultraThinMaterial, in: Capsule())
                .background(Color.black.opacity(0.45), in: Capsule())
                .overlay(Capsule().stroke(AIOTheme.borderStrong, lineWidth: 1))
                .padding(.top, 26)
                Spacer()
            }
            .transition(.opacity)
            .allowsHitTesting(false)
        }
    }
}

/// Isolated bottom-right fullscreen button observing `PlayerHUDVisibilityModel`.
struct FullscreenToggleButton: View {
    @ObservedObject var hudModel: PlayerHUDVisibilityModel
    let styleProvider: () -> String

    var body: some View {
        Button {
            hudModel.toggleFullscreen(style: styleProvider())
        } label: {
            Image(
                systemName: hudModel.isFullscreen
                    ? "arrow.down.right.and.arrow.up.left"
                    : "arrow.up.left.and.arrow.down.right"
            )
            .font(.system(size: 13.5, weight: .semibold))
            .frame(width: 26, height: 26)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(hudModel.isFullscreen ? "Exit Fullscreen (F)" : "Enter Fullscreen (F)")
    }
}
