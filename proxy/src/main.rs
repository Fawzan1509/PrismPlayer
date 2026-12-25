mod debrid;
mod diagnostics;
mod downloads;
mod error;
mod ffmpeg;
mod hardware;
mod hls_ingest;
mod hls_playlist;
mod hls_proxy;
mod hls_ring;
mod http_client;
mod iptv;
mod media_servers;
mod parental;
mod plugins;
mod probe;
mod provider;
mod session;
mod skip_segments;
mod store;
mod stremio;
mod subtitles;
mod sync;
mod tmdb;
mod up_next;
mod upstream_meter;
mod web_crypto;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::net::SocketAddr;
#[cfg(test)]
use std::path::PathBuf;
use std::time::Duration;

use axum::{
    body::{Body, Bytes},
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, patch, post, put},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use tower_http::cors::CorsLayer;

use crate::debrid::{
    build_magnet_from_hash_with_sources, configured_debrid_providers,
    enrich_magnet_with_fallback_trackers, resolve_magnet_via_settings, test_debrid_by_id,
    P2PStatsResponse, ResolvedDebridLink, TorrServerManager, TorrServerStats, TorrServerStatus,
    TorrServerTuning,
};
use crate::downloads::{DownloadManager, DownloadMediaHint};
use crate::error::ApiError;
use crate::ffmpeg::ToolPaths;
use crate::http_client::HttpClient;
use crate::iptv::{fetch_and_parse_m3u, IptvChannel};
use crate::media_servers::test_media_server;
use crate::parental::is_adult_content;
use crate::plugins::{
    diagnose_repo, fetch_plugin_repo, normalize_repo_url, persist_plugin_diagnostic,
    run_plugin_diagnostic, PluginDiagnostic, PluginRepoProvider, RepoDiagnosticReport,
};
use crate::probe::{ProbeCache, ProbeReport};
use crate::provider::{deduplicate_streams_with_count, StreamCandidate, StreamProvider, StreamQuery};
use crate::session::{SessionManager, SessionResponse};
use crate::skip_segments::{fetch_skip_segments, SkipSegment};
use crate::store::{
    clamp_avplayer_forward_buffer_sec, clamp_ram_buffer_mb, clamp_ram_rewind_percent,
    clamp_torrserver_cache_mb, make_id, now_unix, AppSettings, AppStore, AudioFallbackMode,
    BufferSettingsUpdate, DownloadRecord, IptvPlaylist, PluginRepo, ProviderConfig, SavedItem,
    StremioAddon, WatchProgress,
};
use crate::stremio::{
    fetch_addon_manifest, fetch_addon_subtitles, fetch_cinemeta_catalog, fetch_cinemeta_meta,
    fetch_cinemeta_meta_from_base, AddonSubtitle, CatalogItem, MediaDetails, StremioAddonProvider,
};
use crate::sync::{
    flush_scrobble_queue, scrobble, sync_two_way, ScrobbleOutcome, ScrobbleRequest,
    SyncStatusResponse, TwoWaySyncResponse,
};
use crate::tmdb::{fetch_tmdb_catalog, fetch_tmdb_meta};
use crate::up_next::{compute_up_next, UpNextResponse};

#[derive(Clone)]
struct AppState {
    sessions: SessionManager,
    store: AppStore,
    http: HttpClient,
    downloads: DownloadManager,
    torrserver: TorrServerManager,
    imdb_tmdb_cache: std::sync::Arc<tokio::sync::RwLock<HashMap<String, u64>>>,
    recent_errors: crate::diagnostics::ErrorLogBuffer,
    base_url: String,
}

#[derive(Serialize)]
struct HealthResponse {
    ok: bool,
    ffmpeg_available: bool,
    ffprobe_available: bool,
    dovi_tool_available: bool,
    dovi_rpu_available: bool,
    ffmpeg_version: Option<String>,
    ffmpeg_path: Option<String>,
    ffprobe_path: Option<String>,
    dovi_tool_path: Option<String>,
    active_sessions: usize,
    state_path: String,
}

#[derive(Deserialize)]
struct ProbeQuery {
    url: String,
    #[serde(default)]
    headers: Option<String>,
}

#[derive(Deserialize)]
struct SessionStatsQuery {
    session_id: String,
    #[serde(default)]
    buffering: bool,
}

#[derive(Deserialize, Default)]
struct SessionQuery {
    url: Option<String>,
    audio_stream_index: Option<usize>,
    seek_seconds: Option<f64>,
    dv_p7_convert: Option<bool>,
    keep_existing: Option<bool>,
}

#[derive(Deserialize, Default)]
struct CreateSessionBody {
    url: Option<String>,
    #[serde(default)]
    headers: HashMap<String, String>,
    audio_stream_index: Option<usize>,
    seek_seconds: Option<f64>,
    dv_p7_convert: Option<bool>,
    audio_fallback: Option<AudioFallbackMode>,
    night_mode: Option<bool>,
    audio_offset_ms: Option<i32>,
    keep_existing: Option<bool>,
    preferred_audio_lang: Option<String>,
}

#[derive(Deserialize)]
struct SeekBody {
    position_seconds: f64,
    audio_stream_index: Option<usize>,
    dv_p7_convert: Option<bool>,
    night_mode: Option<bool>,
    audio_offset_ms: Option<i32>,
}

#[derive(Deserialize)]
struct AddUrlBody {
    url: String,
}

#[derive(Deserialize)]
struct ToggleBody {
    enabled: bool,
}

#[derive(Deserialize)]
struct ReorderBody {
    ids: Vec<String>,
}

#[derive(Deserialize)]
struct ProviderUpdateBody {
    providers: Vec<ProviderConfig>,
}

#[derive(Deserialize)]
struct StreamsParams {
    #[serde(rename = "type")]
    media_type: String,
    id: String,
    season: Option<u32>,
    episode: Option<u32>,
    tmdb_id: Option<u64>,
    title: Option<String>,
    year: Option<u32>,
    #[serde(default)]
    is_anime: bool,
    display_max_height: Option<u32>,
    display_hdr: Option<bool>,
}

#[derive(Serialize)]
struct StreamsResponse {
    streams: Vec<StreamCandidate>,
    hidden_streams: Vec<crate::hardware::HiddenStream>,
    hidden_by_profile: usize,
    active_profile_name: String,
    recommended_stream_index: Option<usize>,
    duplicates_hidden: usize,
    errors: Vec<String>,
}

#[derive(Deserialize)]
struct TestConnectorBody {
    /// "real_debrid" | "alldebrid" | "premiumize" | "debridlink" | "torbox" | "jellyfin" | "emby" | "plex"
    kind: String,
    #[serde(default)]
    server_url: String,
    #[serde(default)]
    api_key: String,
}

#[derive(Serialize)]
struct TestConnectorResponse {
    ok: bool,
    message: String,
}

#[derive(Serialize)]
struct AddSourceResponse {
    kind: String, // "addon" | "repo"
    addon: Option<StremioAddon>,
    repo: Option<PluginRepo>,
    message: String,
}

#[derive(Deserialize)]
struct TestRepoBody {
    url: String,
    #[serde(rename = "type", default = "default_movie")]
    media_type: String,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    tmdb_id: Option<u64>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    year: Option<u32>,
    #[serde(default)]
    season: Option<u32>,
    #[serde(default)]
    episode: Option<u32>,
    #[serde(default)]
    run_plugins: bool,
}

#[derive(Deserialize)]
struct TestPluginBody {
    repo_id: String,
    plugin_id: String,
    #[serde(rename = "type", default = "default_movie")]
    media_type: String,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    tmdb_id: Option<u64>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    year: Option<u32>,
    #[serde(default)]
    season: Option<u32>,
    #[serde(default)]
    episode: Option<u32>,
}

#[derive(Deserialize)]
struct CatalogParams {
    #[serde(rename = "type")]
    media_type: String,
    #[serde(default = "default_catalog")]
    catalog: String,
    search: Option<String>,
}
fn default_catalog() -> String {
    "top".to_string()
}

#[derive(Deserialize)]
struct SkipParams {
    imdb_id: String,
    #[serde(rename = "type", default = "default_movie")]
    media_type: String,
    season: Option<u32>,
    episode: Option<u32>,
}
fn default_movie() -> String {
    "movie".to_string()
}

#[derive(Deserialize)]
struct ProxyStreamParams {
    url: String,
    headers: Option<String>,
}

#[derive(Deserialize)]
struct SubtitleFetchParams {
    url: String,
}

#[derive(Deserialize)]
struct ResolveMagnetBody {
    magnet: Option<String>,
    info_hash: Option<String>,
    name: Option<String>,
    file_idx: Option<usize>,
    #[serde(default)]
    sources: Vec<String>,
}

#[derive(Deserialize, Default)]
struct TorrServerStatsQuery {
    hash: Option<String>,
    #[serde(default)]
    buffering: bool,
}

#[derive(Deserialize)]
struct AddIptvBody {
    name: String,
    url: String,
}

#[derive(Deserialize)]
struct IptvChannelsParams {
    playlist_id: Option<String>,
    url: Option<String>,
}

#[derive(Deserialize)]
struct EnqueueDownloadBody {
    title: String,
    url: String,
    #[serde(default)]
    headers: HashMap<String, String>,
    #[serde(default = "default_dl_mode")]
    mode: String,
    imdb_id: Option<String>,
    media_type: Option<String>,
    season: Option<u32>,
    episode: Option<u32>,
    #[serde(default)]
    series_id: Option<String>,
    #[serde(default)]
    series_title: Option<String>,
    #[serde(default)]
    poster: Option<String>,
    #[serde(default)]
    year: Option<u32>,
    #[serde(default)]
    group_id: Option<String>,
}
fn default_dl_mode() -> String {
    "direct".to_string()
}

#[derive(Deserialize, Default)]
struct DeleteDownloadQuery {
    #[serde(default)]
    remove_file: bool,
}

