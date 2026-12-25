import AVFoundation
import CoreAudio
import Foundation
import IOKit

/// Active macOS audio output route, classified natively from CoreAudio.
enum AudioOutputRoute: Equatable {
    case airPods(name: String)
    case bluetooth(name: String)
    case builtInSpeakers
    case wiredOrExternal(name: String)

    var isAirPods: Bool {
        if case .airPods = self { return true }
        return false
    }

    var isWirelessHeadphones: Bool {
        switch self {
        case .airPods, .bluetooth: return true
        default: return false
        }
    }

    var displayName: String {
        switch self {
        case .airPods(let name), .bluetooth(let name), .wiredOrExternal(let name):
            return name
        case .builtInSpeakers:
            return "MacBook Speakers"
        }
    }

    func badgeText(spatialMode: SpatialAudioMode) -> String {
        switch self {
        case .airPods(let name):
            return "\(name) • \(spatialMode.badgeSuffix)"
        case .bluetooth(let name):
            return "\(name) • Bluetooth"
        case .builtInSpeakers:
            return "MacBook Speakers"
        case .wiredOrExternal(let name):
            return name
        }
    }

    var iconName: String {
        switch self {
        case .airPods: return "airpodspro"
        case .bluetooth: return "headphones"
        case .builtInSpeakers: return "laptopcomputer"
        case .wiredOrExternal: return "hifispeaker"
        }
    }
}

/// Spatial Audio mode mapped to `AVPlayerItem.allowedAudioSpatializationFormats`.
enum SpatialAudioMode: String, CaseIterable, Identifiable {
    case multichannel
    case all
    case off

    var id: String { rawValue }

    static func from(_ raw: String) -> SpatialAudioMode {
        SpatialAudioMode(rawValue: raw) ?? .multichannel
    }

    var label: String {
        switch self {
        case .multichannel: return "Multichannel / Atmos Only"
        case .all: return "All Audio (Spatialize Stereo)"
        case .off: return "Off (Pure Stereo)"
        }
    }

    var badgeSuffix: String {
        switch self {
        case .multichannel: return "Spatial Atmos"
        case .all: return "Spatial Stereo"
        case .off: return "Stereo"
        }
    }

    var formats: AVAudioSpatializationFormats {
        switch self {
        case .multichannel: return .multichannel
        case .all: return .monoStereoAndMultichannel
        case .off: return []
        }
    }
}

/// Best-effort AirPods battery values exposed by macOS IORegistry.
struct AirPodsBattery: Equatable, Sendable {
    var left: Int?
    var right: Int?
    var casePercent: Int?
    var single: Int?

    var lowestPercent: Int? {
        [left, right, single].compactMap { $0 }.min()
    }

    var summary: String {
        var parts: [String] = []
        if let single {
            parts.append("\(single)%")
        } else {
            if let left { parts.append("L \(left)%") }
            if let right { parts.append("R \(right)%") }
        }
        if let casePercent, casePercent > 0 {
            parts.append("Case \(casePercent)%")
        }
        return parts.isEmpty ? "—" : parts.joined(separator: " • ")
    }
}

/// Non-blocking IORegistry lookup for AirPods battery keys. Returns nil silently
/// on models or macOS builds that do not expose these properties.
enum AirPodsBatteryReader {
    private static let keys = (
        left: "BatteryPercentLeft",
        right: "BatteryPercentRight",
        casePercent: "BatteryPercentCase",
        single: "BatteryPercentSingle"
    )

