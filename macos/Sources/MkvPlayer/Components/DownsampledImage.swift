import AppKit
import CryptoKit
import ImageIO
import SwiftUI

/// Cost-bounded memory (`NSCache`) + 250 MB LRU disk cache image pipeline using
/// off-main-thread `CGImageSourceCreateThumbnailAtIndex` downsampled to exact rendered pixels.
final class ImagePipeline: @unchecked Sendable {
    static let shared = ImagePipeline()

    private let memoryCache = NSCache<NSString, NSImage>()
    private let diskDir: URL
    private let maxDiskBytes: Int64 = 250 * 1024 * 1024
    private let urlSession: URLSession
    private let ioQueue = DispatchQueue(label: "com.prismplayer.imagepipeline", qos: .userInitiated, attributes: .concurrent)

    private init() {
        memoryCache.totalCostLimit = 120 * 1024 * 1024 // 120 MB RAM cap
        let caches = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first
            ?? URL(fileURLWithPath: NSTemporaryDirectory())
        diskDir = caches.appendingPathComponent("PrismPlayer/Images", isDirectory: true)
        try? FileManager.default.createDirectory(at: diskDir, withIntermediateDirectories: true)

        let cfg = URLSessionConfiguration.default
        cfg.timeoutIntervalForRequest = 15
        cfg.timeoutIntervalForResource = 30
        cfg.urlCache = nil // we manage our own bounded LRU disk cache
        urlSession = URLSession(configuration: cfg)

        // Opportunistic background LRU trim on startup.
        ioQueue.async(flags: .barrier) { [diskDir, maxDiskBytes] in
            Self.trimDiskCache(dir: diskDir, maxBytes: maxDiskBytes)
        }
    }

    func loadImage(url: URL, targetPixelSize: CGFloat) async -> NSImage? {
        let clampedPx = max(64, min(2048, Int(targetPixelSize.rounded(.up))))
        let key = "\(url.absoluteString)#\(clampedPx)" as NSString

        if let cached = memoryCache.object(forKey: key) {
            return cached
        }

        let fileURL = diskFileURL(for: url)
        if let diskData = await readDisk(fileURL: fileURL) {
            if let img = await downsample(data: diskData, maxPixelSize: clampedPx) {
                let cost = estimateCost(img)
                memoryCache.setObject(img, forKey: key, cost: cost)
                return img
            }
        }

        if Task.isCancelled { return nil }

        do {
            let (data, resp) = try await urlSession.data(from: url)
            if Task.isCancelled { return nil }
            guard let http = resp as? HTTPURLResponse, (200...299).contains(http.statusCode), !data.isEmpty else {
                return nil
            }
            writeDiskAsync(data: data, to: fileURL)
            guard let img = await downsample(data: data, maxPixelSize: clampedPx) else {
                return nil
            }
            let cost = estimateCost(img)
            memoryCache.setObject(img, forKey: key, cost: cost)
            return img
        } catch {
            return nil
        }
    }

    private func diskFileURL(for url: URL) -> URL {
        let digest = SHA256.hash(data: Data(url.absoluteString.utf8))
        let hex = digest.map { String(format: "%02x", $0) }.joined()
        return diskDir.appendingPathComponent(hex)
    }

    private func readDisk(fileURL: URL) async -> Data? {
        await withCheckedContinuation { cont in
            ioQueue.async {
                guard let data = try? Data(contentsOf: fileURL), !data.isEmpty else {
                    cont.resume(returning: nil)
                    return
                }
                // Touch mtime for LRU tracking.
                try? FileManager.default.setAttributes(
                    [.modificationDate: Date()],
                    ofItemAtPath: fileURL.path
                )
                cont.resume(returning: data)
            }
        }
    }

    private func writeDiskAsync(data: Data, to fileURL: URL) {
        let dir = diskDir
        let limit = maxDiskBytes
        ioQueue.async(flags: .barrier) {
            try? data.write(to: fileURL, options: .atomic)
            // Trim occasionally when writing new files.
            if Int.random(in: 0..<12) == 0 {
                Self.trimDiskCache(dir: dir, maxBytes: limit)
            }
        }
    }

