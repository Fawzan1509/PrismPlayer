import SwiftUI

struct FilterChipButton: View {
    let title: String
    var icon: String? = nil
    let active: Bool
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 5) {
                if let icon {
                    Image(systemName: icon)
                        .font(.system(size: 10, weight: .bold))
                }
                Text(title)
                    .font(.system(size: 11.5, weight: .semibold))
            }
            .foregroundStyle(active ? .white : AIOTheme.textSecondary)
            .padding(.horizontal, 10)
            .padding(.vertical, 5)
            .background(
                active ? AIOTheme.accent : AIOTheme.card,
                in: Capsule()
            )
            .overlay(
                Capsule()
                    .stroke(active ? AIOTheme.accentBright : AIOTheme.border, lineWidth: 1)
            )
            .shadow(color: active ? AIOTheme.accentGlow : .clear, radius: active ? 6 : 0)
        }
        .buttonStyle(.plain)
    }
}

struct FilterChipBar: View {
    @ObservedObject var appState: AppState

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 7) {
                    FilterChipButton(title: "4K", active: appState.filter4KOnly) {
                        appState.filter4KOnly.toggle()
                    }
                    FilterChipButton(title: "1080p", active: appState.filter1080pOnly) {
                        appState.filter1080pOnly.toggle()
                    }
                    FilterChipButton(title: "DV", icon: "sparkles", active: appState.filterDVOnly) {
                        appState.filterDVOnly.toggle()
                    }
                    FilterChipButton(title: "HDR10", active: appState.filterHDR10Only) {
                        appState.filterHDR10Only.toggle()
                    }
                    FilterChipButton(title: "Atmos", icon: "waveform", active: appState.filterAtmosOnly) {
                        appState.filterAtmosOnly.toggle()
                    }
                    FilterChipButton(title: "Cached / Debrid", icon: "bolt.fill", active: appState.filterCachedOnly) {
                        appState.filterCachedOnly.toggle()
                    }

                    if appState.availableLanguages.count > 1 {
                        Menu {
                            ForEach(appState.availableLanguages, id: \.self) { lang in
                                Button {
                                    appState.filterLanguage = lang
                                } label: {
                                    if appState.filterLanguage == lang {
                                        Label(lang, systemImage: "checkmark")
                                    } else {
                                        Text(lang)
                                    }
                                }
                            }
                        } label: {
                            chipMenuLabel(appState.filterLanguage == "All" ? "Language" : appState.filterLanguage, active: appState.filterLanguage != "All")
                        }
                        .menuStyle(.borderlessButton)
                        .fixedSize()
                    }

                    Menu {
                        ForEach([(0.0, "Any Size"), (5.0, "≤ 5 GB"), (15.0, "≤ 15 GB"), (30.0, "≤ 30 GB"), (60.0, "≤ 60 GB")], id: \.0) { val, label in
                            Button {
                                appState.filterMaxSizeGB = val
                            } label: {
                                if appState.filterMaxSizeGB == val {
                                    Label(label, systemImage: "checkmark")
                                } else {
                                    Text(label)
                                }
                            }
                        }
                    } label: {
                        chipMenuLabel(appState.filterMaxSizeGB > 0 ? "≤ \(Int(appState.filterMaxSizeGB)) GB" : "Max Size", active: appState.filterMaxSizeGB > 0)
                    }
                    .menuStyle(.borderlessButton)
                    .fixedSize()

                    Divider().frame(height: 16).opacity(0.25)

                    Menu {
                        ForEach(StreamSortMode.allCases) { mode in
                            Button {
                                appState.streamSortMode = mode
                            } label: {
                                if appState.streamSortMode == mode {
                                    Label(mode.label, systemImage: "checkmark")
                                } else {
                                    Text(mode.label)
                                }
                            }
                        }
                    } label: {
                        HStack(spacing: 5) {
                            Image(systemName: "arrow.up.arrow.down")
                                .font(.system(size: 10, weight: .semibold))
                            Text(appState.streamSortMode.label)
                                .font(.system(size: 11.5, weight: .semibold))
                        }
                        .foregroundStyle(AIOTheme.textPrimary)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 5)
                        .background(AIOTheme.elevated, in: Capsule())
                        .overlay(Capsule().stroke(AIOTheme.borderStrong, lineWidth: 1))
                    }
                    .menuStyle(.borderlessButton)
                    .fixedSize()

                    if appState.hasActiveStreamFilters {
                        Button {
                            appState.resetStreamFilters()
                        } label: {
                            Text("Reset")
                                .font(.system(size: 11, weight: .semibold))
                                .foregroundStyle(AIOTheme.accentBright)
                                .padding(.horizontal, 8)
                                .padding(.vertical, 5)
                        }
                        .buttonStyle(.plain)
                    }
                }
            }

            // Deduplication / source summary line
            HStack(spacing: 8) {
                let providerCount = Set(appState.availableStreams.map(\.providerId)).count
                Text("\(appState.filteredStreams.count) streams from \(providerCount) provider\(providerCount == 1 ? "" : "s")")
                    .font(.system(size: 11, weight: .medium).monospacedDigit())
                    .foregroundStyle(AIOTheme.textSecondary)
                if appState.duplicatesHidden > 0 {
                    Text("• \(appState.duplicatesHidden) duplicate\(appState.duplicatesHidden == 1 ? "" : "s") hidden")
                        .font(.system(size: 11, weight: .medium).monospacedDigit())
                        .foregroundStyle(AIOTheme.textTertiary)
                }
                if appState.filteredStreams.count != appState.availableStreams.count {
                    Text("• \(appState.availableStreams.count - appState.filteredStreams.count) filtered out")
                        .font(.system(size: 11, weight: .medium).monospacedDigit())
                        .foregroundStyle(AIOTheme.accentBright)
                }
            }
        }
    }

    private func chipMenuLabel(_ text: String, active: Bool) -> some View {
        HStack(spacing: 4) {
            Text(text)
                .font(.system(size: 11.5, weight: .semibold))
            Image(systemName: "chevron.down")
                .font(.system(size: 9, weight: .bold))
        }
        .foregroundStyle(active ? .white : AIOTheme.textSecondary)
        .padding(.horizontal, 10)
        .padding(.vertical, 5)
        .background(active ? AIOTheme.accentSurface : AIOTheme.card, in: Capsule())
        .overlay(Capsule().stroke(active ? AIOTheme.accentBright.opacity(0.6) : AIOTheme.border, lineWidth: 1))
    }
}
