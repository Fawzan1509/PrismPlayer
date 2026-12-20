import AppKit
import SwiftUI

/// Lightweight always-on-top floating mini player panel so users can browse
/// Home / Search / Details while playback continues smoothly.
@MainActor
final class MiniPlayerController {
    private var panel: NSPanel?
    var onExpand: (() -> Void)?

    func show(playerVM: PlayerViewModel) {
        if let panel {
            panel.orderFront(nil)
            return
        }

        let content = MiniPlayerContentView(vm: playerVM) { [weak self] in
            self?.onExpand?()
        } onClose: { [weak self] in
            playerVM.stopAndClear()
            self?.close()
        }

        let hosting = NSHostingView(rootView: content)
        let panel = NSPanel(
            contentRect: NSRect(x: 120, y: 120, width: 380, height: 224),
            styleMask: [.titled, .closable, .resizable, .fullSizeContentView, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        panel.titleVisibility = .hidden
        panel.titlebarAppearsTransparent = true
        panel.isFloatingPanel = true
        panel.level = .floating
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        panel.isMovableByWindowBackground = true
        panel.backgroundColor = .black
        panel.contentView = hosting
        panel.aspectRatio = NSSize(width: 16, height: 9)
        panel.orderFront(nil)
        self.panel = panel
    }

    func close() {
        panel?.close()
        panel = nil
    }
}

private struct MiniPlayerContentView: View {
    @ObservedObject var vm: PlayerViewModel
    let onExpand: () -> Void
    let onClose: () -> Void

    var body: some View {
        ZStack {
            PlayerViewRepresentable(player: vm.player)
                .ignoresSafeArea()

            VStack {
                HStack {
                    Text(vm.context.title)
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.white)
                        .lineLimit(1)
                        .padding(.horizontal, 8)
                        .padding(.vertical, 3)
                        .background(Color.black.opacity(0.6), in: Capsule())
                    Spacer()
                    Button(action: onExpand) {
                        Image(systemName: "arrow.up.left.and.arrow.down.right")
                            .font(.caption.weight(.bold))
                            .foregroundStyle(.white)
                            .padding(6)
                            .background(Color.black.opacity(0.6), in: Circle())
                    }
                    .buttonStyle(.plain)
                    .help("Expand to full player")

                    Button(action: onClose) {
                        Image(systemName: "xmark")
                            .font(.caption.weight(.bold))
                            .foregroundStyle(.white)
                            .padding(6)
                            .background(Color.black.opacity(0.6), in: Circle())
                    }
                    .buttonStyle(.plain)
                    .help("Stop & close")
                }
                .padding(8)

                Spacer()

                HStack(spacing: 14) {
                    Button { vm.skip(by: -10) } label: {
                        Image(systemName: "gobackward.10")
                    }
                    Button { vm.togglePlayPause() } label: {
                        Image(systemName: vm.isPlaying ? "pause.fill" : "play.fill")
                    }
                    Button { vm.skip(by: 10) } label: {
                        Image(systemName: "goforward.10")
                    }
                }
                .font(.callout)
                .foregroundStyle(.white)
                .padding(.horizontal, 14)
                .padding(.vertical, 6)
                .background(Color.black.opacity(0.65), in: Capsule())
                .buttonStyle(.plain)
                .padding(.bottom, 10)
            }
        }
        .background(Color.black)
    }
}