    private func downsample(data: Data, maxPixelSize: Int) async -> NSImage? {
        await withCheckedContinuation { cont in
            ioQueue.async {
                let sourceOpts: [CFString: Any] = [kCGImageSourceShouldCache: false]
                guard let src = CGImageSourceCreateWithData(data as CFData, sourceOpts as CFDictionary) else {
                    cont.resume(returning: nil)
                    return
                }
                let thumbOpts: [CFString: Any] = [
                    kCGImageSourceCreateThumbnailFromImageAlways: true,
                    kCGImageSourceShouldCacheImmediately: true,
                    kCGImageSourceCreateThumbnailWithTransform: true,
                    kCGImageSourceThumbnailMaxPixelSize: maxPixelSize,
                ]
                guard let cg = CGImageSourceCreateThumbnailAtIndex(src, 0, thumbOpts as CFDictionary) else {
                    cont.resume(returning: nil)
                    return
                }
                let img = NSImage(cgImage: cg, size: NSSize(width: cg.width, height: cg.height))
                cont.resume(returning: img)
            }
        }
    }

    private func estimateCost(_ img: NSImage) -> Int {
        guard let cg = img.cgImage(forProposedRect: nil, context: nil, hints: nil) else {
            return 256 * 1024
        }
        return max(1024, cg.bytesPerRow * cg.height)
    }

    private static func trimDiskCache(dir: URL, maxBytes: Int64) {
        let fm = FileManager.default
        let keys: [URLResourceKey] = [.contentModificationDateKey, .fileSizeKey, .isRegularFileKey]
        guard let urls = try? fm.contentsOfDirectory(at: dir, includingPropertiesForKeys: keys) else {
            return
        }
        var items: [(url: URL, size: Int64, mtime: Date)] = []
        var total: Int64 = 0
        for u in urls {
            guard let vals = try? u.resourceValues(forKeys: Set(keys)), vals.isRegularFile == true else {
                continue
            }
            let sz = Int64(vals.fileSize ?? 0)
            total += sz
            items.append((u, sz, vals.contentModificationDate ?? .distantPast))
        }
        guard total > maxBytes else { return }
        items.sort { $0.mtime < $1.mtime }
        for item in items {
            if total <= maxBytes { break }
            try? fm.removeItem(at: item.url)
            total -= item.size
        }
    }
}

@MainActor
private final class DownsampledImageLoader: ObservableObject {
    @Published var image: NSImage?
    private var currentURL: URL?
    private var loadTask: Task<Void, Never>?

    func load(url: URL?, maxPointDimension: CGFloat) {
        if url == currentURL && image != nil {
            return
        }
        loadTask?.cancel()
        loadTask = nil
        currentURL = url
        guard let url else {
            image = nil
            return
        }
        let scale = NSScreen.main?.backingScaleFactor ?? 2.0
        let px = maxPointDimension * scale
        loadTask = Task { [weak self] in
            let fetched = await ImagePipeline.shared.loadImage(url: url, targetPixelSize: px)
            if !Task.isCancelled {
                self?.image = fetched
            }
        }
    }

    func cancel() {
        loadTask?.cancel()
        loadTask = nil
    }

    deinit {
        loadTask?.cancel()
    }
}

/// Drop-in replacement for `AsyncImage` that decodes and downsamples off the main thread
/// and cancels automatically when the view leaves the viewport.
struct DownsampledImage<Placeholder: View>: View {
    let url: URL?
    let maxPointDimension: CGFloat
    var contentMode: ContentMode = .fill
    let placeholder: () -> Placeholder

    @StateObject private var loader = DownsampledImageLoader()

    init(
        url: URL?,
        maxPointDimension: CGFloat,
        contentMode: ContentMode = .fill,
        @ViewBuilder placeholder: @escaping () -> Placeholder
    ) {
        self.url = url
        self.maxPointDimension = maxPointDimension
        self.contentMode = contentMode
        self.placeholder = placeholder
    }

    var body: some View {
        Group {
            if let img = loader.image {
                Image(nsImage: img)
                    .resizable()
                    .aspectRatio(contentMode: contentMode)
            } else {
                placeholder()
            }
        }
        .onAppear {
            loader.load(url: url, maxPointDimension: maxPointDimension)
        }
        .onChange(of: url) { _, next in
            loader.load(url: next, maxPointDimension: maxPointDimension)
        }
        .onDisappear {
            loader.cancel()
        }
    }
}
