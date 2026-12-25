import AppKit
import CryptoKit
import Foundation
import MkvPlayerCore
import SwiftUI

enum UpdatePhase: Equatable {
    case idle
    case checking
    case available
    case downloading
    case verifying
    case preparing
    case installing
    case failed(String)
}

struct AvailableUpdate: Equatable {
    let tag: String
    let version: String
    let title: String
    let notes: String
    let releasePageURL: URL
    let assetName: String?
    let assetURL: URL?
    let assetSize: Int64
    let digest: String?

    var isZip: Bool {
        assetName?.lowercased().hasSuffix(".zip") ?? false
    }
}

enum UpdaterError: LocalizedError {
    case invalidResponse
    case httpStatus(Int)
    case repoUnavailable(String)
    case invalidReleaseTag(String)
    case noAsset
    case downloadFailed
    case unsupportedDigest
    case checksumMismatch(expected: String, actual: String)
    case stagingFailed(String)
    case commandFailed(String)
    case notWritable

    var errorDescription: String? {
        switch self {
        case .invalidResponse:
            return "The update server returned an invalid response."
        case .httpStatus(let code):
            return "The update server returned HTTP \(code)."
        case .repoUnavailable(let repo):
            return "Could not access releases for \(repo) (HTTP 404). The repository may be private or unreachable."
        case .invalidReleaseTag(let tag):
            return "The latest release has an invalid version tag: \(tag)"
        case .noAsset:
            return "The latest release has no downloadable macOS asset."
        case .downloadFailed:
            return "The update download did not complete."
        case .unsupportedDigest:
            return "The release asset uses an unsupported checksum format."
        case .checksumMismatch:
            return "The downloaded update failed its SHA-256 checksum check. It was not installed."
        case .stagingFailed(let message):
            return message
        case .commandFailed(let message):
            return message
        case .notWritable:
            return "PrismPlayer cannot replace the current app bundle because its folder is not writable. Download the update from the release page."
        }
    }
}

@MainActor
final class AppUpdater: ObservableObject {
    static let repoSlug = "Fawzan1509/PrismPlayer"
    static let releasesListURL = URL(string: "https://api.github.com/repos/Fawzan1509/PrismPlayer/releases?per_page=10")!
    static let releasePageURL = URL(string: "https://github.com/Fawzan1509/PrismPlayer/releases")!
    private static let autoCheckKey = "com.prismplayer.autoCheckUpdates"
    private static let includePrereleasesKey = "com.prismplayer.includePrereleases"
    private static let skippedVersionKey = "com.prismplayer.skippedUpdateVersion"

    @Published var autoCheckEnabled: Bool {
        didSet {
            UserDefaults.standard.set(autoCheckEnabled, forKey: Self.autoCheckKey)
        }
    }
    @Published var includePrereleases: Bool {
        didSet {
            UserDefaults.standard.set(includePrereleases, forKey: Self.includePrereleasesKey)
        }
    }
    @Published private(set) var skippedVersion: String?
    @Published private(set) var availableUpdate: AvailableUpdate?
    @Published private(set) var phase: UpdatePhase = .idle
    @Published private(set) var isChecking = false
    @Published private(set) var showPrompt = false
    @Published private(set) var downloadFraction: Double = 0
    @Published private(set) var downloadedBytes: Int64 = 0
    @Published private(set) var expectedBytes: Int64 = 0
    @Published private(set) var statusText = ""
    @Published private(set) var lastError: String?
    @Published private(set) var lastCheckSummary = "Not checked yet."
    @Published private(set) var fallbackToReleasePage = false

    var onPrepareTermination: (@MainActor () -> Void)?

    private var checkTask: Task<Void, Never>?
    private var installTask: Task<Void, Never>?
    private var didAutoCheck = false

