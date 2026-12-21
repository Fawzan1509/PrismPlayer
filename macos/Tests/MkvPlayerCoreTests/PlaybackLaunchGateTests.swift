import Testing
@testable import MkvPlayerCore

@Suite("PlaybackLaunchGate")
struct PlaybackLaunchGateTests {
    @Test func newLaunchSupersedesOlderGeneration() {
        var gate = PlaybackLaunchGate()
        let first = gate.beginLaunch()
        let second = gate.beginLaunch()
        #expect(first != second)
        #expect(gate.isCurrent(generation: second))
        #expect(!gate.isCurrent(generation: first))
        #expect(gate.requiresTeardown(generation: first), "stale launch must tear down its session/item")
        #expect(!gate.requiresTeardown(generation: second))
    }

    @Test func invalidateOnStopMakesEveryGenerationStale() {
        var gate = PlaybackLaunchGate()
        let gen = gate.beginLaunch()
        gate.invalidate()
        #expect(gate.requiresTeardown(generation: gen))
        #expect(!gate.isCurrent(generation: gen))
        // A new launch after invalidation is valid again.
        let next = gate.beginLaunch()
        #expect(gate.isCurrent(generation: next))
    }

    @Test func cancelledTaskOrInactiveOverlayForcesTeardown() {
        var gate = PlaybackLaunchGate()
        let gen = gate.beginLaunch()
        #expect(gate.requiresTeardown(generation: gen, cancelled: true))
        #expect(gate.requiresTeardown(generation: gen, cancelled: false, overlayActive: false))
        #expect(!gate.requiresTeardown(generation: gen, cancelled: false, overlayActive: true))
    }

    @Test func staleContinueWatchingLaunchSequence() {
        var gate = PlaybackLaunchGate()
        // User taps Continue Watching, leaves quickly, then starts another item.
        let continueWatching = gate.beginLaunch()
        gate.invalidate() // closePlayerOverlay / dismissPlayer
        let next = gate.beginLaunch()
        #expect(gate.requiresTeardown(generation: continueWatching))
        #expect(!gate.isCurrent(generation: continueWatching, cancelled: false, overlayActive: false))
        #expect(gate.isCurrent(generation: next, cancelled: false, overlayActive: true))
    }
}
