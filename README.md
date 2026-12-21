# PrismPlayer — Free, Open-Source Native macOS 4K HDR / Dolby Vision / Atmos Player

A lightweight, native macOS media and streaming player built for Apple Silicon and styled after **AIOStreams** (obsidian/zinc `#09090B` dark theme with selective `#7C3AED` / `#8B5CF6` violet accents). PrismPlayer remuxes live `.mkv` files and streams into fMP4 HLS **strictly inside a bounded RAM ring buffer** (zero SSD segment wear) and hands native decoding directly to Apple's `AVPlayer` + `AVKit` hardware decoders—zero video re-encoding, zero paid Dolby SDKs, and **100% free & open source with no paywalls or subscriptions**.

> **Status:** Actively under development. Features, playback edge cases, and UI polish are being refined ahead of the first stable public release.

### Screenshots

![Home & Catalog](docs/screenshots/home.jpg)

| Playback & Controls (`4K • DV P8.1 • E-AC-3 Atmos`) | Stats for Nerds (`I`) & RAM Ring Buffer |
|---|---|
| ![Playback & Controls](docs/screenshots/player.jpg) | ![Stats for Nerds](docs/screenshots/stats.jpg) |

---

## Why PrismPlayer?

Watching high-bitrate 4K HDR/Dolby Vision `.mkv` files on macOS usually forces a compromise: heavy Electron apps that miss native macOS polish, paid players locking HDR/Atmos behind subscriptions, or local remuxers that write gigabytes of temporary video segments to your SSD.

PrismPlayer pairs a native **SwiftUI** frontend with a local **Rust** remuxing proxy that streams fMP4 HLS segments straight into RAM over loopback HTTP `PUT`—delivering full Apple XDR/EDR brightness headroom, smooth 120Hz scrolling, and zero temporary segment wear on your SSD.

---

## Quick Install (Apple Silicon, macOS 14+)

1. Download **`PrismPlayer.dmg`** from [GitHub Releases](../../releases), open it, and drag **PrismPlayer.app** into **Applications**.
2. **First launch (ad-hoc signed open-source build):**
   - Right-click **PrismPlayer.app** → **Open** → **Open** (or open once, click **Done**, then go to **System Settings → Privacy & Security → Security → Open Anyway**).
   - *(Alternative Terminal command: `xattr -dr com.apple.quarantine /Applications/PrismPlayer.app`)*
3. **Self-contained bundle:** `PrismPlayer.app` already bundles `mkv-remux-proxy`, `ffmpeg`, `ffprobe`, `dovi_tool`, and `TorrServer` inside `Contents/`—no Homebrew or Terminal setup is required to run the DMG.

---

## First-Time Setup (Watch in 2 Minutes)

- **Home catalogs, search, and episode details** work out of the box via Cinemeta—no account or API key required to start browsing.
- **Choose how you want to watch:**
  - **Local Files (Zero Setup):** Drag and drop any `.mkv`, `.mp4`, `.mov`, `.m4v`, or `.m3u8` file directly onto the PrismPlayer window or Dock icon.
  - **Stremio Addons & Plugins:** Open **Settings → Sources**, paste any Stremio `manifest.json` addon URL (or VyseTV-compatible `repo.json`), and enable it.
  - **Debrid or P2P (Optional):** Add your Real-Debrid / AllDebrid / Premiumize / Debrid-Link / TorBox key in **Settings → Debrid & Servers**, or use the bundled `TorrServer` P2P sidecar (RAM-only, `UseDisk: false`) for `magnet:` links.
  - **Quick Open:** Press `⌘K` anytime to paste a stream URL, `magnet:` link, or jump straight into search.
