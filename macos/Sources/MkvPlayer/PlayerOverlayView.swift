import AppKit
import SwiftUI

struct PlayerOverlayView: View {
    @ObservedObject var vm: PlayerViewModel

    var body: some View {
        ZStack {
            Color.black.ignoresSafeArea()

            // Full-bleed native AVPlayerView (4K HDR / Dolby Vision / Spatial Audio),
            // strictly isolated from implicit SwiftUI animations, HUD fades, and mouse tracking.
            PlayerViewRepresentable(player: vm.player, aspectMode: vm.aspectMode, isHDR: vm.isHDRContent)
                .equatable()
                .transaction { $0.animation = nil }
                .padding(.top, vm.isNotchSafe && HardwareMonitor.currentDisplayInfo().isNotched ? 32 : 0)
                .ignoresSafeArea()

            // True-black theater window attachment (transparent titlebar + #000000 letterbox bars)
            PlayerWindowConfigurator(hudModel: vm.hudModel)
                .frame(width: 0, height: 0)
                .allowsHitTesting(false)

            // Isolated AppKit mouse-tracking, double-click fullscreen, pinch-to-zoom, and hold-to-2× overlay
            PlayerInteractionOverlay(
                hudModel: vm.hudModel,
                isPlaying: { [weak vm] in vm?.isPlaying ?? false },
                onSingleClick: { [weak vm] in vm?.togglePlayPause() },
                onDoubleClick: { [weak vm] in
                    guard let vm else { return }
                    vm.hudModel.toggleFullscreen(style: vm.settings.fullscreenStyle)
                },
                onPinchZoom: { [weak vm] mode in vm?.setAspectMode(mode) },
                onBeginBoost2x: { [weak vm] in vm?.beginSpeedBoost2x() },
                onEndBoost2x: { [weak vm] in vm?.endSpeedBoost2x() }
            )
            .ignoresSafeArea()
            .contextMenu {
                Button(vm.showStatsForNerds ? "Hide Stats for Nerds" : "Show Stats for Nerds (I)") {
                    vm.showStatsForNerds.toggle()
                }
                Button("Copy Diagnostics") {
                    vm.copyDiagnostics()
                }
                Divider()
                Button("Cycle Video Fit (Z)") {
                    vm.cycleAspectMode()
                }
                Button(vm.isNotchSafe ? "Full Display (Include Notch)" : "Notch-Safe Fullscreen") {
                    vm.toggleNotchSafe()
                }
            }

            // Hold-to-2× translucent top-center pill
            SpeedBoost2xPill(hudModel: vm.hudModel)

            // Styled isolated subtitle overlay (preserves italics, bold, and top/bottom positioning)
            if let subLine = vm.activeSubtitleLine, !subLine.text.isEmpty {
                VStack {
                    if !subLine.topAligned { Spacer() }
                    let baseFont = Font.system(size: vm.subtitleFontSize, weight: subLine.isBold ? .bold : .semibold)
                    Text(subLine.text)
                        .font(subLine.isItalic ? baseFont.italic() : baseFont)
                        .foregroundStyle(.white)
                        .multilineTextAlignment(.center)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 6)
                        .background(
                            Color.black.opacity(vm.subtitleBgOpacity),
                            in: RoundedRectangle(cornerRadius: 8, style: .continuous)
                        )
                        .padding(.horizontal, 44)
                        .padding(.top, subLine.topAligned ? 54 : 0)
                        .padding(.bottom, subLine.topAligned ? 0 : vm.subtitleBottomOffset)
                    if subLine.topAligned { Spacer() }
                }
                .allowsHitTesting(false)
            }

            // Classic Netflix-style Skip Intro / Recap / Credits button
            if let seg = vm.activeSkipSegment {
                VStack {
                    Spacer()
                    HStack {
                        Spacer()
                        Button {
                            vm.skipActiveSegment()
                        } label: {
                            HStack(spacing: 8) {
                                Text(seg.label)
                                    .font(.system(size: 14, weight: .bold))
                                Image(systemName: "forward.end.fill")
                                    .font(.system(size: 11, weight: .bold))
                            }
                            .foregroundStyle(.white)
                            .padding(.horizontal, 20)
                            .padding(.vertical, 10)
                            .background(Color.black.opacity(0.75), in: RoundedRectangle(cornerRadius: 4, style: .continuous))
                            .overlay(RoundedRectangle(cornerRadius: 4, style: .continuous).stroke(Color.white.opacity(0.85), lineWidth: 1.5))
                        }
                        .buttonStyle(.plain)
                        .padding(.trailing, 32)
                        .padding(.bottom, 118)
                    }
                }
            }

            // Next Episode countdown card with Play Now + Cancel
            if vm.showNextEpisodePrompt, let nextEp = vm.context.nextEpisode {
                let secsLeft = max(0, Int((vm.duration - vm.currentTime).rounded(.down)))
                VStack {
                    Spacer()
                    HStack {
                        Spacer()
                        HStack(spacing: 10) {
                            Button {
                                vm.showNextEpisodePrompt = false
                                vm.onRequestPlayEpisode?(nextEp, vm.context)
                            } label: {
                                HStack(spacing: 10) {
                                    Image(systemName: "play.fill")
                                        .font(.system(size: 13, weight: .bold))
                                        .foregroundStyle(.black)
                                    VStack(alignment: .leading, spacing: 2) {
                                        Text("Next Episode in \(secsLeft)s")
                                            .font(.system(size: 11, weight: .bold))
                                            .foregroundStyle(Color.black.opacity(0.65))
                                        Text("S\(nextEp.season)E\(nextEp.episode) • \(nextEp.title)")
                                            .font(.system(size: 13, weight: .bold))
                                            .foregroundStyle(.black)
                                            .lineLimit(1)
                                    }
                                }
                                .padding(.horizontal, 16)
                                .padding(.vertical, 10)
                                .background(Color.white, in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                                .shadow(color: .black.opacity(0.45), radius: 12, y: 4)
                            }
                            .buttonStyle(.plain)

                            Button {
                                vm.showNextEpisodePrompt = false
                                vm.cancelNextEpisodePrewarm()
                            } label: {
                                Text("Cancel")
                                    .font(.system(size: 11.5, weight: .semibold))
                                    .foregroundStyle(.white)
                                    .padding(.horizontal, 12)
                                    .padding(.vertical, 10)
                                    .background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                                    .overlay(RoundedRectangle(cornerRadius: 6, style: .continuous).stroke(AIOTheme.borderStrong, lineWidth: 1))
                            }
                            .buttonStyle(.plain)
                        }
                        .padding(.trailing, 32)
                        .padding(.bottom, vm.activeSkipSegment != nil ? 176 : 118)
                    }
                }
            }

            // Minimal floating top bar + bottom bar inside isolated leaf fader observing PlayerHUDVisibilityModel
            PlayerChromeFader(hudModel: vm.hudModel) {
                VStack(spacing: 0) {
                    topBar
                        .onHover { vm.hudModel.isHoveringHUD = $0 }
                    Spacer()
                    bottomControls
                        .onHover { vm.hudModel.isHoveringHUD = $0 }
                }
            }

            // In-player Episode Drawer
            if vm.showEpisodeDrawer && !vm.context.allEpisodes.isEmpty {
                HStack {
                    Spacer()
                    episodeDrawer
                        .transition(.move(edge: .trailing))
                }
            }

            // In-player Subtitle Settings & Picker Drawer (toggleable via S key)
            if vm.showSubtitleSheet {
                HStack {
                    Spacer()
                    subtitleDrawer
                        .transition(.move(edge: .trailing))
                }
            }

            // Loading / seeking pill (+ live P2P telemetry when streaming from TorrServer)
            if let status = vm.statusMessage {
                VStack(spacing: 8) {
                    HStack(spacing: 10) {
                        ProgressView().controlSize(.small).tint(AIOTheme.accentBright)
                        Text(status)
                            .font(.system(size: 12.5, weight: .semibold))
                            .foregroundStyle(.white)
                    }
                    .padding(.horizontal, 16)
                    .padding(.vertical, 9)
                    .background(.ultraThinMaterial, in: Capsule())
                    .overlay(Capsule().stroke(AIOTheme.borderStrong, lineWidth: 1))

                    P2PBufferingPill(model: vm.p2pTelemetry)
                }
            }

            // Isolated Stats for Nerds overlay (toggled with `I` hotkey / HUD icon / right-click)
            if vm.showStatsForNerds {
                ZStack(alignment: vm.statsModel.corner.alignment) {
                    Color.clear
                    StatsForNerdsOverlayView(
                        model: vm.statsModel,
                        metrics: vm.metricsTracker,
                        audioMonitor: vm.audioMonitor,
                        session: vm.session,
                        nightMode: vm.nightMode,
                        audioOffsetMs: vm.audioOffsetMs,
                        spatialAudioMode: vm.settings.spatialAudioMode,
                        onCopyDiagnostics: { vm.copyDiagnostics() },
                        onClose: { vm.showStatsForNerds = false }
                    )
                    .padding(.top, 74)
                    .padding(.horizontal, 20)
                    .padding(.bottom, 108)
                }
            }

            // Brief floating HUD toast (volume, speed, audio cycle)
            if let toast = vm.hudToast {
                VStack {
                    Text(toast)
                        .font(.system(size: 12.5, weight: .semibold, design: .monospaced))
                        .foregroundStyle(.white)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 7)
                        .background(.ultraThinMaterial, in: Capsule())
                        .overlay(Capsule().stroke(AIOTheme.borderStrong, lineWidth: 1))
                        .padding(.top, 74)
                    Spacer()
                }
                .allowsHitTesting(false)
            }

            // Slide-over Streams fallback drawer
            if vm.showStreamsDrawer && !vm.context.fallbackCandidates.isEmpty {
                HStack {
                    Spacer()
                    streamsDrawer
                        .transition(.move(edge: .trailing))
                }
            }

            // Error / Failover banner
            if let error = vm.errorMessage {
                VStack {
                    Spacer()
                    HStack(spacing: 10) {
                        Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(AIOTheme.warning)
                        Text(error).font(.system(size: 12.5)).foregroundStyle(.white).lineLimit(3)
                        if vm.nextFailoverCandidate != nil {
                            Button("Try Next Stream") {
                                vm.triggerManualFailover()
                            }
                            .font(.system(size: 11.5, weight: .semibold))
                            .foregroundStyle(.white)
                            .padding(.horizontal, 10)
                            .padding(.vertical, 5)
                            .background(AIOTheme.accent, in: Capsule())
                            .buttonStyle(.plain)
                        }
                        Button { vm.errorMessage = nil } label: {
                            Image(systemName: "xmark.circle.fill").foregroundStyle(.white.opacity(0.75))
                        }.buttonStyle(.plain)
                    }
                    .padding(.horizontal, 14)
                    .padding(.vertical, 10)
                    .background(AIOTheme.danger.opacity(0.86), in: RoundedRectangle(cornerRadius: 10))
                    .overlay(RoundedRectangle(cornerRadius: 10).stroke(Color.white.opacity(0.18), lineWidth: 1))
                    .padding(.horizontal, 24)
                    .padding(.bottom, 108)
                }
            }
        }
        .environment(\.colorScheme, .dark)
        .onDisappear {
            vm.handlePlayerViewDisappear()
        }
    }

    private var topBar: some View {
        HStack(spacing: 12) {
            Button {
                vm.onRequestClose?()
            } label: {
                Image(systemName: "chevron.left")
                    .font(.system(size: 13, weight: .bold))
                    .foregroundStyle(.white)
                    .frame(width: 32, height: 32)
                    .background(.ultraThinMaterial, in: Circle())
                    .overlay(Circle().stroke(AIOTheme.borderStrong, lineWidth: 1))
            }
            .buttonStyle(.plain)
            .help("Back (Esc)")

            VStack(alignment: .leading, spacing: 1) {
                Text(vm.context.title)
                    .font(.system(size: 14, weight: .semibold))
                    .foregroundStyle(.white)
                    .lineLimit(1)
                if let s = vm.context.season, let e = vm.context.episode {
                    Text("S\(s)E\(e)\(vm.context.episodeTitle.map { " • \($0)" } ?? "")")
                        .font(.system(size: 11))
                        .foregroundStyle(AIOTheme.textSecondary)
                } else if vm.context.isHlsDirect {
                    Text("Direct HLS")
                        .font(.system(size: 11, weight: .medium))
                        .foregroundStyle(AIOTheme.hlsText)
                }
            }

            Spacer()

            // Live P2P swarm pill (fades with controls unless pinned or stalled >6s)
            P2PHudPill(
                model: vm.p2pTelemetry,
                controlsVisible: vm.hudModel.isHUDVisible,
                bitrateWarning: vm.bitrateWarning,
                onSwitchStream: {
                    vm.showSubtitleSheet = false
                    vm.showEpisodeDrawer = false
                    vm.showStreamsDrawer = true
                }
            )

            // Compact translucent Top Spec Pill (e.g., 4K • DV P8.1 • E-AC-3 Atmos)
            if let session = vm.session {
                compactSpecPill(session: session)
            }

            // Fullscreen Info Whisper (clock, movie finish time, MacBook battery)
            PlayerFullscreenWhisperView(hudModel: vm.hudModel)

            if !vm.context.allEpisodes.isEmpty {
                Button {
                    vm.showSubtitleSheet = false
                    vm.showEpisodeDrawer.toggle()
                } label: {
                    Image(systemName: "list.bullet")
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundStyle(.white)
                        .frame(width: 32, height: 32)
                        .background(.ultraThinMaterial, in: Circle())
                        .overlay(Circle().stroke(AIOTheme.borderStrong, lineWidth: 1))
                }
                .buttonStyle(.plain)
                .help("Episodes")
            }

            Button {
                vm.onRequestMiniPlayer?()
            } label: {
                Image(systemName: "pip.enter")
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(.white)
                    .frame(width: 32, height: 32)
                    .background(.ultraThinMaterial, in: Circle())
                    .overlay(Circle().stroke(AIOTheme.borderStrong, lineWidth: 1))
            }
            .buttonStyle(.plain)
            .help("Floating Mini Player")
        }
        .padding(.horizontal, 20)
        .padding(.top, 32)
        .padding(.bottom, 16)
        .background(
            LinearGradient(
                colors: [Color.black.opacity(0.76), .clear],
                startPoint: .top,
                endPoint: .bottom
            )
        )
    }

    private func compactSpecPill(session: SessionResponse) -> some View {
        HStack(spacing: 6) {
            if let video = session.probe.video {
                Text(video.resolutionBadge)
                    .foregroundStyle(AIOTheme.res4kText)
                Text("•").foregroundStyle(AIOTheme.textTertiary)
                Text(video.dynamicRangeBadge)
                    .foregroundStyle(video.dynamicRange == .dolbyVision ? AIOTheme.dvText : (video.dynamicRange == .hdr10 ? AIOTheme.hdrText : .white))
            }
            if let audio = vm.activeAudioTrack {
                Text("•").foregroundStyle(AIOTheme.textTertiary)
                Text(audio.badgeText)
                    .foregroundStyle(audio.isAtmos && audio.codec == "eac3" ? AIOTheme.atmosText : AIOTheme.textSecondary)
            }
            if vm.canConvertDvP7 {
                Button { vm.toggleDvP7Conversion() } label: {
                    Text(session.dvP7Convert ? "P8.1" : "P7→8.1")
                        .font(.system(size: 10, weight: .bold))
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(AIOTheme.accent, in: Capsule())
                        .foregroundStyle(.white)
                }
                .buttonStyle(.plain)
            }
            if !session.probe.warnings.isEmpty {
                Button { vm.showWarningsPopover.toggle() } label: {
                    Image(systemName: "info.circle.fill")
                        .font(.system(size: 11))
                        .foregroundStyle(AIOTheme.warning)
                }
                .buttonStyle(.plain)
                .popover(isPresented: $vm.showWarningsPopover) {
                    VStack(alignment: .leading, spacing: 8) {
                        Text("Stream Notes").font(.headline)
                        ForEach(session.probe.warnings, id: \.self) { w in
                            Text("• \(w)").font(.callout)
                        }
                    }
                    .padding(14)
                    .frame(width: 340)
                }
            }
        }
        .font(.system(size: 11, weight: .semibold, design: .monospaced))
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .background(.ultraThinMaterial, in: Capsule())
        .overlay(Capsule().stroke(AIOTheme.borderStrong, lineWidth: 1))
    }

    private var bottomControls: some View {
        VStack(spacing: 10) {
            // Isolated leaf scrubber bar (4 Hz clock updates never invalidate AVPlayerView).
            PlaybackScrubberBar(
                clock: vm.playbackClock,
                chapters: vm.chapters,
                formatTime: vm.formatTime,
                onScrubChange: { val in
                    if !vm.isScrubbing {
                        vm.isScrubbing = true
                        vm.hudModel.setScrubbing(true)
                    }
                    vm.scrubValue = val
                    vm.scheduleDebouncedSeek(to: val)
                },
                onScrubStart: {
                    vm.isScrubbing = true
                    vm.hudModel.setScrubbing(true)
                    vm.scrubValue = vm.playbackClock.currentTime
                },
                onScrubCommit: { target in
                    vm.hudModel.setScrubbing(false)
                    vm.commitSeek(to: target)
                }
            )

            HStack(spacing: 14) {
                Button { vm.skip(by: -10) } label: { Image(systemName: "gobackward.10").font(.system(size: 16)) }
                    .buttonStyle(.plain)
                Button { vm.togglePlayPause() } label: {
                    Image(systemName: vm.isPlaying ? "pause.fill" : "play.fill")
                        .font(.system(size: 18, weight: .bold))
                        .frame(width: 34, height: 34)
                        .background(AIOTheme.accent, in: Circle())
                }
                .buttonStyle(.plain)
                Button { vm.skip(by: 10) } label: { Image(systemName: "goforward.10").font(.system(size: 16)) }
                    .buttonStyle(.plain)

                HStack(spacing: 6) {
                    Button { vm.toggleMute() } label: {
                        Image(systemName: vm.isMuted || vm.volume == 0 ? "speaker.slash.fill" : "speaker.wave.2.fill")
                            .font(.system(size: 13))
                    }
                    .buttonStyle(.plain)
                    Slider(
                        value: Binding(get: { vm.isMuted ? 0 : Double(vm.volume) }, set: { vm.setVolume(Float($0)) }),
                        in: 0...1
                    )
                    .frame(width: 78)
                    .tint(.white)
                }

                Spacer()

                if !vm.chapters.isEmpty {
                    Menu {
                        ForEach(vm.chapters) { ch in
                            Button("\(vm.formatTime(ch.startSeconds)) • \(ch.title)") {
                                vm.commitSeek(to: ch.startSeconds)
                            }
                        }
                    } label: {
                        Label("Chapters", systemImage: "bookmark").font(.system(size: 12))
                    }
                    .menuStyle(.borderlessButton)
                    .fixedSize()
                }

                Button {
                    vm.showAudioPopover.toggle()
                } label: {
                    Label("Audio", systemImage: "waveform")
                        .font(.system(size: 12))
                        .foregroundStyle(vm.showAudioPopover ? AIOTheme.accentBright : .white)
                }
                .buttonStyle(.plain)
                .help("Audio Output, Spatial Audio & AirPods")
                .popover(isPresented: $vm.showAudioPopover) {
                    AudioControlPopoverView(vm: vm, monitor: vm.audioMonitor)
                        .onAppear { vm.audioMonitor.refreshBatteryForPopover() }
                }

                if !vm.context.fallbackCandidates.isEmpty {
                    Button {
                        vm.showSubtitleSheet = false
                        vm.showEpisodeDrawer = false
                        vm.showStreamsDrawer.toggle()
                    } label: {
                        Image(systemName: "arrow.triangle.swap")
                            .font(.system(size: 12.5, weight: .semibold))
                            .foregroundStyle(vm.showStreamsDrawer ? AIOTheme.accentBright : .white)
                    }
                    .buttonStyle(.plain)
                    .help("Switch Stream (keeps timestamp)")
                }

                Button { vm.toggleNightMode() } label: {
                    Image(systemName: vm.nightMode ? "moon.fill" : "moon")
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(vm.nightMode ? AIOTheme.accentBright : .white)
                }
                .buttonStyle(.plain)
                .help("Dialogue Boost / Night Mode (DRC)")

                AirPlayPickerView(player: vm.player)
                    .frame(width: 22, height: 22)
                    .help("AirPlay")

                Button {
                    vm.showStatsForNerds.toggle()
                } label: {
                    Image(systemName: "waveform.path.ecg")
                        .font(.system(size: 13))
                        .foregroundStyle(vm.showStatsForNerds ? AIOTheme.accentBright : .white)
                }
                .buttonStyle(.plain)
                .help("Stats for Nerds (I)")

                Button {
                    vm.showEpisodeDrawer = false
                    vm.showSubtitleSheet.toggle()
                } label: {
                    Image(systemName: "captions.bubble")
                        .font(.system(size: 14))
                        .foregroundStyle(vm.showSubtitleSheet ? AIOTheme.accentBright : .white)
                }
                .buttonStyle(.plain)
                .help("Subtitles & Sync (S)")

                Button { vm.cycleAspectMode() } label: {
                    Text(vm.aspectMode.label)
                        .font(.system(size: 10.5, weight: .bold, design: .monospaced))
                        .padding(.horizontal, 7)
                        .padding(.vertical, 3)
                        .background(Color.white.opacity(0.1), in: Capsule())
                        .overlay(Capsule().stroke(AIOTheme.borderStrong, lineWidth: 1))
                }
                .buttonStyle(.plain)
                .help("Cycle Scaling: Fit / Fill / Zoom / 16:9 / 21:9 (Z)")

                Button {
                    vm.pipManager.toggle()
                } label: {
                    Image(systemName: vm.pipManager.isActive ? "pip.exit" : "pip.enter")
                        .font(.system(size: 13.5))
                        .foregroundStyle(vm.pipManager.isActive ? AIOTheme.accentBright : .white)
                }
                .buttonStyle(.plain)
                .disabled(!vm.pipManager.isPossible)
                .opacity(vm.pipManager.isPossible ? 1.0 : 0.4)
                .help("Picture in Picture (P)")

                FullscreenToggleButton(
                    hudModel: vm.hudModel,
                    styleProvider: { [weak vm] in vm?.settings.fullscreenStyle ?? FullscreenStyle.native.rawValue }
                )
            }
            .foregroundStyle(.white)
        }
        .padding(.horizontal, 18)
        .padding(.vertical, 12)
        .background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: AIOTheme.radiusLG, style: .continuous))
        .background(AIOTheme.card.opacity(0.72), in: RoundedRectangle(cornerRadius: AIOTheme.radiusLG, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: AIOTheme.radiusLG).stroke(AIOTheme.borderStrong, lineWidth: 1))
        .padding(.horizontal, 18)
        .padding(.bottom, 16)
    }

    private var streamsDrawer: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text("Switch Stream").font(.system(size: 14, weight: .bold))
                Spacer()
                Button { vm.showStreamsDrawer = false } label: { Image(systemName: "xmark") }
                    .buttonStyle(.plain)
            }
            Text("Resumes at \(vm.formatTime(vm.currentTime)) and drops the previous torrent.")
                .font(.system(size: 11))
                .foregroundStyle(AIOTheme.textTertiary)
            ScrollView {
                VStack(alignment: .leading, spacing: 8) {
                    ForEach(vm.context.fallbackCandidates) { cand in
                        Button {
                            vm.switchToFallbackStream(cand)
                        } label: {
                            VStack(alignment: .leading, spacing: 4) {
                                HStack(spacing: 6) {
                                    Text(cand.quality)
                                        .font(.system(size: 10.5, weight: .bold, design: .monospaced))
                                        .foregroundStyle(AIOTheme.accentBright)
                                    if let hdr = cand.hdrTag {
                                        Text(hdr).font(.system(size: 10, weight: .semibold)).foregroundStyle(AIOTheme.textSecondary)
                                    }
                                    if let aud = cand.audioTag {
                                        Text(aud).font(.system(size: 10, weight: .semibold)).foregroundStyle(AIOTheme.textSecondary)
                                    }
                                    Spacer()
                                    if let sz = cand.sizeText {
                                        Text(sz).font(.system(size: 10, design: .monospaced)).foregroundStyle(AIOTheme.textTertiary)
                                    }
                                }
                                Text(cand.title)
                                    .font(.system(size: 11.5))
                                    .foregroundStyle(.white)
                                    .lineLimit(2)
                                Text(cand.providerName)
                                    .font(.system(size: 10))
                                    .foregroundStyle(AIOTheme.textTertiary)
                            }
                            .padding(10)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(AIOTheme.elevated, in: RoundedRectangle(cornerRadius: 8))
                            .overlay(RoundedRectangle(cornerRadius: 8).stroke(AIOTheme.border, lineWidth: 1))
                        }
                        .buttonStyle(.plain)
                    }
                }
            }
        }
        .padding(16)
        .frame(width: 310)
        .frame(maxHeight: .infinity)
        .background(.ultraThinMaterial)
        .background(AIOTheme.card.opacity(0.92))
        .overlay(alignment: .leading) { Divider().overlay(AIOTheme.borderStrong) }
    }

    private var episodeDrawer: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text("Episodes").font(.system(size: 14, weight: .bold))
                Spacer()
                Button { vm.showEpisodeDrawer = false } label: { Image(systemName: "xmark") }
                    .buttonStyle(.plain)
            }
            ScrollView {
                VStack(alignment: .leading, spacing: 8) {
                    ForEach(vm.context.allEpisodes) { ep in
                        let active = (vm.context.season == ep.season && vm.context.episode == ep.episode)
                        Button {
                            vm.showEpisodeDrawer = false
                            vm.onRequestPlayEpisode?(ep, vm.context)
                        } label: {
                            VStack(alignment: .leading, spacing: 2) {
                                Text("S\(ep.season)E\(ep.episode) • \(ep.title)")
                                    .font(.system(size: 12, weight: .semibold))
                                    .foregroundStyle(active ? AIOTheme.accentBright : .white)
                                    .lineLimit(1)
                                if let ov = ep.overview {
                                    Text(ov).font(.system(size: 11)).foregroundStyle(AIOTheme.textTertiary).lineLimit(2)
                                }
                            }
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(9)
                            .aioCard(highlighted: active, cornerRadius: 8)
                        }
                        .buttonStyle(.plain)
                    }
                }
            }
        }
        .padding(16)
        .frame(width: 300)
        .frame(maxHeight: .infinity)
        .background(.ultraThinMaterial)
        .background(AIOTheme.sidebar.opacity(0.88))
        .overlay(alignment: .leading) { Rectangle().fill(AIOTheme.border).frame(width: 1) }
    }

    private var subtitleDrawer: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack {
                Text("Subtitles & Sync").font(.system(size: 14, weight: .bold))
                Spacer()
                Button { vm.showSubtitleSheet = false } label: { Image(systemName: "xmark") }
                    .buttonStyle(.plain)
            }

            VStack(alignment: .leading, spacing: 8) {
                HStack {
                    Text("Sync: \(Int(vm.subtitleOffsetMs)) ms").font(.system(size: 11, design: .monospaced))
                    Spacer()
                    Button("−500") { vm.adjustSubtitleOffset(by: -500) }.buttonStyle(.bordered).controlSize(.small)
                    Button("−100") { vm.adjustSubtitleOffset(by: -100) }.buttonStyle(.bordered).controlSize(.small)
                    Button("+100") { vm.adjustSubtitleOffset(by: 100) }.buttonStyle(.bordered).controlSize(.small)
                    Button("+500") { vm.adjustSubtitleOffset(by: 500) }.buttonStyle(.bordered).controlSize(.small)
                }
                LabeledContent("Size: \(Int(vm.subtitleFontSize)) pt") {
                    Slider(value: $vm.subtitleFontSize, in: 14...38).tint(AIOTheme.accentBright)
                }.font(.system(size: 11))
                LabeledContent("BG: \(Int(vm.subtitleBgOpacity * 100))%") {
                    Slider(value: $vm.subtitleBgOpacity, in: 0...0.95).tint(AIOTheme.accentBright)
                }.font(.system(size: 11))
            }
            .padding(10)
            .aioCard(cornerRadius: 8)

            ScrollView {
                VStack(alignment: .leading, spacing: 6) {
                    Button { vm.selectSubtitleOff() } label: {
                        HStack {
                            Text("Off").font(.system(size: 12))
                            Spacer()
                            if vm.selectedSubtitleID == "off" { Image(systemName: "checkmark").foregroundStyle(AIOTheme.accentBright) }
                        }
                        .padding(8)
                        .aioCard(highlighted: vm.selectedSubtitleID == "off", cornerRadius: 7)
                    }
                    .buttonStyle(.plain)

                    Button { vm.loadExternalSubtitle() } label: {
                        Label(vm.externalSubtitleName ?? "Load External .srt / .vtt…", systemImage: "folder")
                            .font(.system(size: 12, weight: .medium))
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(8)
                            .background(AIOTheme.accentSurface, in: RoundedRectangle(cornerRadius: 7))
                            .overlay(RoundedRectangle(cornerRadius: 7).stroke(AIOTheme.accentBright.opacity(0.4), lineWidth: 1))
                    }
                    .buttonStyle(.plain)

                    VStack(alignment: .leading, spacing: 4) {
                        HStack {
                            Text("Vertical Position")
                                .font(.system(size: 11, weight: .medium))
                                .foregroundStyle(AIOTheme.textSecondary)
                            Spacer()
                            Text("\(Int(vm.subtitleBottomOffset)) pt")
                                .font(.system(size: 10.5, design: .monospaced))
                                .foregroundStyle(AIOTheme.textTertiary)
                        }
                        Slider(value: $vm.subtitleBottomOffset, in: 60...240)
                            .tint(AIOTheme.accentBright)
                    }
                    .padding(.vertical, 4)

                    if let embedded = vm.session?.probe.subtitleStreams, !embedded.isEmpty {
                        Text("EMBEDDED (.MKV)").font(.system(size: 10, weight: .bold)).foregroundStyle(AIOTheme.textTertiary).padding(.top, 6)
                        ForEach(embedded) { sub in
                            Button { vm.selectEmbeddedSubtitle(sub) } label: {
                                HStack {
                                    Text(sub.displayName).font(.system(size: 11.5)).lineLimit(1)
                                    Spacer()
                                    if vm.selectedSubtitleID == "embedded:\(sub.streamIndex)" {
                                        Image(systemName: "checkmark").foregroundStyle(AIOTheme.accentBright)
                                    }
                                }
                                .padding(8)
                                .aioCard(highlighted: vm.selectedSubtitleID == "embedded:\(sub.streamIndex)", cornerRadius: 7)
                            }
                            .buttonStyle(.plain)
                            .disabled(!sub.isTextBased)
                        }
                    }

                    if !vm.addonSubtitles.isEmpty {
                        Text("STREMIO ADDON SUBTITLES").font(.system(size: 10, weight: .bold)).foregroundStyle(AIOTheme.textTertiary).padding(.top, 6)
                        ForEach(vm.addonSubtitles.prefix(40)) { sub in
                            Button { vm.selectAddonSubtitle(sub) } label: {
                                HStack {
                                    Text("\(sub.lang.uppercased()) • \(sub.addonName) (\(sub.format.uppercased()))")
                                        .font(.system(size: 11.5))
                                        .lineLimit(1)
                                    Spacer()
                                    if vm.selectedSubtitleID == "addon:\(sub.id)" {
                                        Image(systemName: "checkmark").foregroundStyle(AIOTheme.accentBright)
                                    }
                                }
                                .padding(8)
                                .aioCard(highlighted: vm.selectedSubtitleID == "addon:\(sub.id)", cornerRadius: 7)
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
            }
        }
        .padding(16)
        .frame(width: 332)
        .frame(maxHeight: .infinity)
        .background(.ultraThinMaterial)
        .background(AIOTheme.sidebar.opacity(0.88))
        .overlay(alignment: .leading) { Rectangle().fill(AIOTheme.border).frame(width: 1) }
    }

}

/// Isolated leaf wrapper that fades top & bottom HUD chrome smoothly without invalidating
/// `PlayerOverlayView` or `AVPlayerView` / `AVPlayerLayer`.
private struct PlayerChromeFader<Content: View>: View {
    @ObservedObject var hudModel: PlayerHUDVisibilityModel
    @ViewBuilder let content: () -> Content

    var body: some View {
        content()
            .opacity(hudModel.isHUDVisible ? 1 : 0)
            .allowsHitTesting(hudModel.isHUDVisible)
            .animation(.easeOut(duration: 0.16), value: hudModel.isHUDVisible)
    }
}

/// Isolated leaf scrubber bar observing `PlaybackClock` (`4 Hz` / `0.25s`) so timeline
/// ticks only redraw this tiny strip and never touch the video layer container.
private struct PlaybackScrubberBar: View {
    @ObservedObject var clock: PlaybackClock
    let chapters: [ChapterInfo]
    let formatTime: (Double) -> String
    let onScrubChange: (Double) -> Void
    let onScrubStart: () -> Void
    let onScrubCommit: (Double) -> Void

    var body: some View {
        HStack(spacing: 10) {
            Text(formatTime(clock.isScrubbing ? clock.scrubValue : clock.currentTime))
                .font(.system(size: 11.5, weight: .medium, design: .monospaced))
                .foregroundStyle(.white.opacity(0.9))
                .frame(width: 58, alignment: .leading)

            ZStack {
                Slider(
                    value: Binding(
                        get: { clock.isScrubbing ? clock.scrubValue : clock.currentTime },
                        set: { val in
                            clock.isScrubbing = true
                            clock.scrubValue = val
                            onScrubChange(val)
                        }
                    ),
                    in: 0...max(clock.duration, 1),
                    onEditingChanged: { editing in
                        if editing {
                            clock.isScrubbing = true
                            clock.scrubValue = clock.currentTime
                            onScrubStart()
                        } else {
                            let target = clock.scrubValue
                            clock.isScrubbing = false
                            onScrubCommit(target)
                        }
                    }
                )
                .tint(AIOTheme.accent)

                if clock.duration > 0 && !chapters.isEmpty {
                    GeometryReader { geo in
                        ForEach(chapters) { chapter in
                            let ratio = min(max(chapter.startSeconds / clock.duration, 0), 1)
                            Rectangle()
                                .fill(Color.white.opacity(0.75))
                                .frame(width: 2, height: 9)
                                .position(x: geo.size.width * ratio, y: geo.size.height / 2)
                                .help("\(chapter.title) (\(formatTime(chapter.startSeconds)))")
                        }
                    }
                    .allowsHitTesting(false)
                }
            }
            .frame(height: 18)

            let remaining = max(0, clock.duration - (clock.isScrubbing ? clock.scrubValue : clock.currentTime))
            Text(clock.duration > 0 ? "-\(formatTime(remaining))" : formatTime(clock.duration))
                .font(.system(size: 11.5, weight: .medium, design: .monospaced))
                .foregroundStyle(AIOTheme.textSecondary)
                .frame(width: 64, alignment: .trailing)
        }
    }
}
