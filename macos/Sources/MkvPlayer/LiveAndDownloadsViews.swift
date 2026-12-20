import AppKit
import SwiftUI

struct LiveTVView: View {
    @ObservedObject var appState: AppState

    var body: some View {
        VStack(alignment: .leading, spacing: 18) {
            HStack {
                Text("Live TV")
                    .font(.system(size: 22, weight: .bold))
                    .foregroundStyle(AIOTheme.textPrimary)
                MetaPill(text: "\(appState.iptvChannels.count) channels")
                Spacer()
            }

            HStack(spacing: 10) {
                TextField("Playlist name", text: $appState.newIptvName)
                    .textFieldStyle(.plain)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 8)
                    .frame(width: 170)
                    .aioCard(cornerRadius: 8)
                TextField("https://…/playlist.m3u or /path/to/list.m3u", text: $appState.newIptvUrl)
                    .textFieldStyle(.plain)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 8)
                    .aioCard(cornerRadius: 8)
                Button {
                    Task { await appState.addIptvPlaylist() }
                } label: {
                    Text("Add Playlist")
                        .font(.system(size: 12.5, weight: .semibold))
                        .foregroundStyle(.white)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 8)
                        .background(AIOTheme.accent, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                }
                .buttonStyle(.plain)
                .disabled(appState.isLoadingIptv)
            }

            if !appState.iptvPlaylists.isEmpty {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 8) {
                        ForEach(appState.iptvPlaylists) { pl in
                            HStack(spacing: 6) {
                                FilterChipButton(
                                    title: "\(pl.name) (\(pl.channelCount))",
                                    active: appState.selectedPlaylistId == pl.id
                                ) {
                                    Task { await appState.loadIptvChannels(playlistId: pl.id) }
                                }
                                Button {
                                    Task { await appState.deleteIptvPlaylist(pl.id) }
                                } label: {
                                    Image(systemName: "trash")
                                        .font(.system(size: 11))
                                        .foregroundStyle(AIOTheme.textTertiary)
                                }
                                .buttonStyle(.plain)
                            }
                        }
                    }
                }
            }

            if !appState.iptvChannels.isEmpty {
                HStack(spacing: 10) {
                    TextField("Filter channels…", text: $appState.iptvFilter)
                        .textFieldStyle(.plain)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 7)
                        .frame(width: 240)
                        .aioCard(cornerRadius: 8)
                    Picker("Group", selection: $appState.iptvGroupFilter) {
                        ForEach(appState.iptvGroups, id: \.self) { g in
                            Text(g).tag(g)
                        }
                    }
                    .frame(width: 170)
                    Spacer()
                }

                ScrollView {
                    LazyVStack(spacing: 8) {
                        ForEach(appState.filteredIptvChannels) { ch in
                            HStack(spacing: 12) {
                                if let logo = ch.logo, let url = URL(string: logo) {
                                    DownsampledImage(url: url, maxPointDimension: 38, contentMode: .fit) {
                                        AIOTheme.elevated
                                    }
                                    .frame(width: 38, height: 26)
                                    .clipShape(RoundedRectangle(cornerRadius: 5))
                                } else {
                                    Image(systemName: "tv")
                                        .foregroundStyle(AIOTheme.textTertiary)
                                        .frame(width: 38, height: 26)
                                }
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(ch.name)
                                        .font(.system(size: 13, weight: .semibold))
                                        .foregroundStyle(AIOTheme.textPrimary)
                                    Text(ch.group)
                                        .font(.system(size: 11))
                                        .foregroundStyle(AIOTheme.textTertiary)
                                }
                                Spacer()
                                BadgePill.hls()
                                Button {
                                    appState.playIptvChannel(ch)
                                } label: {
                                    HStack(spacing: 5) {
                                        Image(systemName: "play.fill").font(.system(size: 10, weight: .bold))
                                        Text("Watch").font(.system(size: 12, weight: .semibold))
                                    }
                                    .foregroundStyle(.white)
                                    .padding(.horizontal, 12)
                                    .padding(.vertical, 6)
                                    .background(AIOTheme.accent, in: RoundedRectangle(cornerRadius: 7))
                                }
                                .buttonStyle(.plain)
                            }
                            .padding(.horizontal, 12)
                            .padding(.vertical, 10)
                            .aioCard()
                        }
                    }
                }
            } else if !appState.isLoadingIptv {
                VStack(spacing: 10) {
                    Image(systemName: "tv.and.mediabox")
                        .font(.system(size: 38, weight: .ultraLight))
                        .foregroundStyle(AIOTheme.textTertiary)
                    Text("Add an M3U / M3U8 playlist to browse and stream live channels.")
                        .font(.system(size: 13))
                        .foregroundStyle(AIOTheme.textSecondary)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .padding(24)
    }
}

struct DownloadsView: View {
    @ObservedObject var appState: AppState

