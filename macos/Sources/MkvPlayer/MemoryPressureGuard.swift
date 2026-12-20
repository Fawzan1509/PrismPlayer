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
    private var lastEventAt = Date.distantPast
    private let clearCooldown: TimeInterval = 15
    private let pollIntervalNs: UInt64 = 3_000_000_000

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
        pressureActive = false
        stateLock.unlock()
        if wasActive {
            Task { [proxy] in await proxy.notifyMemoryPressure(active: false) }
        }
    }

    private func handlePressure(critical: Bool) {
        stateLock.lock()
        lastEventAt = Date()
        let newlyActive = !pressureActive
        pressureActive = true
        clearTask?.cancel()
        stateLock.unlock()

        if newlyActive || critical {
            Task { [proxy] in await proxy.notifyMemoryPressure(active: true) }
        }

        let task = Task { [weak self] in
            guard let self else { return }
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: self.pollIntervalNs)
                if Task.isCancelled { return }
                if !self.isPressureActive() { return }
                if self.takeClearDecision(now: Date()) {
                    await self.proxy.notifyMemoryPressure(active: false)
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

    private func takeClearDecision(now: Date) -> Bool {
        stateLock.lock()
        defer { stateLock.unlock() }
        guard pressureActive else { return false }
        if now.timeIntervalSince(lastEventAt) >= clearCooldown {
            pressureActive = false
            return true
        }
        return false
    }

    deinit {
        if let src = source {
            src.setEventHandler {}
            src.cancel()
        }
        clearTask?.cancel()
    }
}