- **Match your MacBook automatically:** Open **Settings → Playback** and leave **Hardware Profile** set to **Auto-Detect**. PrismPlayer adapts to your Apple Silicon chip and active display—automatically hiding incompatible streams (like AV1 on M1/M2 or HDR on SDR monitors) while keeping a one-click footer toggle to reveal hidden streams anytime.
- **Settings tabs:** **Sources**, **Debrid & Servers**, **Playback**, **Formatting**, and **Sync & Home**.
- **Press Play:** Pick a movie or episode, choose a stream, and press `I` anytime to inspect live codec/HDR info, display Hz/EDR headroom, real upstream speed, buffer health, and RAM ring usage in **Stats for Nerds**.

---

## Features

### RAM-Only Remux Engine & Native Apple Silicon Playback
- **Zero-Copy Video & Audio:** Stream-copies video (`-c:v copy`) to fMP4 HLS for native Apple 4K HDR10 (`hvc1`), Dolby Vision P5/P8 (`dvh1`), full macOS EDR headroom, E-AC-3 Atmos passthrough (`-c:a copy`), TrueHD/DTS fallback (`eac3` `768k` or lossless `alac`), upstream `proxyHeaders` forwarding, and `.mkv` chapter markers.
- **RAM-Only HLS Ring Buffer (Zero SSD Wear):** `ffmpeg` pushes `init*.mp4`, `.m4s`, and `.m3u8` segments directly into memory via a half-close-safe loopback HTTP/1.1 ingest server (`hls_ingest.rs` → `hls_ring.rs`) using `-method PUT -http_persistent 0` with configurable RAM budgets, rewind-reserve eviction, automatic backpressure pacing, live hot-reload (`PUT /settings/buffer`), macOS memory-pressure trimming (`MemoryPressureGuard.swift`), and zero disk writes.
- **Direct & Proxied HLS + Real Upstream Speed:** Public `.m3u8` streams (including fMP4 / `#EXT-X-BYTERANGE` Dolby Atmos) play directly in `AVPlayer` with zero proxy hop; header-protected HLS/IPTV streams route through `/proxy/stream` with full `Range` / `206 Partial Content` forwarding and playlist rewriting. Remote HTTP/Debrid remux inputs flow through `/internal/upstream/{session_id}/g/{gen}/{token}` so Stats for Nerds plots true upstream bytes/sec rather than localhost loopback speed.
- **Apple Silicon Hardware Profile & Display Filter:** Auto-detects your Mac model and live `NSScreen` capabilities (`HardwareMonitor.swift`), dynamically filtering unsupported codecs or SDR/HDR mismatches without deleting sources.

### Interface, Fullscreen Theater, AirPods & Telemetry
- **AIOStreams-Style Dark UI:** `#09090B` obsidian dark theme with `#7C3AED` / `#8B5CF6` violet accents, compact Hero Header, `⌘K` Quick Open palette, instant filter chips (`4K`, `1080p`, `DV`, `HDR10`, `Atmos`, `Cached/Debrid`, `Language`, `Max Size`), Sort dropdown, customizable Stream Formatter rows, and skeleton loaders.
- **Fullscreen Theater Immersion:** Bottom-right fullscreen toggle synced with `NSWindow` notifications, **Native macOS** or **Instant Borderless Fullscreen** (`Settings → Playback`), pure `#000000` letterbox chrome, `2.5s` HUD + traffic-light + safe cursor (`NSCursor.setHiddenUntilMouseMoves`) auto-hide with keep-alive rules, `30s` fullscreen Info Whisper (clock, calculated movie finish time, MacBook battery %), double-click fullscreen, trackpad pinch-to-zoom (`Fit` ↔ `Fill`), and hold-to-`2×` speed (`> 0.35s` hold or `Shift+Space`).
- **Isolated Stats for Nerds (`I`):** Separate HUD displaying codec/HDR profile, live display refresh rate & EDR headroom, real upstream speed sparkline (`Local Disk` for local files), forward buffer, stall/drop counters, active audio output & AirPods battery, and RAM ring buffer usage without re-rendering `AVPlayerView` / `AVPlayerLayer`.
- **Native AirPods & Audio Controls:** CoreAudio route listener (`AudioRouteMonitor.swift`) with per-output presets (AirPods vs Speakers), IOKit battery readout, live **Spatial Audio** mode switching (`AVPlayerItem.allowedAudioSpatializationFormats` without pipeline restart), auto-pause on AirPods disconnect, optional reconnect auto-resume within 60s, and AirPlay picker (`AVRoutePickerView`).
- **Playback Polish:** Automatic stream failover (**Try Next Stream**), Night Mode / Dialogue Boost (audio-only DRC preserving `-c:v copy` and HDR/DV), aspect scaling (`Fit` / `Fill` / `Zoom` / `16:9` / `21:9`), Match Display Refresh Rate (`DisplayRefreshRateManager.swift`), IntroDB/TheIntroDB skip pills (+ auto-skip and offline MKV chapter fallback), in-player Episode Drawer & Up Next countdown, styled Subtitle & Sync drawer (`± ms` offset, font size, opacity, italics/bold/top-alignment, embedded + addon + external `.srt`/`.vtt`/`.ass`), PiP / floating Mini Player, and macOS Media Keys / Control Center (`MPNowPlayingInfoCenter`).

