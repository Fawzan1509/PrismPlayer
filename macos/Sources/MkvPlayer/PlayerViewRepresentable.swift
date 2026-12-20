import AVKit
import SwiftUI

struct PlayerViewRepresentable: NSViewRepresentable, Equatable {
    let player: AVPlayer
    var aspectMode: VideoAspectMode = .fit
    var isHDR: Bool = false

    static func == (lhs: PlayerViewRepresentable, rhs: PlayerViewRepresentable) -> Bool {
        lhs.player === rhs.player && lhs.aspectMode == rhs.aspectMode && lhs.isHDR == rhs.isHDR
    }

    func makeNSView(context: Context) -> AVPlayerView {
        let view = AVPlayerView()
        view.player = player
        view.controlsStyle = .none
        view.videoGravity = gravity(for: aspectMode)
        view.allowsPictureInPicturePlayback = true
        view.showsFullScreenToggleButton = false
        view.wantsLayer = true
        view.layer?.backgroundColor = NSColor.black.cgColor
        applyDynamicRange(to: view.layer, isHDR: isHDR)
        return view
    }

    func updateNSView(_ nsView: AVPlayerView, context: Context) {
        if nsView.player !== player {
            nsView.player = player
        }
        let targetGravity = gravity(for: aspectMode)
        if nsView.videoGravity != targetGravity {
            nsView.videoGravity = targetGravity
        }
        applyDynamicRange(to: nsView.layer, isHDR: isHDR)
        // Only touch sublayerTransform when the zoom scale actually changes so periodic HUD
        // ticks never trigger layer/layout invalidation on the hardware video surface.
        if let layer = nsView.layer {
            let scale: CGFloat = aspectMode == .zoom ? 1.18 : 1.0
            if abs(layer.sublayerTransform.m11 - scale) > 0.001 {
                CATransaction.begin()
                CATransaction.setDisableActions(true)
                layer.sublayerTransform = CATransform3DMakeScale(scale, scale, 1.0)
                CATransaction.commit()
            }
        }
    }

    private func applyDynamicRange(to rootLayer: CALayer?, isHDR: Bool) {
        guard let rootLayer else { return }
        if #available(macOS 26.0, *) {
            let desired: CALayer.DynamicRange = isHDR ? .high : .standard
            func walk(_ layer: CALayer) {
                if layer is AVPlayerLayer {
                    if layer.preferredDynamicRange != desired {
                        layer.preferredDynamicRange = desired
                    }
                }
                if let subs = layer.sublayers {
                    for s in subs { walk(s) }
                }
            }
            if rootLayer.preferredDynamicRange != desired {
                rootLayer.preferredDynamicRange = desired
            }
            walk(rootLayer)
        }
    }

    private func gravity(for mode: VideoAspectMode) -> AVLayerVideoGravity {
        switch mode {
        case .fit: return .resizeAspect
        case .fill, .zoom: return .resizeAspectFill
        case .ratio16x9, .ratio21x9: return .resize
        }
    }
}