    static func read() -> AirPodsBattery? {
        for serviceClass in ["AppleDeviceManagementHIDEventService", "IOHIDDevice"] {
            guard let matching = IOServiceMatching(serviceClass) else { continue }
            var iterator: io_iterator_t = 0
            let kr = IOServiceGetMatchingServices(kIOMainPortDefault, matching, &iterator)
            guard kr == KERN_SUCCESS else { continue }
            var service = IOIteratorNext(iterator)
            while service != 0 {
                var propsRef: Unmanaged<CFMutableDictionary>?
                let status = IORegistryEntryCreateCFProperties(service, &propsRef, kCFAllocatorDefault, 0)
                IOObjectRelease(service)
                if status == KERN_SUCCESS,
                   let props = propsRef?.takeRetainedValue() as? [String: Any] {
                    var battery = AirPodsBattery()
                    battery.left = intValue(props[keys.left])
                    battery.right = intValue(props[keys.right])
                    battery.casePercent = intValue(props[keys.casePercent])
                    battery.single = intValue(props[keys.single])
                    if battery.left != nil || battery.right != nil
                        || battery.casePercent != nil || battery.single != nil {
                        IOObjectRelease(iterator)
                        return battery
                    }
                }
                service = IOIteratorNext(iterator)
            }
            IOObjectRelease(iterator)
        }
        return nil
    }

    private static func intValue(_ raw: Any?) -> Int? {
        if let number = raw as? NSNumber { return number.intValue }
        if let value = raw as? Int { return value }
        if let value = raw as? String { return Int(value) }
        return nil
    }
}

/// Retains the CoreAudio property listener block and removes it on deallocation.
private final class CoreAudioListenerToken {
    private var address: AudioObjectPropertyAddress
    private let block: AudioObjectPropertyListenerBlock

    private let queue: DispatchQueue

    init?(
        address: AudioObjectPropertyAddress,
        queue: DispatchQueue,
        handler: @escaping () -> Void
    ) {
        self.address = address
        self.queue = queue
        self.block = { _, _ in handler() }
        let status = AudioObjectAddPropertyListenerBlock(
            AudioObjectID(kAudioObjectSystemObject),
            &self.address,
            queue,
            block
        )
        if status != noErr { return nil }
    }

    deinit {
        var addr = address
        AudioObjectRemovePropertyListenerBlock(
            AudioObjectID(kAudioObjectSystemObject),
            &addr,
            queue,
            block
        )
    }
}

/// Live CoreAudio output-route monitor. Keeps all observation in an isolated
/// observable object; only published route/battery changes reach SwiftUI.
@MainActor
final class AudioRouteMonitor: ObservableObject {
    @Published private(set) var route: AudioOutputRoute
    @Published private(set) var battery: AirPodsBattery?

    var onRouteChange: ((AudioOutputRoute, AudioOutputRoute) -> Void)?
    var onLowBattery: ((String) -> Void)?

    private var listenerToken: CoreAudioListenerToken?
    private var batteryTask: Task<Void, Never>?
    private let routeQueue = DispatchQueue(label: "com.prismplayer.audio-route", qos: .utility)
    private var started = false
    private var lowBatteryNotified = false

    init() {
        self.route = Self.currentRoute()
    }

    func start() {
        guard !started else { return }
        started = true
        route = Self.currentRoute()
        let address = AudioObjectPropertyAddress(
            mSelector: kAudioHardwarePropertyDefaultOutputDevice,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain
        )
        // Read CoreAudio properties on the utility queue so route changes never
        // block the main thread or the video layer.
        listenerToken = CoreAudioListenerToken(address: address, queue: routeQueue) { [weak self] in
            guard let self else { return }
            let updated = Self.currentRoute()
            Task { @MainActor in self.applyRoute(updated) }
        }
        scheduleBatteryLoopIfNeeded()
    }

    func refreshRoute() {
        let updated = Self.currentRoute()
        applyRoute(updated)
    }

    private func applyRoute(_ updated: AudioOutputRoute) {
        guard updated != route else { return }
        let previous = route
        route = updated
        lowBatteryNotified = false
        scheduleBatteryLoopIfNeeded()
        onRouteChange?(previous, updated)
    }

    /// Called only when the Audio popover opens.
    func refreshBatteryForPopover() {
        guard route.isAirPods else {
            if battery != nil { battery = nil }
            return
        }
        refreshBattery()
    }