### Sources, Sync, Live TV & Downloads
- **Addons, Plugins & Discovery:** Stremio `manifest.json` addons, sandboxed `rquickjs` JS plugin repos (`96 MB` memory cap, `20 s` overall timeout, `10 s` default per-fetch timeout, SSRF-guarded including redirect validation), optional Cloudflare/Quad9 DoH fallback, TMDB + Cinemeta catalogs (Movies, Series, Anime), Up Next as the **New Episodes** Home shelf with unwatched-episode badges, My List, Continue Watching, Smart Auto-Play track rules (preferred audio language, quality priority, default subtitle mode, and original-audio subtitles), and optional parental filter.
- **Sync, IPTV & Offline Downloads:** Keychain-backed Trakt & AniList two-way sync (`>= 90%` scrobble threshold + offline retry queue), drag-and-drop local files, `magnet:` (confirmation prompt) / `prismplayer://` URL schemes, M3U/M3U8 **Live TV** tab, and resumable direct HTTP / HLS / `.m4v` offline downloads with sidecar subtitle bundling, storage readout, and offline **Play Downloaded** override.

---

## Architecture Overview

```text
[Local File / Addon / Debrid / P2P (TorrServer)]
                    │
                    ▼  (remote HTTP/Debrid metered via /internal/upstream)
   ffmpeg (remux only: -c:v copy -c:a copy)
                    │  HTTP PUT -http_persistent 0 (fMP4 HLS, zero disk writes)
                    ▼
   Half-close-safe loopback ingest (hls_ingest.rs)
                    │
                    ▼
   Bounded RAM ring buffer (hls_ring.rs, memory-pressure aware)
                    │
                    ▼
   Rust proxy (axum + tokio) ──► SwiftUI Frontend (isolated AVPlayer / AVKit + EDR)
```

---

## Keyboard & Trackpad Shortcuts

| Shortcut / Gesture | Action |
|---|---|
| `⌘K` | Quick Open URL / magnet / search palette |
| `⌘V` / `⌘⇧V` | Paste & play clipboard URL / stream |
| `⌘⇧O` | Load external `.srt` / `.vtt` subtitle file |
| `Space` / Single-Click | Play / Pause |
| `Shift + Space` / Hold Click (`> 0.35s`) | Temporary `2×` speed boost |
| `←` / `→` | Seek `−10s` / `+10s` |
| `Shift + ←` / `Shift + →` | Previous / Next chapter |
| `↑` / `↓` | Volume up / down |
| `F` / Double-Click | Toggle fullscreen |
| Trackpad Pinch Out / In | Snap scaling between `Fill` and `Fit` |
| `Z` | Cycle video scaling (`Fit` / `Fill` / `Zoom` / `16:9` / `21:9`) |
| `A` | Cycle audio track |
| `S` | Cycle / toggle Subtitles & Sync |
| `G` / `H` | Nudge subtitle offset `−50ms` / `+50ms` |
| `[` / `]` | Decrease / increase playback speed (`0.5×`–`2.0×`) |
| `P` | Toggle Picture-in-Picture |
| `I` | Toggle Stats for Nerds overlay |
| `Esc` | Close drawer / exit fullscreen / close player |