    init() {
        let defaults = UserDefaults.standard
        if defaults.object(forKey: Self.autoCheckKey) == nil {
            self.autoCheckEnabled = true
        } else {
            self.autoCheckEnabled = defaults.bool(forKey: Self.autoCheckKey)
        }
        let detectedVersion: String = {
            if let value = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String {
                let trimmed = value.trimmingCharacters(in: .whitespacesAndNewlines)
                if !trimmed.isEmpty { return trimmed }
            }
            return "0.2.0"
        }()
        if defaults.object(forKey: Self.includePrereleasesKey) == nil {
            self.includePrereleases = ReleaseSelector.defaultIncludePrereleases(forVersion: detectedVersion)
        } else {
            self.includePrereleases = defaults.bool(forKey: Self.includePrereleasesKey)
        }
        self.skippedVersion = defaults.string(forKey: Self.skippedVersionKey)
    }

    var currentVersion: String {
        if let value = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String {
            let trimmed = value.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty { return trimmed }
        }
        return "0.2.0"
    }

    var isBusy: Bool {
        switch phase {
        case .downloading, .verifying, .preparing, .installing:
            return true
        default:
            return false
        }
    }

    var isInstalling: Bool {
        phase == .installing
    }

    var isDownloading: Bool {
        phase == .downloading
    }

    var showsProgress: Bool {
        switch phase {
        case .downloading, .verifying, .preparing, .installing:
            return true
        default:
            return false
        }
    }

    var progressFraction: Double {
        switch phase {
        case .downloading:
            return min(1, max(0, downloadFraction))
        case .verifying, .preparing, .installing:
            return 1
        default:
            return 0
        }
    }

    var progressPercent: Int {
        Int((progressFraction * 100).rounded())
    }

    // MARK: - Checking

    func checkAutomaticallyOnLaunchIfNeeded() {
        guard !didAutoCheck else { return }
        didAutoCheck = true
        guard autoCheckEnabled else { return }
        checkForUpdates(manual: false)
    }

    func checkForUpdates(manual: Bool) {
        guard !isChecking, !isBusy else { return }
        checkTask?.cancel()
        isChecking = true
        lastError = nil
        lastCheckSummary = "Checking for updates…"
        checkTask = Task { [weak self] in
            guard let self else { return }
            do {
                let release = try await self.fetchLatestRelease()
                try Task.checkCancellation()
                self.isChecking = false
                if let release {
                    self.handle(release: release, manual: manual)
                } else {
                    self.availableUpdate = nil
                    self.phase = .idle
                    self.fallbackToReleasePage = false
                    let msg = "No releases published yet (you're on \(self.currentVersion))"
                    self.lastCheckSummary = msg
                    if manual {
                        self.presentAlert(title: "No Releases Yet", text: msg)
                    }
                }
            } catch is CancellationError {
                self.isChecking = false
            } catch {
                self.isChecking = false
                let message = error.localizedDescription
                self.lastError = message
                self.lastCheckSummary = "Update check failed."
                if manual {
                    self.presentAlert(title: "Update Check Failed", text: message)
                }
            }
        }
    }

    private func handle(release: GitHubRelease, manual: Bool) {
        guard let candidate = SemanticVersion(parsing: release.tagName) else {
            let message = UpdaterError.invalidReleaseTag(release.tagName).localizedDescription
            lastError = message
            lastCheckSummary = "Update check failed."
            if manual {
                presentAlert(title: "Update Check Failed", text: message)
            }
            return
        }

        let current = SemanticVersion(parsing: currentVersion) ?? SemanticVersion(major: 0, minor: 0, patch: 0)
        guard candidate > current else {
            availableUpdate = nil
            phase = .idle
            fallbackToReleasePage = false
            lastCheckSummary = "PrismPlayer \(currentVersion) is up to date."
            if manual {
                presentAlert(
                    title: "You're Up to Date",
                    text: "PrismPlayer \(currentVersion) is the latest version."
                )
            }
            return
        }

        let asset = Self.selectAsset(from: release.assets)
        let tag = release.tagName.trimmingCharacters(in: .whitespacesAndNewlines)
        let pageURL = release.htmlURL ?? Self.releasePageURL
        let update = AvailableUpdate(
            tag: tag,
            version: candidate.description,
            title: release.name?.trimmingCharacters(in: .whitespacesAndNewlines).nilIfEmpty ?? "PrismPlayer \(candidate.description)",
            notes: release.body?.trimmingCharacters(in: .whitespacesAndNewlines) ?? "",
            releasePageURL: pageURL,
            assetName: asset?.name,
            assetURL: asset?.browserDownloadURL,
            assetSize: asset?.size ?? 0,
            digest: asset?.digest
        )
        availableUpdate = update
        phase = .available
        fallbackToReleasePage = asset == nil
        lastError = nil
        statusText = ""

        if !manual, skippedVersion == update.version {
            lastCheckSummary = "Update \(update.version) is available (skipped)."
            return
        }
        lastCheckSummary = "Update \(update.version) is available."
        showPrompt = true
    }

