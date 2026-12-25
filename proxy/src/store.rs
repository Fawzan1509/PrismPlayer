use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

use crate::error::ApiError;

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AudioFallbackMode {
    #[default]
    Eac3,
    Alac,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HomeShelfConfig {
    pub id: String,
    pub title: String,
    #[serde(default = "default_true")]
    pub visible: bool,
    #[serde(default)]
    pub order: i32,
}

pub fn default_home_shelves() -> Vec<HomeShelfConfig> {
    vec![
        HomeShelfConfig { id: "continue_watching".to_string(), title: "Continue Watching".to_string(), visible: true, order: 0 },
        HomeShelfConfig { id: "up_next".to_string(), title: "Up Next / New Episodes".to_string(), visible: true, order: 1 },
        HomeShelfConfig { id: "my_list".to_string(), title: "My List".to_string(), visible: true, order: 2 },
        HomeShelfConfig { id: "trending_movies".to_string(), title: "Trending Movies".to_string(), visible: true, order: 3 },
        HomeShelfConfig { id: "trending_series".to_string(), title: "Trending Series".to_string(), visible: true, order: 4 },
        HomeShelfConfig { id: "anime".to_string(), title: "Anime".to_string(), visible: true, order: 5 },
        HomeShelfConfig { id: "live_tv".to_string(), title: "Live TV".to_string(), visible: true, order: 6 },
    ]
}

pub const SPATIAL_AUDIO_MULTICHANNEL: &str = "multichannel";
pub const SPATIAL_AUDIO_ALL: &str = "all";
pub const SPATIAL_AUDIO_OFF: &str = "off";
pub const AUDIO_OFFSET_MIN_MS: i32 = -500;
pub const AUDIO_OFFSET_MAX_MS: i32 = 500;

fn default_spatial_audio_mode() -> String {
    SPATIAL_AUDIO_MULTICHANNEL.to_string()
}

pub fn is_valid_spatial_audio_mode(mode: &str) -> bool {
    matches!(mode, SPATIAL_AUDIO_MULTICHANNEL | SPATIAL_AUDIO_ALL | SPATIAL_AUDIO_OFF)
}

/// Per-output audio preset (AirPods/Bluetooth vs. Speakers/Wired).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AudioOutputPreset {
    #[serde(default)]
    pub audio_offset_ms: i32,
    #[serde(default)]
    pub night_mode: bool,
    #[serde(default = "default_spatial_audio_mode")]
    pub spatial_audio_mode: String,
}