---

## Repository Layout

```text
PrismPlayer/
├── AGENTS.md
├── LICENSE
├── README.md
├── proxy/
│   ├── Cargo.toml
│   └── src/
│       ├── debrid.rs             # Debrid providers & managed TorrServer lifecycle
│       ├── diagnostics.rs        # Session stats, bitrate watchdog & secret redaction
│       ├── downloads.rs          # Resumable direct/HLS/m4v downloads & subtitle bundling
│       ├── error.rs              # Structured HTTP error responses
│       ├── ffmpeg.rs             # fMP4 HLS remux, DV P7 guard, Night Mode & stderr ring
│       ├── hardware.rs           # Apple Silicon catalog, stream filter & Smart Auto-Play
│       ├── hls_ingest.rs         # Half-close-safe HTTP/1.1 PUT/POST ingest server
│       ├── hls_proxy.rs          # Header-injecting HLS/Range stream proxy & rewriter
│       ├── hls_ring.rs           # Bounded RAM-only fMP4 HLS ring buffer & pacing
│       ├── http_client.rs        # Pooled reqwest client + DoH + streaming client
│       ├── iptv.rs               # M3U / M3U8 playlist parser
│       ├── main.rs               # axum router & server entrypoint
│       ├── media_servers.rs      # Jellyfin / Emby / Plex connector checks
│       ├── parental.rs           # Optional 18+ catalog filtering
│       ├── plugins.rs            # Sandboxed QuickJS plugin runner & diagnostics
│       ├── probe.rs              # ffprobe wrapper, DV/HDR/Atmos parsing & LRU cache
│       ├── provider.rs           # StreamProvider trait, dedup & playability scoring
│       ├── session.rs            # Remux session lifecycle, seeks & health checks
│       ├── skip_segments.rs      # IntroDB/TheIntroDB & offline MKV chapter fallback
│       ├── store.rs              # Atomic JSON state store & settings validation
│       ├── stremio.rs            # Stremio addons, Cinemeta & subtitle fetch
│       ├── sync.rs               # Trakt & AniList two-way sync + retry queue
│       ├── tests.rs              # Unit & live integration tests (78 passing)
│       ├── tmdb.rs               # Optional TMDB v3 catalogs & metadata
│       ├── up_next.rs            # Air-date parsing & Up Next New Episodes shelf
│       ├── upstream_meter.rs     # Atomic real upstream byte-rate meter
│       ├── vysetv_helpers.js     # JS plugin runtime helpers
│       ├── vysetv_vega.js        # Vega/VyseTV plugin compatibility bridge
│       └── web_crypto.rs         # WebCrypto polyfills for JS plugins
├── macos/
│   ├── Package.swift
│   └── Sources/MkvPlayer/
│       ├── AppState.swift
│       ├── AudioPopoverView.swift
│       ├── AudioRouteMonitor.swift
│       ├── CatalogViews.swift
│       ├── ContentView.swift
│       ├── DiagnosticsExporter.swift
│       ├── DisplayRefreshRateManager.swift
│       ├── HardwareMonitor.swift
│       ├── KeychainHelper.swift
│       ├── LiveAndDownloadsViews.swift
│       ├── MediaIntegration.swift
│       ├── MemoryPressureGuard.swift
│       ├── MiniPlayerWindow.swift
│       ├── MkvPlayerApp.swift
│       ├── Models.swift
│       ├── P2PTelemetryView.swift
│       ├── PlayerOverlayView.swift
│       ├── PlayerTheaterController.swift
│       ├── PlayerViewModel.swift
│       ├── PlayerViewRepresentable.swift
│       ├── ProxyClient.swift
│       ├── SettingsView.swift
│       ├── StatsForNerdsOverlay.swift
│       ├── SubtitleParser.swift
│       ├── Components/
│       │   ├── BadgePills.swift
│       │   ├── DownsampledImage.swift
│       │   ├── FilterChipBar.swift
│       │   ├── PosterCard.swift
│       │   ├── QuickOpenPalette.swift
│       │   ├── SkeletonLoaders.swift
│       │   └── StreamFormatterRow.swift
│       └── Theme/
│           └── AIOTheme.swift
└── scripts/
    ├── build-dmg.sh
    └── test-hls.sh
```