    private func fetchLatestRelease() async throws -> GitHubRelease? {
        var request = URLRequest(url: Self.releasesListURL, timeoutInterval: 20)
        request.setValue("application/vnd.github+json", forHTTPHeaderField: "Accept")
        request.setValue("PrismPlayer/\(currentVersion)", forHTTPHeaderField: "User-Agent")
        request.setValue("2022-11-28", forHTTPHeaderField: "X-GitHub-Api-Version")
        let (data, response) = try await URLSession.shared.data(for: request)
        guard let http = response as? HTTPURLResponse else {
            throw UpdaterError.invalidResponse
        }
        if http.statusCode == 404 {
            throw UpdaterError.repoUnavailable(Self.repoSlug)
        }
        guard (200..<300).contains(http.statusCode) else {
            throw UpdaterError.httpStatus(http.statusCode)
        }
        let releases = try JSONDecoder().decode([GitHubRelease].self, from: data)
        return ReleaseSelector.selectLatest(
            from: releases,
            includePrereleases: includePrereleases
        ) { ($0.tagName, $0.draft, $0.prerelease) }
    }

    private static func selectAsset(from assets: [GitHubAsset]) -> GitHubAsset? {
        let named = assets.filter { asset in
            let lower = asset.name.lowercased()
            return lower.contains("prismplayer") && !lower.hasSuffix(".sha256") && !lower.hasSuffix(".txt")
        }
        let pool = named.isEmpty ? assets : named
        let zips = pool.filter { $0.name.lowercased().hasSuffix(".zip") }
        if let preferredZip = zips.first(where: { $0.name.lowercased().contains("arm64") }) ?? zips.first {
            return preferredZip
        }
        let dmgs = pool.filter { $0.name.lowercased().hasSuffix(".dmg") }
        if let preferredDMG = dmgs.first(where: { $0.name.lowercased().contains("arm64") }) ?? dmgs.first {
            return preferredDMG
        }
        return nil
    }

    // MARK: - Prompt Actions

    func remindMeLater() {
        guard !isInstalling else { return }
        installTask?.cancel()
        installTask = nil
        showPrompt = false
        resetDownloadState()
    }

    func skipCurrentVersion() {
        guard !isInstalling, let update = availableUpdate else { return }
        installTask?.cancel()
        installTask = nil
        skippedVersion = update.version
        UserDefaults.standard.set(update.version, forKey: Self.skippedVersionKey)
        showPrompt = false
        resetDownloadState()
        phase = .idle
        lastCheckSummary = "Version \(update.version) skipped."
    }

    func clearSkippedVersion() {
        skippedVersion = nil
        UserDefaults.standard.removeObject(forKey: Self.skippedVersionKey)
    }

    func openReleasePage() {
        NSWorkspace.shared.open(availableUpdate?.releasePageURL ?? Self.releasePageURL)
    }

    func presentPromptIfAvailable() {
        guard availableUpdate != nil, !isBusy else { return }
        showPrompt = true
    }

    private func resetDownloadState() {
        downloadFraction = 0
        downloadedBytes = 0
        lastError = nil
        fallbackToReleasePage = availableUpdate?.assetURL == nil
        phase = availableUpdate == nil ? .idle : .available
        statusText = ""
    }

    // MARK: - Install

    func installAndRelaunch() {
        guard let update = availableUpdate, !isBusy else { return }
        guard update.assetURL != nil, update.assetName != nil else {
            fallbackToReleasePage = true
            lastError = UpdaterError.noAsset.localizedDescription
            phase = .failed(UpdaterError.noAsset.localizedDescription)
            return
        }
        installTask?.cancel()
        installTask = Task { [weak self] in
            await self?.performInstall(update)
        }
    }