impl Default for AudioOutputPreset {
    fn default() -> Self {
        Self {
            audio_offset_ms: 0,
            night_mode: false,
            spatial_audio_mode: default_spatial_audio_mode(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct AudioOutputPresets {
    #[serde(default)]
    pub airpods: AudioOutputPreset,
    #[serde(default)]
    pub speakers: AudioOutputPreset,
}

/// Clamps offsets and replaces invalid spatial-audio modes with the default.
pub fn normalize_audio_output_settings(settings: &mut AppSettings) {
    if !is_valid_spatial_audio_mode(&settings.spatial_audio_mode) {
        settings.spatial_audio_mode = default_spatial_audio_mode();
    }
    for preset in [
        &mut settings.audio_output_presets.airpods,
        &mut settings.audio_output_presets.speakers,
    ] {
        preset.audio_offset_ms = preset
            .audio_offset_ms
            .clamp(AUDIO_OFFSET_MIN_MS, AUDIO_OFFSET_MAX_MS);
        if !is_valid_spatial_audio_mode(&preset.spatial_audio_mode) {
            preset.spatial_audio_mode = default_spatial_audio_mode();
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SeriesTrackPref {
    #[serde(default)]
    pub audio_lang: Option<String>,
    #[serde(default)]
    pub subtitle_lang: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    #[serde(default)]
    pub doh_enabled: bool,
    #[serde(default = "default_doh_url")]
    pub doh_url: String,
    #[serde(default)]
    pub auto_skip_intro: bool,
    #[serde(default)]
    pub auto_skip_recap: bool,
    #[serde(default)]
    pub auto_skip_outro: bool,
    #[serde(default)]
    pub tmdb_api_key: String,
    // External tracking & Debrid & Media Servers
    #[serde(default)]
    pub real_debrid_api_key: String,
    #[serde(default)]
    pub alldebrid_api_key: String,
    #[serde(default)]
    pub premiumize_api_key: String,
    #[serde(default)]
    pub debridlink_api_key: String,
    #[serde(default)]
    pub torbox_api_key: String,
    #[serde(default)]
    pub jellyfin_url: String,
    #[serde(default)]
    pub jellyfin_token: String,
    #[serde(default)]
    pub emby_url: String,
    #[serde(default)]
    pub emby_token: String,
    #[serde(default)]
    pub plex_url: String,
    #[serde(default)]
    pub plex_token: String,
    #[serde(default = "default_true")]
    pub torrserver_enabled: bool,
    #[serde(default)]
    pub torrserver_custom_path_enabled: bool,
    #[serde(default)]
    pub torrserver_path: String,
    #[serde(default = "default_torrserver_port")]
    pub torrserver_port: u16,
    #[serde(default)]
    pub torrserver_prestart: bool,
    #[serde(default = "default_torrserver_idle_sleep_secs")]
    pub torrserver_idle_sleep_secs: u64, // 300 (5m), 600 (10m), 0 (Never)
    #[serde(default = "default_torrserver_cache_mb")]
    pub torrserver_cache_mb: u64,
    #[serde(default = "default_torrserver_preload")]
    pub torrserver_preload_cache: u64,
    #[serde(default = "default_torrserver_conns")]
    pub torrserver_connections_limit: u64,
    #[serde(default)]
    pub torrserver_force_encrypt: bool,
    #[serde(default)]
    pub audio_fallback: AudioFallbackMode,
    // Native macOS AirPods & audio route integration
    #[serde(default = "default_spatial_audio_mode")]
    pub spatial_audio_mode: String, // "multichannel" | "all" | "off"
    #[serde(default = "default_true")]
    pub pause_on_airpods_disconnect: bool,
    #[serde(default)]
    pub auto_resume_airpods: bool,
    #[serde(default)]
    pub audio_output_presets: AudioOutputPresets,
    #[serde(default = "default_sub_font_size")]
    pub subtitle_font_size: f64,
    #[serde(default = "default_sub_opacity")]
    pub subtitle_bg_opacity: f64,
    /// Subtitle luminance during HDR / Dolby Vision playback (default 0.75 to avoid searing #FFFFFF).
    #[serde(default = "default_sub_hdr_brightness")]
    pub subtitle_hdr_brightness: f64,
    /// Per-series remembered audio & subtitle languages (keyed by series IMDb/TMDB ID).
    #[serde(default)]
    pub series_track_prefs: std::collections::HashMap<String, SeriesTrackPref>,
    #[serde(default)]
    pub download_dir: String,
    // External tracking (Trakt & AniList)
    #[serde(default)]
    pub trakt_client_id: String,
    #[serde(default)]
    pub trakt_access_token: String,
    #[serde(default)]
    pub trakt_refresh_token: String,
    #[serde(default)]
    pub anilist_access_token: String,
    // Playback & picture-quality polish
    #[serde(default = "default_true")]
    pub auto_failover: bool,
    #[serde(default)]
    pub night_mode: bool,
    #[serde(default)]
    pub match_frame_rate: bool,
    #[serde(default = "default_aspect_mode")]
    pub video_aspect_mode: String, // "fit" | "fill" | "zoom" | "16:9" | "21:9"
    #[serde(default = "default_fullscreen_style")]
    pub fullscreen_style: String, // "native" | "borderless"
    // Parental filter & custom Home shelf order
    #[serde(default)]
    pub parental_filter: bool,
    #[serde(default = "default_home_shelves")]
    pub home_shelves: Vec<HomeShelfConfig>,
    // Apple Silicon Hardware Profile & bandwidth-saving filter
    #[serde(default = "default_hardware_profile_id")]
    pub hardware_profile_id: String,
    #[serde(default = "default_true")]
    pub hardware_strict_codec: bool,
    #[serde(default)]
    pub hardware_allow_4k_sdr: bool,
    #[serde(default = "default_true")]
    pub hardware_allow_4k_remux: bool,
    #[serde(default = "default_true")]
    pub hardware_adapt_display: bool,
    /// Strict native filter: hide streams with codecs, bit depths, or HDR profiles
    /// that the active Mac / display cannot decode natively.
    #[serde(default = "default_true")]
    pub hide_unsupported_streams: bool,
    // Smart Auto-Play & Track Rules
    #[serde(default = "default_preferred_audio_lang")]
    pub preferred_audio_lang: String,
    #[serde(default = "default_true")]
    pub original_audio_preferred_subs: bool,
    #[serde(default = "default_subtitle_mode")]
    pub default_subtitle_mode: String, // "off" | "forced" | "full"
    #[serde(default = "default_quality_priority")]
    pub quality_priority: String, // "balanced" | "highest_fidelity" | "bandwidth_saver"
    #[serde(default)]
    pub instant_play: bool,
    // Memory & RAM Buffer
    #[serde(default = "default_ram_buffer_limit_mb")]
    pub ram_buffer_limit_mb: u64,
    #[serde(default = "default_ram_rewind_percent")]
    pub ram_rewind_percent: u64,
    #[serde(default = "default_avplayer_forward_buffer_sec")]
    pub avplayer_forward_buffer_sec: u64,
    #[serde(default = "default_true")]
    pub prebuffer_while_paused: bool,
    /// Opt-in, off-by-default escape hatch for CDNs/R2 endpoints with broken TLS chains.
    /// Strict certificate verification always remains ON by default.
    #[serde(default)]
    pub allow_insecure_tls_fallback: bool,
}

/// Partial live-reload payload for `PUT /settings/buffer`.
/// Signed integers are used so negative values are clamped (not a JSON parse error).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct BufferSettingsUpdate {
    pub ram_buffer_limit_mb: Option<i64>,
    pub ram_rewind_percent: Option<i64>,
    pub avplayer_forward_buffer_sec: Option<i64>,
    pub prebuffer_while_paused: Option<bool>,
    pub torrserver_cache_mb: Option<i64>,
}

pub const RAM_BUFFER_MIN_MB: u64 = 128;
pub const RAM_BUFFER_MAX_MB: u64 = 4096;
pub const REWIND_MIN_PERCENT: u64 = 5;
pub const REWIND_MAX_PERCENT: u64 = 35;
pub const AVPLAYER_BUFFER_MIN_SEC: u64 = 15;
pub const AVPLAYER_BUFFER_MAX_SEC: u64 = 180;
pub const TORRSERVER_CACHE_MIN_MB: u64 = 64;
pub const TORRSERVER_CACHE_MAX_MB: u64 = 1024;

pub fn clamp_ram_buffer_mb(v: i64) -> u64 {
    v.clamp(RAM_BUFFER_MIN_MB as i64, RAM_BUFFER_MAX_MB as i64) as u64
}
pub fn clamp_ram_rewind_percent(v: i64) -> u64 {
    v.clamp(REWIND_MIN_PERCENT as i64, REWIND_MAX_PERCENT as i64) as u64
}
pub fn clamp_avplayer_forward_buffer_sec(v: i64) -> u64 {
    v.clamp(AVPLAYER_BUFFER_MIN_SEC as i64, AVPLAYER_BUFFER_MAX_SEC as i64) as u64
}
pub fn clamp_torrserver_cache_mb(v: i64) -> u64 {
    v.clamp(TORRSERVER_CACHE_MIN_MB as i64, TORRSERVER_CACHE_MAX_MB as i64) as u64
}

fn default_doh_url() -> String {
    "https://cloudflare-dns.com/dns-query".to_string()
}
fn default_torrserver_port() -> u16 {
    8090
}
fn default_torrserver_idle_sleep_secs() -> u64 {
    300
}
fn default_torrserver_cache_mb() -> u64 {
    512
}
fn default_torrserver_preload() -> u64 {
    25
}
fn default_torrserver_conns() -> u64 {
    100
}
fn default_sub_font_size() -> f64 {
    21.0
}
fn default_sub_opacity() -> f64 {
    0.65
}
fn default_sub_hdr_brightness() -> f64 {
    0.75
}
fn default_aspect_mode() -> String {
    "fit".to_string()
}
fn default_fullscreen_style() -> String {
    "native".to_string()
}
fn default_hardware_profile_id() -> String {
    "auto".to_string()
}
fn default_preferred_audio_lang() -> String {
    "eng".to_string()
}
fn default_subtitle_mode() -> String {
    "forced".to_string()
}
fn default_quality_priority() -> String {
    "balanced".to_string()
}
fn default_ram_buffer_limit_mb() -> u64 {
    1024
}
fn default_ram_rewind_percent() -> u64 {
    15
}
fn default_avplayer_forward_buffer_sec() -> u64 {
    90
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            doh_enabled: false,
            doh_url: default_doh_url(),
            auto_skip_intro: false,
            auto_skip_recap: false,
            auto_skip_outro: false,
            tmdb_api_key: String::new(),
            real_debrid_api_key: String::new(),
            alldebrid_api_key: String::new(),
            premiumize_api_key: String::new(),
            debridlink_api_key: String::new(),
            torbox_api_key: String::new(),
            jellyfin_url: String::new(),
            jellyfin_token: String::new(),
            emby_url: String::new(),
            emby_token: String::new(),
            plex_url: String::new(),
            plex_token: String::new(),
            torrserver_enabled: true,
            torrserver_custom_path_enabled: false,
            torrserver_path: String::new(),
            torrserver_port: default_torrserver_port(),
            torrserver_prestart: false,
            torrserver_idle_sleep_secs: default_torrserver_idle_sleep_secs(),
            torrserver_cache_mb: default_torrserver_cache_mb(),
            torrserver_preload_cache: default_torrserver_preload(),
            torrserver_connections_limit: default_torrserver_conns(),
            torrserver_force_encrypt: false,
            audio_fallback: AudioFallbackMode::Eac3,
            spatial_audio_mode: default_spatial_audio_mode(),
            pause_on_airpods_disconnect: true,
            auto_resume_airpods: false,
            audio_output_presets: AudioOutputPresets::default(),
            subtitle_font_size: default_sub_font_size(),
            subtitle_bg_opacity: default_sub_opacity(),
            subtitle_hdr_brightness: default_sub_hdr_brightness(),
            series_track_prefs: std::collections::HashMap::new(),
            download_dir: default_download_dir(),
            trakt_client_id: String::new(),
            trakt_access_token: String::new(),
            trakt_refresh_token: String::new(),
            anilist_access_token: String::new(),
            auto_failover: true,
            night_mode: false,
            match_frame_rate: false,
            video_aspect_mode: default_aspect_mode(),
            fullscreen_style: default_fullscreen_style(),
            parental_filter: false,
            home_shelves: default_home_shelves(),
            hardware_profile_id: default_hardware_profile_id(),
            hardware_strict_codec: true,
            hardware_allow_4k_sdr: false,
            hardware_allow_4k_remux: true,
            hardware_adapt_display: true,
            hide_unsupported_streams: true,
            preferred_audio_lang: default_preferred_audio_lang(),
            original_audio_preferred_subs: true,
            default_subtitle_mode: default_subtitle_mode(),
            quality_priority: default_quality_priority(),
            instant_play: false,
            ram_buffer_limit_mb: default_ram_buffer_limit_mb(),
            ram_rewind_percent: default_ram_rewind_percent(),
            avplayer_forward_buffer_sec: default_avplayer_forward_buffer_sec(),
            prebuffer_while_paused: true,
            allow_insecure_tls_fallback: false,
        }
    }
}

pub fn normalize_home_shelves(shelves: &mut Vec<HomeShelfConfig>) {
    let defaults = default_home_shelves();
    if shelves.is_empty() {
        *shelves = defaults;
        return;
    }
    let mut next_order = shelves.iter().map(|s| s.order).max().unwrap_or(-1) + 1;
    for def in defaults {
        if !shelves.iter().any(|s| s.id == def.id) {
            let mut item = def;
            item.order = next_order;
            next_order += 1;
            shelves.push(item);
        }
    }
    shelves.sort_by_key(|s| s.order);
    for (idx, shelf) in shelves.iter_mut().enumerate() {
        shelf.order = idx as i32;
    }
}

pub fn default_download_dir() -> String {
    if let Ok(home) = std::env::var("HOME") {
        PathBuf::from(home)
            .join("Downloads")
            .join("MkvPlayer")
            .display()
            .to_string()
    } else {
        "/tmp/mkv-player-downloads".to_string()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StremioAddon {
    pub id: String,
    pub manifest_url: String,
    pub base_url: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub resources: Vec<String>,
    #[serde(default)]
    pub types: Vec<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub order: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginEntry {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub description: String,
    pub script_url: String,
    #[serde(default)]
    pub media_types: Vec<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub last_status: Option<String>, // "ready" | "slow" | "error"
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub last_logs: Vec<String>,
    #[serde(default)]
    pub last_run_unix: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginRepo {
    pub id: String,
    pub repo_url: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub order: i32,
    #[serde(default)]
    pub format: String, // "vysetv_repo" | "scraper_manifest"
    #[serde(default)]
    pub plugins: Vec<PluginEntry>,
    #[serde(default)]
    pub last_status: Option<String>,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub last_refreshed_unix: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderConfig {
    pub id: String,
    pub name: String,
    /// "stremio_addon" | "plugin_repo" | "debrid" | "builtin"
    pub kind: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub order: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedItem {
    pub imdb_id: String,
    #[serde(rename = "type")]
    pub media_type: String,
    pub name: String,
    #[serde(default)]
    pub poster: Option<String>,
    #[serde(default)]
    pub background: Option<String>,
    #[serde(default)]
    pub year: Option<String>,
    #[serde(default)]
    pub added_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WatchProgress {
    pub key: String, // "{imdb_id}" or "{imdb_id}:{season}:{episode}"
    pub imdb_id: String,
    #[serde(rename = "type")]
    pub media_type: String,
    pub title: String,
    #[serde(default)]
    pub episode_title: Option<String>,
    #[serde(default)]
    pub poster: Option<String>,
    #[serde(default)]
    pub season: Option<u32>,
    #[serde(default)]
    pub episode: Option<u32>,
    pub position_seconds: f64,
    pub duration_seconds: f64,
    #[serde(default)]
    pub stream_url: Option<String>,
    pub updated_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SyncQueueItem {
    pub id: String,
    /// "trakt" | "anilist"
    pub target: String,
    /// "start" | "pause" | "stop"
    pub action: String,
    pub media_type: String,
    pub imdb_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub season: Option<u32>,
    #[serde(default)]
    pub episode: Option<u32>,
    pub progress_percent: f64,
    #[serde(default)]
    pub anilist_id: Option<u64>,
    #[serde(default)]
    pub attempts: u32,
    #[serde(default)]
    pub last_error: Option<String>,
    pub created_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IptvPlaylist {
    pub id: String,
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub channel_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadRecord {
    pub id: String,
    pub title: String,
    pub url: String,
    #[serde(default)]
    pub headers: std::collections::HashMap<String, String>,
    /// "direct" | "hls" | "remux_m4v"
    pub mode: String,
    pub output_path: String,
    #[serde(default)]
    pub subtitle_paths: Vec<String>,
    /// "queued" | "downloading" | "paused" | "completed" | "failed" | "cancelled"
    pub status: String,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    #[serde(default)]
    pub progress: f64,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub imdb_id: Option<String>,
    #[serde(default)]
    pub media_type: Option<String>,
    #[serde(default)]
    pub season: Option<u32>,
    #[serde(default)]
    pub episode: Option<u32>,
    #[serde(default)]
    pub series_id: Option<String>,
    #[serde(default)]
    pub series_title: Option<String>,
    #[serde(default)]
    pub poster: Option<String>,
    #[serde(default)]
    pub year: Option<u32>,
    #[serde(default)]
    pub group_id: Option<String>,
    pub created_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PersistedState {
    #[serde(default)]
    pub addons: Vec<StremioAddon>,
    #[serde(default)]
    pub plugin_repos: Vec<PluginRepo>,
    #[serde(default)]
    pub provider_order: Vec<ProviderConfig>,
    #[serde(default)]
    pub settings: AppSettings,
    #[serde(default)]
    pub my_list: Vec<SavedItem>,
    #[serde(default)]
    pub continue_watching: Vec<WatchProgress>,
    #[serde(default)]
    pub watched_ids: Vec<String>,
    #[serde(default)]
    pub scrobble_queue: Vec<SyncQueueItem>,
    #[serde(default)]
    pub iptv_playlists: Vec<IptvPlaylist>,
    #[serde(default)]
    pub downloads: Vec<DownloadRecord>,
}

fn default_true() -> bool {
    true
}

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn make_id(prefix: &str) -> String {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{prefix}_{:x}_{n}", now_unix())
}

#[derive(Clone)]
pub struct AppStore {
    path: PathBuf,
    state: Arc<RwLock<PersistedState>>,
}

impl AppStore {
    pub fn load() -> Self {
        Self::load_from_path(resolve_state_path())
    }

    pub fn load_from_path(path: PathBuf) -> Self {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let mut initial: PersistedState = match std::fs::read_to_string(&path) {
            Ok(raw) if !raw.trim().is_empty() => match serde_json::from_str(&raw) {
                Ok(parsed) => parsed,
                Err(err) => {
                    eprintln!("warning: corrupt state file at {} ({err}); backing up and resetting to defaults", path.display());
                    let backup = path.with_extension("json.corrupt");
                    let _ = std::fs::copy(&path, backup);
                    PersistedState::default()
                }
            },
            _ => PersistedState::default(),
        };

        for dl in &mut initial.downloads {
            if dl.status == "downloading" || dl.status == "queued" {
                dl.status = "paused".to_string();
            }
        }
        normalize_home_shelves(&mut initial.settings.home_shelves);
        normalize_audio_output_settings(&mut initial.settings);
        ensure_builtin_providers(&mut initial);

        Self {
            path,
            state: Arc::new(RwLock::new(initial)),
        }
    }

    pub fn path(&self) -> &PathBuf {
        &self.path
    }

    pub async fn read<T>(&self, f: impl FnOnce(&PersistedState) -> T) -> T {
        let guard = self.state.read().await;
        f(&guard)
    }

    pub async fn update<T>(
        &self,
        f: impl FnOnce(&mut PersistedState) -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        let mut guard = self.state.write().await;
        let result = f(&mut guard)?;
        normalize_home_shelves(&mut guard.settings.home_shelves);
        normalize_audio_output_settings(&mut guard.settings);
        ensure_builtin_providers(&mut guard);
        let serialized = serde_json::to_vec_pretty(&*guard).map_err(|err| {
            ApiError::internal("state_serialize_failed", format!("Failed to save state: {err}"))
        })?;
        drop(guard);
        write_atomic(&self.path, &serialized).await?;
        Ok(result)
    }
}

fn ensure_builtin_providers(state: &mut PersistedState) {
    let mut known_ids: Vec<(String, String, String, bool)> = Vec::new();
    for addon in &state.addons {
        known_ids.push((
            format!("addon:{}", addon.id),
            addon.name.clone(),
            "stremio_addon".to_string(),
            addon.enabled,
        ));
    }
    for repo in &state.plugin_repos {
        known_ids.push((
            format!("repo:{}", repo.id),
            repo.name.clone(),
            "plugin_repo".to_string(),
            repo.enabled,
        ));
    }
    known_ids.push((
        "debrid:real_debrid".to_string(),
        "Real-Debrid".to_string(),
        "debrid".to_string(),
        !state.settings.real_debrid_api_key.trim().is_empty(),
    ));
    known_ids.push((
        "debrid:alldebrid".to_string(),
        "AllDebrid".to_string(),
        "debrid".to_string(),
        !state.settings.alldebrid_api_key.trim().is_empty(),
    ));
    known_ids.push((
        "debrid:premiumize".to_string(),
        "Premiumize".to_string(),
        "debrid".to_string(),
        !state.settings.premiumize_api_key.trim().is_empty(),
    ));
    known_ids.push((
        "debrid:debridlink".to_string(),
        "Debrid-Link".to_string(),
        "debrid".to_string(),
        !state.settings.debridlink_api_key.trim().is_empty(),
    ));
    known_ids.push((
        "debrid:torbox".to_string(),
        "TorBox".to_string(),
        "debrid".to_string(),
        !state.settings.torbox_api_key.trim().is_empty(),
    ));
    known_ids.push((
        "media_server:jellyfin".to_string(),
        "Jellyfin".to_string(),
        "media_server".to_string(),
        !state.settings.jellyfin_url.trim().is_empty(),
    ));
    known_ids.push((
        "media_server:emby".to_string(),
        "Emby".to_string(),
        "media_server".to_string(),
        !state.settings.emby_url.trim().is_empty(),
    ));
    known_ids.push((
        "media_server:plex".to_string(),
        "Plex".to_string(),
        "media_server".to_string(),
        !state.settings.plex_url.trim().is_empty(),
    ));
    known_ids.push((
        "builtin:torrserver".to_string(),
        "TorrServer P2P".to_string(),
        "p2p".to_string(),
        state.settings.torrserver_enabled,
    ));

    state
        .provider_order
        .retain(|p| known_ids.iter().any(|(id, _, _, _)| id == &p.id));

    let mut next_order = state
        .provider_order
        .iter()
        .map(|p| p.order)
        .max()
        .unwrap_or(-1)
        + 1;

    for (id, name, kind, enabled_default) in known_ids {
        if let Some(existing) = state.provider_order.iter_mut().find(|p| p.id == id) {
            existing.name = name;
            existing.kind = kind;
        } else {
            state.provider_order.push(ProviderConfig {
                id,
                name,
                kind,
                enabled: enabled_default,
                order: next_order,
            });
            next_order += 1;
        }
    }
    state.provider_order.sort_by_key(|p| p.order);
}

fn resolve_state_path() -> PathBuf {
    if let Ok(custom) = std::env::var("MKV_PLAYER_STATE_PATH") {
        return PathBuf::from(custom);
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("MkvPlayer")
            .join("state.json");
    }
    PathBuf::from(".mkv-player-state.json")
}

async fn write_atomic(path: &PathBuf, bytes: &[u8]) -> Result<(), ApiError> {
    use tokio::io::AsyncWriteExt;

    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await.map_err(|err| {
            ApiError::internal("state_dir_failed", format!("Could not create state dir: {err}"))
        })?;
    }
    let tmp = path.with_extension("json.tmp");
    let mut file = tokio::fs::File::create(&tmp).await.map_err(|err| {
        ApiError::internal("state_write_failed", format!("Could not create state temp file: {err}"))
    })?;
    file.write_all(bytes).await.map_err(|err| {
        ApiError::internal("state_write_failed", format!("Could not write state file: {err}"))
    })?;
    // Flush OS buffers before atomic rename so a sudden crash/power loss never leaves a zero-byte file.
    let _ = file.sync_all().await;
    drop(file);
    tokio::fs::rename(&tmp, path).await.map_err(|err| {
        ApiError::internal("state_rename_failed", format!("Could not commit state file: {err}"))
    })?;
    Ok(())
}