---

## Build From Source & Verify

Requirements: Apple Silicon Mac (macOS 14+), Xcode Command Line Tools, Rust (`cargo`), and Homebrew `ffmpeg` (`9.1+` recommended; optionally `dovi_tool` and `TorrServer` for bundling).

```zsh
# Optional build-time dependencies
/bin/bash -c "$(curl -fsSL https://raw.githubusercontent.com/Homebrew/install/HEAD/install.sh)"
eval "$(/opt/homebrew/bin/brew shellenv)"
brew install ffmpeg
# Optional: enables live DV Profile 7 -> Profile 8.1 conversion
brew install dovi_tool

# 1. Verify & test the Rust backend (78 tests)
cargo check --offline --manifest-path proxy/Cargo.toml
cargo clippy --offline --all-targets -- -D warnings --manifest-path proxy/Cargo.toml
cargo test --offline --manifest-path proxy/Cargo.toml -- --test-threads=1

# 2. Build the SwiftUI app and package PrismPlayer.app + PrismPlayer.dmg
swift build -c release --package-path macos
cargo build --release --offline --manifest-path proxy/Cargo.toml
./scripts/build-dmg.sh
```

The app bundle and disk image are output to `dist/PrismPlayer.app` and `dist/PrismPlayer.dmg`.

To verify a live `.mkv` URL in QuickTime Player or Safari:

```zsh
./scripts/test-hls.sh "http://127.0.0.1:11470/<your-stream>.mkv" quicktime
```

---

## Key Proxy API Endpoints

Default bind: `http://127.0.0.1:11480` (configurable via `--port` or `PORT`). State is stored atomically at `~/Library/Application Support/MkvPlayer/state.json` (override with `MKV_PLAYER_STATE_PATH`) and secrets/tokens are stored in macOS Keychain.

- **Remux, HLS & Telemetry:** `GET /health`, `GET /probe`, `POST /session`, `GET|DELETE /session/{id}`, `POST /session/{id}/seek`, `GET /session/{id}/health`, `GET /session/stats`, `GET /diagnostics`, `POST /sessions/cleanup`, `GET /hls/{id}/{file}`, `GET /hls/{id}/g/{gen}/{file}`, `GET /hls/{id}/subtitles/{idx}`, `GET /proxy/stream`, `GET /hls-proxy`, `GET /internal/upstream/{id}/g/{gen}/{token}`
- **Addons, Plugins & Connectors:** `GET|POST /addons`, `PATCH|DELETE /addons/{id}`, `POST /addons/reorder`, `GET|POST /plugin-repos`, `POST /plugin-repos/reorder`, `PATCH|DELETE /plugin-repos/{id}`, `POST /plugin-repos/{id}/refresh`, `PATCH /plugin-repos/{repo_id}/plugins/{plugin_id}`, `POST /sources/add`, `POST /sources/test-repo`, `POST /sources/test-plugin`, `POST /connectors/test`, `GET /providers`, `POST /providers/update`, `GET /hardware/profiles`
- **Catalog, Streams & Subtitles:** `GET /catalog`, `GET /meta/{type}/{id}`, `GET /streams`, `GET /subtitles/search`, `GET /subtitles/fetch`, `GET /skip-segments`, `GET /up-next`
- **Sync, Watch State & Settings:** `GET /sync/status`, `POST /sync/scrobble`, `POST /sync/flush`, `POST /sync/two-way`, `GET|POST /my-list`, `DELETE /my-list/{imdb_id}`, `GET|POST /continue-watching`, `DELETE /continue-watching/{key}`, `GET|PUT /settings`, `PUT /settings/buffer`, `POST /internal/memory-pressure`
- **Debrid, TorrServer P2P, IPTV & Downloads:** `POST /resolve/magnet`, `GET /torrserver/status`, `GET /torrserver/stats`, `GET /p2p/stats`, `POST /torrserver/start`, `POST /torrserver/restart`, `POST /torrserver/stop`, `POST /torrserver/drop`, `GET|POST /iptv/playlists`, `DELETE /iptv/playlists/{id}`, `GET /iptv/channels`, `GET|POST /downloads`, `GET /downloads/storage`, `POST /downloads/{id}/pause`, `POST /downloads/{id}/resume`, `DELETE /downloads/{id}`, `POST /internal/shutdown`

