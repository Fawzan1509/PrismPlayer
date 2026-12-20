import SwiftUI

/// Leaf view: observing the route monitor here keeps route changes isolated
/// from `AVPlayerView` / `AVPlayerLayer`.
struct AudioRouteBadgeView: View {
    @ObservedObject var monitor: AudioRouteMonitor
    let spatialMode: String
    var compact: Bool = false

    var body: some View {
        let mode = SpatialAudioMode.from(spatialMode)
        HStack(spacing: 5) {
            Image(systemName: monitor.route.iconName)
                .font(.system(size: compact ? 10.5 : 12, weight: .semibold))
                .foregroundStyle(AIOTheme.accentBright)
            Text(monitor.route.badgeText(spatialMode: mode))
                .font(.system(size: compact ? 10.5 : 11.5, weight: .semibold))
                .foregroundStyle(.white.opacity(0.95))
                .lineLimit(1)
        }
        .padding(.horizontal, compact ? 7 : 9)
        .padding(.vertical, compact ? 3 : 5)
        .background(Color.white.opacity(0.08), in: Capsule())
        .overlay(Capsule().stroke(AIOTheme.borderStrong, lineWidth: 1))
    }
}

/// Player Audio popover: live output badge, AirPods battery pill, spatial audio
/// selector, tracks, sync, night mode, and the native AVRoutePickerView.
struct AudioControlPopoverView: View {
    @ObservedObject var vm: PlayerViewModel
    @ObservedObject var monitor: AudioRouteMonitor

    private var spatialBinding: Binding<SpatialAudioMode> {
        Binding(
            get: { SpatialAudioMode.from(vm.settings.spatialAudioMode) },
            set: { vm.setSpatialAudioMode($0) }
        )
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 8) {
                Text("Audio Output")
                    .font(.system(size: 10, weight: .bold, design: .monospaced))
                    .foregroundStyle(AIOTheme.textTertiary)
                Spacer()
                AudioRouteBadgeView(
                    monitor: monitor,
                    spatialMode: vm.settings.spatialAudioMode,
                    compact: true
                )
            }

            if monitor.route.isAirPods {
                if let battery = monitor.battery {
                    HStack(spacing: 6) {
                        Image(systemName: "battery.75percent")
                            .font(.system(size: 11, weight: .semibold))
                            .foregroundStyle((battery.lowestPercent ?? 100) < 15 ? AIOTheme.warning : AIOTheme.success)
                        Text(battery.summary)
                            .font(.system(size: 11, weight: .semibold, design: .monospaced))
                            .foregroundStyle(.white.opacity(0.9))
                        Spacer()
                    }
                    .padding(.horizontal, 8)
                    .padding(.vertical, 5)
                    .background(Color.white.opacity(0.06), in: RoundedRectangle(cornerRadius: 7, style: .continuous))
                }
            }

            Divider().overlay(AIOTheme.border)

            HStack(spacing: 8) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Switch Output")
                        .font(.system(size: 11.5, weight: .semibold))
                        .foregroundStyle(.white)
                    Text("AirPods, MacBook Speakers, or AirPlay")
                        .font(.system(size: 10))
                        .foregroundStyle(AIOTheme.textTertiary)
                }
                Spacer()
                AirPlayPickerView(player: vm.player)
                    .frame(width: 24, height: 24)
                    .help("Choose audio output")
            }

            Divider().overlay(AIOTheme.border)

            VStack(alignment: .leading, spacing: 5) {
                Text("Spatial Audio")
                    .font(.system(size: 11.5, weight: .semibold))
                    .foregroundStyle(.white)
                Picker("Spatial Audio", selection: spatialBinding) {
                    ForEach(SpatialAudioMode.allCases) { mode in
                        Text(mode.label).tag(mode)
                    }
                }
                .labelsHidden()
                .pickerStyle(.menu)
                .frame(maxWidth: .infinity, alignment: .leading)
                Text("Atmos / multichannel stays native on AirPods; stereo tracks stay stereo unless All Audio is selected.")
                    .font(.system(size: 10))
                    .foregroundStyle(AIOTheme.textTertiary)
                    .fixedSize(horizontal: false, vertical: true)
            }

            if let tracks = vm.session?.probe.audioStreams, !tracks.isEmpty {
                Divider().overlay(AIOTheme.border)
                VStack(alignment: .leading, spacing: 5) {
                    Text("Audio Track")
                        .font(.system(size: 10, weight: .bold, design: .monospaced))
                        .foregroundStyle(AIOTheme.textTertiary)
                    ForEach(tracks) { track in
                        Button {
                            vm.selectAudioTrack(track.streamIndex)
                        } label: {
                            HStack(spacing: 6) {
                                Text(track.displayName)
                                    .font(.system(size: 11.5, weight: .medium))
                                    .foregroundStyle(.white)
                                    .lineLimit(1)
                                Spacer()
                                if track.streamIndex == vm.selectedAudioIndex {
                                    Image(systemName: "checkmark")
                                        .font(.system(size: 10, weight: .bold))
                                        .foregroundStyle(AIOTheme.accentBright)
                                }
                            }
                            .padding(.horizontal, 8)
                            .padding(.vertical, 5)
                            .background(
                                Color.white.opacity(track.streamIndex == vm.selectedAudioIndex ? 0.1 : 0.04),
                                in: RoundedRectangle(cornerRadius: 6, style: .continuous)
                            )
                        }
                        .buttonStyle(.plain)
                    }
                }
            }

            Divider().overlay(AIOTheme.border)

            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    Text("Audio Sync")
                        .font(.system(size: 11.5, weight: .semibold))
                        .foregroundStyle(.white)
                    Spacer()
                    Text("\(vm.audioOffsetMs > 0 ? "+" : "")\(vm.audioOffsetMs) ms")
                        .font(.system(size: 11, weight: .semibold, design: .monospaced))
                        .foregroundStyle(AIOTheme.accentBright)
                }
                HStack(spacing: 6) {
                    Button("−50 ms") { vm.setAudioOffsetMs(vm.audioOffsetMs - 50) }
                        .disabled(vm.audioOffsetMs <= -500)
                    Button("+50 ms") { vm.setAudioOffsetMs(vm.audioOffsetMs + 50) }
                        .disabled(vm.audioOffsetMs >= 500)
                    Spacer()
                    if vm.audioOffsetMs != 0 {
                        Button("Reset") { vm.setAudioOffsetMs(0) }
                    }
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
            }

            Toggle(
                isOn: Binding(
                    get: { vm.nightMode },
                    set: { vm.setNightModeEnabled($0) }
                )
            ) {
                VStack(alignment: .leading, spacing: 1) {
                    Text("Night Mode (Dialogue Boost)")
                        .font(.system(size: 11.5, weight: .semibold))
                    Text("May briefly toggle the ffmpeg pipeline")
                        .font(.system(size: 10))
                        .foregroundStyle(AIOTheme.textTertiary)
                }
            }
            .toggleStyle(.switch)
            .controlSize(.small)

            Text("Audio Sync, Night Mode, and Spatial Audio are saved separately for AirPods/Bluetooth and Speakers/Wired.")
                .font(.system(size: 10))
                .foregroundStyle(AIOTheme.textTertiary)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(14)
        .frame(width: 330)
        .background(AIOTheme.card)
    }
}