#[tokio::main]
async fn main() {
    let port = parse_port();
    let parent_pid = parse_parent_pid();
    let tools = ToolPaths::discover();
    let store = AppStore::load();
    let http = HttpClient::new();
    let downloads = DownloadManager::new(store.clone(), http.clone(), tools.clone());
    let torrserver = TorrServerManager::default();
    let recent_errors = crate::diagnostics::ErrorLogBuffer::new();

    eprintln!("mkv-remux-proxy v0.2 starting on http://127.0.0.1:{port}");
    if let Some(pid) = parent_pid {
        eprintln!("  watchdog:  parent pid {pid}");
    }
    eprintln!("  state:     {}", store.path().display());
    eprintln!(
        "  ffmpeg:    {}",
        tools
            .ffmpeg
            .as_deref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "NOT FOUND (run: brew install ffmpeg)".to_string())
    );
    eprintln!(
        "  ffprobe:   {}",
        tools
            .ffprobe
            .as_deref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "NOT FOUND (run: brew install ffmpeg)".to_string())
    );
    eprintln!(
        "  dovi_tool: {}",
        tools
            .dovi_tool
            .as_deref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "not installed (optional for DV P7 -> P8.1)".to_string())
    );
    let ca_bundle = crate::ffmpeg::discover_ca_bundle();
    eprintln!(
        "  ca_bundle: {}",
        ca_bundle
            .as_deref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "none detected (relying on compiled-in OpenSSL / rustls roots)".to_string())
    );

    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .unwrap_or_else(|err| {
            eprintln!("error: could not bind {addr}: {err}");
            std::process::exit(1);
        });
    let bound_addr = listener.local_addr().unwrap_or(addr);
    let base_url = format!("http://127.0.0.1:{}", bound_addr.port());

    let probe_cache = ProbeCache::load_default();
    let sessions = SessionManager::new(tools, base_url.clone(), probe_cache).unwrap_or_else(|err| {
        eprintln!("error: could not initialize session manager: {err}");
        std::process::exit(1);
    });
    sessions.set_base_url(base_url.clone()).await;
    let (ingest_base_url, ingest_handle) =
        hls_ingest::spawn_hls_ingest_server(sessions.clone())
            .await
            .unwrap_or_else(|err| {
                eprintln!("error: could not bind internal HLS ingest server: {err}");
                std::process::exit(1);
            });
    sessions.set_ingest_base_url(ingest_base_url.clone()).await;
    {
        let settings = store.read(|s| s.settings.clone()).await;
        sessions
            .set_ring_config(crate::ring_config_from_settings(&settings))
            .await;
        sessions.set_allow_insecure_tls_fallback(settings.allow_insecure_tls_fallback);
    }
    eprintln!("  hls_ingest: {ingest_base_url} (half-close safe)");

    let shutdown_downloads = downloads.clone();
    let state = AppState {
        sessions: sessions.clone(),
        store: store.clone(),
        http,
        downloads,
        torrserver: torrserver.clone(),
        imdb_tmdb_cache: std::sync::Arc::new(tokio::sync::RwLock::new(HashMap::new())),
        recent_errors,
        base_url: base_url.clone(),
    };

    // Background idle auto-sleep watchdog for managed TorrServer (lazy boot; never touches external instances).
    {
        let wd_torr = torrserver.clone();
        let wd_sessions = sessions.clone();
        let wd_store = store.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(15));
            loop {
                interval.tick().await;
                let p2p_active = wd_sessions.active_p2p_count().await;
                wd_torr.sync_active_p2p_sessions(p2p_active).await;
                let idle_secs = wd_store
                    .read(|s| s.settings.torrserver_idle_sleep_secs)
                    .await;
                if idle_secs > 0 {
                    let _ = wd_torr.sleep_if_idle(Duration::from_secs(idle_secs)).await;
                }
            }
        });
    }

    let internal_put_router = Router::new()
        .route(
            "/internal/hls/{session_id}/g/{gen}/{token}/{file}",
            put(internal_hls_put_handler).post(internal_hls_put_handler),
        )
        .layer(DefaultBodyLimit::max(128 * 1024 * 1024));

    let app = Router::new()
        // Core remux proxy
        .route("/health", get(health_handler))
        .route("/probe", get(probe_handler))
        .route("/session", post(create_session_handler))
        .route("/session/stats", get(session_stats_handler))
        .route(
            "/session/{session_id}",
            get(get_session_handler).delete(delete_session_handler),
        )
        .route("/session/{session_id}/seek", post(seek_session_handler))
        .route("/session/{session_id}/health", get(session_health_handler))
        .route("/diagnostics", get(diagnostics_handler))
        .route("/sessions/cleanup", post(cleanup_all_handler))
        .route("/hls/{session_id}/{file}", get(hls_active_file_handler))
        .route(
            "/hls/{session_id}/g/{gen}/{file}",
            get(hls_gen_file_handler),
        )
        .route(
            "/hls/{session_id}/subtitles/{stream_index}",
            get(subtitle_vtt_handler),
        )
        .route("/subtitles/convert", post(convert_subtitle_ram_handler))
        .route(
            "/hls/{session_id}/subtitles/ram",
            post(upload_session_ram_subtitle_handler),
        )
        .route(
            "/hls/{session_id}/subtitles/ram/{sub_id}",
            get(get_session_ram_subtitle_handler),
        )
        .merge(internal_put_router)
        .route(
            "/internal/upstream/{session_id}/g/{gen}/{token}",
            get(internal_upstream_proxy_handler),
        )
        .route("/proxy/stream", get(proxy_stream_handler))
        .route("/hls-proxy", get(proxy_stream_handler))
        // Stremio addons
        .route("/addons", get(list_addons_handler).post(add_addon_handler))
        .route(
            "/addons/{id}",
            patch(toggle_addon_handler).delete(delete_addon_handler),
        )
        .route("/addons/reorder", post(reorder_addons_handler))
        // Plugin repos (sandboxed JS)
        .route(
            "/plugin-repos",
            get(list_repos_handler).post(add_repo_handler),
        )
        .route("/plugin-repos/reorder", post(reorder_repos_handler))
        .route(
            "/plugin-repos/{id}",
            patch(toggle_repo_handler).delete(delete_repo_handler),
        )
        .route("/plugin-repos/{id}/refresh", post(refresh_repo_handler))
        .route(
            "/plugin-repos/{repo_id}/plugins/{plugin_id}",
            patch(toggle_single_plugin_handler),
        )
        // Connectors test endpoint (Debrid & Media Servers)
        .route("/connectors/test", post(test_connector_handler))
        // Unified auto-detect source installer + live diagnostics
        .route("/sources/add", post(add_source_auto_handler))
        .route("/sources/test-repo", post(test_repo_handler))
        .route("/sources/test-plugin", post(test_plugin_handler))
        // Unified providers
        .route("/providers", get(list_providers_handler))
        .route("/providers/update", post(update_providers_handler))
        .route("/hardware/profiles", get(hardware_profiles_handler))
        // Streams, catalogs, metadata, subtitles
        .route("/streams", get(streams_handler))
        .route("/subtitles/search", get(search_subtitles_handler))
        .route("/subtitles/fetch", get(fetch_external_subtitle_handler))
        .route("/catalog", get(catalog_handler))
        .route("/meta/{media_type}/{id}", get(meta_handler))
        // Skip intro / recap / outro & Up Next calendar & External Sync
        .route("/skip-segments", get(skip_segments_handler))
        .route("/up-next", get(up_next_handler))
        .route("/sync/status", get(sync_status_handler))
        .route("/sync/scrobble", post(sync_scrobble_handler))
        .route("/sync/flush", post(sync_flush_handler))
        .route("/sync/two-way", post(sync_two_way_handler))
        // Debrid & P2P magnet resolver + managed TorrServer sidecar
        .route("/resolve/magnet", post(resolve_magnet_handler))
        .route("/torrserver/status", get(torrserver_status_handler))
        .route("/torrserver/stats", get(torrserver_stats_handler))
        .route("/p2p/stats", get(p2p_stats_handler))
        .route("/p2p/preload", post(p2p_preload_handler))
        .route("/torrserver/start", post(torrserver_start_handler))
        .route("/torrserver/restart", post(torrserver_restart_handler))
        .route("/torrserver/stop", post(torrserver_stop_handler))
        .route("/torrserver/drop", post(torrserver_drop_handler))
        .route("/internal/shutdown", post(internal_shutdown_handler))
        .route("/internal/memory-pressure", post(internal_memory_pressure_handler))
        // Watch state, My List, Settings
        .route("/my-list", get(get_my_list_handler).post(add_my_list_handler))
        .route("/my-list/{imdb_id}", delete(remove_my_list_handler))
        .route(
            "/continue-watching",
            get(get_continue_watching_handler).post(save_continue_watching_handler),
        )
        .route(
            "/continue-watching/{key}",
            delete(remove_continue_watching_handler),
        )
        .route("/settings", get(get_settings_handler).put(update_settings_handler))
        .route("/settings/buffer", put(update_buffer_settings_handler))
        // IPTV / Live TV
        .route(
            "/iptv/playlists",
            get(list_iptv_playlists_handler).post(add_iptv_playlist_handler),
        )
        .route("/iptv/playlists/{id}", delete(delete_iptv_playlist_handler))
        .route("/iptv/channels", get(iptv_channels_handler))
        // Offline Downloads
        .route(
            "/downloads",
            get(list_downloads_handler).post(enqueue_download_handler),
        )
        .route("/downloads/storage", get(downloads_storage_handler))
        .route("/downloads/{id}", delete(delete_download_handler))
        .route("/downloads/{id}/pause", post(pause_download_handler))
        .route("/downloads/{id}/resume", post(resume_download_handler))
        .layer(CorsLayer::permissive())
        .layer(axum::middleware::from_fn(log_internal_hls_errors))
        .with_state(state);

    eprintln!("READY {base_url}");

    let shutdown_sessions = sessions.clone();
    let shutdown_torr = torrserver.clone();
    let nodelay_listener = NoDelayListener(listener);
    axum::serve(nodelay_listener, app)
        .with_graceful_shutdown(async move {
            shutdown_signal(parent_pid).await;
            eprintln!("Shutting down: terminating ffmpeg workers, TorrServer, and temp segments...");
            shutdown_sessions.cleanup_all().await;
            shutdown_torr.stop().await;
            shutdown_downloads.shutdown().await;
            shutdown_sessions.remove_root_temp_dir().await;
        })
        .await
        .unwrap_or_else(|err| {
            eprintln!("server error: {err}");
        });

    ingest_handle.abort();
    torrserver.stop().await;
    sessions.remove_root_temp_dir().await;
}

struct NoDelayListener(tokio::net::TcpListener);

impl axum::serve::Listener for NoDelayListener {
    type Io = tokio::net::TcpStream;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            match self.0.accept().await {
                Ok((stream, addr)) => {
                    let _ = stream.set_nodelay(true);
                    return (stream, addr);
                }
                Err(_) => {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            }
        }
    }

    fn local_addr(&self) -> std::io::Result<Self::Addr> {
        self.0.local_addr()
    }
}

fn parse_port() -> u16 {
    let args: Vec<String> = std::env::args().collect();
    let mut i = 1;
    while i < args.len() {
        if args[i] == "--port" && i + 1 < args.len() {
            if let Ok(p) = args[i + 1].parse::<u16>() {
                return p;
            }
        } else if let Some(val) = args[i].strip_prefix("--port=") {
            if let Ok(p) = val.parse::<u16>() {
                return p;
            }
        }
        i += 1;
    }
    std::env::var("PORT")
        .ok()
        .and_then(|v| v.parse::<u16>().ok())
        .unwrap_or(11480)
}

fn parse_parent_pid() -> Option<u32> {
    let args: Vec<String> = std::env::args().collect();
    let mut i = 1;
    while i < args.len() {
        if args[i] == "--parent-pid" && i + 1 < args.len() {
            if let Ok(pid) = args[i + 1].parse::<u32>() {
                return (pid > 0).then_some(pid);
            }
        } else if let Some(val) = args[i].strip_prefix("--parent-pid=") {
            if let Ok(pid) = val.parse::<u32>() {
                return (pid > 0).then_some(pid);
            }
        }
        i += 1;
    }
    None
}

#[cfg(unix)]
fn parent_pid_is_alive(pid: u32) -> bool {
    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    let Ok(raw_pid) = i32::try_from(pid) else {
        return false;
    };
    if raw_pid <= 0 {
        return false;
    }
    let rc = unsafe { kill(raw_pid, 0) };
    if rc == 0 {
        return true;
    }
    // EPERM means the process exists but is owned by another user; ESRCH (3) means exited.
    std::io::Error::last_os_error().raw_os_error() != Some(3)
}

#[cfg(not(unix))]
fn parent_pid_is_alive(_pid: u32) -> bool {
    true
}

pub(crate) async fn wait_for_parent_exit(
    pid: u32,
    interval: Duration,
    mut is_alive: impl FnMut(u32) -> bool,
) {
    loop {
        tokio::time::sleep(interval).await;
        if !is_alive(pid) {
            return;
        }
    }
}

async fn shutdown_signal(parent_pid: Option<u32>) {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    let parent_exit = async {
        if let Some(pid) = parent_pid {
            wait_for_parent_exit(pid, Duration::from_secs(1), parent_pid_is_alive).await;
            eprintln!("[watchdog] parent pid {pid} exited — initiating clean shutdown");
        } else {
            std::future::pending::<()>().await;
        }
    };
    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
        _ = parent_exit => {},
    }
}

// --- Core Remux Proxy Handlers ---

async fn health_handler(State(state): State<AppState>) -> Json<HealthResponse> {
    let tools = state.sessions.tools();
    Json(HealthResponse {
        ok: true,
        ffmpeg_available: tools.ffmpeg.is_some(),
        ffprobe_available: tools.ffprobe.is_some(),
        dovi_tool_available: tools.dovi_tool.is_some(),
        dovi_rpu_available: tools.dovi_rpu_available,
        ffmpeg_version: tools.ffmpeg_version.clone(),
        ffmpeg_path: tools.ffmpeg.as_deref().map(|p| p.display().to_string()),
        ffprobe_path: tools.ffprobe.as_deref().map(|p| p.display().to_string()),
        dovi_tool_path: tools.dovi_tool.as_deref().map(|p| p.display().to_string()),
        active_sessions: state.sessions.active_count().await,
        state_path: state.store.path().display().to_string(),
    })
}

