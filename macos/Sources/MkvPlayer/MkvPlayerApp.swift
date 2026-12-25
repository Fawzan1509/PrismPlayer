import AppKit
import SwiftUI

final class AppDelegate: NSObject, NSApplicationDelegate {
    var onTerminate: (@MainActor () -> Void)?
    var onOpenURLs: (@MainActor ([URL]) -> Void)?

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.regular)
        NSApp.activate(ignoringOtherApps: true)
    }

    func application(_ application: NSApplication, open urls: [URL]) {
        MainActor.assumeIsolated {
            onOpenURLs?(urls)
        }
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        true
    }

    func applicationWillTerminate(_ notification: Notification) {
        MainActor.assumeIsolated {
            onTerminate?()
        }
    }
}

@main
struct MkvPlayerApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate
    @StateObject private var appState = AppState()

    var body: some Scene {
        WindowGroup("PrismPlayer — 4K HDR / DV / Atmos") {
            ContentView(appState: appState, vm: appState.playerVM)
                .onAppear {
                    let state = appState
                    appDelegate.onTerminate = {
                        state.shutdownSync()
                    }
                    state.updater.onPrepareTermination = { [weak state] in
                        state?.shutdownSync()
                    }
                    state.updater.checkAutomaticallyOnLaunchIfNeeded()
                    appDelegate.onOpenURLs = { urls in
                        for url in urls {
                            state.handleIncomingURL(url)
                        }
                    }
                }
        }
        .windowStyle(.hiddenTitleBar)
        .commands {
            CommandGroup(after: .appInfo) {
                Button("Check for Updates…") {
                    appState.updater.checkForUpdates(manual: true)
                }
            }
            CommandGroup(replacing: .pasteboard) {
                Button("Cut") {
                    NSApp.sendAction(#selector(NSText.cut(_:)), to: nil, from: nil)
                }
                .keyboardShortcut("x", modifiers: .command)

                Button("Copy") {
                    NSApp.sendAction(#selector(NSText.copy(_:)), to: nil, from: nil)
                }
                .keyboardShortcut("c", modifiers: .command)

                Button("Paste") {
                    if NSApp.keyWindow?.firstResponder is NSTextView {
                        NSApp.sendAction(#selector(NSText.paste(_:)), to: nil, from: nil)
                    } else if let raw = NSPasteboard.general.string(forType: .string) {
                        appState.playQuickURL(raw)
                    }
                }
                .keyboardShortcut("v", modifiers: .command)

                Button("Paste & Play Stream") {
                    if let raw = NSPasteboard.general.string(forType: .string) {
                        appState.playQuickURL(raw)
                    }
                }
                .keyboardShortcut("v", modifiers: [.command, .shift])

                Button("Select All") {
                    NSApp.sendAction(#selector(NSText.selectAll(_:)), to: nil, from: nil)
                }
                .keyboardShortcut("a", modifiers: .command)

                Divider()

                Button("Quick Open URL / Search…") {
                    appState.showCommandPalette.toggle()
                }
                .keyboardShortcut("k", modifiers: .command)

                Button("Load External Subtitles…") {
                    appState.playerVM.loadExternalSubtitle()
                }
                .keyboardShortcut("o", modifiers: [.command, .shift])
            }
        }
    }
}
