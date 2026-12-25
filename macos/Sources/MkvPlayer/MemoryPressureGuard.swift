import Foundation

/// Retains a `DispatchSource.makeMemoryPressureSource` for the app lifetime and
/// cancels it on teardown. When macOS emits `.warning` or `.critical`, the Rust
/// ring buffer pauses ahead-buffering and trims behind-playhead segments so the
/// app stays out of SSD swap. Buffering resumes automatically after pressure clears.
final class MemoryPressureGuard {
    private let proxy: ProxyClient
    private let queue = DispatchQueue.global(qos: .utility)
    private let stateLock = NSLock()
    private var source: DispatchSourceMemoryPressure?
    private var clearTask: Task<Void, Never>?
    private var pressureActive = false
    private var criticalActive = false
    private var lastEventAt = Date.distantPast
    private let clearCooldown: TimeInterval = 15
    private let pollIntervalNs: UInt64 = 3_000_000_000

    /// Called on the main queue only when the critical-pressure state changes.
    var onCriticalChange: ((Bool) -> Void)?

    init(proxy: ProxyClient) {
        self.proxy = proxy
    }

    func start() {
        stateLock.lock()
        defer { stateLock.unlock() }
        guard source == nil else { return }
        let src = DispatchSource.makeMemoryPressureSource(
            eventMask: [.warning, .critical],
            queue: queue
        )
        src.setEventHandler { [weak self] in
            guard let self else { return }
            let critical = src.data.contains(.critical)
            self.handlePressure(critical: critical)
        }
        src.resume()
        source = src
    }

    func stop() {
        stateLock.lock()
        clearTask?.cancel()
        clearTask = nil
        if let src = source {
            src.setEventHandler {}
            src.cancel()
        }
        source = nil
        let wasActive = pressureActive
        let wasCritical = criticalActive
        pressureActive = false
        criticalActive = false
        stateLock.unlock()
        if wasActive {
            Task { [proxy] in await proxy.notifyMemoryPressure(active: false) }
        }
        if wasCritical {
            emitCritical(false)
        }
    }

    private func handlePressure(critical: Bool) {
        stateLock.lock()
        lastEventAt = Date()
        let newlyActive = !pressureActive
        let criticalChanged = criticalActive != critical
        pressureActive = true
        criticalActive = critical
        clearTask?.cancel()
        stateLock.unlock()

        if newlyActive || critical {
            Task { [proxy] in await proxy.notifyMemoryPressure(active: true) }
        }
        if criticalChanged {
            emitCritical(critical)
        }

        let task = Task { [weak self] in
            guard let self else { return }
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: self.pollIntervalNs)
                if Task.isCancelled { return }
                if !self.isPressureActive() { return }
                let decision = self.takeClearDecision(now: Date())
                if decision.cleared {
                    await self.proxy.notifyMemoryPressure(active: false)
                    if decision.criticalCleared {
                        self.emitCritical(false)
                    }
                    return
                }
            }
        }
        stateLock.lock()
        clearTask = task
        stateLock.unlock()
    }

    private func isPressureActive() -> Bool {
        stateLock.lock()
        defer { stateLock.unlock() }
        return pressureActive
    }

    private func takeClearDecision(now: Date) -> (cleared: Bool, criticalCleared: Bool) {
        stateLock.lock()
        defer { stateLock.unlock() }
        guard pressureActive else { return (false, false) }
        if now.timeIntervalSince(lastEventAt) >= clearCooldown {
            pressureActive = false
            let criticalCleared = criticalActive
            criticalActive = false
            return (true, criticalCleared)
        }
        return (false, false)
    }

    private func emitCritical(_ critical: Bool) {
        let callback = onCriticalChange
        DispatchQueue.main.async {
            callback?(critical)
        }
    }

    deinit {
        if let src = source {
            src.setEventHandler {}
            src.cancel()
        }
        clearTask?.cancel()
    }
}