    private func performInstall(_ update: AvailableUpdate) async {
        guard let assetURL = update.assetURL, let assetName = update.assetName else {
            fallbackToReleasePage = true
            lastError = UpdaterError.noAsset.localizedDescription
            phase = .failed(UpdaterError.noAsset.localizedDescription)
            return
        }

        let fm = FileManager.default
        let tempDir = fm.temporaryDirectory
            .appendingPathComponent("PrismPlayerUpdate-\(UUID().uuidString)", isDirectory: true)
        var keepTemp = false
        defer {
            if !keepTemp {
                try? fm.removeItem(at: tempDir)
            }
        }

        lastError = nil
        fallbackToReleasePage = false
        downloadFraction = 0
        downloadedBytes = 0
        expectedBytes = max(0, update.assetSize)

        do {
            try fm.createDirectory(at: tempDir, withIntermediateDirectories: true)
            let safeName = assetName
                .replacingOccurrences(of: "/", with: "_")
                .replacingOccurrences(of: ":", with: "_")
            let downloadedURL = tempDir.appendingPathComponent(safeName.isEmpty ? "PrismPlayer-update" : safeName)

            phase = .downloading
            statusText = "Downloading update…"
            try await download(assetURL, to: downloadedURL, expectedSize: update.assetSize)
            try Task.checkCancellation()

            phase = .verifying
            statusText = "Verifying checksum…"
            if let rawDigest = update.digest?.trimmingCharacters(in: .whitespacesAndNewlines), !rawDigest.isEmpty {
                guard let expected = UpdateDigest.normalizedExpected(rawDigest) else {
                    throw UpdaterError.unsupportedDigest
                }
                let actual = try Self.sha256Hex(of: downloadedURL)
                guard UpdateDigest.matches(expectedDigest: expected, actualHex: actual) else {
                    throw UpdaterError.checksumMismatch(expected: expected, actual: actual)
                }
            }

            try Task.checkCancellation()
            phase = .preparing
            statusText = "Preparing update…"
            let stagedApp = try stageApp(from: downloadedURL, isZip: update.isZip, in: tempDir)
            _ = try? Self.runCommandRaw("/usr/bin/xattr", ["-dr", "com.apple.quarantine", stagedApp.path])
            try Task.checkCancellation()

            let targetApp = try resolveTargetApp()
            let scriptURL = try writeHelperScript(stagedApp: stagedApp, targetApp: targetApp, tempDir: tempDir)
            try Task.checkCancellation()

            let helper = Process()
            helper.executableURL = URL(fileURLWithPath: "/usr/bin/nohup")
            helper.arguments = ["/bin/bash", scriptURL.path]
            helper.standardInput = FileHandle.nullDevice
            helper.standardOutput = FileHandle.nullDevice
            helper.standardError = FileHandle.nullDevice
            try helper.run()
            keepTemp = true

            phase = .installing
            statusText = "Installing and relaunching…"
            onPrepareTermination?()
            try? await Task.sleep(nanoseconds: 200_000_000)
            NSApp.terminate(nil)
        } catch {
            if Task.isCancelled || (error as? URLError)?.code == .cancelled {
                resetDownloadState()
                return
            }
            let message = error.localizedDescription
            lastError = message
            phase = .failed(message)
            statusText = "Update failed"
            fallbackToReleasePage = true
            lastCheckSummary = "Update failed."
        }
    }

    private func download(_ url: URL, to destination: URL, expectedSize: Int64) async throws {
        var request = URLRequest(url: url)
        request.setValue("PrismPlayer/\(currentVersion)", forHTTPHeaderField: "User-Agent")
        request.setValue("application/octet-stream", forHTTPHeaderField: "Accept")

        let downloader = UpdateDownloader(destination: destination, expectedSize: expectedSize) { [weak self] fraction, written, total in
            Task { @MainActor [weak self] in
                guard let self, self.isDownloading else { return }
                self.downloadFraction = max(self.downloadFraction, min(1, fraction))
                self.downloadedBytes = written
                if total > 0 { self.expectedBytes = total }
            }
        }
        _ = try await downloader.start(request: request)
        downloadFraction = 1
    }

