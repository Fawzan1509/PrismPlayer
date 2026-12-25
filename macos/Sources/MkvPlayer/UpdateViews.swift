import SwiftUI

/// Leaf presenter so update progress ticks never re-render ContentView or AVPlayerView.
struct UpdatePromptPresenter: View {
    @ObservedObject var updater: AppUpdater

    var body: some View {
        Color.clear
            .frame(width: 0, height: 0)
            .sheet(
                isPresented: Binding(
                    get: { updater.showPrompt },
                    set: { if !$0 { updater.remindMeLater() } }
                )
            ) {
                UpdatePromptView(updater: updater)
            }
    }
}

struct UpdatePromptView: View {
    @ObservedObject var updater: AppUpdater

    var body: some View {
        Group {
            if let update = updater.availableUpdate {
                promptContent(update)
            } else {
                EmptyView()
            }
        }
        .background(AIOTheme.card)
        .environment(\.colorScheme, .dark)
        .interactiveDismissDisabled(updater.isInstalling)
    }

    private func promptContent(_ update: AvailableUpdate) -> some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack(alignment: .top, spacing: 12) {
                VStack(alignment: .leading, spacing: 5) {
                    Text("Update Available")
                        .font(.system(size: 17, weight: .bold))
                        .foregroundStyle(AIOTheme.textPrimary)
                    HStack(spacing: 6) {
                        Text(updater.currentVersion)
                            .foregroundStyle(AIOTheme.textTertiary)
                        Image(systemName: "arrow.right")
                            .font(.system(size: 9.5, weight: .semibold))
                            .foregroundStyle(AIOTheme.textTertiary)
                        Text(update.version)
                            .foregroundStyle(AIOTheme.accentBright)
                    }
                    .font(.system(size: 12.5, weight: .semibold, design: .monospaced))
                    .monospacedDigit()
                }
                Spacer()
                Image(systemName: "arrow.down.circle.fill")
                    .font(.system(size: 25, weight: .medium))
                    .foregroundStyle(AIOTheme.accentBright)
            }