async fn probe_handler(
    State(state): State<AppState>,
    Query(query): Query<ProbeQuery>,
) -> Result<Json<ProbeReport>, ApiError> {
    let headers: HashMap<String, String> = query
        .headers
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();
    let report = state
        .sessions
        .probe_with_tls_fallback(&query.url, &headers)
        .await
        .inspect_err(|err| {
            state
                .recent_errors
                .push(format!("[probe:{}] {}", err.code, err.message));
        })?;
    Ok(Json(report))
}

async fn create_session_handler(
    State(state): State<AppState>,
    Query(query): Query<SessionQuery>,
    body_bytes: Bytes,
) -> Result<(StatusCode, Json<SessionResponse>), ApiError> {
    let body: CreateSessionBody = if body_bytes.is_empty() {
        CreateSessionBody::default()
    } else {
        serde_json::from_slice(&body_bytes).map_err(|err| {
            ApiError::bad_request("invalid_json", format!("Invalid JSON body: {err}"))
        })?
    };
    let url = body.url.or(query.url).ok_or_else(|| {
        ApiError::bad_request(
            "missing_url",
            "Provide `url` either in JSON body or query parameter `?url=...`.",
        )
    })?;
    let default_fallback = state.store.read(|s| s.settings.audio_fallback.clone()).await;
    let default_night = state.store.read(|s| s.settings.night_mode).await;
    let default_preferred_audio = state
        .store
        .read(|s| s.settings.preferred_audio_lang.clone())
        .await;
    let preferred_audio_lang = body
        .preferred_audio_lang
        .unwrap_or(default_preferred_audio);
    let audio_fallback = body.audio_fallback.unwrap_or(default_fallback);
    let night_mode = body.night_mode.unwrap_or(default_night);
    let audio_idx = body.audio_stream_index.or(query.audio_stream_index);
    let seek = body.seek_seconds.or(query.seek_seconds).unwrap_or(0.0);
    let dv_convert = body.dv_p7_convert.or(query.dv_p7_convert).unwrap_or(false);
    let keep_existing = body.keep_existing.or(query.keep_existing).unwrap_or(false);

    let session = state
        .sessions
        .create_session(
            &url,
            body.headers,
            audio_idx,
            seek,
            dv_convert,
            audio_fallback,
            night_mode,
            body.audio_offset_ms.unwrap_or(0),
            !keep_existing,
            &preferred_audio_lang,
        )
        .await
        .inspect_err(|err| {
            state
                .recent_errors
                .push(format!("[session:{}] {}", err.code, err.message));
        })?;
    state
        .torrserver
        .sync_active_p2p_sessions(state.sessions.active_p2p_count().await)
        .await;
    Ok((StatusCode::CREATED, Json(session)))
}

async fn get_session_handler(
    State(state): State<AppState>,
    Path(session_id): Path<String>,
) -> Result<Json<SessionResponse>, ApiError> {
    Ok(Json(state.sessions.get_session(&session_id).await?))
}

async fn seek_session_handler(
    State(state): State<AppState>,
    Path(session_id): Path<String>,
    Json(body): Json<SeekBody>,
) -> Result<Json<SessionResponse>, ApiError> {
    let session = state
        .sessions
        .seek_or_switch_track(
            &session_id,
            body.position_seconds,
            body.audio_stream_index,
            body.dv_p7_convert,
            body.night_mode,
            body.audio_offset_ms,
        )
        .await?;
    Ok(Json(session))
}

async fn session_stats_handler(
    State(state): State<AppState>,
    Query(query): Query<SessionStatsQuery>,
) -> Result<Json<crate::diagnostics::SessionStatsResponse>, ApiError> {
    let is_p2p = state.sessions.session_source_is_p2p(&query.session_id).await?;
    let p2p = if is_p2p {
        Some(
            state
                .torrserver
                .p2p_stats(&state.http, None, query.buffering)
                .await,
        )
    } else {
        None
    };
    let hw_id = state
        .store
        .read(|s| s.settings.hardware_profile_id.clone())
        .await;
    let hw = crate::hardware::resolve_active_profile(&hw_id);
    let stats = state
        .sessions
        .session_stats(&query.session_id, hw.name, p2p)
        .await?;
    Ok(Json(stats))
}

async fn session_health_handler(
    State(state): State<AppState>,
    Path(session_id): Path<String>,
) -> Result<Json<crate::diagnostics::SessionHealthResponse>, ApiError> {
    Ok(Json(state.sessions.check_process_health(&session_id).await?))
}

async fn diagnostics_handler(
    State(state): State<AppState>,
) -> Json<crate::diagnostics::DiagnosticsResponse> {
    let tools = state.sessions.tools();
    let settings = state.store.read(|s| s.settings.clone()).await;
    let sess = state.sessions.primary_session_diagnostics().await;
    let ts = state
        .torrserver
        .status(settings.torrserver_custom_path_enabled, &settings.torrserver_path)
        .await;
    let p2p = state.torrserver.p2p_stats(&state.http, None, false).await;

    let (playback_mode, dynamic_range, dv_profile, last_cmd, ring_stats) = match sess {
        Some(s) => {
            let dr = s.probe.video.as_ref().map(|v| format!("{:?}", v.dynamic_range));
            let dvp = s.probe.video.as_ref().and_then(|v| v.dolby_vision.as_ref().map(|d| d.profile));
            let redacted = crate::diagnostics::redact_secrets(&s.ffmpeg_command);
            (Some(s.playback_mode), dr, dvp, Some(redacted), s.ring_stats)
        }
        None => (None, None, None, None, None),
    };

    Json(crate::diagnostics::DiagnosticsResponse {
        app: "PrismPlayer".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        arch: std::env::consts::ARCH.to_string(),
        os: std::env::consts::OS.to_string(),
        ffmpeg_version: tools.ffmpeg_version.clone(),
        dovi_rpu_available: tools.dovi_rpu_available,
        dovi_tool_available: tools.dovi_tool.is_some(),
        active_sessions: state.sessions.active_count().await,
        hardware_profile: Some(settings.hardware_profile_id.clone()),
        playback_mode,
        dynamic_range,
        dv_profile,
        last_ffmpeg_command: last_cmd,
        ring_stats,
        torrserver_state: ts.state,
        torrserver_port: ts.port,
        torrserver_running: ts.running,
        torrserver_binary_source: ts.binary_source,
        p2p_speed: p2p.speed_formatted,
        p2p_seeders: p2p.connected_seeders,
        p2p_peers: p2p.active_peers,
        p2p_preload_percent: p2p.preload_percent,
        p2p_health: p2p.health,
        recent_errors: state.recent_errors.snapshot(),
    })
}

