import SwiftUI

struct SettingsView: View {
    @ObservedObject var appState: AppState

    var body: some View {
        HStack(spacing: 0) {
            settingsSidebar
            Divider().overlay(AIOTheme.border)
            settingsContent
        }
        .background(AIOTheme.background)
        .sheet(isPresented: $appState.showPluginLogsSheet) {
            pluginLogsSheet
        }
    }

    // MARK: - Left Sidebar Rail

    private var settingsSidebar: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text("Settings")
                .font(.system(size: 13, weight: .semibold))
                .foregroundStyle(AIOTheme.textTertiary)
                .padding(.horizontal, 12)
                .padding(.top, 20)
                .padding(.bottom, 8)

            ForEach(SettingsTab.allCases) { tab in
                let active = appState.selectedSettingsTab == tab
                Button {
                    appState.selectedSettingsTab = tab
                } label: {
                    HStack(spacing: 9) {
                        Image(systemName: tab.icon)
                            .font(.system(size: 13, weight: active ? .semibold : .regular))
                            .foregroundStyle(active ? AIOTheme.accentBright : AIOTheme.textSecondary)
                            .frame(width: 18)
                        Text(tab.rawValue)
                            .font(.system(size: 13, weight: active ? .semibold : .regular))
                            .foregroundStyle(active ? AIOTheme.textPrimary : AIOTheme.textSecondary)
                        Spacer()
                    }
                    .padding(.horizontal, 10)
                    .padding(.vertical, 8)
                    .background(
                        active ? AIOTheme.accent.opacity(0.16) : Color.clear,
                        in: RoundedRectangle(cornerRadius: 8, style: .continuous)
                    )
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }

            Spacer()

            // Compact Save action pinned at bottom of rail
            Button {
                Task { await appState.saveSettings() }
            } label: {
                HStack(spacing: 6) {
                    Image(systemName: appState.isSavingSettings ? "hourglass" : "checkmark")
                        .font(.system(size: 11, weight: .bold))
                    Text(appState.isSavingSettings ? "Saving…" : "Save Changes")
                        .font(.system(size: 12.5, weight: .semibold))
                }
                .foregroundStyle(.white)
                .frame(maxWidth: .infinity)
                .padding(.vertical, 8)
                .background(AIOTheme.accent, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
            }
            .buttonStyle(.plain)
            .disabled(appState.isSavingSettings)
            .padding(.bottom, 16)
        }
        .padding(.horizontal, 12)
        .frame(width: 196)
        .frame(maxHeight: .infinity, alignment: .top)
        .background(AIOTheme.sidebar)
    }

    // MARK: - Main Content Column