            if !update.notes.isEmpty {
                ScrollView {
                    Text(update.notes)
                        .font(.system(size: 12))
                        .lineSpacing(2)
                        .foregroundStyle(AIOTheme.textSecondary)
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .frame(maxHeight: 150)
                .padding(12)
                .background(AIOTheme.background, in: RoundedRectangle(cornerRadius: 9, style: .continuous))
                .overlay(
                    RoundedRectangle(cornerRadius: 9, style: .continuous)
                        .stroke(AIOTheme.border, lineWidth: 1)
                )
            }

            if updater.showsProgress {
                VStack(alignment: .leading, spacing: 7) {
                    ProgressView(value: updater.progressFraction)
                        .progressViewStyle(.linear)
                        .tint(AIOTheme.accentBright)
                    HStack(spacing: 8) {
                        Text(updater.statusText.isEmpty ? "Downloading update…" : updater.statusText)
                            .font(.system(size: 11.5))
                            .foregroundStyle(AIOTheme.textSecondary)
                        Spacer()
                        if updater.phase == .downloading, updater.expectedBytes > 0 {
                            Text("\(Self.formatBytes(updater.downloadedBytes)) / \(Self.formatBytes(updater.expectedBytes))")
                                .font(.system(size: 11, design: .monospaced))
                                .foregroundStyle(AIOTheme.textTertiary)
                                .monospacedDigit()
                        }
                        Text("\(updater.progressPercent)%")
                            .font(.system(size: 11.5, weight: .semibold, design: .monospaced))
                            .foregroundStyle(AIOTheme.textPrimary)
                            .monospacedDigit()
                    }
                }
                .padding(12)
                .background(AIOTheme.elevated, in: RoundedRectangle(cornerRadius: 9, style: .continuous))
                .overlay(
                    RoundedRectangle(cornerRadius: 9, style: .continuous)
                        .stroke(AIOTheme.border, lineWidth: 1)
                )
            } else if case .failed(let message) = updater.phase {
                HStack(alignment: .top, spacing: 8) {
                    Image(systemName: "exclamationmark.triangle.fill")
                        .font(.system(size: 12))
                        .foregroundStyle(AIOTheme.warning)
                        .padding(.top, 1)
                    Text(message)
                        .font(.system(size: 11.5))
                        .foregroundStyle(AIOTheme.textSecondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .padding(11)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(AIOTheme.warning.opacity(0.12), in: RoundedRectangle(cornerRadius: 9, style: .continuous))
                .overlay(
                    RoundedRectangle(cornerRadius: 9, style: .continuous)
                        .stroke(AIOTheme.warning.opacity(0.32), lineWidth: 1)
                )
            } else if update.assetURL == nil {
                Text("This release has no automatic download asset. Open the release page to download it.")
                    .font(.system(size: 11.5))
                    .foregroundStyle(AIOTheme.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
            }

            if updater.fallbackToReleasePage || update.assetURL == nil {
                Button {
                    updater.openReleasePage()
                } label: {
                    HStack(spacing: 6) {
                        Image(systemName: "safari")
                            .font(.system(size: 11.5, weight: .semibold))
                        Text("Open Release Page")
                            .font(.system(size: 12.5, weight: .semibold))
                    }
                    .foregroundStyle(.white)
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 8)
                    .background(AIOTheme.accent, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                }
                .buttonStyle(.plain)
            }

            HStack(spacing: 12) {
                Button {
                    updater.installAndRelaunch()
                } label: {
                    Text(updater.isBusy ? "Installing…" : "Install & Relaunch")
                        .font(.system(size: 12.5, weight: .semibold))
                        .foregroundStyle(.white)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 8)
                        .background(
                            update.assetURL == nil ? AIOTheme.accentMuted : AIOTheme.accent,
                            in: RoundedRectangle(cornerRadius: 8, style: .continuous)
                        )
                }
                .buttonStyle(.plain)
                .disabled(updater.isBusy || update.assetURL == nil)
                .opacity(updater.isBusy || update.assetURL == nil ? 0.65 : 1)

                Spacer()

                Button("Remind Me Later") {
                    updater.remindMeLater()
                }
                .buttonStyle(.plain)
                .font(.system(size: 12, weight: .medium))
                .foregroundStyle(AIOTheme.textSecondary)
                .disabled(updater.isInstalling)

                Button("Skip Version") {
                    updater.skipCurrentVersion()
                }
                .buttonStyle(.plain)
                .font(.system(size: 12, weight: .medium))
                .foregroundStyle(AIOTheme.textSecondary)
                .disabled(updater.isInstalling)
            }
        }
        .padding(22)
        .frame(width: 440)
        .background(AIOTheme.card)
    }

    private static func formatBytes(_ bytes: Int64) -> String {
        let formatter = ByteCountFormatter()
        formatter.allowedUnits = [.useMB]
        formatter.countStyle = .file
        return formatter.string(fromByteCount: bytes)
    }
}

struct UpdatesSettingsPane: View {
    @ObservedObject var updater: AppUpdater