async fn delete_session_handler(
    State(state): State<AppState>,
    Path(session_id): Path<String>,
) -> Result<StatusCode, ApiError> {
    state.sessions.delete_session(&session_id).await?;
    let p2p_active = state.sessions.active_p2p_count().await;
    state.torrserver.sync_active_p2p_sessions(p2p_active).await;
    if state.sessions.active_count().await == 0 {
        state.torrserver.drop_active_torrent(&state.http).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn cleanup_all_handler(State(state): State<AppState>) -> StatusCode {
    state.sessions.cleanup_all().await;
    state.torrserver.sync_active_p2p_sessions(0).await;
    state.torrserver.drop_active_torrent(&state.http).await;
    StatusCode::NO_CONTENT
}

async fn read_bounded_body(req_body: axum::body::Body, max_bytes: usize) -> Result<Bytes, ApiError> {
    let mut stream = req_body.into_data_stream();
    let mut collected = Vec::new();
    while let Some(chunk) = futures_util::StreamExt::next(&mut stream).await {
        let b = chunk.map_err(|err| {
            ApiError::bad_request("body_read_failed", format!("Failed reading upload body: {err}"))
        })?;
        if collected.len().saturating_add(b.len()) > max_bytes {
            return Err(ApiError {
                status: StatusCode::PAYLOAD_TOO_LARGE,
                code: "payload_too_large",
                message: "HLS segment upload exceeded 128 MB limit.".to_string(),
            });
        }
        collected.extend_from_slice(&b);
    }
    Ok(Bytes::from(collected))
}

async fn log_internal_hls_errors(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let is_internal = path.starts_with("/internal/hls/");
    let resp = next.run(req).await;
    if is_internal && !resp.status().is_success() {
        eprintln!(
            "[internal-hls] NON-2XX {} {} -> {}",
            method,
            path,
            resp.status()
        );
    }
    resp
}

async fn internal_hls_put_handler(
    State(state): State<AppState>,
    Path((session_id, gen, token, file)): Path<(String, u64, String, String)>,
    req_body: axum::body::Body,
) -> Result<StatusCode, ApiError> {
    if !crate::session::is_safe_hls_filename(&file) {
        return Err(ApiError::bad_request("invalid_filename", "Invalid HLS filename."));
    }
    let body = read_bounded_body(req_body, 128 * 1024 * 1024).await?;
    let ring = state
        .sessions
        .get_ring_for_put(&session_id, gen, &token)
        .await?;

    // Automatic remux pacing: wait inside PUT if ffmpeg runs >12 segments ahead of AVPlayer.
    if !ring.wait_for_backpressure(&file).await {
        return Err(ApiError::not_found("ring_cancelled", "Session cancelled or sought."));
    }
    if !ring.commit_file(&file, body).await {
        return Err(ApiError::not_found("ring_cancelled", "Session cancelled or sought."));
    }
    Ok(StatusCode::OK)
}

/// How long a segment GET waits for ffmpeg to commit a not-yet-ready segment
/// before returning 503 to AVPlayer (which retries instead of failing playback).
const HLS_SEGMENT_WAIT: std::time::Duration = std::time::Duration::from_secs(8);

async fn hls_active_file_handler(
    State(state): State<AppState>,
    Path((session_id, file)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let bytes = state
        .sessions
        .get_hls_bytes_wait(&session_id, None, &file, HLS_SEGMENT_WAIT)
        .await?;
    Ok(serve_hls_bytes(bytes, &file, &headers))
}

async fn hls_gen_file_handler(
    State(state): State<AppState>,
    Path((session_id, gen, file)): Path<(String, u64, String)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let bytes = state
        .sessions
        .get_hls_bytes_wait(&session_id, Some(gen), &file, HLS_SEGMENT_WAIT)
        .await?;
    Ok(serve_hls_bytes(bytes, &file, &headers))
}

#[derive(Deserialize)]
struct ConvertSubtitleBody {
    #[serde(default)]
    filename: String,
    content: String,
}

#[derive(Serialize)]
struct UploadRamSubtitleResponse {
    id: String,
    url: String,
    format: String,
    cue_count: usize,
}

async fn convert_subtitle_ram_handler(
    Json(body): Json<ConvertSubtitleBody>,
) -> Result<Json<crate::subtitles::ConvertedSubtitle>, ApiError> {
    let converted = crate::subtitles::convert_to_webvtt_in_ram(&body.filename, &body.content)?;
    Ok(Json(converted))
}

async fn upload_session_ram_subtitle_handler(
    State(state): State<AppState>,
    Path(session_id): Path<String>,
    Json(body): Json<ConvertSubtitleBody>,
) -> Result<Json<UploadRamSubtitleResponse>, ApiError> {
    let converted = crate::subtitles::convert_to_webvtt_in_ram(&body.filename, &body.content)?;
    let id = make_id("rsub");
    state
        .sessions
        .store_ram_subtitle(&session_id, &id, Bytes::from(converted.vtt.into_bytes()))
        .await?;
    let url = format!("{}/hls/{session_id}/subtitles/ram/{id}.vtt", state.base_url);
    Ok(Json(UploadRamSubtitleResponse {
        id,
        url,
        format: converted.format,
        cue_count: converted.cue_count,
    }))
}

async fn get_session_ram_subtitle_handler(
    State(state): State<AppState>,
    Path((session_id, sub_key)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    let sub_id = sub_key.strip_suffix(".vtt").unwrap_or(&sub_key);
    let bytes = state.sessions.get_ram_subtitle(&session_id, sub_id).await?;
    Ok((
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "text/vtt; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
            (header::CONNECTION, "keep-alive"),
        ],
        bytes,
    )
        .into_response())
}

async fn subtitle_vtt_handler(
    State(state): State<AppState>,
    Path((session_id, stream_key)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    let raw_idx = stream_key.strip_suffix(".vtt").unwrap_or(&stream_key);
    let stream_index: usize = raw_idx.parse().map_err(|_| {
        ApiError::bad_request(
            "invalid_subtitle_index",
            "Subtitle track path must be `{stream_index}.vtt`.",
        )
    })?;
    let path = state
        .sessions
        .get_or_extract_subtitle_vtt(&session_id, stream_index)
        .await?;
    let bytes = tokio::fs::read(&path).await.map_err(|err| {
        ApiError::internal("subtitle_read_failed", format!("Could not read WebVTT: {err}"))
    })?;
    Ok((
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "text/vtt; charset=utf-8"),
            (header::CACHE_CONTROL, "public, max-age=3600"),
        ],
        bytes,
    )
        .into_response())
}

async fn proxy_stream_handler(
    State(state): State<AppState>,
    Query(params): Query<ProxyStreamParams>,
    incoming_headers: HeaderMap,
) -> Result<Response, ApiError> {
    let headers: HashMap<String, String> = params
        .headers
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();
    let settings = state.store.read(|s| s.settings.clone()).await;
    crate::hls_proxy::proxy_stream_url_with_tls(
        &state.http,
        &state.base_url,
        &params.url,
        &headers,
        &incoming_headers,
        settings.doh_enabled,
        &settings.doh_url,
        settings.allow_insecure_tls_fallback,
    )
    .await
}

async fn internal_upstream_proxy_handler(
    State(state): State<AppState>,
    Path((session_id, gen, token)): Path<(String, u64, String)>,
    Query(query): Query<ProxyStreamParams>,
    incoming_headers: HeaderMap,
) -> Result<Response, ApiError> {
    use futures_util::StreamExt;

    let meter = state
        .sessions
        .upstream_meter_for(&session_id, gen, &token)
        .await?;
    let target = query.url.trim();
    let parsed = url::Url::parse(target).map_err(|_| {
        ApiError::bad_request("invalid_upstream_url", "Invalid upstream media URL.")
    })?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(ApiError::bad_request(
            "invalid_upstream_url",
            "Upstream media proxy only supports http:// and https://.",
        ));
    }

    let mut forwarded = HashMap::new();
    for (name, value) in incoming_headers.iter() {
        let key = name.as_str().to_ascii_lowercase();
        if matches!(
            key.as_str(),
            "host" | "connection" | "content-length" | "transfer-encoding" | "accept-encoding"
                | "keep-alive" | "upgrade" | "te" | "trailer"
        ) {
            continue;
        }
        if let Ok(v) = value.to_str() {
            forwarded.insert(key, v.to_string());
        }
    }
    forwarded.insert("accept-encoding".to_string(), "identity".to_string());

    let allow_insecure_tls = state
        .store
        .read(|s| s.settings.allow_insecure_tls_fallback)
        .await;
    let resp = state
        .http
        .get_streaming_resilient_with_tls(target, &forwarded, 3, allow_insecure_tls)
        .await?;

    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let mut builder = Response::builder().status(status);
    if let Some(out_headers) = builder.headers_mut() {
        for key in [
            header::CONTENT_TYPE,
            header::CONTENT_LENGTH,
            header::CONTENT_RANGE,
            header::ACCEPT_RANGES,
            header::ETAG,
            header::LAST_MODIFIED,
            header::CACHE_CONTROL,
        ] {
            if let Some(value) = resp.headers().get(&key) {
                out_headers.insert(key, value.clone());
            }
        }
    }

    let stream_meter = meter.clone();
    let stream = resp.bytes_stream().map(move |chunk| match chunk {
        Ok(bytes) => {
            stream_meter.record_bytes(bytes.len() as u64);
            Ok::<Bytes, std::io::Error>(bytes)
        }
        Err(err) => {
            // Mid-stream upstream drop: end the local response cleanly. ffmpeg's
            // bounded reconnect (with Range resume) re-requests through this proxy.
            eprintln!("[upstream] stream interrupted: {err}");
            Err(std::io::Error::other(err))
        }
    });
    builder.body(Body::from_stream(stream)).map_err(|err| {
        ApiError::internal(
            "upstream_response_failed",
            format!("Failed to build upstream media response: {err}"),
        )
    })
}

// --- Addons, Plugin Repos, Unified Providers ---

async fn list_addons_handler(State(state): State<AppState>) -> Json<Vec<StremioAddon>> {
    let mut addons = state.store.read(|s| s.addons.clone()).await;
    addons.sort_by_key(|a| a.order);
    Json(addons)
}

async fn add_addon_handler(
    State(state): State<AppState>,
    Json(body): Json<AddUrlBody>,
) -> Result<(StatusCode, Json<StremioAddon>), ApiError> {
    let settings = state.store.read(|s| s.settings.clone()).await;
    let next_order = state
        .store
        .read(|s| s.addons.iter().map(|a| a.order).max().unwrap_or(-1) + 1)
        .await;
    let addon = fetch_addon_manifest(
        &state.http,
        &body.url,
        settings.doh_enabled,
        &settings.doh_url,
        next_order,
    )
    .await?;
    let saved = addon.clone();
    state
        .store
        .update(|s| {
            if let Some(existing) = s
                .addons
                .iter_mut()
                .find(|a| a.manifest_url == saved.manifest_url || a.id == saved.id)
            {
                let order = existing.order;
                *existing = saved;
                existing.order = order;
            } else {
                s.addons.push(saved);
            }
            Ok(())
        })
        .await?;
    Ok((StatusCode::CREATED, Json(addon)))
}

async fn toggle_addon_handler(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ToggleBody>,
) -> Result<Json<StremioAddon>, ApiError> {
    let updated = state
        .store
        .update(|s| {
            let addon = s
                .addons
                .iter_mut()
                .find(|a| a.id == id)
                .ok_or_else(|| ApiError::not_found("addon_not_found", "Addon not found."))?;
            addon.enabled = body.enabled;
            let pid = format!("addon:{id}");
            if let Some(p) = s.provider_order.iter_mut().find(|p| p.id == pid) {
                p.enabled = body.enabled;
            }
            Ok(addon.clone())
        })
        .await?;
    Ok(Json(updated))
}

async fn delete_addon_handler(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    state
        .store
        .update(|s| {
            s.addons.retain(|a| a.id != id);
            Ok(())
        })
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn reorder_addons_handler(
    State(state): State<AppState>,
    Json(body): Json<ReorderBody>,
) -> Result<Json<Vec<StremioAddon>>, ApiError> {
    let list = state
        .store
        .update(|s| {
            for (idx, id) in body.ids.iter().enumerate() {
                if let Some(addon) = s.addons.iter_mut().find(|a| &a.id == id) {
                    addon.order = idx as i32;
                }
            }
            s.addons.sort_by_key(|a| a.order);
            Ok(s.addons.clone())
        })
        .await?;
    Ok(Json(list))
}

async fn list_repos_handler(State(state): State<AppState>) -> Json<Vec<PluginRepo>> {
    let mut repos = state.store.read(|s| s.plugin_repos.clone()).await;
    repos.sort_by_key(|r| r.order);
    Json(repos)
}

async fn add_repo_handler(
    State(state): State<AppState>,
    Json(body): Json<AddUrlBody>,
) -> Result<(StatusCode, Json<PluginRepo>), ApiError> {
    let settings = state.store.read(|s| s.settings.clone()).await;
    let next_order = state
        .store
        .read(|s| s.plugin_repos.iter().map(|r| r.order).max().unwrap_or(-1) + 1)
        .await;
    let repo = fetch_plugin_repo(
        &state.http,
        &body.url,
        settings.doh_enabled,
        &settings.doh_url,
        next_order,
    )
    .await?;
    let saved = repo.clone();
    state
        .store
        .update(|s| {
            if let Some(existing) = s
                .plugin_repos
                .iter_mut()
                .find(|r| r.repo_url == saved.repo_url || r.id == saved.id)
            {
                let order = existing.order;
                *existing = saved;
                existing.order = order;
            } else {
                s.plugin_repos.push(saved);
            }
            Ok(())
        })
        .await?;
    Ok((StatusCode::CREATED, Json(repo)))
}

async fn toggle_repo_handler(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ToggleBody>,
) -> Result<Json<PluginRepo>, ApiError> {
    let updated = state
        .store
        .update(|s| {
            let repo = s
                .plugin_repos
                .iter_mut()
                .find(|r| r.id == id)
                .ok_or_else(|| ApiError::not_found("repo_not_found", "Plugin repo not found."))?;
            repo.enabled = body.enabled;
            let pid = format!("repo:{id}");
            if let Some(p) = s.provider_order.iter_mut().find(|p| p.id == pid) {
                p.enabled = body.enabled;
            }
            Ok(repo.clone())
        })
        .await?;
    Ok(Json(updated))
}

async fn delete_repo_handler(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    state
        .store
        .update(|s| {
            s.plugin_repos.retain(|r| r.id != id);
            Ok(())
        })
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn reorder_repos_handler(
    State(state): State<AppState>,
    Json(body): Json<ReorderBody>,
) -> Result<Json<Vec<PluginRepo>>, ApiError> {
    let list = state
        .store
        .update(|s| {
            for (idx, id) in body.ids.iter().enumerate() {
                if let Some(repo) = s.plugin_repos.iter_mut().find(|r| &r.id == id) {
                    repo.order = idx as i32;
                }
            }
            s.plugin_repos.sort_by_key(|r| r.order);
            Ok(s.plugin_repos.clone())
        })
        .await?;
    Ok(Json(list))
}

async fn refresh_repo_handler(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<PluginRepo>, ApiError> {
    let (repo_url, order, settings, old_enabled_map) = state
        .store
        .read(|s| {
            let repo = s.plugin_repos.iter().find(|r| r.id == id);
            let map: HashMap<String, bool> = repo
                .map(|r| r.plugins.iter().map(|p| (p.id.clone(), p.enabled)).collect())
                .unwrap_or_default();
            (
                repo.map(|r| r.repo_url.clone()),
                repo.map(|r| r.order).unwrap_or(0),
                s.settings.clone(),
                map,
            )
        })
        .await;
    let Some(repo_url) = repo_url else {
        return Err(ApiError::not_found("repo_not_found", "Plugin repo not found."));
    };

    let fetched = fetch_plugin_repo(
        &state.http,
        &repo_url,
        settings.doh_enabled,
        &settings.doh_url,
        order,
    )
    .await;

    match fetched {
        Ok(mut fresh) => {
            fresh.id = id.clone();
            for p in &mut fresh.plugins {
                if let Some(&prev_enabled) = old_enabled_map.get(&p.id) {
                    p.enabled = prev_enabled;
                }
            }
            let saved = fresh.clone();
            state
                .store
                .update(|s| {
                    if let Some(existing) = s.plugin_repos.iter_mut().find(|r| r.id == id) {
                        saved.clone_into(existing);
                    }
                    Ok(())
                })
                .await?;
            Ok(Json(fresh))
        }
        Err(err) => {
            let msg = err.message.clone();
            let _ = state
                .store
                .update(|s| {
                    if let Some(existing) = s.plugin_repos.iter_mut().find(|r| r.id == id) {
                        existing.last_status = Some("error".to_string());
                        existing.last_error = Some(msg);
                    }
                    Ok(())
                })
                .await;
            Err(err)
        }
    }
}

async fn toggle_single_plugin_handler(
    State(state): State<AppState>,
    Path((repo_id, plugin_id)): Path<(String, String)>,
    Json(body): Json<ToggleBody>,
) -> Result<Json<PluginRepo>, ApiError> {
    let updated = state
        .store
        .update(|s| {
            let repo = s
                .plugin_repos
                .iter_mut()
                .find(|r| r.id == repo_id)
                .ok_or_else(|| ApiError::not_found("repo_not_found", "Plugin repo not found."))?;
            let plugin = repo
                .plugins
                .iter_mut()
                .find(|p| p.id == plugin_id)
                .ok_or_else(|| ApiError::not_found("plugin_not_found", "Plugin not found."))?;
            plugin.enabled = body.enabled;
            Ok(repo.clone())
        })
        .await?;
    Ok(Json(updated))
}

async fn test_connector_handler(
    State(state): State<AppState>,
    Json(body): Json<TestConnectorBody>,
) -> Result<Json<TestConnectorResponse>, ApiError> {
    let kind_lc = body.kind.to_ascii_lowercase();
    let msg = if matches!(
        kind_lc.as_str(),
        "jellyfin" | "emby" | "plex" | "media_server:jellyfin" | "media_server:emby" | "media_server:plex"
    ) {
        test_media_server(&state.http, &kind_lc, &body.server_url, &body.api_key).await?
    } else {
        test_debrid_by_id(&state.http, &kind_lc, &body.api_key).await?
    };
    Ok(Json(TestConnectorResponse { ok: true, message: msg }))
}

async fn hydrate_stream_query(
    state: &AppState,
    settings: &AppSettings,
    query: StreamQuery,
) -> StreamQuery {
    hydrate_stream_query_with_cinemeta_base(
        &state.http,
        &state.imdb_tmdb_cache,
        settings,
        "https://v3-cinemeta.strem.io",
        query,
    )
    .await
}

pub(crate) async fn hydrate_stream_query_with_cinemeta_base(
    http: &HttpClient,
    imdb_tmdb_cache: &tokio::sync::RwLock<HashMap<String, u64>>,
    settings: &AppSettings,
    cinemeta_base: &str,
    mut query: StreamQuery,
) -> StreamQuery {
    // Parse `tmdb:<num>` if caller supplied a TMDB catalog id.
    if query.tmdb_id.is_none() {
        if let Some(raw_num) = query.imdb_id.strip_prefix("tmdb:") {
            if let Ok(parsed) = raw_num.parse::<u64>() {
                query.tmdb_id = Some(parsed);
            }
        }
    }
    // Check cached IMDb -> TMDB mapping before hitting network.
    if query.tmdb_id.is_none() && !query.imdb_id.trim().is_empty() {
        if let Some(&cached_tid) = imdb_tmdb_cache.read().await.get(&query.imdb_id) {
            query.tmdb_id = Some(cached_tid);
        }
    }
    let has_title = query.title.as_deref().is_some_and(|t| !t.trim().is_empty());
    if has_title && query.tmdb_id.is_some() {
        return query;
    }
    if query.imdb_id.trim().is_empty() && query.tmdb_id.is_none() {
        return query;
    }

    let lookup_id = if !query.imdb_id.trim().is_empty() {
        query.imdb_id.clone()
    } else if let Some(tid) = query.tmdb_id {
        format!("tmdb:{tid}")
    } else {
        return query;
    };

    let meta_opt = if !settings.tmdb_api_key.trim().is_empty() {
        match fetch_tmdb_meta(
            http,
            &settings.tmdb_api_key,
            &query.media_type,
            &lookup_id,
            settings.doh_enabled,
            &settings.doh_url,
        )
        .await
        {
            Ok(m) => Some(m),
            Err(_) => fetch_cinemeta_meta_from_base(
                http,
                cinemeta_base,
                &query.media_type,
                &lookup_id,
                settings.doh_enabled,
                &settings.doh_url,
            )
            .await
            .ok(),
        }
    } else {
        fetch_cinemeta_meta_from_base(
            http,
            cinemeta_base,
            &query.media_type,
            &lookup_id,
            settings.doh_enabled,
            &settings.doh_url,
        )
        .await
        .ok()
    };

    if let Some(meta) = meta_opt {
        if !has_title && !meta.name.trim().is_empty() {
            query.title = Some(meta.name.clone());
            query.original_title = Some(meta.name.clone());
            if !query.titles.iter().any(|t| t.eq_ignore_ascii_case(&meta.name)) {
                query.titles.push(meta.name);
            }
        }
        if query.year.is_none() {
            query.year = meta
                .year
                .as_deref()
                .and_then(|y| y.chars().take(4).collect::<String>().parse::<u32>().ok());
        }
        if !query.is_anime
            && meta
                .genres
                .iter()
                .any(|g| g.eq_ignore_ascii_case("anime") || g.eq_ignore_ascii_case("animation"))
        {
            query.is_anime = meta.genres.iter().any(|g| g.eq_ignore_ascii_case("anime"));
        }
        if query.tmdb_id.is_none() {
            query.tmdb_id = meta.tmdb_id.or_else(|| {
                meta.id
                    .strip_prefix("tmdb:")
                    .and_then(|num| num.parse::<u64>().ok())
            });
        }
        if let Some(tid) = query.tmdb_id {
            if query.imdb_id.starts_with("tt") {
                imdb_tmdb_cache
                    .write()
                    .await
                    .insert(query.imdb_id.clone(), tid);
            }
        }
    }
    query
}

#[allow(clippy::too_many_arguments)]
fn build_diagnostic_query(
    media_type: String,
    id: Option<String>,
    tmdb_id: Option<u64>,
    title: Option<String>,
    year: Option<u32>,
    season: Option<u32>,
    episode: Option<u32>,
) -> StreamQuery {
    let raw_id = id
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "tt0133093".to_string());
    let base_imdb = raw_id.split(':').next().unwrap_or(&raw_id).to_string();
    let stremio_id = if media_type == "series" || media_type == "tv" {
        if let (Some(s), Some(e)) = (season, episode) {
            if raw_id.contains(':') {
                raw_id
            } else {
                format!("{base_imdb}:{s}:{e}")
            }
        } else {
            raw_id
        }
    } else {
        raw_id
    };
    StreamQuery {
        media_type,
        imdb_id: base_imdb,
        tmdb_id,
        title: title.clone(),
        original_title: title.clone(),
        year,
        titles: title.into_iter().collect(),
        is_anime: false,
        season,
        episode,
        stremio_id,
    }
}

async fn save_addon_to_store(state: &AppState, saved: StremioAddon) -> Result<(), ApiError> {
    state
        .store
        .update(|s| {
            if let Some(existing) = s
                .addons
                .iter_mut()
                .find(|a| a.manifest_url == saved.manifest_url || a.id == saved.id)
            {
                let order = existing.order;
                *existing = saved;
                existing.order = order;
            } else {
                s.addons.push(saved);
            }
            Ok(())
        })
        .await
}

async fn save_repo_to_store(state: &AppState, saved: PluginRepo) -> Result<(), ApiError> {
    state
        .store
        .update(|s| {
            if let Some(existing) = s
                .plugin_repos
                .iter_mut()
                .find(|r| r.repo_url == saved.repo_url || r.id == saved.id)
            {
                let order = existing.order;
                *existing = saved;
                existing.order = order;
            } else {
                s.plugin_repos.push(saved);
            }
            Ok(())
        })
        .await
}

async fn add_source_auto_handler(
    State(state): State<AppState>,
    Json(body): Json<AddUrlBody>,
) -> Result<(StatusCode, Json<AddSourceResponse>), ApiError> {
    let raw = body.url.trim();
    if raw.is_empty() {
        return Err(ApiError::bad_request("missing_url", "Paste a Stremio manifest.json or VyseTV repo.json URL."));
    }
    let settings = state.store.read(|s| s.settings.clone()).await;
    let lower = raw.to_ascii_lowercase();

    // Explicit scheme shortcuts
    if lower.starts_with("stremio://") {
        let next_order = state
            .store
            .read(|s| s.addons.iter().map(|a| a.order).max().unwrap_or(-1) + 1)
            .await;
        let addon = fetch_addon_manifest(&state.http, raw, settings.doh_enabled, &settings.doh_url, next_order).await?;
        save_addon_to_store(&state, addon.clone()).await?;
        let msg = format!("Installed Stremio addon '{}'.", addon.name);
        return Ok((StatusCode::CREATED, Json(AddSourceResponse { kind: "addon".to_string(), addon: Some(addon), repo: None, message: msg })));
    }
    if lower.starts_with("vyse://") || lower.starts_with("vysetv://") {
        let next_order = state
            .store
            .read(|s| s.plugin_repos.iter().map(|r| r.order).max().unwrap_or(-1) + 1)
            .await;
        let repo = fetch_plugin_repo(&state.http, raw, settings.doh_enabled, &settings.doh_url, next_order).await?;
        save_repo_to_store(&state, repo.clone()).await?;
        let msg = format!("Installed '{}' ({} plugins).", repo.name, repo.plugins.len());
        return Ok((StatusCode::CREATED, Json(AddSourceResponse { kind: "repo".to_string(), addon: None, repo: Some(repo), message: msg })));
    }

    // Fetch once and auto-detect format from JSON payload
    let normalized_repo = normalize_repo_url(raw);
    let resp = state
        .http
        .get_with_doh(&normalized_repo, &HashMap::new(), settings.doh_enabled, &settings.doh_url, Duration::from_secs(12))
        .await?;
    if !resp.status().is_success() {
        return Err(ApiError::bad_gateway(
            "source_http_error",
            format!("Source URL returned HTTP {}.", resp.status()),
        ));
    }
    let json: serde_json::Value = resp.json().await.map_err(|err| {
        ApiError::unprocessable("invalid_source_json", format!("URL did not return valid JSON: {err}"))
    })?;

    let is_repo_obj = json.get("plugins").and_then(|v| v.as_array()).is_some()
        || json.get("scrapers").and_then(|v| v.as_array()).is_some()
        || json.get("providers").and_then(|v| v.as_array()).is_some();

    if is_repo_obj || json.is_array() {
        let next_order = state
            .store
            .read(|s| s.plugin_repos.iter().map(|r| r.order).max().unwrap_or(-1) + 1)
            .await;
        let repo = crate::plugins::parse_plugin_repo_json(&normalized_repo, &json, next_order)?;
        if repo.plugins.is_empty() {
            return Err(ApiError::unprocessable(
                "empty_plugin_repo",
                "Repository JSON loaded, but no valid plugin entries were found.",
            ));
        }
        save_repo_to_store(&state, repo.clone()).await?;
        let msg = format!("Installed '{}' ({} plugins).", repo.name, repo.plugins.len());
        return Ok((StatusCode::CREATED, Json(AddSourceResponse { kind: "repo".to_string(), addon: None, repo: Some(repo), message: msg })));
    }

    let is_stremio = json.get("resources").and_then(|v| v.as_array()).is_some()
        || (json.get("id").is_some() && json.get("name").is_some() && json.get("version").is_some());
    if is_stremio {
        let next_order = state
            .store
            .read(|s| s.addons.iter().map(|a| a.order).max().unwrap_or(-1) + 1)
            .await;
        let addon = fetch_addon_manifest(&state.http, &normalized_repo, settings.doh_enabled, &settings.doh_url, next_order).await?;
        save_addon_to_store(&state, addon.clone()).await?;
        let msg = format!("Installed Stremio addon '{}'.", addon.name);
        return Ok((StatusCode::CREATED, Json(AddSourceResponse { kind: "addon".to_string(), addon: Some(addon), repo: None, message: msg })));
    }

    Err(ApiError::unprocessable(
        "unrecognized_source_schema",
        "Unrecognized JSON schema. Expected a VyseTV repo.json (`plugins`), scraper list (`scrapers`), or Stremio manifest.json (`resources`).",
    ))
}

async fn test_repo_handler(
    State(state): State<AppState>,
    Json(body): Json<TestRepoBody>,
) -> Json<RepoDiagnosticReport> {
    let settings = state.store.read(|s| s.settings.clone()).await;
    let sample_query = if body.run_plugins {
        let base_q = build_diagnostic_query(
            body.media_type,
            body.id,
            body.tmdb_id,
            body.title,
            body.year,
            body.season,
            body.episode,
        );
        Some(hydrate_stream_query(&state, &settings, base_q).await)
    } else {
        None
    };

    let report = diagnose_repo(
        &state.http,
        &body.url,
        settings.doh_enabled,
        &settings.doh_url,
        sample_query,
    )
    .await;

    let norm_url = normalize_repo_url(&body.url);
    let _ = state
        .store
        .update(|s| {
            if let Some(repo) = s
                .plugin_repos
                .iter_mut()
                .find(|r| r.repo_url == norm_url || r.repo_url == body.url)
            {
                if let Some(ref err) = report.parse_error {
                    repo.last_status = Some("error".to_string());
                    repo.last_error = Some(err.clone());
                } else {
                    repo.last_status = Some("ready".to_string());
                    repo.last_error = None;
                }
                repo.last_refreshed_unix = Some(now_unix());
                for diag in &report.plugins {
                    if let Some(p) = repo.plugins.iter_mut().find(|p| p.id == diag.plugin_id) {
                        p.last_status = Some(diag.status.clone());
                        p.last_error = diag.error.clone();
                        p.last_logs = diag.logs.clone();
                        p.last_run_unix = Some(now_unix());
                    }
                }
            }
            Ok(())
        })
        .await;

    Json(report)
}

async fn test_plugin_handler(
    State(state): State<AppState>,
    Json(body): Json<TestPluginBody>,
) -> Result<Json<PluginDiagnostic>, ApiError> {
    let (repo, plugin, settings) = state
        .store
        .read(|s| {
            let repo = s.plugin_repos.iter().find(|r| r.id == body.repo_id).cloned();
            let plugin = repo
                .as_ref()
                .and_then(|r| r.plugins.iter().find(|p| p.id == body.plugin_id).cloned());
            (repo, plugin, s.settings.clone())
        })
        .await;
    let Some(repo) = repo else {
        return Err(ApiError::not_found("repo_not_found", "Plugin repo not found."));
    };
    let Some(plugin) = plugin else {
        return Err(ApiError::not_found("plugin_not_found", "Plugin not found."));
    };

    let base_q = build_diagnostic_query(
        body.media_type,
        body.id,
        body.tmdb_id,
        body.title,
        body.year,
        body.season,
        body.episode,
    );
    let query = hydrate_stream_query(&state, &settings, base_q).await;
    let diag = run_plugin_diagnostic(&state.http, &repo, &plugin, &query, false).await;
    persist_plugin_diagnostic(&state.store, &repo.id, &diag).await;
    Ok(Json(diag))
}

async fn list_providers_handler(State(state): State<AppState>) -> Json<Vec<ProviderConfig>> {
    let mut providers = state.store.read(|s| s.provider_order.clone()).await;
    providers.sort_by_key(|p| p.order);
    Json(providers)
}

async fn update_providers_handler(
    State(state): State<AppState>,
    Json(body): Json<ProviderUpdateBody>,
) -> Result<Json<Vec<ProviderConfig>>, ApiError> {
    let updated = state
        .store
        .update(|s| {
            for (idx, item) in body.providers.iter().enumerate() {
                if let Some(existing) = s.provider_order.iter_mut().find(|p| p.id == item.id) {
                    existing.enabled = item.enabled;
                    existing.order = idx as i32;
                }
                if let Some(addon_id) = item.id.strip_prefix("addon:") {
                    if let Some(a) = s.addons.iter_mut().find(|a| a.id == addon_id) {
                        a.enabled = item.enabled;
                        a.order = idx as i32;
                    }
                } else if let Some(repo_id) = item.id.strip_prefix("repo:") {
                    if let Some(r) = s.plugin_repos.iter_mut().find(|r| r.id == repo_id) {
                        r.enabled = item.enabled;
                        r.order = idx as i32;
                    }
                }
            }
            s.provider_order.sort_by_key(|p| p.order);
            Ok(s.provider_order.clone())
        })
        .await?;
    Ok(Json(updated))
}

// --- Aggregated Stream Search, Subtitles, Catalog, Meta ---

async fn hardware_profiles_handler() -> Json<crate::hardware::HardwareCatalogResponse> {
    Json(crate::hardware::HardwareCatalogResponse {
        detected: crate::hardware::detect_host_hardware_profile(),
        profiles: crate::hardware::macbook_catalog(),
    })
}

async fn streams_handler(
    State(state): State<AppState>,
    Query(params): Query<StreamsParams>,
) -> Json<StreamsResponse> {
    let stremio_id = if params.media_type == "series" {
        if let (Some(s), Some(e)) = (params.season, params.episode) {
            if params.id.contains(':') {
                params.id.clone()
            } else {
                format!("{}:{s}:{e}", params.id)
            }
        } else {
            params.id.clone()
        }
    } else {
        params.id.clone()
    };

    let base_imdb = params
        .id
        .split(':')
        .next()
        .unwrap_or(&params.id)
        .to_string();

    let query = StreamQuery {
        media_type: params.media_type,
        imdb_id: base_imdb,
        tmdb_id: params.tmdb_id,
        title: params.title.clone(),
        original_title: params.title.clone(),
        year: params.year,
        titles: params.title.into_iter().collect(),
        is_anime: params.is_anime,
        season: params.season,
        episode: params.episode,
        stremio_id,
    };

    let (addons, repos, provider_order, settings) = state
        .store
        .read(|s| {
            (
                s.addons.clone(),
                s.plugin_repos.clone(),
                s.provider_order.clone(),
                s.settings.clone(),
            )
        })
        .await;

    let query = hydrate_stream_query(&state, &settings, query).await;

    let order_for = |pid: &str| -> (bool, i32) {
        provider_order
            .iter()
            .find(|p| p.id == pid)
            .map(|p| (p.enabled, p.order))
            .unwrap_or((true, 999))
    };

    let mut providers: Vec<Box<dyn StreamProvider>> = Vec::new();
    for addon in addons {
        let (enabled, ord) = order_for(&format!("addon:{}", addon.id));
        if addon.enabled && enabled {
            providers.push(Box::new(StremioAddonProvider {
                addon,
                http: state.http.clone(),
                doh_enabled: settings.doh_enabled,
                doh_url: settings.doh_url.clone(),
                order: ord,
            }));
        }
    }
    for repo in repos {
        let (enabled, ord) = order_for(&format!("repo:{}", repo.id));
        if repo.enabled && enabled {
            providers.push(Box::new(PluginRepoProvider {
                repo,
                http: state.http.clone(),
                order: ord,
                store: Some(state.store.clone()),
            }));
        }
    }

    let mut handles = Vec::new();
    for provider in providers {
        let q = query.clone();
        handles.push(tokio::spawn(async move {
            let pname = provider.name().to_string();
            let res = match tokio::time::timeout(Duration::from_secs(25), provider.resolve_streams(&q)).await {
                Ok(inner) => inner,
                Err(_) => Err(ApiError::timeout("provider_timeout", "Timed out after 25s")),
            };
            (pname, res)
        }));
    }

    let mut all_streams = Vec::new();
    let mut errors = Vec::new();
    for h in handles {
        match h.await {
            Ok((_, Ok(mut list))) => all_streams.append(&mut list),
            Ok((name, Err(err))) => errors.push(format!("{name}: {}", err.message)),
            Err(join_err) => errors.push(format!("Provider task error: {join_err}")),
        }
    }

    let (deduped, duplicates_hidden) = deduplicate_streams_with_count(all_streams);
    let active_profile = crate::hardware::resolve_active_profile(&settings.hardware_profile_id);
    let display_override = match (params.display_max_height, params.display_hdr) {
        (Some(max_h), Some(hdr)) => Some(crate::hardware::DisplayOverride {
            max_height: max_h,
            hdr_capable: hdr,
        }),
        _ => None,
    };
    let (visible, hidden_streams) = crate::hardware::filter_streams_for_hardware(
        deduped,
        &active_profile,
        &settings,
        display_override.as_ref(),
        state.sessions.tools().dovi_rpu_available,
    );
    let hidden_by_profile = hidden_streams.len();
    let recommended_stream_index =
        crate::hardware::select_autoplay_stream_index(&visible, &settings);
    Json(StreamsResponse {
        streams: visible,
        hidden_streams,
        hidden_by_profile,
        active_profile_name: active_profile.name,
        recommended_stream_index,
        duplicates_hidden,
        errors,
    })
}

async fn search_subtitles_handler(
    State(state): State<AppState>,
    Query(params): Query<StreamsParams>,
) -> Json<Vec<AddonSubtitle>> {
    let stremio_id = if params.media_type == "series" {
        if let (Some(s), Some(e)) = (params.season, params.episode) {
            if params.id.contains(':') {
                params.id
            } else {
                format!("{}:{s}:{e}", params.id)
            }
        } else {
            params.id
        }
    } else {
        params.id
    };

    let (addons, settings) = state
        .store
        .read(|s| (s.addons.clone(), s.settings.clone()))
        .await;
    let subs = fetch_addon_subtitles(
        &state.http,
        &addons,
        &params.media_type,
        &stremio_id,
        settings.doh_enabled,
        &settings.doh_url,
    )
    .await;
    Json(subs)
}

async fn fetch_external_subtitle_handler(
    State(state): State<AppState>,
    Query(params): Query<SubtitleFetchParams>,
) -> Result<Response, ApiError> {
    let settings = state.store.read(|s| s.settings.clone()).await;
    let resp = state
        .http
        .get_with_doh(
            &params.url,
            &HashMap::new(),
            settings.doh_enabled,
            &settings.doh_url,
            Duration::from_secs(12),
        )
        .await?;
    if !resp.status().is_success() {
        return Err(ApiError::bad_gateway(
            "subtitle_fetch_error",
            format!("Subtitle URL returned HTTP {}", resp.status()),
        ));
    }
    let raw_bytes = resp.bytes().await.map_err(|e| {
        ApiError::bad_gateway("subtitle_read_error", format!("Could not read subtitle: {e}"))
    })?;

    // If ASS/SSA and ffmpeg is available, convert cleanly to WebVTT via temp files.
    let lower = params.url.to_ascii_lowercase();
    if (lower.contains(".ass") || lower.contains(".ssa")) && state.sessions.tools().ffmpeg.is_some()
    {
        let tmp_dir = std::env::temp_dir().join(format!("mkv-sub-{}", make_id("t")));
        let _ = tokio::fs::create_dir_all(&tmp_dir).await;
        let in_path = tmp_dir.join("in.ass");
        let out_path = tmp_dir.join("out.vtt");
        if tokio::fs::write(&in_path, &raw_bytes).await.is_ok() {
            let ok = crate::ffmpeg::extract_subtitle_vtt(
                state.sessions.tools(),
                in_path.to_str().unwrap_or(""),
                &HashMap::new(),
                0,
                &out_path,
            )
            .await;
            if ok.is_ok() {
                if let Ok(vtt_bytes) = tokio::fs::read(&out_path).await {
                    let _ = tokio::fs::remove_dir_all(&tmp_dir).await;
                    return Ok((
                        StatusCode::OK,
                        [(header::CONTENT_TYPE, "text/vtt; charset=utf-8")],
                        vtt_bytes,
                    )
                        .into_response());
                }
            }
        }
        let _ = tokio::fs::remove_dir_all(&tmp_dir).await;
    }

    Ok((
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        raw_bytes.to_vec(),
    )
        .into_response())
}

async fn catalog_handler(
    State(state): State<AppState>,
    Query(params): Query<CatalogParams>,
) -> Result<Json<Vec<CatalogItem>>, ApiError> {
    let settings = state.store.read(|s| s.settings.clone()).await;
    let mut items = if !settings.tmdb_api_key.trim().is_empty() {
        match fetch_tmdb_catalog(
            &state.http,
            &settings.tmdb_api_key,
            &params.media_type,
            &params.catalog,
            params.search.as_deref(),
            settings.doh_enabled,
            &settings.doh_url,
        )
        .await
        {
            Ok(tmdb_items) if !tmdb_items.is_empty() => tmdb_items,
            _ => {
                let (mtype, search_q) = if params.media_type == "anime" {
                    ("series", params.search.as_deref().or(Some("anime")))
                } else {
                    (params.media_type.as_str(), params.search.as_deref())
                };
                fetch_cinemeta_catalog(
                    &state.http,
                    mtype,
                    &params.catalog,
                    search_q,
                    settings.doh_enabled,
                    &settings.doh_url,
                )
                .await?
            }
        }
    } else {
        let (mtype, search_q) = if params.media_type == "anime" {
            ("series", params.search.as_deref().or(Some("anime")))
        } else {
            (params.media_type.as_str(), params.search.as_deref())
        };
        fetch_cinemeta_catalog(
            &state.http,
            mtype,
            &params.catalog,
            search_q,
            settings.doh_enabled,
            &settings.doh_url,
        )
        .await?
    };
    if settings.parental_filter {
        items.retain(|i| !is_adult_content(&i.name, i.description.as_deref(), &i.genres));
    }
    Ok(Json(items))
}

async fn meta_handler(
    State(state): State<AppState>,
    Path((media_type, id)): Path<(String, String)>,
) -> Result<Json<MediaDetails>, ApiError> {
    let settings = state.store.read(|s| s.settings.clone()).await;
    if !settings.tmdb_api_key.trim().is_empty() {
        if let Ok(tmdb_meta) = fetch_tmdb_meta(
            &state.http,
            &settings.tmdb_api_key,
            &media_type,
            &id,
            settings.doh_enabled,
            &settings.doh_url,
        )
        .await
        {
            return Ok(Json(tmdb_meta));
        }
    }
    let meta = fetch_cinemeta_meta(
        &state.http,
        &media_type,
        &id,
        settings.doh_enabled,
        &settings.doh_url,
    )
    .await?;
    Ok(Json(meta))
}

// --- Skip Intro / Recap / Outro ---

async fn skip_segments_handler(
    State(state): State<AppState>,
    Query(params): Query<SkipParams>,
) -> Json<Vec<SkipSegment>> {
    let settings = state.store.read(|s| s.settings.clone()).await;
    let segs = fetch_skip_segments(
        &state.http,
        &params.imdb_id,
        params.season,
        params.episode,
        params.media_type == "movie",
        settings.doh_enabled,
        &settings.doh_url,
    )
    .await;
    Json(segs)
}

async fn up_next_handler(State(state): State<AppState>) -> Json<UpNextResponse> {
    let (my_list, watched_ids, settings) = state
        .store
        .read(|s| (s.my_list.clone(), s.watched_ids.clone(), s.settings.clone()))
        .await;
    let resp = compute_up_next(
        &state.http,
        &my_list,
        &watched_ids,
        settings.doh_enabled,
        &settings.doh_url,
    )
    .await;
    Json(resp)
}

async fn sync_status_handler(State(state): State<AppState>) -> Json<SyncStatusResponse> {
    let status = state
        .store
        .read(|s| SyncStatusResponse {
            trakt_connected: !s.settings.trakt_access_token.trim().is_empty(),
            anilist_connected: !s.settings.anilist_access_token.trim().is_empty(),
            queued_count: s.scrobble_queue.len(),
            watched_count: s.watched_ids.len(),
        })
        .await;
    Json(status)
}

async fn sync_scrobble_handler(
    State(state): State<AppState>,
    Json(req): Json<ScrobbleRequest>,
) -> Result<Json<ScrobbleOutcome>, ApiError> {
    Ok(Json(scrobble(&state.http, &state.store, req).await?))
}

async fn sync_flush_handler(State(state): State<AppState>) -> Json<serde_json::Value> {
    let flushed = flush_scrobble_queue(&state.http, &state.store).await;
    let remaining = state.store.read(|s| s.scrobble_queue.len()).await;
    Json(serde_json::json!({ "flushed": flushed, "remaining": remaining }))
}

async fn sync_two_way_handler(State(state): State<AppState>) -> Json<TwoWaySyncResponse> {
    Json(sync_two_way(&state.http, &state.store).await)
}

// --- Debrid / TorrServer Magnet Resolver ---

async fn resolve_magnet_handler(
    State(state): State<AppState>,
    Json(body): Json<ResolveMagnetBody>,
) -> Result<Json<ResolvedDebridLink>, ApiError> {
    let magnet = if let Some(m) = body.magnet.filter(|m| !m.trim().is_empty()) {
        enrich_magnet_with_fallback_trackers(&m)
    } else if let Some(hash) = body.info_hash.filter(|h| !h.trim().is_empty()) {
        build_magnet_from_hash_with_sources(
            &hash,
            body.name.as_deref().unwrap_or("stream"),
            &body.sources,
        )
    } else {
        return Err(ApiError::bad_request(
            "missing_magnet",
            "Provide either `magnet` or `info_hash`.",
        ));
    };

    let settings = state.store.read(|s| s.settings.clone()).await;
    if !configured_debrid_providers(&settings).is_empty() {
        match resolve_magnet_via_settings(&state.http, &magnet, &settings).await {
            Ok(link) => return Ok(Json(link)),
            Err(err) if !settings.torrserver_enabled => return Err(err),
            Err(_) => {}
        }
    }

    if settings.torrserver_enabled {
        let tuning = TorrServerTuning::from(&settings);
        let url = state
            .torrserver
            .stream_url_for_magnet(
                &state.http,
                settings.torrserver_custom_path_enabled,
                &settings.torrserver_path,
                settings.torrserver_port,
                &tuning,
                &magnet,
                body.file_idx,
            )
            .await?;
        state.torrserver.touch_activity().await;
        return Ok(Json(ResolvedDebridLink {
            provider: "TorrServer P2P".to_string(),
            url,
            filename: body.name,
        }));
    }

    Err(ApiError::bad_request(
        "magnet_resolver_unconfigured",
        "Configure a Real-Debrid or TorBox API key, or enable TorrServer P2P in Settings.",
    ))
}

async fn torrserver_status_handler(State(state): State<AppState>) -> Json<TorrServerStatus> {
    let settings = state.store.read(|s| s.settings.clone()).await;
    Json(
        state
            .torrserver
            .status(settings.torrserver_custom_path_enabled, &settings.torrserver_path)
            .await,
    )
}

async fn p2p_stats_handler(
    State(state): State<AppState>,
    Query(query): Query<TorrServerStatsQuery>,
) -> Json<P2PStatsResponse> {
    Json(
        state
            .torrserver
            .p2p_stats(&state.http, query.hash.as_deref(), query.buffering)
            .await,
    )
}

async fn torrserver_stats_handler(
    State(state): State<AppState>,
    Query(query): Query<TorrServerStatsQuery>,
) -> Json<Option<TorrServerStats>> {
    Json(
        state
            .torrserver
            .stats(&state.http, query.hash.as_deref())
            .await,
    )
}

async fn torrserver_start_handler(State(state): State<AppState>) -> Result<Json<TorrServerStatus>, ApiError> {
    let settings = state.store.read(|s| s.settings.clone()).await;
    let tuning = TorrServerTuning::from(&settings);
    state
        .torrserver
        .ensure_started_with_tuning(
            settings.torrserver_custom_path_enabled,
            &settings.torrserver_path,
            settings.torrserver_port,
            &tuning,
        )
        .await?;
    Ok(Json(
        state
            .torrserver
            .status(settings.torrserver_custom_path_enabled, &settings.torrserver_path)
            .await,
    ))
}

async fn torrserver_restart_handler(State(state): State<AppState>) -> Result<Json<TorrServerStatus>, ApiError> {
    let settings = state.store.read(|s| s.settings.clone()).await;
    let tuning = TorrServerTuning::from(&settings);
    state
        .torrserver
        .restart_with_tuning(
            settings.torrserver_custom_path_enabled,
            &settings.torrserver_path,
            settings.torrserver_port,
            &tuning,
        )
        .await?;
    Ok(Json(
        state
            .torrserver
            .status(settings.torrserver_custom_path_enabled, &settings.torrserver_path)
            .await,
    ))
}

async fn torrserver_drop_handler(State(state): State<AppState>) -> StatusCode {
    state.torrserver.drop_active_torrent(&state.http).await;
    StatusCode::NO_CONTENT
}

#[derive(Deserialize)]
struct PreloadBody {
    url: String,
}

async fn p2p_preload_handler(
    State(state): State<AppState>,
    Json(body): Json<PreloadBody>,
) -> StatusCode {
    state.torrserver.kick_preload(&state.http, &body.url).await;
    StatusCode::ACCEPTED
}

async fn torrserver_stop_handler(State(state): State<AppState>) -> Json<TorrServerStatus> {
    state.torrserver.stop().await;
    let settings = state.store.read(|s| s.settings.clone()).await;
    Json(
        state
            .torrserver
            .status(settings.torrserver_custom_path_enabled, &settings.torrserver_path)
            .await,
    )
}

async fn internal_shutdown_handler(State(state): State<AppState>) -> StatusCode {
    state.sessions.cleanup_all().await;
    state.torrserver.stop().await;
    StatusCode::NO_CONTENT
}

// --- My List, Continue Watching, Settings ---

async fn get_my_list_handler(State(state): State<AppState>) -> Json<Vec<SavedItem>> {
    Json(state.store.read(|s| s.my_list.clone()).await)
}

async fn add_my_list_handler(
    State(state): State<AppState>,
    Json(mut item): Json<SavedItem>,
) -> Result<Json<Vec<SavedItem>>, ApiError> {
    if item.added_at == 0 {
        item.added_at = now_unix();
    }
    let list = state
        .store
        .update(|s| {
            s.my_list.retain(|x| x.imdb_id != item.imdb_id);
            s.my_list.insert(0, item);
            Ok(s.my_list.clone())
        })
        .await?;
    Ok(Json(list))
}

async fn remove_my_list_handler(
    State(state): State<AppState>,
    Path(imdb_id): Path<String>,
) -> Result<StatusCode, ApiError> {
    state
        .store
        .update(|s| {
            s.my_list.retain(|x| x.imdb_id != imdb_id);
            Ok(())
        })
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn get_continue_watching_handler(State(state): State<AppState>) -> Json<Vec<WatchProgress>> {
    let mut items = state.store.read(|s| s.continue_watching.clone()).await;
    items.sort_by_key(|a| std::cmp::Reverse(a.updated_at));
    Json(items)
}

async fn save_continue_watching_handler(
    State(state): State<AppState>,
    Json(mut progress): Json<WatchProgress>,
) -> Result<Json<WatchProgress>, ApiError> {
    progress.updated_at = now_unix();
    if progress.key.trim().is_empty() {
        progress.key = match (progress.season, progress.episode) {
            (Some(s), Some(e)) => format!("{}:{s}:{e}", progress.imdb_id),
            _ => progress.imdb_id.clone(),
        };
    }
    let saved = progress.clone();
    state
        .store
        .update(|s| {
            s.continue_watching.retain(|x| x.key != saved.key);
            // Auto-complete and drop from Continue Watching once progress reaches >= 90%.
            let mut clamped = saved;
            if clamped.duration_seconds > 0.0 && clamped.position_seconds > clamped.duration_seconds {
                clamped.position_seconds = clamped.duration_seconds;
            }
            if clamped.position_seconds < 0.0 {
                clamped.position_seconds = 0.0;
            }
            let ratio = if clamped.duration_seconds > 0.0 {
                clamped.position_seconds / clamped.duration_seconds
            } else {
                0.0
            };
            if ratio >= 0.90 {
                if !s.watched_ids.iter().any(|id| id == &clamped.key) {
                    s.watched_ids.push(clamped.key.clone());
                }
            } else if clamped.position_seconds > 10.0 {
                s.continue_watching.insert(0, clamped);
                s.continue_watching.truncate(40);
            }
            Ok(())
        })
        .await?;
    Ok(Json(progress))
}

async fn remove_continue_watching_handler(
    State(state): State<AppState>,
    Path(key): Path<String>,
) -> Result<StatusCode, ApiError> {
    state
        .store
        .update(|s| {
            s.continue_watching.retain(|x| x.key != key);
            Ok(())
        })
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn get_settings_handler(State(state): State<AppState>) -> Json<AppSettings> {
    Json(state.store.read(|s| s.settings.clone()).await)
}

async fn update_settings_handler(
    State(state): State<AppState>,
    Json(mut new_settings): Json<AppSettings>,
) -> Result<Json<AppSettings>, ApiError> {
    new_settings.ram_buffer_limit_mb =
        clamp_ram_buffer_mb(new_settings.ram_buffer_limit_mb as i64);
    new_settings.ram_rewind_percent =
        clamp_ram_rewind_percent(new_settings.ram_rewind_percent as i64);
    new_settings.avplayer_forward_buffer_sec =
        clamp_avplayer_forward_buffer_sec(new_settings.avplayer_forward_buffer_sec as i64);
    new_settings.torrserver_cache_mb =
        clamp_torrserver_cache_mb(new_settings.torrserver_cache_mb as i64);
    crate::store::normalize_audio_output_settings(&mut new_settings);
    let saved = new_settings.clone();
    let tuning = TorrServerTuning::from(&new_settings);
    state
        .store
        .update(|s| {
            s.settings = new_settings;
            Ok(())
        })
        .await?;
    state
        .sessions
        .set_ring_config(crate::ring_config_from_settings(&saved))
        .await;
    state
        .sessions
        .set_allow_insecure_tls_fallback(saved.allow_insecure_tls_fallback);
    let _ = state.torrserver.apply_settings_if_running(&tuning).await;
    Ok(Json(saved))
}

pub(crate) fn ring_config_from_settings(s: &AppSettings) -> crate::hls_ring::RingConfig {
    crate::hls_ring::RingConfig {
        max_bytes: clamp_ram_buffer_mb(s.ram_buffer_limit_mb as i64) as usize * 1024 * 1024,
        rewind_percent: clamp_ram_rewind_percent(s.ram_rewind_percent as i64) as u8,
        forward_buffer_sec: clamp_avplayer_forward_buffer_sec(s.avplayer_forward_buffer_sec as i64),
        prebuffer_while_paused: s.prebuffer_while_paused,
    }
}

/// Validates, clamps, persists, and live-applies buffer settings to all active rings.
pub(crate) async fn apply_buffer_settings_update(
    sessions: &SessionManager,
    store: &AppStore,
    torrserver: Option<&TorrServerManager>,
    update: BufferSettingsUpdate,
) -> Result<AppSettings, ApiError> {
    let saved = store
        .update(|s| {
            if let Some(v) = update.ram_buffer_limit_mb {
                s.settings.ram_buffer_limit_mb = clamp_ram_buffer_mb(v);
            }
            if let Some(v) = update.ram_rewind_percent {
                s.settings.ram_rewind_percent = clamp_ram_rewind_percent(v);
            }
            if let Some(v) = update.avplayer_forward_buffer_sec {
                s.settings.avplayer_forward_buffer_sec = clamp_avplayer_forward_buffer_sec(v);
            }
            if let Some(v) = update.prebuffer_while_paused {
                s.settings.prebuffer_while_paused = v;
            }
            if let Some(v) = update.torrserver_cache_mb {
                s.settings.torrserver_cache_mb = clamp_torrserver_cache_mb(v);
            }
            Ok(s.settings.clone())
        })
        .await?;
    sessions
        .set_ring_config(crate::ring_config_from_settings(&saved))
        .await;
    if let Some(torr) = torrserver {
        let tuning = TorrServerTuning::from(&saved);
        let _ = torr.apply_settings_if_running(&tuning).await;
    }
    Ok(saved)
}

async fn update_buffer_settings_handler(
    State(state): State<AppState>,
    Json(update): Json<BufferSettingsUpdate>,
) -> Result<Json<AppSettings>, ApiError> {
    let saved = apply_buffer_settings_update(
        &state.sessions,
        &state.store,
        Some(&state.torrserver),
        update,
    )
    .await?;
    Ok(Json(saved))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct MemoryPressureBody {
    active: Option<bool>,
    level: Option<String>,
}

#[derive(Serialize)]
struct MemoryPressureAck {
    ok: bool,
    active: bool,
}

async fn internal_memory_pressure_handler(
    State(state): State<AppState>,
    body: Bytes,
) -> Json<MemoryPressureAck> {
    let parsed: MemoryPressureBody = if body.is_empty() {
        MemoryPressureBody::default()
    } else {
        serde_json::from_slice(&body).unwrap_or_default()
    };
    let active = parsed
        .active
        .unwrap_or(!matches!(parsed.level.as_deref(), Some("normal") | Some("clear") | Some("ok")));
    state.sessions.set_memory_pressure(active).await;
    Json(MemoryPressureAck { ok: true, active })
}

// --- IPTV / Live TV ---

async fn list_iptv_playlists_handler(State(state): State<AppState>) -> Json<Vec<IptvPlaylist>> {
    Json(state.store.read(|s| s.iptv_playlists.clone()).await)
}

async fn add_iptv_playlist_handler(
    State(state): State<AppState>,
    Json(body): Json<AddIptvBody>,
) -> Result<(StatusCode, Json<IptvPlaylist>), ApiError> {
    let settings = state.store.read(|s| s.settings.clone()).await;
    let channels = fetch_and_parse_m3u(
        &state.http,
        &body.url,
        settings.doh_enabled,
        &settings.doh_url,
    )
    .await?;
    let pl = IptvPlaylist {
        id: make_id("iptv"),
        name: body.name.trim().to_string(),
        url: body.url.trim().to_string(),
        channel_count: channels.len(),
    };
    let saved = pl.clone();
    state
        .store
        .update(|s| {
            s.iptv_playlists.push(saved);
            Ok(())
        })
        .await?;
    Ok((StatusCode::CREATED, Json(pl)))
}

async fn delete_iptv_playlist_handler(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    state
        .store
        .update(|s| {
            s.iptv_playlists.retain(|p| p.id != id);
            Ok(())
        })
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn iptv_channels_handler(
    State(state): State<AppState>,
    Query(params): Query<IptvChannelsParams>,
) -> Result<Json<Vec<IptvChannel>>, ApiError> {
    let url = if let Some(u) = params.url.filter(|u| !u.trim().is_empty()) {
        u
    } else if let Some(pid) = params.playlist_id {
        state
            .store
            .read(|s| {
                s.iptv_playlists
                    .iter()
                    .find(|p| p.id == pid)
                    .map(|p| p.url.clone())
            })
            .await
            .ok_or_else(|| ApiError::not_found("playlist_not_found", "IPTV playlist not found."))?
    } else {
        return Ok(Json(Vec::new()));
    };
    let settings = state.store.read(|s| s.settings.clone()).await;
    let channels =
        fetch_and_parse_m3u(&state.http, &url, settings.doh_enabled, &settings.doh_url).await?;
    Ok(Json(channels))
}

// --- Offline Downloads ---

async fn list_downloads_handler(State(state): State<AppState>) -> Json<Vec<DownloadRecord>> {
    Json(state.downloads.list().await)
}

#[derive(Serialize)]
struct DownloadsStorageResponse {
    download_dir: String,
    used_bytes: u64,
    completed_count: usize,
    active_count: usize,
}

async fn downloads_storage_handler(
    State(state): State<AppState>,
) -> Json<DownloadsStorageResponse> {
    let list = state.downloads.list().await;
    let download_dir = state.store.read(|s| s.settings.download_dir.clone()).await;
    let used_bytes = crate::downloads::compute_download_storage_bytes(&list);
    let completed_count = list.iter().filter(|d| d.status == "completed").count();
    let active_count = list
        .iter()
        .filter(|d| d.status == "downloading" || d.status == "queued")
        .count();
    Json(DownloadsStorageResponse {
        download_dir,
        used_bytes,
        completed_count,
        active_count,
    })
}

async fn enqueue_download_handler(
    State(state): State<AppState>,
    Json(body): Json<EnqueueDownloadBody>,
) -> Result<(StatusCode, Json<DownloadRecord>), ApiError> {
    let (rec, created) = state
        .downloads
        .enqueue(
            body.title,
            body.url,
            body.headers,
            body.mode,
            DownloadMediaHint {
                imdb_id: body.imdb_id,
                media_type: body.media_type,
                season: body.season,
                episode: body.episode,
                series_id: body.series_id,
                series_title: body.series_title,
                poster: body.poster,
                year: body.year,
                group_id: body.group_id,
            },
        )
        .await?;
    let status = if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(rec)))
}

async fn pause_download_handler(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    state.downloads.pause(&id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn resume_download_handler(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<DownloadRecord>, ApiError> {
    Ok(Json(state.downloads.resume(&id).await?))
}

async fn delete_download_handler(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<DeleteDownloadQuery>,
) -> Result<StatusCode, ApiError> {
    state.downloads.delete(&id, query.remove_file).await?;
    Ok(StatusCode::NO_CONTENT)
}

// --- In-Memory HLS Bytes + Zero-Copy Byte-Range Serving ---

pub(crate) fn serve_hls_bytes(bytes: Bytes, filename: &str, headers: &HeaderMap) -> Response {
    let is_playlist = filename.ends_with(".m3u8");
    let content_type = if is_playlist {
        "application/vnd.apple.mpegurl"
    } else {
        "video/mp4"
    };
    let cache_control = if is_playlist {
        "no-cache, no-store"
    } else {
        "public, max-age=3600"
    };

    if is_playlist {
        return (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, content_type),
                (header::CACHE_CONTROL, cache_control),
                (header::CONNECTION, "keep-alive"),
            ],
            bytes,
        )
            .into_response();
    }

    let total_len = bytes.len() as u64;
    if let Some(range_hdr) = headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
        if let Some((start, end)) = parse_byte_range(range_hdr, total_len) {
            let chunk = bytes.slice(start as usize..=end as usize);
            let chunk_len = chunk.len() as u64;
            let mut resp = Response::new(Body::from(chunk));
            *resp.status_mut() = StatusCode::PARTIAL_CONTENT;
            let resp_headers = resp.headers_mut();
            resp_headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
            resp_headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache_control));
            resp_headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
            resp_headers.insert(
                header::CONTENT_LENGTH,
                HeaderValue::from_str(&chunk_len.to_string()).unwrap(),
            );
            resp_headers.insert(
                header::CONTENT_RANGE,
                HeaderValue::from_str(&format!("bytes {start}-{end}/{total_len}")).unwrap(),
            );
            return resp;
        }
    }

    let mut resp = Response::new(Body::from(bytes));
    *resp.status_mut() = StatusCode::OK;
    let resp_headers = resp.headers_mut();
    resp_headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    resp_headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache_control));
    resp_headers.insert(header::CONNECTION, HeaderValue::from_static("keep-alive"));
    resp_headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    resp_headers.insert(
        header::CONTENT_LENGTH,
        HeaderValue::from_str(&total_len.to_string()).unwrap(),
    );
    resp
}

#[cfg(test)]
pub(crate) async fn serve_hls_file(
    path: PathBuf,
    filename: &str,
    headers: &HeaderMap,
) -> Result<Response, ApiError> {
    let bytes = tokio::fs::read(&path).await.map_err(|err| {
        ApiError::not_found("segment_open_failed", format!("Could not read segment: {err}"))
    })?;
    Ok(serve_hls_bytes(Bytes::from(bytes), filename, headers))
}

fn parse_byte_range(header_val: &str, total_len: u64) -> Option<(u64, u64)> {
    if total_len == 0 {
        return None;
    }
    let spec = header_val.strip_prefix("bytes=")?;
    if spec.contains(',') {
        return None;
    }
    let (start_s, end_s) = spec.split_once('-')?;
    if start_s.is_empty() {
        let suffix = end_s.parse::<u64>().ok()?;
        if suffix == 0 {
            return None;
        }
        return Some((total_len.saturating_sub(suffix), total_len - 1));
    }
    let start = start_s.parse::<u64>().ok()?;
    if start >= total_len {
        return None;
    }
    let end = if end_s.is_empty() {
        total_len - 1
    } else {
        end_s.parse::<u64>().ok()?.min(total_len - 1)
    };
    if end < start {
        return None;
    }
    Some((start, end))
}