---

## Troubleshooting FAQ

### macOS says "PrismPlayer can't be opened" or "App is damaged"
Because PrismPlayer is an independently distributed open-source app without a paid Apple notarization certificate, macOS Gatekeeper flags the first launch:
1. Right-click **PrismPlayer.app** → **Open** → **Open**, or open once, click **Done**, then go to **System Settings → Privacy & Security → Security → Open Anyway**.
2. If macOS says the app is "damaged" after downloading from a browser, clear the quarantine attribute in Terminal:
   ```zsh
   xattr -dr com.apple.quarantine /Applications/PrismPlayer.app
   ```

### How can I verify PrismPlayer isn't writing HLS video segments to my SSD?
While a movie is playing, run this in Terminal:
```zsh
find /tmp /var/folders -name "*.m4s" -mmin -5 2>/dev/null
```
An empty output confirms zero `.m4s` segments were written to disk. You can also check **Activity Monitor → Disk** (*Bytes Written* for `ffmpeg` stays near `0 KB`) and **Memory** (*Swap Used* stays flat).

### Why are some 4K / AV1 / HDR streams hidden in the Stream Picker?
Your **Hardware Profile** automatically hides streams your chip or active display can't decode efficiently (e.g., AV1 on M1/M2 Macs or HDR on external SDR monitors). Expand the **Hidden Streams** footer at the bottom of the Stream Picker to play them anyway, or adjust your profile in **Settings → Playback**.

### My settings or API keys stayed after reinstalling—are they stored inside the app?
No. User data lives strictly in your Mac's user profile (`~/Library/Application Support/MkvPlayer/`, `UserDefaults`, and macOS Keychain)—never inside `PrismPlayer.app`.

---

## Known Limitations & Notes

- **Dolby Vision Profile 7:** Apple's `AVPlayer` does not decode dual-layer P7 directly. Defaults to stripping RPU to clean HDR10 (`-bsf:v dovi_rpu=strip=1 -tag:v hvc1`); opt-in live P7 → P8.1 piping is available via the bundled `dovi_tool`.
- **TrueHD Atmos / DTS:** Transcoded to `768 kbps` E-AC-3 (5.1) or lossless ALAC. TrueHD Atmos 3D object metadata is not preserved.
- **Zero-Copy Video Codecs:** Only `hevc`, `h264`, and `av1` are accepted for zero-copy fMP4 HLS remuxing; other codecs fall back to hardware `hevc_videotoolbox` encoding.
- **Bitmap Subtitles (PGS / VobSub):** `AVPlayer` HLS text overlays do not render image-based Blu-ray/DVD subtitles directly; PrismPlayer detects PGS/VobSub-only tracks and suggests external text subtitle addons.
- **Storage:** Uses atomic JSON persistence (with `.corrupt` backup recovery) rather than SQLite to avoid C dependencies.
- **Simkl Sync (Planned):** Only Trakt and AniList two-way sync are implemented today. Simkl sync is on the roadmap and is not yet available.

---

## Disclaimer

PrismPlayer is a media player and does not host, provide, or distribute any movies, shows, or copyrighted content. Users are solely responsible for the local files and third-party addons they choose to connect.

## License

GPL-3.0 License — see [LICENSE](LICENSE) for details.