    var body: some View {
        VStack(alignment: .leading, spacing: 24) {
            VStack(alignment: .leading, spacing: 4) {
                Text("Updates")
                    .font(.system(size: 22, weight: .bold))
                    .foregroundStyle(AIOTheme.textPrimary)
                Text("PrismPlayer checks GitHub Releases for new versions.")
                    .font(.system(size: 12.5))
                    .foregroundStyle(AIOTheme.textSecondary)
            }

            settingsGroup("Automatic Updates") {
                HStack {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Check for updates automatically")
                            .font(.system(size: 13, weight: .medium))
                            .foregroundStyle(AIOTheme.textPrimary)
                        Text("Checks once on launch and shows a prompt when a new version is available.")
                            .font(.system(size: 11.5))
                            .foregroundStyle(AIOTheme.textTertiary)
                    }
                    Spacer()
                    Toggle(
                        "",
                        isOn: Binding(
                            get: { updater.autoCheckEnabled },
                            set: { updater.autoCheckEnabled = $0 }
                        )
                    )
                    .labelsHidden()
                    .toggleStyle(.switch)
                    .controlSize(.small)
                    .tint(AIOTheme.accent)
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 11)

                hairline

                HStack {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Include pre-releases (alpha/beta)")
                            .font(.system(size: 13, weight: .medium))
                            .foregroundStyle(AIOTheme.textPrimary)
                        Text("Includes early preview builds when checking GitHub Releases.")
                            .font(.system(size: 11.5))
                            .foregroundStyle(AIOTheme.textTertiary)
                    }
                    Spacer()
                    Toggle(
                        "",
                        isOn: Binding(
                            get: { updater.includePrereleases },
                            set: { updater.includePrereleases = $0 }
                        )
                    )
                    .labelsHidden()
                    .toggleStyle(.switch)
                    .controlSize(.small)
                    .tint(AIOTheme.accent)
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 11)

                hairline

                HStack(spacing: 12) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Current Version")
                            .font(.system(size: 13, weight: .medium))
                            .foregroundStyle(AIOTheme.textPrimary)
                        Text(updater.currentVersion)
                            .font(.system(size: 11.5, design: .monospaced))
                            .foregroundStyle(AIOTheme.textTertiary)
                    }
                    Spacer()
                    if let skipped = updater.skippedVersion {
                        Text("Skipped: \(skipped)")
                            .font(.system(size: 11.5, design: .monospaced))
                            .foregroundStyle(AIOTheme.textTertiary)
                        Button("Clear") {
                            updater.clearSkippedVersion()
                        }
                        .buttonStyle(.plain)
                        .font(.system(size: 11.5, weight: .semibold))
                        .foregroundStyle(AIOTheme.accentBright)
                    }
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 11)
            }

            settingsGroup("Check for Updates") {
                VStack(alignment: .leading, spacing: 10) {
                    HStack(spacing: 10) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(updater.lastCheckSummary)
                                .font(.system(size: 12.5, weight: .medium))
                                .foregroundStyle(AIOTheme.textPrimary)
                            if let update = updater.availableUpdate, !updater.isBusy {
                                Text("Latest release: \(update.version)")
                                    .font(.system(size: 11.5, design: .monospaced))
                                    .foregroundStyle(AIOTheme.textTertiary)
                            }
                        }
                        Spacer()
                        if updater.availableUpdate != nil, !updater.isBusy {
                            Button("Show Update Prompt") {
                                updater.presentPromptIfAvailable()
                            }
                            .buttonStyle(.plain)
                            .font(.system(size: 12, weight: .semibold))
                            .foregroundStyle(AIOTheme.accentBright)
                        }
                        Button {
                            updater.checkForUpdates(manual: true)
                        } label: {
                            Text(updater.isChecking ? "Checking…" : "Check for Updates…")
                                .font(.system(size: 12.5, weight: .semibold))
                                .foregroundStyle(.white)
                                .padding(.horizontal, 13)
                                .padding(.vertical, 7)
                                .background(
                                    (updater.isChecking || updater.isBusy) ? AIOTheme.accentMuted : AIOTheme.accent,
                                    in: RoundedRectangle(cornerRadius: 8, style: .continuous)
                                )
                        }
                        .buttonStyle(.plain)
                        .disabled(updater.isChecking || updater.isBusy)
                    }
                    if let error = updater.lastError, case .failed = updater.phase {
                        Text(error)
                            .font(.system(size: 11.5))
                            .foregroundStyle(AIOTheme.warning)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                .padding(14)
            }
        }
    }

    private func settingsGroup<Content: View>(_ label: String, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(label.uppercased())
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(AIOTheme.textTertiary)
                .tracking(0.5)
                .padding(.leading, 4)
            VStack(spacing: 0) {
                content()
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(AIOTheme.card, in: RoundedRectangle(cornerRadius: 11, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 11, style: .continuous)
                    .stroke(AIOTheme.border, lineWidth: 1)
            )
        }
    }

    private var hairline: some View {
        Divider().overlay(AIOTheme.border).padding(.horizontal, 14)
    }
}