    var body: some View {
        VStack(alignment: .leading, spacing: 18) {
            HStack {
                Text("Downloads")
                    .font(.system(size: 22, weight: .bold))
                    .foregroundStyle(AIOTheme.textPrimary)
                MetaPill(text: "\(appState.downloads.count) items")
                if let storage = appState.downloadsStorage {
                    MetaPill(text: "\(formatBytes(storage.usedBytes)) used", icon: "internaldrive")
                }
                Spacer()
                if let dir = appState.downloadsStorage?.downloadDir, !dir.isEmpty {
                    Button {
                        NSWorkspace.shared.open(URL(fileURLWithPath: dir))
                    } label: {
                        HStack(spacing: 5) {
                            Image(systemName: "folder").font(.system(size: 11, weight: .semibold))
                            Text("Show Folder").font(.system(size: 12, weight: .medium))
                        }
                        .foregroundStyle(AIOTheme.textSecondary)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 6)
                        .aioCard(cornerRadius: 7)
                    }
                    .buttonStyle(.plain)
                }
                Button {
                    Task { await appState.refreshDownloads() }
                } label: {
                    HStack(spacing: 5) {
                        Image(systemName: "arrow.clockwise").font(.system(size: 11, weight: .semibold))
                        Text("Refresh").font(.system(size: 12, weight: .medium))
                    }
                    .foregroundStyle(AIOTheme.textSecondary)
                    .padding(.horizontal, 10)
                    .padding(.vertical, 6)
                    .aioCard(cornerRadius: 7)
                }
                .buttonStyle(.plain)
            }

            if appState.downloads.isEmpty {
                VStack(spacing: 10) {
                    Image(systemName: "arrow.down.circle")
                        .font(.system(size: 38, weight: .ultraLight))
                        .foregroundStyle(AIOTheme.textTertiary)
                    Text("Click the download icon on any stream row to save it locally with sidecar subtitles.")
                        .font(.system(size: 13))
                        .foregroundStyle(AIOTheme.textSecondary)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                ScrollView {
                    LazyVStack(spacing: 10) {
                        ForEach(appState.downloads) { dl in
                            VStack(alignment: .leading, spacing: 10) {
                                HStack(spacing: 10) {
                                    VStack(alignment: .leading, spacing: 4) {
                                        Text(dl.title)
                                            .font(.system(size: 13, weight: .semibold))
                                            .foregroundStyle(AIOTheme.textPrimary)
                                        HStack(spacing: 6) {
                                            BadgePill(text: dl.mode.uppercased(), monospaced: true)
                                            BadgePill(
                                                text: dl.status.capitalized,
                                                background: dl.status == "completed" ? AIOTheme.cachedTint : (dl.status == "failed" ? AIOTheme.danger.opacity(0.25) : AIOTheme.accentSurface),
                                                border: dl.status == "completed" ? AIOTheme.cachedBorder : AIOTheme.border,
                                                foreground: dl.status == "completed" ? AIOTheme.cachedText : AIOTheme.textPrimary
                                            )
                                            Text("\(formatBytes(dl.downloadedBytes))\(dl.totalBytes.map { " / " + formatBytes($0) } ?? "")")
                                                .font(.system(size: 11).monospacedDigit())
                                                .foregroundStyle(AIOTheme.textTertiary)
                                            if !dl.subtitlePaths.isEmpty {
                                                MetaPill(text: "\(dl.subtitlePaths.count) sub(s)", icon: "captions.bubble")
                                            }
                                        }
                                    }
                                    Spacer()
                                    if dl.status == "downloading" || dl.status == "queued" {
                                        Button("Pause") { appState.pauseDownload(dl.id) }
                                            .buttonStyle(.bordered)
                                    } else if dl.status == "paused" || dl.status == "failed" {
                                        Button("Resume") { appState.resumeDownload(dl.id) }
                                            .buttonStyle(.bordered)
                                    } else if dl.status == "completed" {
                                        Button {
                                            appState.playLocalDownload(dl)
                                        } label: {
                                            Label("Play", systemImage: "play.fill")
                                        }
                                        .buttonStyle(.borderedProminent)
                                    }
                                    Button {
                                        appState.deleteDownload(dl.id, removeFile: true)
                                    } label: {
                                        Image(systemName: "trash")
                                            .foregroundStyle(AIOTheme.textTertiary)
                                    }
                                    .buttonStyle(.plain)
                                }

                                if dl.status == "downloading" || dl.progress > 0 {
                                    ProgressView(value: dl.progress)
                                        .tint(AIOTheme.accentBright)
                                }
                                if let err = dl.error {
                                    Text(err).font(.system(size: 11)).foregroundStyle(AIOTheme.danger)
                                }
                            }
                            .padding(14)
                            .aioCard()
                        }
                    }
                }
            }
        }
        .padding(24)
    }

    private func formatBytes(_ bytes: UInt64) -> String {
        let formatter = ByteCountFormatter()
        formatter.allowedUnits = [.useGB, .useMB, .useKB]
        formatter.countStyle = .file
        return formatter.string(fromByteCount: Int64(bytes))
    }
}