    private func stageApp(from downloaded: URL, isZip: Bool, in tempDir: URL) throws -> URL {
        let fm = FileManager.default
        let stagedDir = tempDir.appendingPathComponent("Staged", isDirectory: true)
        try? fm.removeItem(at: stagedDir)
        try fm.createDirectory(at: stagedDir, withIntermediateDirectories: true)
        let stagedApp = stagedDir.appendingPathComponent("PrismPlayer.app", isDirectory: true)

        if isZip {
            let extractDir = tempDir.appendingPathComponent("Extracted", isDirectory: true)
            try? fm.removeItem(at: extractDir)
            try fm.createDirectory(at: extractDir, withIntermediateDirectories: true)
            try Self.runCommand("/usr/bin/ditto", ["-x", "-k", downloaded.path, extractDir.path])
            guard let app = Self.findPrismPlayerApp(in: extractDir) else {
                throw UpdaterError.stagingFailed("PrismPlayer.app was not found in the update archive.")
            }
            try Self.runCommand("/usr/bin/ditto", [app.path, stagedApp.path])
        } else {
            let mountDir = tempDir.appendingPathComponent("Mount", isDirectory: true)
            try? fm.removeItem(at: mountDir)
            try fm.createDirectory(at: mountDir, withIntermediateDirectories: true)
            try Self.runCommand(
                "/usr/bin/hdiutil",
                ["attach", "-nobrowse", "-quiet", "-readonly", "-mountpoint", mountDir.path, downloaded.path]
            )
            defer {
                _ = try? Self.runCommandRaw("/usr/bin/hdiutil", ["detach", mountDir.path, "-quiet"])
            }
            guard let app = Self.findPrismPlayerApp(in: mountDir) else {
                throw UpdaterError.stagingFailed("PrismPlayer.app was not found in the update disk image.")
            }
            try Self.runCommand("/usr/bin/ditto", [app.path, stagedApp.path])
        }

        let executable = stagedApp.appendingPathComponent("Contents/MacOS/PrismPlayer")
        guard fm.fileExists(atPath: stagedApp.path), fm.isExecutableFile(atPath: executable.path) else {
            throw UpdaterError.stagingFailed("The staged PrismPlayer.app bundle is incomplete.")
        }
        return stagedApp
    }

    private static func findPrismPlayerApp(in root: URL) -> URL? {
        let fm = FileManager.default
        let direct = root.appendingPathComponent("PrismPlayer.app", isDirectory: true)
        if fm.fileExists(atPath: direct.path) { return direct }
        guard let enumerator = fm.enumerator(
            at: root,
            includingPropertiesForKeys: [.isDirectoryKey],
            options: [.skipsHiddenFiles]
        ) else {
            return nil
        }
        for case let url as URL in enumerator {
            if url.lastPathComponent == "PrismPlayer.app", url.pathExtension == "app" {
                return url
            }
        }
        return nil
    }

    private func resolveTargetApp() throws -> URL {
        let fm = FileManager.default
        let running = Bundle.main.bundleURL
        if running.pathExtension == "app" {
            // Prefer replacing the running app in place when its folder is writable.
            // If it is not writable (for example, launched from a read-only DMG or
            // App Translocation), use the Open Release Page fallback instead.
            if fm.isWritableFile(atPath: running.deletingLastPathComponent().path) {
                return running
            }
            throw UpdaterError.notWritable
        }
        let applications = URL(fileURLWithPath: "/Applications/PrismPlayer.app", isDirectory: true)
        if fm.isWritableFile(atPath: applications.deletingLastPathComponent().path) {
            return applications
        }
        throw UpdaterError.notWritable
    }