    private var settingsContent: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 26) {
                switch appState.selectedSettingsTab {
                case .providers:
                    sourcesPane
                case .debrid:
                    debridAndServersPane
                case .playback:
                    playbackPane
                case .formatting:
                    formattingPane
                case .sync:
                    syncAndHomePane
                case .updates:
                    UpdatesSettingsPane(updater: appState.updater)
                }
            }
            .padding(.horizontal, 36)
            .padding(.vertical, 28)
            .frame(maxWidth: 740, alignment: .leading)
            .frame(maxWidth: .infinity, alignment: .center)
        }
    }

    // MARK: - 1. Sources (Unified Add Bar + Addons + VyseTV Plugin Repos)

    private var sourcesPane: some View {
        VStack(alignment: .leading, spacing: 24) {
            paneHeader(
                "Sources",
                subtitle: "Paste a VyseTV repo.json, scraper manifest.json, Stremio addon, vyse://, stremio://, or GitHub URL."
            )

            // Unified Auto-Detect Add Bar
            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 8) {
                    TextField("https://…/repo.json  or  manifest.json", text: $appState.sourceUrlInput)
                        .textFieldStyle(.plain)
                        .font(.system(size: 13))
                        .padding(.horizontal, 12)
                        .padding(.vertical, 9)
                        .background(AIOTheme.card, in: RoundedRectangle(cornerRadius: 9, style: .continuous))
                        .overlay(RoundedRectangle(cornerRadius: 9, style: .continuous).stroke(AIOTheme.borderStrong, lineWidth: 1))
                        .onSubmit {
                            Task { await appState.addSourceAuto() }
                        }

                    Button {
                        Task { await appState.addSourceAuto() }
                    } label: {
                        HStack(spacing: 6) {
                            if appState.isAddingSource {
                                ProgressView().controlSize(.mini)
                            }
                            Text(appState.isAddingSource ? "Adding…" : "Add Source")
                                .font(.system(size: 12.5, weight: .semibold))
                        }
                        .foregroundStyle(.white)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 9)
                        .background(AIOTheme.accent, in: RoundedRectangle(cornerRadius: 9, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .disabled(appState.isAddingSource || appState.sourceUrlInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }

                if let msg = appState.sourceInstallMessage {
                    HStack(spacing: 6) {
                        Image(systemName: msg.ok ? "checkmark.circle.fill" : "exclamationmark.triangle.fill")
                            .font(.system(size: 11.5))
                            .foregroundStyle(msg.ok ? AIOTheme.success : AIOTheme.danger)
                        Text(msg.text)
                            .font(.system(size: 12))
                            .foregroundStyle(msg.ok ? AIOTheme.success : AIOTheme.danger)
                        Spacer()
                        Button("Dismiss") { appState.sourceInstallMessage = nil }
                            .buttonStyle(.plain)
                            .font(.system(size: 11, weight: .medium))
                            .foregroundStyle(AIOTheme.textTertiary)
                    }
                    .padding(.top, 2)
                }
            }

            // Installed Sources (clean flat grouped list)
            if appState.pluginRepos.isEmpty && appState.addons.isEmpty {
                VStack(spacing: 8) {
                    Image(systemName: "puzzlepiece.extension")
                        .font(.system(size: 26))
                        .foregroundStyle(AIOTheme.textTertiary)
                    Text("No sources installed yet")
                        .font(.system(size: 14, weight: .semibold))
                        .foregroundStyle(AIOTheme.textPrimary)
                    Text("Add a VyseTV plugin repository or Stremio addon link above to start finding streams.")
                        .font(.system(size: 12.5))
                        .foregroundStyle(AIOTheme.textSecondary)
                        .multilineTextAlignment(.center)
                }
                .frame(maxWidth: .infinity)
                .padding(.vertical, 36)
                .background(AIOTheme.card, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(AIOTheme.border, lineWidth: 1))
            } else {
                // Plugin Repos
                if !appState.pluginRepos.isEmpty {
                    settingsGroup("Plugin Repositories") {
                        ForEach(Array(appState.pluginRepos.enumerated()), id: \.element.id) { idx, repo in
                            if idx > 0 { hairline }
                            pluginRepoRow(repo)
                        }
                    }

                    HStack(spacing: 8) {
                        Text("Diagnostic Lookup ID")
                            .font(.system(size: 12))
                            .foregroundStyle(AIOTheme.textTertiary)
                        TextField("tt0133093", text: $appState.testLookupId)
                            .textFieldStyle(.plain)
                            .font(.system(size: 11.5, design: .monospaced))
                            .padding(.horizontal, 8)
                            .padding(.vertical, 4)
                            .frame(width: 120)
                            .background(AIOTheme.card, in: RoundedRectangle(cornerRadius: 6))
                            .overlay(RoundedRectangle(cornerRadius: 6).stroke(AIOTheme.border, lineWidth: 1))
                        Spacer()
                        if appState.settings.tmdbApiKey.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                            Button("Add TMDB key for scraper lists →") {
                                appState.selectedSettingsTab = .debrid
                            }
                            .buttonStyle(.plain)
                            .font(.system(size: 11.5))
                            .foregroundStyle(AIOTheme.accentBright)
                        }
                    }
                }

                // Stremio Addons
                if !appState.addons.isEmpty {
                    settingsGroup("Stremio Addons") {
                        ForEach(Array(appState.addons.enumerated()), id: \.element.id) { idx, addon in
                            if idx > 0 { hairline }
                            HStack(spacing: 12) {
                                Circle()
                                    .fill(addon.enabled ? AIOTheme.success : AIOTheme.textTertiary)
                                    .frame(width: 7, height: 7)
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(addon.name)
                                        .font(.system(size: 13, weight: .semibold))
                                        .foregroundStyle(AIOTheme.textPrimary)
                                    Text("v\(addon.version)  ·  \(addon.manifestUrl)")
                                        .font(.system(size: 11, design: .monospaced))
                                        .foregroundStyle(AIOTheme.textTertiary)
                                        .lineLimit(1)
                                }
                                Spacer()
                                Toggle("", isOn: Binding(
                                    get: { addon.enabled },
                                    set: { _ in Task { await appState.toggleAddon(addon) } }
                                ))
                                .labelsHidden()
                                .toggleStyle(.switch)
                                .controlSize(.small)
                                .tint(AIOTheme.accent)
                                subtleIconBtn("trash") {
                                    Task { await appState.deleteAddon(addon.id) }
                                }
                            }
                            .padding(.horizontal, 14)
                            .padding(.vertical, 11)
                        }
                    }
                }

                // Optional collapsible Provider Priority
                if !appState.providers.isEmpty {
                    VStack(alignment: .leading, spacing: 10) {
                        Button {
                            appState.showPriorityEditor.toggle()
                        } label: {
                            HStack(spacing: 6) {
                                Image(systemName: appState.showPriorityEditor ? "chevron.down" : "chevron.right")
                                    .font(.system(size: 10, weight: .semibold))
                                Text("Source Priority Order")
                                    .font(.system(size: 12.5, weight: .medium))
                                Spacer()
                                Text("\(appState.activeProviderCount) active")
                                    .font(.system(size: 11.5))
                                    .foregroundStyle(AIOTheme.textTertiary)
                            }
                            .foregroundStyle(AIOTheme.textSecondary)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)

                        if appState.showPriorityEditor {
                            settingsGroup(nil) {
                                ForEach(Array(appState.providers.enumerated()), id: \.element.id) { idx, provider in
                                    if idx > 0 { hairline }
                                    HStack(spacing: 12) {
                                        Text("\(idx + 1)")
                                            .font(.system(size: 11, design: .monospaced))
                                            .foregroundStyle(AIOTheme.textTertiary)
                                            .frame(width: 18)
                                        Text(provider.name)
                                            .font(.system(size: 12.5, weight: .medium))
                                            .foregroundStyle(AIOTheme.textPrimary)
                                        Text(provider.kind.replacingOccurrences(of: "_", with: " "))
                                            .font(.system(size: 11))
                                            .foregroundStyle(AIOTheme.textTertiary)
                                        Spacer()
                                        Toggle("", isOn: Binding(
                                            get: { provider.enabled },
                                            set: { _ in Task { await appState.toggleProvider(id: provider.id) } }
                                        ))
                                        .labelsHidden()
                                        .toggleStyle(.switch)
                                        .controlSize(.mini)
                                        .tint(AIOTheme.accent)
                                        subtleIconBtn("chevron.up", disabled: idx == 0) {
                                            Task { await appState.moveProvider(at: idx, direction: -1) }
                                        }
                                        subtleIconBtn("chevron.down", disabled: idx == appState.providers.count - 1) {
                                            Task { await appState.moveProvider(at: idx, direction: 1) }
                                        }
                                    }
                                    .padding(.horizontal, 14)
                                    .padding(.vertical, 8)
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    private func pluginRepoRow(_ repo: PluginRepo) -> some View {
        let isExpanded = appState.expandedRepoIds.contains(repo.id)
        let isTestingRepo = appState.testingRepoIds.contains(repo.id)
        let report = appState.repoDiagnostics[repo.id]
        let hasError = !(report?.parseError ?? repo.lastError ?? "").isEmpty

        return VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 10) {
                Button {
                    appState.toggleExpandedRepo(repo.id)
                } label: {
                    Image(systemName: isExpanded ? "chevron.down" : "chevron.right")
                        .font(.system(size: 10, weight: .semibold))
                        .foregroundStyle(AIOTheme.textTertiary)
                        .frame(width: 14)
                }
                .buttonStyle(.plain)

                Circle()
                    .fill(hasError ? AIOTheme.danger : (repo.enabled ? AIOTheme.success : AIOTheme.textTertiary))
                    .frame(width: 7, height: 7)

                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 7) {
                        Text(repo.name)
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundStyle(AIOTheme.textPrimary)
                        Text(isTestingRepo ? "Testing…" : (hasError ? "Error" : "\(repo.plugins.count) plugins"))
                            .font(.system(size: 10.5, weight: .medium))
                            .foregroundStyle(isTestingRepo ? AIOTheme.accentBright : (hasError ? AIOTheme.danger : AIOTheme.textTertiary))
                    }
                    Text(repo.repoUrl)
                        .font(.system(size: 11, design: .monospaced))
                        .foregroundStyle(AIOTheme.textTertiary)
                        .lineLimit(1)
                }

                Spacer()

                Button {
                    Task { await appState.runRepoDiagnostic(repo) }
                } label: {
                    Text("Test")
                        .font(.system(size: 11.5, weight: .medium))
                        .foregroundStyle(AIOTheme.textSecondary)
                        .padding(.horizontal, 9)
                        .padding(.vertical, 4)
                        .background(Color.white.opacity(0.06), in: RoundedRectangle(cornerRadius: 6))
                }
                .buttonStyle(.plain)
                .disabled(isTestingRepo)

                subtleIconBtn("arrow.clockwise") {
                    Task { await appState.refreshPluginRepo(repo.id) }
                }
                Toggle("", isOn: Binding(
                    get: { repo.enabled },
                    set: { _ in Task { await appState.togglePluginRepo(repo) } }
                ))
                .labelsHidden()
                .toggleStyle(.switch)
                .controlSize(.small)
                .tint(AIOTheme.accent)
                subtleIconBtn("trash") {
                    Task { await appState.deletePluginRepo(repo.id) }
                }
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 12)

            if let err = report?.parseError ?? repo.lastError, !err.isEmpty {
                Text(err)
                    .font(.system(size: 11, design: .monospaced))
                    .foregroundStyle(AIOTheme.danger)
                    .lineLimit(3)
                    .padding(.horizontal, 38)
                    .padding(.bottom, 10)
            }

            if isExpanded && !repo.plugins.isEmpty {
                VStack(spacing: 0) {
                    ForEach(Array(repo.plugins.enumerated()), id: \.element.id) { _, plugin in
                        let pKey = "\(repo.id):\(plugin.id)"
                        let isTestingP = appState.testingPluginKeys.contains(pKey)
                        let pDiag = appState.pluginDiagnostics[pKey]
                        let pStatus = pDiag?.status ?? plugin.lastStatus ?? (plugin.enabled ? "ready" : "off")
                        let pColor = statusColor(pStatus)

                        Divider().overlay(AIOTheme.border).padding(.leading, 38)
                        HStack(spacing: 10) {
                            Circle().fill(pColor).frame(width: 6, height: 6)
                            Text(plugin.name)
                                .font(.system(size: 12, weight: .medium))
                                .foregroundStyle(AIOTheme.textPrimary)
                            Text("v\(plugin.version)")
                                .font(.system(size: 10.5, design: .monospaced))
                                .foregroundStyle(AIOTheme.textTertiary)
                            if let d = pDiag {
                                Text(d.status == "ready" ? "\(d.normalizedCount) streams · \(d.elapsedMs)ms" : appState.pluginStatusLabel(d.status))
                                    .font(.system(size: 10.5, weight: .medium))
                                    .foregroundStyle(pColor)
                            } else if let s = plugin.lastStatus {
                                Text(appState.pluginStatusLabel(s))
                                    .font(.system(size: 10.5, weight: .medium))
                                    .foregroundStyle(pColor)
                            }
                            Spacer()
                            if isTestingP {
                                ProgressView().controlSize(.mini)
                            } else {
                                Button("Logs") {
                                    appState.openPluginLogs(repoId: repo.id, plugin: plugin)
                                }
                                .buttonStyle(.plain)
                                .font(.system(size: 11))
                                .foregroundStyle(AIOTheme.textSecondary)

                                Button("Test") {
                                    Task { await appState.runPluginDiagnostic(repoId: repo.id, plugin: plugin) }
                                }
                                .buttonStyle(.plain)
                                .font(.system(size: 11, weight: .medium))
                                .foregroundStyle(AIOTheme.accentBright)
                            }
                            Toggle("", isOn: Binding(
                                get: { plugin.enabled },
                                set: { _ in Task { await appState.toggleSinglePlugin(repoId: repo.id, plugin: plugin) } }
                            ))
                            .labelsHidden()
                            .toggleStyle(.switch)
                            .controlSize(.mini)
                            .tint(AIOTheme.accent)
                        }
                        .padding(.leading, 38)
                        .padding(.trailing, 14)
                        .padding(.vertical, 8)
                    }
                }
                .background(Color.white.opacity(0.02))
            }
        }
    }

    // MARK: - 2. Debrid, TMDB & Media Servers (clean collapsible rows)

    private var debridAndServersPane: some View {
        VStack(alignment: .leading, spacing: 24) {
            paneHeader(
                "Debrid & Servers",
                subtitle: "API keys and server tokens are stored securely in macOS Keychain."
            )

            settingsGroup("Metadata (TMDB)") {
                VStack(alignment: .leading, spacing: 8) {
                    HStack {
                        VStack(alignment: .leading, spacing: 2) {
                            Text("TMDB API Key (v3)")
                                .font(.system(size: 13, weight: .medium))
                            Text("Enables TMDB IDs for scraper-list plugins, richer posters, cast, and episode details.")
                                .font(.system(size: 11.5))
                                .foregroundStyle(AIOTheme.textTertiary)
                        }
                        Spacer()
                        statusLabel(configured: !appState.settings.tmdbApiKey.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                    }
                    SecureField("Paste TMDB v3 API key", text: $appState.settings.tmdbApiKey)
                        .textFieldStyle(.plain)
                        .font(.system(size: 12.5, design: .monospaced))
                        .padding(.horizontal, 10)
                        .padding(.vertical, 7)
                        .background(AIOTheme.elevated, in: RoundedRectangle(cornerRadius: 7))
                        .overlay(RoundedRectangle(cornerRadius: 7).stroke(AIOTheme.border, lineWidth: 1))
                }
                .padding(14)
            }

            settingsGroup("Debrid Services") {
                collapsibleDebridRow(kind: "real_debrid", label: "Real-Debrid", key: $appState.settings.realDebridApiKey)
                hairline
                collapsibleDebridRow(kind: "torbox", label: "TorBox", key: $appState.settings.torboxApiKey)
                hairline
                collapsibleDebridRow(kind: "alldebrid", label: "AllDebrid", key: $appState.settings.alldebridApiKey)
                hairline
                collapsibleDebridRow(kind: "premiumize", label: "Premiumize", key: $appState.settings.premiumizeApiKey)
                hairline
                collapsibleDebridRow(kind: "debridlink", label: "Debrid-Link", key: $appState.settings.debridlinkApiKey)
            }

            settingsGroup("Personal Media Servers") {
                collapsibleMediaServerRow(kind: "jellyfin", label: "Jellyfin", url: $appState.settings.jellyfinUrl, token: $appState.settings.jellyfinToken)
                hairline
                collapsibleMediaServerRow(kind: "emby", label: "Emby", url: $appState.settings.embyUrl, token: $appState.settings.embyToken)
                hairline
                collapsibleMediaServerRow(kind: "plex", label: "Plex", url: $appState.settings.plexUrl, token: $appState.settings.plexToken)
            }

            settingsGroup("P2P Sidecar (TorrServer)") {
                VStack(alignment: .leading, spacing: 12) {
                    HStack(spacing: 10) {
                        let st = appState.torrServerStatus
                        let dotColor: Color = {
                            if appState.isRestartingTorrServer { return AIOTheme.accentBright }
                            guard let st else { return AIOTheme.textTertiary }
                            if st.running { return AIOTheme.success }
                            switch st.state {
                            case "ready": return st.binaryFound ? AIOTheme.success : AIOTheme.warning
                            case "starting": return AIOTheme.accentBright
                            case "error", "missing": return AIOTheme.danger
                            default: return AIOTheme.textTertiary
                            }
                        }()
                        let pillText: String = {
                            if appState.isRestartingTorrServer { return "Starting…" }
                            guard let st else { return "Checking…" }
                            if st.running, let port = st.port { return "Running on 127.0.0.1:\(port)" }
                            if st.state == "error" { return "Error" }
                            if !st.binaryFound { return "Not Found" }
                            switch st.binarySource {
                            case "bundled": return "Ready • Bundled"
                            case "homebrew": return "Ready • Homebrew"
                            case "custom": return "Ready • Custom"
                            case "env": return "Ready • Env"
                            default: return "Ready"
                            }
                        }()

                        Circle().fill(dotColor).frame(width: 7, height: 7)
                        VStack(alignment: .leading, spacing: 1) {
                            Text("Automatic (Bundled TorrServer)")
                                .font(.system(size: 13, weight: .semibold))
                                .foregroundStyle(AIOTheme.textPrimary)
                            Text(pillText)
                                .font(.system(size: 11, design: .monospaced))
                                .foregroundStyle(dotColor)
                        }
                        Spacer()
                        Button {
                            Task { await appState.restartTorrServer() }
                        } label: {
                            HStack(spacing: 5) {
                                Image(systemName: "arrow.clockwise")
                                    .font(.system(size: 10.5, weight: .semibold))
                                Text("Restart Sidecar")
                                    .font(.system(size: 11.5, weight: .medium))
                            }
                            .foregroundStyle(AIOTheme.textSecondary)
                            .padding(.horizontal, 10)
                            .padding(.vertical, 5)
                            .background(Color.white.opacity(0.06), in: RoundedRectangle(cornerRadius: 7))
                        }
                        .buttonStyle(.plain)
                        .disabled(appState.isRestartingTorrServer)
                    }

                    if let err = appState.torrServerStatus?.lastError, !err.isEmpty {
                        Text(err)
                            .font(.system(size: 11, design: .monospaced))
                            .foregroundStyle(AIOTheme.danger)
                            .lineLimit(3)
                    }

                    Divider().overlay(AIOTheme.border)

                    toggleRow("Enable P2P magnet streaming", subtitle: "Streams magnet / infoHash links locally with zero setup", isOn: $appState.settings.torrserverEnabled)
                    Divider().overlay(AIOTheme.border)
                    toggleRow("Pre-start TorrServer on app launch", subtitle: "Off by default to save RAM until you play a magnet link", isOn: $appState.settings.torrserverPrestart)
                    Divider().overlay(AIOTheme.border)
                    HStack {
                        VStack(alignment: .leading, spacing: 1) {
                            Text("Idle Auto-Sleep")
                                .font(.system(size: 12.5, weight: .medium))
                                .foregroundStyle(AIOTheme.textPrimary)
                            Text("Stops managed TorrServer when idle to save battery")
                                .font(.system(size: 10.5))
                                .foregroundStyle(AIOTheme.textTertiary)
                        }
                        Spacer()
                        Picker("", selection: $appState.settings.torrserverIdleSleepSecs) {
                            Text("5 min").tag(300)
                            Text("10 min").tag(600)
                            Text("Never").tag(0)
                        }
                        .pickerStyle(.segmented)
                        .labelsHidden()
                        .frame(width: 230)
                        .onChange(of: appState.settings.torrserverIdleSleepSecs) { _, _ in
                            Task { await appState.saveSettings() }
                        }
                    }
                    Divider().overlay(AIOTheme.border)

                    // Compact P2P throughput tuning (pushed live to running TorrServer on Save)
                    HStack {
                        Text("RAM Cache Size")
                            .font(.system(size: 12.5, weight: .medium))
                            .foregroundStyle(AIOTheme.textPrimary)
                        Spacer()
                        Picker("", selection: $appState.settings.torrserverCacheMb) {
                            Text("128 MB").tag(128)
                            Text("256 MB").tag(256)
                            Text("512 MB").tag(512)
                        }
                        .pickerStyle(.segmented)
                        .labelsHidden()
                        .frame(width: 230)
                        .onChange(of: appState.settings.torrserverCacheMb) { _, _ in
                            Task { await appState.saveSettings() }
                        }
                    }
                    HStack {
                        Text("Preload Threshold")
                            .font(.system(size: 12.5, weight: .medium))
                            .foregroundStyle(AIOTheme.textPrimary)
                        Spacer()
                        Picker("", selection: $appState.settings.torrserverPreloadCache) {
                            Text("10%").tag(10)
                            Text("15%").tag(15)
                            Text("25%").tag(25)
                        }
                        .pickerStyle(.segmented)
                        .labelsHidden()
                        .frame(width: 230)
                        .onChange(of: appState.settings.torrserverPreloadCache) { _, _ in
                            Task { await appState.saveSettings() }
                        }
                    }
                    HStack {
                        Text("Max Peer Connections")
                            .font(.system(size: 12.5, weight: .medium))
                            .foregroundStyle(AIOTheme.textPrimary)
                        Spacer()
                        Picker("", selection: $appState.settings.torrserverConnectionsLimit) {
                            Text("50").tag(50)
                            Text("100").tag(100)
                            Text("150").tag(150)
                        }
                        .pickerStyle(.segmented)
                        .labelsHidden()
                        .frame(width: 230)
                        .onChange(of: appState.settings.torrserverConnectionsLimit) { _, _ in
                            Task { await appState.saveSettings() }
                        }
                    }
                    toggleRow(
                        "Force Encryption",
                        subtitle: "Helps bypass ISP torrent throttling",
                        isOn: Binding(
                            get: { appState.settings.torrserverForceEncrypt },
                            set: { val in
                                appState.settings.torrserverForceEncrypt = val
                                Task { await appState.saveSettings() }
                            }
                        )
                    )
                    Divider().overlay(AIOTheme.border)
                    toggleRow("Use custom binary path", subtitle: "Override the bundled TorrServer executable", isOn: $appState.settings.torrserverCustomPathEnabled)

                    if appState.settings.torrserverCustomPathEnabled {
                        TextField("/path/to/TorrServer", text: $appState.settings.torrserverPath)
                            .textFieldStyle(.plain)
                            .font(.system(size: 12, design: .monospaced))
                            .padding(.horizontal, 10)
                            .padding(.vertical, 7)
                            .background(AIOTheme.elevated, in: RoundedRectangle(cornerRadius: 7))
                            .overlay(RoundedRectangle(cornerRadius: 7).stroke(AIOTheme.border, lineWidth: 1))
                    }

                    if let logs = appState.torrServerStatus?.logs, !logs.isEmpty {
                        Button {
                            appState.showTorrServerLogs.toggle()
                        } label: {
                            HStack(spacing: 5) {
                                Image(systemName: appState.showTorrServerLogs ? "chevron.down" : "chevron.right")
                                    .font(.system(size: 9.5, weight: .semibold))
                                Text("Sidecar Logs (\(logs.count))")
                                    .font(.system(size: 11, weight: .medium))
                            }
                            .foregroundStyle(AIOTheme.textTertiary)
                        }
                        .buttonStyle(.plain)

                        if appState.showTorrServerLogs {
                            ScrollView {
                                VStack(alignment: .leading, spacing: 3) {
                                    ForEach(Array(logs.enumerated()), id: \.offset) { _, line in
                                        Text(line)
                                            .font(.system(size: 10.5, design: .monospaced))
                                            .foregroundStyle(line.contains("[stderr]") ? AIOTheme.danger : AIOTheme.textSecondary)
                                            .frame(maxWidth: .infinity, alignment: .leading)
                                            .textSelection(.enabled)
                                    }
                                }
                            }
                            .frame(maxHeight: 120)
                            .padding(8)
                            .background(AIOTheme.background, in: RoundedRectangle(cornerRadius: 7))
                            .overlay(RoundedRectangle(cornerRadius: 7).stroke(AIOTheme.border, lineWidth: 1))
                        }
                    }
                }
                .padding(14)
            }

            settingsGroup("TLS / Certificate Security") {
                VStack(alignment: .leading, spacing: 8) {
                    toggleRow(
                        "Allow insecure TLS fallback (not recommended)",
                        subtitle: "Off by default. Only retries without certificate verification if strict TLS and the built-in rustls fallback both fail.",
                        isOn: Binding(
                            get: { appState.settings.allowInsecureTlsFallback },
                            set: { val in
                                appState.settings.allowInsecureTlsFallback = val
                                Task { await appState.saveSettings() }
                            }
                        )
                    )
                    if appState.settings.allowInsecureTlsFallback {
                        HStack(spacing: 6) {
                            Image(systemName: "exclamationmark.shield.fill")
                                .foregroundStyle(AIOTheme.warning)
                                .font(.system(size: 11.5))
                            Text("Disabling certificate verification exposes affected HTTPS streams to interception. Turn this back off after testing.")
                                .font(.system(size: 11))
                                .foregroundStyle(AIOTheme.warning)
                        }
                    }
                }
                .padding(14)
            }
        }
    }

    private func collapsibleDebridRow(kind: String, label: String, key: Binding<String>) -> some View {
        let expanded = appState.expandedConnectorIds.contains(kind)
        let configured = !key.wrappedValue.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        return VStack(alignment: .leading, spacing: 0) {
            Button {
                appState.toggleExpandedConnector(kind)
            } label: {
                HStack {
                    Text(label)
                        .font(.system(size: 13, weight: .medium))
                        .foregroundStyle(AIOTheme.textPrimary)
                    Spacer()
                    statusLabel(configured: configured)
                    Image(systemName: expanded ? "chevron.down" : "chevron.right")
                        .font(.system(size: 10, weight: .semibold))
                        .foregroundStyle(AIOTheme.textTertiary)
                        .padding(.leading, 6)
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 11)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)

            if expanded {
                VStack(alignment: .leading, spacing: 6) {
                    HStack(spacing: 8) {
                        SecureField("API key", text: key)
                            .textFieldStyle(.plain)
                            .font(.system(size: 12, design: .monospaced))
                            .padding(.horizontal, 10)
                            .padding(.vertical, 7)
                            .background(AIOTheme.elevated, in: RoundedRectangle(cornerRadius: 7))
                            .overlay(RoundedRectangle(cornerRadius: 7).stroke(AIOTheme.border, lineWidth: 1))
                        Button("Test") {
                            Task { await appState.testConnector(kind: kind, apiKey: key.wrappedValue) }
                        }
                        .buttonStyle(.bordered)
                        .controlSize(.small)
                    }
                    if let st = appState.connectorTestStatus[kind] {
                        Text(st.text)
                            .font(.system(size: 11))
                            .foregroundStyle(st.ok ? AIOTheme.success : AIOTheme.danger)
                    }
                }
                .padding(.horizontal, 14)
                .padding(.bottom, 12)
            }
        }
    }

    private func collapsibleMediaServerRow(kind: String, label: String, url: Binding<String>, token: Binding<String>) -> some View {
        let expanded = appState.expandedConnectorIds.contains(kind)
        let configured = !url.wrappedValue.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        return VStack(alignment: .leading, spacing: 0) {
            Button {
                appState.toggleExpandedConnector(kind)
            } label: {
                HStack {
                    Text(label)
                        .font(.system(size: 13, weight: .medium))
                        .foregroundStyle(AIOTheme.textPrimary)
                    Spacer()
                    statusLabel(configured: configured, configuredText: "Set")
                    Image(systemName: expanded ? "chevron.down" : "chevron.right")
                        .font(.system(size: 10, weight: .semibold))
                        .foregroundStyle(AIOTheme.textTertiary)
                        .padding(.leading, 6)
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 11)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)

            if expanded {
                VStack(alignment: .leading, spacing: 6) {
                    HStack(spacing: 8) {
                        TextField("http://server:port", text: url)
                            .textFieldStyle(.plain)
                            .font(.system(size: 12, design: .monospaced))
                            .padding(.horizontal, 10)
                            .padding(.vertical, 7)
                            .frame(width: 210)
                            .background(AIOTheme.elevated, in: RoundedRectangle(cornerRadius: 7))
                            .overlay(RoundedRectangle(cornerRadius: 7).stroke(AIOTheme.border, lineWidth: 1))
                        SecureField("API token", text: token)
                            .textFieldStyle(.plain)
                            .font(.system(size: 12, design: .monospaced))
                            .padding(.horizontal, 10)
                            .padding(.vertical, 7)
                            .background(AIOTheme.elevated, in: RoundedRectangle(cornerRadius: 7))
                            .overlay(RoundedRectangle(cornerRadius: 7).stroke(AIOTheme.border, lineWidth: 1))
                        Button("Test") {
                            Task { await appState.testConnector(kind: kind, serverUrl: url.wrappedValue, apiKey: token.wrappedValue) }
                        }
                        .buttonStyle(.bordered)
                        .controlSize(.small)
                    }
                    if let st = appState.connectorTestStatus[kind] {
                        Text(st.text)
                            .font(.system(size: 11))
                            .foregroundStyle(st.ok ? AIOTheme.success : AIOTheme.danger)
                    }
                }
                .padding(.horizontal, 14)
                .padding(.bottom, 12)
            }
        }
    }

    // MARK: - 3. Playback

    private var playbackPane: some View {
        VStack(alignment: .leading, spacing: 24) {
            paneHeader(
                "Playback & Hardware",
                subtitle: "Video stays untouched (-c:v copy) so Apple-native HDR10 and Dolby Vision pass straight to AVPlayer."
            )

            settingsGroup("MacBook Hardware Profile (Bandwidth Saver)") {
                VStack(alignment: .leading, spacing: 12) {
                    HStack {
                        VStack(alignment: .leading, spacing: 2) {
                            Text("Hardware Profile")
                                .font(.system(size: 13, weight: .medium))
                            Text("Filters out codecs, HDR metadata, and resolutions wasted on this MacBook.")
                                .font(.system(size: 11.5))
                                .foregroundStyle(AIOTheme.textTertiary)
                        }
                        Spacer()
                        Picker("", selection: $appState.settings.hardwareProfileId) {
                            if let cat = appState.hardwareCatalog {
                                Text("Auto-Detect (\(cat.detected.name))").tag("auto")
                                let groups = Array(NSOrderedSet(array: cat.profiles.map(\.group))) as? [String] ?? []
                                ForEach(groups, id: \.self) { group in
                                    Section(group) {
                                        ForEach(cat.profiles.filter { $0.group == group }) { prof in
                                            Text(prof.name).tag(prof.id)
                                        }
                                    }
                                }
                            } else {
                                Text("Auto-Detect This Mac").tag("auto")
                            }
                        }
                        .labelsHidden()
                        .frame(width: 280)
                        .onChange(of: appState.settings.hardwareProfileId) { _, _ in
                            Task { await appState.saveSettings() }
                        }
                    }

                    if let prof = appState.activeHardwareProfile {
                        let live = HardwareMonitor.currentDisplayInfo()
                        VStack(alignment: .leading, spacing: 6) {
                            HStack(spacing: 16) {
                                hwStat("Panel", prof.panelSummary)
                                Spacer()
                                hwStat("BW Saved", prof.estimatedBandwidthSaved, accent: true)
                            }
                            HStack(spacing: 18) {
                                hwStat("HDR / DV", prof.trueHdrXdr ? "True XDR" : "SDR Only")
                                hwStat("HW AV1", prof.hwAv1 ? "Yes" : "No (hidden)")
                                hwStat("Max Tier", prof.maxNativeTier)
                                hwStat("Active Display", "\(live.pixelWidth)×\(live.pixelHeight) @ \(live.refreshHz)Hz")
                                Spacer()
                            }
                        }
                        .padding(10)
                        .background(AIOTheme.elevated, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                        .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).stroke(AIOTheme.border, lineWidth: 1))
                    }

                    hairline
                    toggleRow("Strict Native Filter (Hide Unsupported Streams)", subtitle: "Excludes streams with non-native codecs, 12-bit / 10-bit H.264, or HDR profiles this Mac and display cannot decode. Default ON; use Show Hidden Streams in the stream picker to override.", isOn: $appState.settings.hideUnsupportedStreams)
                        .onChange(of: appState.settings.hideUnsupportedStreams) { _, _ in
                            Task { await appState.saveSettings() }
                        }
                    hairline
                    toggleRow("Adapt to Current Window Display", subtitle: "Dynamically adjusts HDR/4K cap when moving to external monitors (keeps chip AV1 rule)", isOn: $appState.settings.hardwareAdaptDisplay)
                    hairline
                    toggleRow("Strict Hardware Codec Mode", subtitle: "Hides VC-1, XviD, DivX, and MPEG-2 streams", isOn: $appState.settings.hardwareStrictCodec)
                    hairline
                    toggleRow("Allow 4K SDR Downscaling", subtitle: "Lets SDR Air / Neo / 13\" Pro users opt in to 4K SDR streams", isOn: $appState.settings.hardwareAllow4kSdr)
                    hairline
                    toggleRow("Allow 4K Remux (>25 GB)", subtitle: "Uncheck to prefer smaller 4K WEB-DL files on XDR displays", isOn: $appState.settings.hardwareAllow4kRemux)
                }
                .padding(14)
            }

            settingsGroup("Audio & Video") {
                pickerRow("TrueHD / DTS Fallback") {
                    Picker("", selection: $appState.settings.audioFallback) {
                        Text("E-AC-3 768 kbps").tag("eac3")
                        Text("ALAC Lossless").tag("alac")
                    }
                    .labelsHidden()
                    .frame(width: 190)
                }
                hairline
                pickerRow("Default Video Scaling") {
                    Picker("", selection: $appState.settings.videoAspectMode) {
                        ForEach(VideoAspectMode.allCases) { mode in
                            Text(mode.label).tag(mode.rawValue)
                        }
                    }
                    .labelsHidden()
                    .frame(width: 190)
                }
                hairline
                pickerRow("Fullscreen Style") {
                    Picker("", selection: $appState.settings.fullscreenStyle) {
                        ForEach(FullscreenStyle.allCases) { style in
                            Text(style.label).tag(style.rawValue)
                        }
                    }
                    .labelsHidden()
                    .frame(width: 220)
                }
                hairline
                toggleRow(
                    "Night Mode / Dialogue Boost",
                    subtitle: "Gentle audio compression without affecting HDR or Dolby Vision",
                    isOn: Binding(
                        get: { appState.playerVM.nightMode },
                        set: { appState.playerVM.setNightModeEnabled($0) }
                    )
                )
                    .padding(.horizontal, 14)
                    .padding(.vertical, 11)
                hairline
                toggleRow("Match Display Refresh Rate", subtitle: "Matches display Hz to 24 / 25 / 30 / 50 / 60 fps streams", isOn: $appState.settings.matchFrameRate)
                    .padding(.horizontal, 14)
                    .padding(.vertical, 11)
                hairline
                toggleRow("Auto-try next stream on failure (once)", subtitle: "Automatically switches once to the next native-compatible stream on fatal stall, TLS, or timeout", isOn: $appState.settings.autoFailover)
                    .padding(.horizontal, 14)
                    .padding(.vertical, 11)
            }

            airpodsAudioCard

            memoryBufferCard

            settingsGroup("Smart Auto-Play & Track Rules") {
                pickerRow("Preferred Audio Language") {
                    Picker("", selection: $appState.settings.preferredAudioLang) {
                        Text("English").tag("eng")
                        Text("Japanese").tag("jpn")
                        Text("Spanish").tag("spa")
                        Text("French").tag("fra")
                        Text("German").tag("deu")
                        Text("Hindi").tag("hin")
                        Text("Arabic").tag("ara")
                        Text("Any").tag("any")
                    }
                    .labelsHidden()
                    .frame(width: 190)
                }
                hairline
                pickerRow("Quality Priority") {
                    Picker("", selection: $appState.settings.qualityPriority) {
                        Text("Balanced").tag("balanced")
                        Text("Highest Fidelity").tag("highest_fidelity")
                        Text("Bandwidth Saver").tag("bandwidth_saver")
                    }
                    .labelsHidden()
                    .frame(width: 190)
                }
                hairline
                pickerRow("Default Subtitle Mode") {
                    Picker("", selection: $appState.settings.defaultSubtitleMode) {
                        Text("Off").tag("off")
                        Text("Forced Only").tag("forced")
                        Text("Full").tag("full")
                    }
                    .labelsHidden()
                    .frame(width: 190)
                }
                hairline
                toggleRow("Prefer Subs with Original Audio", subtitle: "Automatically enables subtitles when audio isn't in your preferred language", isOn: $appState.settings.originalAudioPreferredSubs)
                    .padding(.horizontal, 14)
                    .padding(.vertical, 11)
                hairline
                toggleRow("Instant Play on Home Hero", subtitle: "Play picks the top hardware-filtered stream immediately instead of opening Details", isOn: $appState.settings.instantPlay)
                    .padding(.horizontal, 14)
                    .padding(.vertical, 11)
            }

            settingsGroup("Network & Storage") {
                toggleRow("DNS-over-HTTPS (DoH) Fallback", subtitle: "Used only when system DNS cannot reach a source domain", isOn: $appState.settings.dohEnabled)
                    .padding(.horizontal, 14)
                    .padding(.vertical, 11)
                if appState.settings.dohEnabled {
                    hairline
                    pickerRow("DoH Provider") {
                        Picker("", selection: $appState.settings.dohUrl) {
                            Text("Cloudflare").tag("https://cloudflare-dns.com/dns-query")
                            Text("Quad9").tag("https://dns.quad9.net/dns-query")
                        }
                        .labelsHidden()
                        .frame(width: 190)
                    }
                }
                hairline
                HStack {
                    Text("Download Folder")
                        .font(.system(size: 13, weight: .medium))
                    Spacer()
                    TextField("~/Downloads/MkvPlayer", text: $appState.settings.downloadDir)
                        .textFieldStyle(.plain)
                        .font(.system(size: 12, design: .monospaced))
                        .padding(.horizontal, 10)
                        .padding(.vertical, 6)
                        .frame(width: 280)
                        .background(AIOTheme.elevated, in: RoundedRectangle(cornerRadius: 7))
                        .overlay(RoundedRectangle(cornerRadius: 7).stroke(AIOTheme.border, lineWidth: 1))
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 11)
            }

            if let health = appState.playerVM.health {
                HStack(spacing: 16) {
                    toolStatus("ffmpeg", ok: health.ffmpegAvailable)
                    toolStatus("ffprobe", ok: health.ffprobeAvailable)
                    toolStatus("dovi_tool", ok: health.doviToolAvailable, optional: true)
                    Spacer()
                }
                .padding(.horizontal, 4)
            }

            settingsGroup("Diagnostics") {
                HStack {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Troubleshooting Bundle")
                            .font(.system(size: 13, weight: .medium))
                        Text("Copies redacted backend, ffmpeg, ring buffer, AVMetrics, and P2P diagnostics.")
                            .font(.system(size: 11.5))
                            .foregroundStyle(AIOTheme.textTertiary)
                    }
                    Spacer()
                    Button {
                        appState.copyDiagnostics()
                    } label: {
                        Label("Copy Diagnostics", systemImage: "doc.on.doc")
                            .font(.system(size: 12, weight: .semibold))
                            .foregroundStyle(.white)
                            .padding(.horizontal, 12)
                            .padding(.vertical, 6)
                            .background(Color.white.opacity(0.08), in: RoundedRectangle(cornerRadius: 7))
                    }
                    .buttonStyle(.plain)
                    Button {
                        appState.exportDiagnostics()
                    } label: {
                        Label("Export Report…", systemImage: "square.and.arrow.up")
                            .font(.system(size: 12, weight: .semibold))
                            .foregroundStyle(.white)
                            .padding(.horizontal, 12)
                            .padding(.vertical, 6)
                            .background(AIOTheme.accent.opacity(0.8), in: RoundedRectangle(cornerRadius: 7))
                    }
                    .buttonStyle(.plain)
                }
                .padding(14)
            }
        }
    }

    // MARK: - Memory & RAM Buffer Card

    private var totalRamMB: Double {
        Double(ProcessInfo.processInfo.physicalMemory) / (1024.0 * 1024.0)
    }

    private var totalRamGB: Double { totalRamMB / 1024.0 }

    private var maxRamSliderMB: Int {
        let cap = Int((totalRamMB * 0.25).rounded(.down))
        let stepped = max(128, (min(cap, 4096) / 64) * 64)
        return max(stepped, min(4096, max(128, appState.settings.ramBufferLimitMb)))
    }

    private var combinedRamPercent: Double {
        guard totalRamMB > 0 else { return 0 }
        let combined = Double(appState.settings.ramBufferLimitMb) + Double(appState.settings.torrserverCacheMb)
        return combined / totalRamMB * 100.0
    }

    private var memoryZone: (color: Color, label: String) {
        let pct = combinedRamPercent
        if pct <= 15 { return (AIOTheme.success, "Safe") }
        if pct <= 20 { return (AIOTheme.warning, "Heavy") }
        return (AIOTheme.danger, "SSD Swap Risk")
    }

    private func capacitySpec(_ minutes: Double) -> String {
        let value = minutes >= 10 ? String(format: "%.0f", minutes) : String(format: "%.1f", minutes)
        return "~\(value) min"
    }

    private func commitRamLimitInput() {
        let trimmed = appState.ramBufferInputText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let raw = Int(trimmed) else {
            appState.ramBufferInputError = "Enter a whole number in MB (128–4096)."
            return
        }
        let clamped = min(max(raw, 128), 4096)
        appState.ramBufferInputError = raw != clamped ? "Clamped to \(clamped) MB (safe range 128–4096 MB)." : nil
        appState.settings.ramBufferLimitMb = clamped
        appState.ramBufferInputText = "\(clamped)"
        appState.pushBufferSettingsLive()
    }

    private func commitTorrCacheInput() {
        let trimmed = appState.torrCacheInputText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let raw = Int(trimmed) else {
            appState.torrCacheInputError = "Enter a whole number in MB (64–1024)."
            return
        }
        let clamped = min(max(raw, 64), 1024)
        appState.torrCacheInputError = raw != clamped ? "Clamped to \(clamped) MB (safe range 64–1024 MB)." : nil
        appState.settings.torrserverCacheMb = clamped
        appState.torrCacheInputText = "\(clamped)"
        appState.pushBufferSettingsLive()
    }

    private var airpodsAudioCard: some View {
        settingsGroup("AirPods & Audio") {
            VStack(alignment: .leading, spacing: 0) {
                HStack(spacing: 10) {
                    AudioRouteBadgeView(
                        monitor: appState.playerVM.audioMonitor,
                        spatialMode: appState.settings.spatialAudioMode
                    )
                    Spacer()
                    if appState.playerVM.audioMonitor.route.isAirPods,
                       let battery = appState.playerVM.audioMonitor.battery {
                        Text(battery.summary)
                            .font(.system(size: 11, weight: .semibold, design: .monospaced))
                            .foregroundStyle(AIOTheme.textSecondary)
                    }
                }
                .padding(.horizontal, 14)
                .padding(.top, 12)
                .padding(.bottom, 10)
                .onAppear { appState.playerVM.audioMonitor.refreshBatteryForPopover() }

                hairline

                pickerRow("Spatial Audio") {
                    Picker(
                        "",
                        selection: Binding(
                            get: { SpatialAudioMode.from(appState.settings.spatialAudioMode) },
                            set: { appState.playerVM.setSpatialAudioMode($0) }
                        )
                    ) {
                        ForEach(SpatialAudioMode.allCases) { mode in
                            Text(mode.label).tag(mode)
                        }
                    }
                    .labelsHidden()
                    .frame(width: 230)
                }

                Text("Multichannel / Atmos Only keeps 5.1, 7.1, and E-AC-3 Atmos native on AirPods without artificially upmixing stereo tracks.")
                    .font(.system(size: 11.5))
                    .foregroundStyle(AIOTheme.textTertiary)
                    .padding(.horizontal, 14)
                    .padding(.bottom, 10)
                    .fixedSize(horizontal: false, vertical: true)

                hairline

                toggleRow(
                    "Pause when AirPods disconnect",
                    subtitle: "Immediately pauses when AirPods or Bluetooth headphones disconnect so audio never blasts from MacBook speakers",
                    isOn: Binding(
                        get: { appState.settings.pauseOnAirpodsDisconnect },
                        set: { appState.playerVM.setPauseOnAirpodsDisconnect($0) }
                    )
                )
                .padding(.horizontal, 14)
                .padding(.vertical, 11)

                hairline

                toggleRow(
                    "Auto-resume when AirPods reconnect within 60s",
                    subtitle: "Only resumes if playback was paused by an AirPods disconnect, not manually by you",
                    isOn: Binding(
                        get: { appState.settings.autoResumeAirpods },
                        set: { appState.playerVM.setAutoResumeAirpods($0) }
                    )
                )
                .padding(.horizontal, 14)
                .padding(.vertical, 11)

                hairline

                Text("Audio Sync, Night Mode, and Spatial Audio are saved separately for AirPods/Bluetooth and Speakers/Wired, and applied automatically when the output route changes.")
                    .font(.system(size: 11.5))
                    .foregroundStyle(AIOTheme.textTertiary)
                    .padding(.horizontal, 14)
                    .padding(.top, 10)
                    .padding(.bottom, 12)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private var memoryBufferCard: some View {
        settingsGroup("Memory & RAM Buffer") {
            VStack(alignment: .leading, spacing: 12) {
                HStack(alignment: .center, spacing: 10) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("HLS RAM Ring Buffer")
                            .font(.system(size: 13, weight: .medium))
                            .foregroundStyle(AIOTheme.textPrimary)
                        Text("How much of the movie ffmpeg pre-loads into RAM before pausing.")
                            .font(.system(size: 11.5))
                            .foregroundStyle(AIOTheme.textTertiary)
                    }
                    Spacer()
                    Text("\(appState.settings.ramBufferLimitMb) MB")
                        .font(.system(size: 12.5, weight: .semibold, design: .monospaced))
                        .foregroundStyle(AIOTheme.accentBright)
                }

                HStack(spacing: 6) {
                    ForEach([256, 512, 1024, 2048], id: \.self) { mb in
                        let selected = appState.settings.ramBufferLimitMb == mb
                        Button {
                            appState.settings.ramBufferLimitMb = mb
                            appState.ramBufferInputText = "\(mb)"
                            appState.ramBufferInputError = nil
                            appState.pushBufferSettingsLive()
                        } label: {
                            Text(mb >= 1024 ? "\(mb / 1024) GB" : "\(mb) MB")
                                .font(.system(size: 11.5, weight: .semibold))
                                .foregroundStyle(selected ? .white : AIOTheme.textSecondary)
                                .padding(.horizontal, 10)
                                .padding(.vertical, 5)
                                .background(selected ? AIOTheme.accent : Color.white.opacity(0.06), in: Capsule())
                        }
                        .buttonStyle(.plain)
                    }
                    Spacer()
                    TextField("MB", text: $appState.ramBufferInputText)
                        .textFieldStyle(.plain)
                        .font(.system(size: 12, design: .monospaced))
                        .multilineTextAlignment(.trailing)
                        .padding(.horizontal, 8)
                        .padding(.vertical, 5)
                        .frame(width: 72)
                        .background(AIOTheme.elevated, in: RoundedRectangle(cornerRadius: 6))
                        .overlay(RoundedRectangle(cornerRadius: 6).stroke(appState.ramBufferInputError == nil ? AIOTheme.border : AIOTheme.danger, lineWidth: 1))
                        .onSubmit { commitRamLimitInput() }
                    Text("MB")
                        .font(.system(size: 11.5))
                        .foregroundStyle(AIOTheme.textTertiary)
                }

                Slider(
                    value: Binding(
                        get: { Double(appState.settings.ramBufferLimitMb) },
                        set: { raw in
                            let stepped = Int((raw / 64.0).rounded()) * 64
                            let clamped = max(128, min(4096, stepped))
                            if appState.settings.ramBufferLimitMb != clamped {
                                appState.settings.ramBufferLimitMb = clamped
                            }
                            if Int(appState.ramBufferInputText) != clamped { appState.ramBufferInputText = "\(clamped)" }
                            appState.ramBufferInputError = nil
                        }
                    ),
                    in: 128...Double(maxRamSliderMB),
                    step: 64
                )
                .tint(AIOTheme.accentBright)
                .onChange(of: appState.settings.ramBufferLimitMb) { _, newValue in
                    if Int(appState.ramBufferInputText) != newValue { appState.ramBufferInputText = "\(newValue)" }
                    appState.pushBufferSettingsLive()
                }

                if let err = appState.ramBufferInputError {
                    Text(err)
                        .font(.system(size: 11))
                        .foregroundStyle(AIOTheme.danger)
                }

                // Live Capacity & Safety Readout
                let limitMB = Double(appState.settings.ramBufferLimitMb)
                VStack(alignment: .leading, spacing: 6) {
                    Text(
                        "Estimated movie held in RAM: " +
                        capacitySpec(limitMB * 8.0 / 5.0 / 60.0) + " @ 5 Mbps  •  " +
                        capacitySpec(limitMB * 8.0 / 25.0 / 60.0) + " @ 25 Mbps 4K WEB-DL  •  " +
                        capacitySpec(limitMB * 8.0 / 80.0 / 60.0) + " @ 80 Mbps Remux"
                    )
                    .font(.system(size: 11.5, weight: .medium, design: .monospaced))
                    .foregroundStyle(AIOTheme.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)

                    let combinedMB = limitMB + Double(appState.settings.torrserverCacheMb)
                    let fraction = totalRamMB > 0 ? min(1.0, combinedMB / totalRamMB) : 0
                    let zone = memoryZone
                    HStack(spacing: 8) {
                        GeometryReader { geo in
                            ZStack(alignment: .leading) {
                                Capsule().fill(Color.white.opacity(0.1))
                                Capsule()
                                    .fill(zone.color)
                                    .frame(width: max(4, geo.size.width * CGFloat(fraction)))
                            }
                        }
                        .frame(height: 7)
                        Text(String(format: "HLS Ring + TorrServer Cache: %.0f MB / %.1f GB (%.1f%%) • %@", combinedMB, totalRamGB, combinedRamPercent, zone.label))
                            .font(.system(size: 11, weight: .semibold, design: .monospaced))
                            .foregroundStyle(zone.color)
                            .lineLimit(1)
                    }
                    if combinedRamPercent > 20 {
                        HStack(spacing: 5) {
                            Image(systemName: "exclamationmark.triangle.fill")
                                .font(.system(size: 10.5))
                            Text("SSD Swap Risk: combined RAM exceeds 20% of system memory. Lower the ring buffer to stay out of SSD swap.")
                                .font(.system(size: 11))
                        }
                        .foregroundStyle(AIOTheme.danger)
                    }
                }
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(AIOTheme.elevated, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).stroke(AIOTheme.border, lineWidth: 1))
            }
            .padding(14)

            hairline
            // Rewind History Reserve
            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    Text("Rewind History Reserve")
                        .font(.system(size: 13, weight: .medium))
                        .foregroundStyle(AIOTheme.textPrimary)
                    Spacer()
                    Text("\(appState.settings.ramRewindPercent)% behind • \(100 - appState.settings.ramRewindPercent)% ahead")
                        .font(.system(size: 11.5, weight: .semibold, design: .monospaced))
                        .foregroundStyle(AIOTheme.textSecondary)
                }
                Text("How much of the RAM ring stays behind the playhead for instant rewind vs. ahead for pre-loading.")
                    .font(.system(size: 11.5))
                    .foregroundStyle(AIOTheme.textTertiary)
                Slider(
                    value: Binding(
                        get: { Double(appState.settings.ramRewindPercent) },
                        set: { appState.settings.ramRewindPercent = max(5, min(35, Int($0.rounded()))) }
                    ),
                    in: 5...35,
                    step: 1
                )
                .tint(AIOTheme.accentBright)
                .onChange(of: appState.settings.ramRewindPercent) { _, _ in
                    appState.pushBufferSettingsLive()
                }
            }
            .padding(14)

            hairline
            // AVPlayer Forward Buffer
            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    Text("AVPlayer Forward Buffer")
                        .font(.system(size: 13, weight: .medium))
                        .foregroundStyle(AIOTheme.textPrimary)
                    Spacer()
                    Text("\(appState.settings.avplayerForwardBufferSec)s")
                        .font(.system(size: 11.5, weight: .semibold, design: .monospaced))
                        .foregroundStyle(AIOTheme.textSecondary)
                }
                Text("Wired directly to AVPlayerItem.preferredForwardBufferDuration.")
                    .font(.system(size: 11.5))
                    .foregroundStyle(AIOTheme.textTertiary)
                Slider(
                    value: Binding(
                        get: { Double(appState.settings.avplayerForwardBufferSec) },
                        set: { raw in
                            let stepped = Int((raw / 15.0).rounded()) * 15
                            appState.settings.avplayerForwardBufferSec = max(15, min(180, stepped))
                        }
                    ),
                    in: 15...180,
                    step: 15
                )
                .tint(AIOTheme.accentBright)
                .onChange(of: appState.settings.avplayerForwardBufferSec) { _, _ in
                    appState.pushBufferSettingsLive()
                }
            }
            .padding(14)

            hairline
            // TorrServer P2P RAM Cache
            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 10) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("TorrServer P2P RAM Cache")
                            .font(.system(size: 13, weight: .medium))
                            .foregroundStyle(AIOTheme.textPrimary)
                        Text("Sent to managed TorrServer as CacheSize (bytes) with UseDisk: false when P2P is active.")
                            .font(.system(size: 11.5))
                            .foregroundStyle(AIOTheme.textTertiary)
                    }
                    Spacer()
                    TextField("MB", text: $appState.torrCacheInputText)
                        .textFieldStyle(.plain)
                        .font(.system(size: 12, design: .monospaced))
                        .multilineTextAlignment(.trailing)
                        .padding(.horizontal, 8)
                        .padding(.vertical, 5)
                        .frame(width: 72)
                        .background(AIOTheme.elevated, in: RoundedRectangle(cornerRadius: 6))
                        .overlay(RoundedRectangle(cornerRadius: 6).stroke(appState.torrCacheInputError == nil ? AIOTheme.border : AIOTheme.danger, lineWidth: 1))
                        .onSubmit { commitTorrCacheInput() }
                    Text("MB")
                        .font(.system(size: 11.5))
                        .foregroundStyle(AIOTheme.textTertiary)
                }
                Slider(
                    value: Binding(
                        get: { Double(appState.settings.torrserverCacheMb) },
                        set: { raw in
                            let stepped = Int((raw / 64.0).rounded()) * 64
                            let clamped = max(64, min(1024, stepped))
                            if appState.settings.torrserverCacheMb != clamped {
                                appState.settings.torrserverCacheMb = clamped
                            }
                            if Int(appState.torrCacheInputText) != clamped { appState.torrCacheInputText = "\(clamped)" }
                            appState.torrCacheInputError = nil
                        }
                    ),
                    in: 64...1024,
                    step: 64
                )
                .tint(AIOTheme.accentBright)
                .onChange(of: appState.settings.torrserverCacheMb) { _, newValue in
                    if Int(appState.torrCacheInputText) != newValue { appState.torrCacheInputText = "\(newValue)" }
                    appState.pushBufferSettingsLive()
                }
                if let err = appState.torrCacheInputError {
                    Text(err)
                        .font(.system(size: 11))
                        .foregroundStyle(AIOTheme.danger)
                }
            }
            .padding(14)

            hairline
            toggleRow(
                "Pre-buffer in RAM while paused",
                subtitle: "Keeps ffmpeg filling the RAM ring buffer up to the limit while paused, then cleanly pauses it once full.",
                isOn: Binding(
                    get: { appState.settings.prebufferWhilePaused },
                    set: { val in
                        appState.settings.prebufferWhilePaused = val
                        appState.pushBufferSettingsLive()
                    }
                )
            )
            .padding(.horizontal, 14)
            .padding(.vertical, 11)

            hairline
            HStack(spacing: 10) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Recommended for this Mac")
                        .font(.system(size: 13, weight: .medium))
                        .foregroundStyle(AIOTheme.textPrimary)
                    Text("\(Int(totalRamGB.rounded())) GB RAM → \(appState.recommendedRamBufferMb()) MB HLS ring, 15% rewind reserve, 90s AVPlayer buffer, 256 MB TorrServer cache.")
                        .font(.system(size: 11.5))
                        .foregroundStyle(AIOTheme.textTertiary)
                }
                Spacer()
                Button {
                    appState.resetBufferSettingsToRecommended()
                    appState.ramBufferInputText = "\(appState.settings.ramBufferLimitMb)"
                    appState.torrCacheInputText = "\(appState.settings.torrserverCacheMb)"
                    appState.ramBufferInputError = nil
                    appState.torrCacheInputError = nil
                } label: {
                    HStack(spacing: 5) {
                        Image(systemName: "arrow.counterclockwise")
                            .font(.system(size: 10.5, weight: .semibold))
                        Text("Reset to Recommended")
                            .font(.system(size: 11.5, weight: .semibold))
                    }
                    .foregroundStyle(.white)
                    .padding(.horizontal, 10)
                    .padding(.vertical, 6)
                    .background(AIOTheme.accent, in: RoundedRectangle(cornerRadius: 7, style: .continuous))
                }
                .buttonStyle(.plain)
            }
            .padding(14)
        }
        .onAppear {
            appState.ramBufferInputText = "\(appState.settings.ramBufferLimitMb)"
            appState.torrCacheInputText = "\(appState.settings.torrserverCacheMb)"
        }
    }

    // MARK: - 4. Stream Formatting

    private var formattingPane: some View {
        VStack(alignment: .leading, spacing: 24) {
            paneHeader(
                "Formatting",
                subtitle: "Choose which badges show on stream rows and set default sorting."
            )

            settingsGroup("Default Sorting & Cap") {
                pickerRow("Default Sort") {
                    Picker("", selection: $appState.formatting.defaultSort) {
                        ForEach(StreamSortMode.allCases) { mode in
                            Text(mode.label).tag(mode.rawValue)
                        }
                    }
                    .labelsHidden()
                    .frame(width: 180)
                }
                hairline
                pickerRow("Max File Size") {
                    Picker("", selection: $appState.formatting.defaultMaxSizeGB) {
                        Text("Unlimited").tag(0.0)
                        Text("≤ 10 GB").tag(10.0)
                        Text("≤ 20 GB").tag(20.0)
                        Text("≤ 40 GB").tag(40.0)
                        Text("≤ 60 GB").tag(60.0)
                    }
                    .labelsHidden()
                    .frame(width: 180)
                }
            }

            settingsGroup("Visible Badges") {
                Group {
                    toggleRow("Resolution (4K / 1080p)", isOn: $appState.formatting.showResolution)
                    hairline
                    toggleRow("HDR / Dolby Vision", isOn: $appState.formatting.showHDR)
                    hairline
                    toggleRow("Audio / Atmos", isOn: $appState.formatting.showAudio)
                    hairline
                    toggleRow("File Size", isOn: $appState.formatting.showSize)
                    hairline
                    toggleRow("Cached / P2P Badge", isOn: $appState.formatting.showCachedBadge)
                    hairline
                    toggleRow("Provider Name", isOn: $appState.formatting.showProvider)
                    hairline
                    toggleRow("Audio Languages", isOn: $appState.formatting.showLanguages)
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 10)
            }
        }
    }

    // MARK: - 5. Sync & Home

    private var syncAndHomePane: some View {
        VStack(alignment: .leading, spacing: 24) {
            paneHeader(
                "Sync & Home",
                subtitle: "External tracking, skip segments, subtitles, and Home shelf order."
            )

            settingsGroup("Trakt & AniList") {
                VStack(spacing: 10) {
                    HStack {
                        Text("Trakt Client ID").font(.system(size: 13, weight: .medium)).frame(width: 145, alignment: .leading)
                        TextField("Client ID", text: $appState.settings.traktClientId)
                            .textFieldStyle(.plain)
                            .font(.system(size: 12, design: .monospaced))
                            .padding(.horizontal, 10).padding(.vertical, 6)
                            .background(AIOTheme.elevated, in: RoundedRectangle(cornerRadius: 7))
                            .overlay(RoundedRectangle(cornerRadius: 7).stroke(AIOTheme.border, lineWidth: 1))
                    }
                    HStack {
                        Text("Trakt Token").font(.system(size: 13, weight: .medium)).frame(width: 145, alignment: .leading)
                        SecureField("OAuth Bearer Token", text: $appState.settings.traktAccessToken)
                            .textFieldStyle(.plain)
                            .font(.system(size: 12, design: .monospaced))
                            .padding(.horizontal, 10).padding(.vertical, 6)
                            .background(AIOTheme.elevated, in: RoundedRectangle(cornerRadius: 7))
                            .overlay(RoundedRectangle(cornerRadius: 7).stroke(AIOTheme.border, lineWidth: 1))
                    }
                    HStack {
                        Text("AniList Token").font(.system(size: 13, weight: .medium)).frame(width: 145, alignment: .leading)
                        SecureField("OAuth Bearer Token", text: $appState.settings.anilistAccessToken)
                            .textFieldStyle(.plain)
                            .font(.system(size: 12, design: .monospaced))
                            .padding(.horizontal, 10).padding(.vertical, 6)
                            .background(AIOTheme.elevated, in: RoundedRectangle(cornerRadius: 7))
                            .overlay(RoundedRectangle(cornerRadius: 7).stroke(AIOTheme.border, lineWidth: 1))
                    }
                    HStack(spacing: 8) {
                        Button("Sync Now") { Task { await appState.runTwoWaySync() } }
                            .buttonStyle(.bordered)
                            .controlSize(.small)
                        if let status = appState.syncStatus {
                            toolStatus("Trakt", ok: status.traktConnected)
                            toolStatus("AniList", ok: status.anilistConnected)
                            Text("Queued: \(status.queuedCount)  ·  Watched: \(status.watchedCount)")
                                .font(.system(size: 11.5))
                                .foregroundStyle(AIOTheme.textTertiary)
                        }
                        Spacer()
                    }
                    .padding(.top, 2)
                    Text("OAuth tokens are stored in macOS Keychain. Sync runs asynchronously without blocking playback.")
                        .font(.system(size: 11))
                        .foregroundStyle(AIOTheme.textTertiary)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .padding(14)
            }

            settingsGroup("Skip & Subtitles") {
                toggleRow("Auto-skip Intro", isOn: $appState.settings.autoSkipIntro)
                    .padding(.horizontal, 14).padding(.vertical, 10)
                hairline
                toggleRow("Auto-skip Recap", isOn: $appState.settings.autoSkipRecap)
                    .padding(.horizontal, 14).padding(.vertical, 10)
                hairline
                toggleRow("Auto-skip Credits / Outro", isOn: $appState.settings.autoSkipOutro)
                    .padding(.horizontal, 14).padding(.vertical, 10)
                hairline
                HStack {
                    Text("Subtitle Size").font(.system(size: 13, weight: .medium))
                    Spacer()
                    Text("\(Int(appState.settings.subtitleFontSize)) pt")
                        .font(.system(size: 11.5, design: .monospaced))
                        .foregroundStyle(AIOTheme.textTertiary)
                    Slider(value: $appState.settings.subtitleFontSize, in: 14...38)
                        .frame(width: 180)
                        .tint(AIOTheme.accentBright)
                }
                .padding(.horizontal, 14).padding(.vertical, 10)
                hairline
                HStack {
                    Text("Background Opacity").font(.system(size: 13, weight: .medium))
                    Spacer()
                    Text("\(Int(appState.settings.subtitleBgOpacity * 100))%")
                        .font(.system(size: 11.5, design: .monospaced))
                        .foregroundStyle(AIOTheme.textTertiary)
                    Slider(value: $appState.settings.subtitleBgOpacity, in: 0...0.95)
                        .frame(width: 180)
                        .tint(AIOTheme.accentBright)
                }
                .padding(.horizontal, 14).padding(.vertical, 10)
                hairline
                HStack {
                    VStack(alignment: .leading, spacing: 1) {
                        Text("HDR Subtitle Brightness").font(.system(size: 13, weight: .medium))
                        Text("Dims white text in HDR/Dolby Vision to prevent eye strain")
                            .font(.system(size: 10.5))
                            .foregroundStyle(AIOTheme.textTertiary)
                    }
                    Spacer()
                    Text("\(Int((appState.settings.subtitleHdrBrightness * 100).rounded()))%")
                        .font(.system(size: 11.5, design: .monospaced))
                        .foregroundStyle(AIOTheme.textTertiary)
                    Slider(value: $appState.settings.subtitleHdrBrightness, in: 0.4...1.0)
                        .frame(width: 180)
                        .tint(AIOTheme.accentBright)
                        .onChange(of: appState.settings.subtitleHdrBrightness) { _, _ in
                            appState.playerVM.applySubtitleTextStyleRules()
                            Task { await appState.saveSettings() }
                        }
                }
                .padding(.horizontal, 14).padding(.vertical, 10)
            }

            settingsGroup("Home Shelves") {
                toggleRow("Parental Filter", subtitle: "Hide 18+ / adult entries from catalogs", isOn: $appState.settings.parentalFilter)
                    .padding(.horizontal, 14).padding(.vertical, 10)
                ForEach(Array(appState.settings.homeShelves.enumerated()), id: \.element.id) { idx, shelf in
                    hairline
                    HStack(spacing: 10) {
                        Toggle("", isOn: Binding(
                            get: { appState.settings.homeShelves[idx].visible },
                            set: { appState.settings.homeShelves[idx].visible = $0 }
                        ))
                        .labelsHidden()
                        .toggleStyle(.switch)
                        .controlSize(.small)
                        .tint(AIOTheme.accent)
                        Text(shelf.title)
                            .font(.system(size: 13, weight: .medium))
                        Spacer()
                        subtleIconBtn("chevron.up", disabled: idx == 0) {
                            appState.moveHomeShelf(at: idx, direction: -1)
                        }
                        subtleIconBtn("chevron.down", disabled: idx == appState.settings.homeShelves.count - 1) {
                            appState.moveHomeShelf(at: idx, direction: 1)
                        }
                    }
                    .padding(.horizontal, 14)
                    .padding(.vertical, 8)
                }
            }
        }
    }

    // MARK: - Clean Reusable Building Blocks

    private func paneHeader(_ title: String, subtitle: String) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title)
                .font(.system(size: 22, weight: .bold))
                .foregroundStyle(AIOTheme.textPrimary)
            Text(subtitle)
                .font(.system(size: 12.5))
                .foregroundStyle(AIOTheme.textSecondary)
        }
    }

    private func settingsGroup<Content: View>(_ label: String?, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            if let label {
                Text(label.uppercased())
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(AIOTheme.textTertiary)
                    .tracking(0.5)
                    .padding(.leading, 4)
            }
            VStack(spacing: 0) {
                content()
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(AIOTheme.card, in: RoundedRectangle(cornerRadius: 11, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 11, style: .continuous).stroke(AIOTheme.border, lineWidth: 1))
        }
    }

    private var hairline: some View {
        Divider().overlay(AIOTheme.border).padding(.horizontal, 14)
    }

    private func toggleRow(_ title: String, subtitle: String? = nil, isOn: Binding<Bool>) -> some View {
        HStack {
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                    .font(.system(size: 13, weight: .medium))
                    .foregroundStyle(AIOTheme.textPrimary)
                if let subtitle {
                    Text(subtitle)
                        .font(.system(size: 11.5))
                        .foregroundStyle(AIOTheme.textTertiary)
                }
            }
            Spacer()
            Toggle("", isOn: isOn)
                .labelsHidden()
                .toggleStyle(.switch)
                .controlSize(.small)
                .tint(AIOTheme.accent)
        }
    }

    private func pickerRow<Content: View>(_ title: String, @ViewBuilder picker: () -> Content) -> some View {
        HStack {
            Text(title)
                .font(.system(size: 13, weight: .medium))
                .foregroundStyle(AIOTheme.textPrimary)
            Spacer()
            picker()
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
    }

    private func statusLabel(configured: Bool, configuredText: String = "Connected") -> some View {
        HStack(spacing: 5) {
            Circle()
                .fill(configured ? AIOTheme.success : AIOTheme.textTertiary.opacity(0.6))
                .frame(width: 6, height: 6)
            Text(configured ? configuredText : "Not set")
                .font(.system(size: 11.5))
                .foregroundStyle(configured ? AIOTheme.success : AIOTheme.textTertiary)
        }
    }

    private func hwStat(_ label: String, _ value: String, accent: Bool = false) -> some View {
        VStack(alignment: .leading, spacing: 1) {
            Text(label.uppercased())
                .font(.system(size: 9.5, weight: .semibold))
                .foregroundStyle(AIOTheme.textTertiary)
            Text(value)
                .font(.system(size: 11, weight: .semibold, design: .monospaced))
                .foregroundStyle(accent ? AIOTheme.success : AIOTheme.textPrimary)
                .lineLimit(1)
        }
    }

    private func toolStatus(_ name: String, ok: Bool, optional: Bool = false) -> some View {
        HStack(spacing: 5) {
            Circle()
                .fill(ok ? AIOTheme.success : (optional ? AIOTheme.textTertiary : AIOTheme.danger))
                .frame(width: 6, height: 6)
            Text(ok ? "\(name) ready" : (optional ? "\(name) optional" : "\(name) missing"))
                .font(.system(size: 11.5, design: .monospaced))
                .foregroundStyle(ok ? AIOTheme.textSecondary : AIOTheme.textTertiary)
        }
    }

    private func statusColor(_ status: String) -> Color {
        switch status.lowercased() {
        case "ready": return AIOTheme.success
        case "slow", "zero_streams": return AIOTheme.warning
        case "error", "js_error", "fetch_error", "timeout": return AIOTheme.danger
        default: return AIOTheme.textTertiary
        }
    }

    private func subtleIconBtn(_ systemName: String, disabled: Bool = false, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: systemName)
                .font(.system(size: 11, weight: .medium))
                .foregroundStyle(disabled ? AIOTheme.textTertiary.opacity(0.4) : AIOTheme.textSecondary)
                .frame(width: 24, height: 24)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(disabled)
    }

    // MARK: - Plugin Logs Sheet

    private var pluginLogsSheet: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack {
                VStack(alignment: .leading, spacing: 2) {
                    Text(appState.activeLogTitle)
                        .font(.system(size: 16, weight: .bold))
                        .foregroundStyle(AIOTheme.textPrimary)
                    Text(appState.activeLogSummary)
                        .font(.system(size: 11.5, design: .monospaced))
                        .foregroundStyle(AIOTheme.textSecondary)
                }
                Spacer()
                Button("Close") {
                    appState.showPluginLogsSheet = false
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
            }
            Divider().overlay(AIOTheme.border)
            if let err = appState.activeLogError, !err.isEmpty {
                VStack(alignment: .leading, spacing: 4) {
                    Text("Error / Stack Trace")
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(AIOTheme.danger)
                    ScrollView {
                        Text(err)
                            .font(.system(size: 11, design: .monospaced))
                            .foregroundStyle(.white)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .textSelection(.enabled)
                    }
                    .frame(maxHeight: 140)
                    .padding(10)
                    .background(AIOTheme.danger.opacity(0.14), in: RoundedRectangle(cornerRadius: 8))
                    .overlay(RoundedRectangle(cornerRadius: 8).stroke(AIOTheme.danger.opacity(0.4), lineWidth: 1))
                }
            }
            Text("Captured Console Output")
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(AIOTheme.textSecondary)
            ScrollView {
                if appState.activeLogLines.isEmpty {
                    Text("No console output captured yet. Click Test to run a live lookup.")
                        .font(.system(size: 12))
                        .foregroundStyle(AIOTheme.textTertiary)
                        .frame(maxWidth: .infinity, alignment: .leading)
                } else {
                    VStack(alignment: .leading, spacing: 4) {
                        ForEach(Array(appState.activeLogLines.enumerated()), id: \.offset) { _, line in
                            Text(line)
                                .font(.system(size: 11, design: .monospaced))
                                .foregroundStyle(line.hasPrefix("[error]") ? AIOTheme.danger : AIOTheme.textPrimary)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .textSelection(.enabled)
                        }
                    }
                }
            }
            .padding(10)
            .frame(maxWidth: .infinity, minHeight: 180)
            .background(AIOTheme.background, in: RoundedRectangle(cornerRadius: 8))
            .overlay(RoundedRectangle(cornerRadius: 8).stroke(AIOTheme.border, lineWidth: 1))
        }
        .padding(20)
        .frame(width: 620, height: 420)
        .background(AIOTheme.card)
    }
}