    private func scheduleBatteryLoopIfNeeded() {
        batteryTask?.cancel()
        batteryTask = nil
        guard route.isAirPods else {
            if battery != nil { battery = nil }
            return
        }
        refreshBattery()
        batteryTask = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 60_000_000_000)
                if Task.isCancelled { return }
                guard let self, self.route.isAirPods else { return }
                self.refreshBattery()
            }
        }
    }

    private func refreshBattery() {
        guard route.isAirPods else {
            if battery != nil { battery = nil }
            return
        }
        // IOKit registry reads run off the main thread.
        Task { @MainActor [weak self] in
            let latest = await Task.detached(priority: .utility) {
                AirPodsBatteryReader.read()
            }.value
            guard let self, self.route.isAirPods else { return }
            self.battery = latest
            if let latest, let lowest = latest.lowestPercent, lowest < 15, !self.lowBatteryNotified {
                self.lowBatteryNotified = true
                self.onLowBattery?("AirPods battery low — \(latest.summary)")
            }
        }
    }

    nonisolated private static func currentRoute() -> AudioOutputRoute {
        guard let deviceID = defaultOutputDevice() else { return .builtInSpeakers }
        let transport = readUInt32(deviceID, kAudioDevicePropertyTransportType)
            ?? UInt32(kAudioDeviceTransportTypeUnknown)
        let name = readCFString(deviceID, kAudioDevicePropertyDeviceNameCFString)
            ?? "Audio Output"
        let manufacturer = readCFString(deviceID, kAudioDevicePropertyDeviceManufacturerCFString) ?? ""
        return classify(transport: transport, name: name, manufacturer: manufacturer)
    }

    nonisolated private static func defaultOutputDevice() -> AudioDeviceID? {
        var address = AudioObjectPropertyAddress(
            mSelector: kAudioHardwarePropertyDefaultOutputDevice,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain
        )
        var deviceID = AudioDeviceID(0)
        var size = UInt32(MemoryLayout<AudioDeviceID>.size)
        let status = AudioObjectGetPropertyData(
            AudioObjectID(kAudioObjectSystemObject),
            &address,
            0,
            nil,
            &size,
            &deviceID
        )
        guard status == noErr, deviceID != kAudioObjectUnknown else { return nil }
        return deviceID
    }

    nonisolated private static func readUInt32(
        _ deviceID: AudioDeviceID,
        _ selector: AudioObjectPropertySelector
    ) -> UInt32? {
        var address = AudioObjectPropertyAddress(
            mSelector: selector,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain
        )
        var value: UInt32 = 0
        var size = UInt32(MemoryLayout<UInt32>.size)
        let status = AudioObjectGetPropertyData(deviceID, &address, 0, nil, &size, &value)
        return status == noErr ? value : nil
    }

    nonisolated private static func readCFString(
        _ deviceID: AudioDeviceID,
        _ selector: AudioObjectPropertySelector
    ) -> String? {
        var address = AudioObjectPropertyAddress(
            mSelector: selector,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain
        )
        var value: Unmanaged<CFString>?
        var size = UInt32(MemoryLayout<Unmanaged<CFString>?>.size)
        let status = AudioObjectGetPropertyData(deviceID, &address, 0, nil, &size, &value)
        guard status == noErr, let value else { return nil }
        return value.takeRetainedValue() as String
    }

    nonisolated static func classify(transport: UInt32, name: String, manufacturer: String) -> AudioOutputRoute {
        let isBluetooth = transport == kAudioDeviceTransportTypeBluetooth
            || transport == kAudioDeviceTransportTypeBluetoothLE
        let lowerName = name.lowercased()
        let lowerManufacturer = manufacturer.lowercased()
        if isBluetooth {
            if lowerName.contains("airpods")
                || lowerName.contains("beats")
                || lowerManufacturer.contains("apple") {
                return .airPods(name: name)
            }
            return .bluetooth(name: name)
        }
        if transport == kAudioDeviceTransportTypeBuiltIn {
            return .builtInSpeakers
        }
        return .wiredOrExternal(name: name)
    }
}