    private func writeHelperScript(stagedApp: URL, targetApp: URL, tempDir: URL) throws -> URL {
        let scriptURL = tempDir.appendingPathComponent("install-update.sh")
        let pid = ProcessInfo.processInfo.processIdentifier
        let logPath = tempDir.appendingPathComponent("install.log").path
        let script = """
        #!/bin/bash
        set -u
        OLD_PID=\(pid)
        STAGED=\(Self.shellQuote(stagedApp.path))
        TARGET=\(Self.shellQuote(targetApp.path))
        TEMP=\(Self.shellQuote(tempDir.path))
        LOG=\(Self.shellQuote(logPath))
        BACKUP="${TARGET}.prismplayer-old-$$"

        # Wait up to 20 seconds for the running app to exit cleanly.
        for _ in $(seq 1 200); do
          if ! kill -0 "$OLD_PID" 2>/dev/null; then break; fi
          sleep 0.1
        done
        sleep 0.4

        rm -rf "$BACKUP" >/dev/null 2>&1
        if [ -d "$TARGET" ]; then
          if ! mv "$TARGET" "$BACKUP" >>"$LOG" 2>&1; then
            /usr/bin/open "$TARGET" >/dev/null 2>&1
            exit 1
          fi
        fi

        if /usr/bin/ditto "$STAGED" "$TARGET" >>"$LOG" 2>&1; then
          /usr/bin/xattr -dr com.apple.quarantine "$TARGET" >/dev/null 2>&1 || true
          rm -rf "$BACKUP" >>"$LOG" 2>&1
          /usr/bin/open "$TARGET"
        else
          rm -rf "$TARGET" >>"$LOG" 2>&1
          mv "$BACKUP" "$TARGET" >>"$LOG" 2>&1
          /usr/bin/open "$TARGET" >/dev/null 2>&1
        fi

        rm -rf "$TEMP" >/dev/null 2>&1
        """
        try script.write(to: scriptURL, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: scriptURL.path)
        return scriptURL
    }

    // MARK: - Helpers

    private static func sha256Hex(of url: URL) throws -> String {
        let handle = try FileHandle(forReadingFrom: url)
        defer { try? handle.close() }
        var hasher = SHA256()
        while true {
            let data = try handle.read(upToCount: 1024 * 1024) ?? Data()
            if data.isEmpty { break }
            hasher.update(data: data)
        }
        let digest = hasher.finalize()
        return UpdateDigest.hexString(digest)
    }

    @discardableResult
    private static func runCommandRaw(_ path: String, _ arguments: [String]) throws -> Int32 {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: path)
        process.arguments = arguments
        process.standardInput = FileHandle.nullDevice
        process.standardOutput = FileHandle.nullDevice
        process.standardError = FileHandle.nullDevice
        try process.run()
        process.waitUntilExit()
        return process.terminationStatus
    }

    private static func runCommand(_ path: String, _ arguments: [String]) throws {
        let status = try runCommandRaw(path, arguments)
        guard status == 0 else {
            let name = URL(fileURLWithPath: path).lastPathComponent
            throw UpdaterError.commandFailed("\(name) exited with status \(status).")
        }
    }

    private static func shellQuote(_ value: String) -> String {
        "'" + value.replacingOccurrences(of: "'", with: "'\\''") + "'"
    }

    private func presentAlert(title: String, text: String) {
        let alert = NSAlert()
        alert.messageText = title
        alert.informativeText = text
        alert.alertStyle = .informational
        alert.addButton(withTitle: "OK")
        alert.runModal()
    }
}

private extension String {
    var nilIfEmpty: String? {
        isEmpty ? nil : self
    }
}

private struct GitHubRelease: Decodable {
    let tagName: String
    let name: String?
    let body: String?
    let htmlURL: URL?
    let draft: Bool
    let prerelease: Bool
    let assets: [GitHubAsset]

    enum CodingKeys: String, CodingKey {
        case tagName = "tag_name"
        case name
        case body
        case htmlURL = "html_url"
        case draft
        case prerelease
        case assets
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.tagName = try c.decode(String.self, forKey: .tagName)
        self.name = try c.decodeIfPresent(String.self, forKey: .name)
        self.body = try c.decodeIfPresent(String.self, forKey: .body)
        self.htmlURL = try c.decodeIfPresent(URL.self, forKey: .htmlURL)
        self.draft = try c.decodeIfPresent(Bool.self, forKey: .draft) ?? false
        self.prerelease = try c.decodeIfPresent(Bool.self, forKey: .prerelease) ?? false
        self.assets = try c.decodeIfPresent([GitHubAsset].self, forKey: .assets) ?? []
    }
}

private struct GitHubAsset: Decodable {
    let name: String
    let browserDownloadURL: URL
    let size: Int64?
    let digest: String?

    enum CodingKeys: String, CodingKey {
        case name
        case browserDownloadURL = "browser_download_url"
        case size
        case digest
    }
}

/// URLSession download delegate with throttled progress callbacks and task cancellation.
private final class UpdateDownloader: NSObject, URLSessionDownloadDelegate, @unchecked Sendable {
    private let destination: URL
    private let expectedSize: Int64
    private let onProgress: @Sendable (Double, Int64, Int64) -> Void

    private let lock = NSLock()
    private var continuation: CheckedContinuation<URL, Error>?
    private var session: URLSession?
    private var downloadTask: URLSessionDownloadTask?
    private var movedDestination: URL?
    private var pendingError: Error?
    private var cancelled = false
    private var lastProgressEmit: UInt64 = 0

    init(
        destination: URL,
        expectedSize: Int64,
        onProgress: @escaping @Sendable (Double, Int64, Int64) -> Void
    ) {
        self.destination = destination
        self.expectedSize = expectedSize
        self.onProgress = onProgress
    }

    func start(request: URLRequest) async throws -> URL {
        try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<URL, Error>) in
                lock.lock()
                self.continuation = continuation
                lock.unlock()

                let configuration = URLSessionConfiguration.ephemeral
                configuration.timeoutIntervalForRequest = 30
                configuration.timeoutIntervalForResource = 1800
                let session = URLSession(configuration: configuration, delegate: self, delegateQueue: nil)
                let task = session.downloadTask(with: request)

                lock.lock()
                self.session = session
                self.downloadTask = task
                let wasCancelled = cancelled
                lock.unlock()

                task.resume()
                if wasCancelled {
                    task.cancel()
                }
            }
        } onCancel: {
            self.cancel()
        }
    }

    private func cancel() {
        lock.lock()
        cancelled = true
        let task = downloadTask
        lock.unlock()
        task?.cancel()
    }

    func urlSession(
        _ session: URLSession,
        downloadTask: URLSessionDownloadTask,
        didWriteData bytesWritten: Int64,
        totalBytesWritten: Int64,
        totalBytesExpectedToWrite: Int64
    ) {
        let total = totalBytesExpectedToWrite > 0 ? totalBytesExpectedToWrite : expectedSize
        let fraction = total > 0 ? min(1.0, Double(totalBytesWritten) / Double(total)) : 0
        let now = DispatchTime.now().uptimeNanoseconds
        lock.lock()
        let shouldEmit = lastProgressEmit == 0 || now &- lastProgressEmit >= 80_000_000
        if shouldEmit { lastProgressEmit = now }
        lock.unlock()
        if shouldEmit {
            onProgress(fraction, totalBytesWritten, total)
        }
    }

    func urlSession(_ session: URLSession, downloadTask: URLSessionDownloadTask, didFinishDownloadingTo location: URL) {
        if let http = downloadTask.response as? HTTPURLResponse, !(200..<300).contains(http.statusCode) {
            lock.lock()
            pendingError = UpdaterError.httpStatus(http.statusCode)
            lock.unlock()
            return
        }
        do {
            let fm = FileManager.default
            if fm.fileExists(atPath: destination.path) {
                try fm.removeItem(at: destination)
            }
            try fm.moveItem(at: location, to: destination)
            lock.lock()
            movedDestination = destination
            lock.unlock()
        } catch {
            lock.lock()
            pendingError = error
            lock.unlock()
        }
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        lock.lock()
        let continuation = self.continuation
        self.continuation = nil
        let moved = movedDestination
        let storedError = pendingError
        let activeSession = self.session
        self.session = nil
        downloadTask = nil
        lock.unlock()

        activeSession?.finishTasksAndInvalidate()

        if let error {
            continuation?.resume(throwing: error)
        } else if let moved {
            continuation?.resume(returning: moved)
        } else {
            continuation?.resume(throwing: storedError ?? UpdaterError.downloadFailed)
        }
    }
}
