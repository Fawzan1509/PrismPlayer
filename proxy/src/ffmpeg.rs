use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex as StdMutex};

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};

use crate::error::ApiError;
use crate::probe::{
    is_http_url, AudioAction, AudioStreamInfo, VideoRemuxMode, VideoStreamInfo,
};
use crate::store::AudioFallbackMode;

const CA_BUNDLE_CANDIDATES: &[&str] = &[
    "/opt/homebrew/etc/ca-certificates/cert.pem",
    "/usr/local/etc/ca-certificates/cert.pem",
    "/etc/ssl/cert.pem",
];

/// Detects a valid PEM CA bundle path for static OpenSSL `ffmpeg`/`ffprobe` builds on macOS.
/// Priority: `SSL_CERT_FILE` env var -> Homebrew arm64 -> Homebrew x86_64 -> macOS system bundle.
pub fn discover_ca_bundle() -> Option<PathBuf> {
    let env_val = std::env::var("SSL_CERT_FILE").ok();
    let paths: Vec<&Path> = CA_BUNDLE_CANDIDATES.iter().map(Path::new).collect();
    discover_ca_bundle_from(env_val.as_deref(), &paths)
}

pub fn discover_ca_bundle_from(
    env_override: Option<&str>,
    candidates: &[&Path],
) -> Option<PathBuf> {
    if let Some(raw) = env_override {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            let p = Path::new(trimmed);
            if p.is_file() {
                return Some(p.to_path_buf());
            }
        }
    }
    for cand in candidates {
        if cand.is_file() {
            return Some(cand.to_path_buf());
        }
    }
    None
}

pub fn is_https_url(raw: &str) -> bool {
    raw.trim_start().to_ascii_lowercase().starts_with("https://")
}

/// Builds `ffmpeg`/`ffprobe` TLS flags strictly for `https://` inputs.
/// Verification stays strictly ON (`-tls_verify 1`) unless `allow_insecure` is explicitly enabled.
pub fn build_tls_args(
    url: &str,
    ca_bundle: Option<&Path>,
    allow_insecure: bool,
) -> Vec<String> {
    if !is_https_url(url) {
        return Vec::new();
    }
    let mut out = Vec::new();
    if let Some(bundle) = ca_bundle {
        out.push("-ca_file".to_string());
        out.push(bundle.to_string_lossy().into_owned());
    }
    out.push("-tls_verify".to_string());
    out.push(if allow_insecure { "0" } else { "1" }.to_string());
    out
}

/// Sets `SSL_CERT_FILE` on child `ffmpeg`/`ffprobe` processes so OpenSSL finds a valid CA bundle.
pub fn apply_tls_env(cmd: &mut Command, ca_bundle: Option<&Path>) {
    if let Some(bundle) = ca_bundle {
        cmd.env("SSL_CERT_FILE", bundle);
    }
}

/// Detects OpenSSL / FFmpeg TLS certificate verification failures in stderr output.
pub fn is_tls_verify_error(stderr: &str) -> bool {
    let lc = stderr.to_ascii_lowercase();
    lc.contains("certificate verify failed")
        || lc.contains("0a000086")
        || lc.contains("unable to get local issuer certificate")
        || lc.contains("self-signed certificate")
        || lc.contains("ssl routines")
        || lc.contains("tls handshake")
}

/// Strips query parameters from any `http://` or `https://` URLs inside error strings so long
/// presigned R2/S3 signatures are never dumped into logs or UI error banners.
pub fn sanitize_presigned_urls(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find("http://").or_else(|| rest.find("https://")) {
        let http_pos = rest.find("http://");
        let https_pos = rest.find("https://");
        let start = match (http_pos, https_pos) {
            (Some(a), Some(b)) => a.min(b),
            _ => pos,
        };
        out.push_str(&rest[..start]);
        let after_scheme = &rest[start..];
        let end = after_scheme
            .find(|c: char| c.is_whitespace() || matches!(c, '\'' | '"' | '>' | ')' | ']'))
            .unwrap_or(after_scheme.len());
        let url_part = &after_scheme[..end];
        if let Some(q_idx) = url_part.find('?') {
            out.push_str(&url_part[..q_idx]);
            out.push_str("?[…]");
        } else {
            out.push_str(url_part);
        }
        rest = &after_scheme[end..];
    }
    out.push_str(rest);
    out
}

pub fn format_ffmpeg_headers(headers: &HashMap<String, String>) -> Option<String> {
    if headers.is_empty() {
        return None;
    }
    let mut out = String::new();
    for (k, v) in headers {
        let key = k.replace(['\r', '\n'], "").trim().to_string();
        let val = v.replace(['\r', '\n'], "").trim().to_string();
        if !key.is_empty() && !val.is_empty() {
            out.push_str(&key);
            out.push_str(": ");
            out.push_str(&val);
            out.push_str("\r\n");
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

#[derive(Debug, Clone)]
pub struct ToolPaths {
    pub ffmpeg: Option<PathBuf>,
    pub ffprobe: Option<PathBuf>,
    pub dovi_tool: Option<PathBuf>,
    pub dovi_rpu_available: bool,
    pub ffmpeg_version: Option<String>,
}

impl ToolPaths {
    pub fn discover() -> Self {
        let ffmpeg = find_binary("ffmpeg");
        let ffprobe = find_binary("ffprobe");
        let dovi_tool = find_binary("dovi_tool");
        let (dovi_rpu_available, ffmpeg_version) = match ffmpeg.as_deref() {
            Some(bin) => (detect_dovi_rpu_bsf(bin), detect_ffmpeg_version(bin)),
            None => (false, None),
        };
        Self {
            ffmpeg,
            ffprobe,
            dovi_tool,
            dovi_rpu_available,
            ffmpeg_version,
        }
    }

    pub fn require_ffmpeg(&self) -> Result<&Path, ApiError> {
        self.ffmpeg.as_deref().ok_or_else(|| {
            ApiError::service_unavailable(
                "missing_ffmpeg",
                "ffmpeg was not found on PATH or /opt/homebrew/bin. Install it with: brew install ffmpeg",
            )
        })
    }
}

fn detect_dovi_rpu_bsf(ffmpeg: &Path) -> bool {
    std::process::Command::new(ffmpeg)
        .arg("-bsfs")
        .output()
        .map(|out| {
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .any(|line| line.trim() == "dovi_rpu")
        })
        .unwrap_or(false)
}

fn detect_ffmpeg_version(ffmpeg: &Path) -> Option<String> {
    let out = std::process::Command::new(ffmpeg).arg("-version").output().ok()?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .next()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn find_binary(name: &str) -> Option<PathBuf> {
    // 1. Check bundled binaries inside PrismPlayer.app first (zero-config, no Homebrew needed).
    if let Ok(exe) = std::env::current_exe() {
        if let Some(macos_dir) = exe.parent() {
            if let Some(contents_dir) = macos_dir.parent() {
                for rel in [
                    format!("Resources/bin/{name}"),
                    format!("Resources/{name}"),
                    format!("Helpers/{name}"),
                ] {
                    let candidate = contents_dir.join(rel);
                    if is_executable(&candidate) {
                        return Some(candidate);
                    }
                }
            }
        }
    }
    // 2. Check PATH.
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(name);
            if is_executable(&candidate) {
                return Some(candidate);
            }
        }
    }
    // 3. Check common macOS Homebrew locations even if launched from a GUI app bundle.
    for dir in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"] {
        let candidate = Path::new(dir).join(name);
        if is_executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    match std::fs::metadata(path) {
        Ok(meta) => meta.is_file() && (meta.permissions().mode() & 0o111 != 0),
        Err(_) => false,
    }
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

const MAX_STDERR_LINES: usize = 40;

/// Holds one or more child processes for a single remux pipeline so all can be
/// terminated cleanly on seek, session replacement, or shutdown.
pub struct RemuxProcess {
    pub(crate) children: Vec<Child>,
    pub log_path: Option<PathBuf>,
    stderr_lines: Arc<StdMutex<VecDeque<String>>>,
    pub command_summary: String,
}

impl RemuxProcess {
    pub async fn kill_all(&mut self) {
        for child in &mut self.children {
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
        self.children.clear();
    }

    #[cfg(test)]
    pub fn new_for_test(child: Child, log_path: Option<PathBuf>, command_summary: &str) -> Self {
        Self {
            children: vec![child],
            log_path,
            stderr_lines: Arc::new(StdMutex::new(VecDeque::new())),
            command_summary: command_summary.to_string(),
        }
    }

    #[allow(dead_code)]
    pub fn recent_stderr(&self) -> Vec<String> {
        self.stderr_lines
            .lock()
            .map(|g| g.iter().cloned().collect())
            .unwrap_or_default()
    }

    #[allow(dead_code)]
    pub fn try_exit_status(&mut self) -> Option<String> {
        let last = self.children.last_mut()?;
        match last.try_wait() {
            Ok(Some(status)) => {
                let tail = self.read_stderr_tail(400);
                if tail.is_empty() {
                    Some(format!("ffmpeg exited with {status}"))
                } else {
                    Some(format!("ffmpeg exited with {status}: {tail}"))
                }
            }
            _ => None,
        }
    }

    #[allow(dead_code)]
    pub fn try_exit_code(&mut self) -> Option<std::process::ExitStatus> {
        let last = self.children.last_mut()?;
        match last.try_wait() {
            Ok(Some(status)) => Some(status),
            _ => None,
        }
    }

    /// Awaits the exit of the primary (last) child process for use inside `tokio::select!`.
    pub async fn wait_for_exit(&mut self) -> Option<std::process::ExitStatus> {
        let last = self.children.last_mut()?;
        last.wait().await.ok()
    }

    pub fn log_failure_context(&self, reason: &str) {
        eprintln!("[ffmpeg] FAILURE: {reason}");
        eprintln!("[ffmpeg] command: {}", self.command_summary);
        let lines = self.recent_stderr();
        if lines.is_empty() {
            eprintln!("[ffmpeg] stderr: (empty)");
        } else {
            eprintln!("[ffmpeg] stderr (last {} lines):", lines.len());
            for line in lines {
                eprintln!("[ffmpeg]   {line}");
            }
        }
    }

    pub(crate) fn read_stderr_tail(&self, max_chars: usize) -> String {
        let from_mem = self
            .stderr_lines
            .lock()
            .map(|g| g.iter().cloned().collect::<Vec<_>>().join(" | "))
            .unwrap_or_default();
        let text = if !from_mem.trim().is_empty() {
            from_mem
        } else if let Some(ref p) = self.log_path {
            read_log_tail(p, max_chars)
        } else {
            String::new()
        };
        let trimmed = text.trim();
        if trimmed.len() <= max_chars {
            trimmed.to_string()
        } else {
            let start = trimmed
                .char_indices()
                .rev()
                .nth(max_chars)
                .map(|(i, _)| i)
                .unwrap_or(0);
            trimmed[start..].to_string()
        }
    }
}

fn spawn_stderr_collector(child: &mut Child, buf: Arc<StdMutex<VecDeque<String>>>) {
    if let Some(stderr) = child.stderr.take() {
        tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let trimmed = line.trim();
                if !trimmed.is_empty() {
                    if let Ok(mut g) = buf.lock() {
                        if g.len() >= MAX_STDERR_LINES {
                            g.pop_front();
                        }
                        g.push_back(trimmed.to_string());
                    }
                }
            }
        });
    }
}

fn read_log_tail(path: &Path, max_chars: usize) -> String {
    let Ok(bytes) = std::fs::read(path) else {
        return String::new();
    };
    let text = String::from_utf8_lossy(&bytes);
    let trimmed = text.trim();
    if trimmed.len() <= max_chars {
        trimmed.to_string()
    } else {
        let start = trimmed
            .char_indices()
            .rev()
            .nth(max_chars)
            .map(|(i, _)| i)
            .unwrap_or(0);
        trimmed[start..].to_string()
    }
}

fn log_ffmpeg_version_once(ffmpeg: &Path) {
    static LOGGED: std::sync::Once = std::sync::Once::new();
    LOGGED.call_once(|| {
        if let Ok(out) = std::process::Command::new(ffmpeg).arg("-version").output() {
            let line = String::from_utf8_lossy(&out.stdout)
                .lines()
                .next()
                .unwrap_or("unknown")
                .to_string();
            eprintln!("[ffmpeg] version: {line}");
        }
    });
}

fn open_stderr_stdio(log_path: &Path) -> Stdio {
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path)
        .map(Stdio::from)
        .unwrap_or_else(|_| Stdio::null())
}

pub enum RemuxOutput<'a> {
    #[allow(dead_code)]
    Disk(&'a Path),
    /// Base URL for HTTP `PUT` into the in-memory HLS ring buffer (no trailing slash).
    HttpPut(&'a str),
}

pub struct RemuxConfig<'a> {
    pub url: &'a str,
    pub headers: &'a HashMap<String, String>,
    pub output: RemuxOutput<'a>,
    pub seek_seconds: f64,
    pub video: &'a VideoStreamInfo,
    pub audio: Option<&'a AudioStreamInfo>,
    pub audio_fallback: &'a AudioFallbackMode,
    pub night_mode: bool,
    pub convert_dv_p7: bool,
    pub dovi_rpu_available: bool,
    pub audio_offset_ms: i32,
}

/// Selects up to 3 distinct-language `AVPlayer`-compatible (`AudioAction::Copy`) audio tracks,
/// always putting `preferred_idx` first so zero-reload HLS multi-audio switching works natively.
#[allow(dead_code)]
pub fn select_compatible_audio_tracks<'a>(
    audio_streams: &'a [AudioStreamInfo],
    preferred_idx: Option<usize>,
) -> Vec<&'a AudioStreamInfo> {
    let mut out: Vec<&'a AudioStreamInfo> = Vec::new();
    let mut seen_langs = std::collections::HashSet::new();

    if let Some(pref) = preferred_idx {
        if let Some(t) = audio_streams
            .iter()
            .find(|a| a.stream_index == pref && matches!(a.action, AudioAction::Copy))
        {
            let lang = t.language.as_deref().unwrap_or("und").to_ascii_lowercase();
            seen_langs.insert(lang);
            out.push(t);
        }
    }

    for t in audio_streams {
        if out.len() >= 3 {
            break;
        }
        if !matches!(t.action, AudioAction::Copy) {
            continue;
        }
        if out.iter().any(|x| x.stream_index == t.stream_index) {
            continue;
        }
        let lang = t.language.as_deref().unwrap_or("und").to_ascii_lowercase();
        if seen_langs.insert(lang) {
            out.push(t);
        }
    }
    out
}

/// Builds an HLS v7 master playlist declaring `EXT-X-MEDIA:TYPE=AUDIO` renditions
/// for compatible multi-audio tracks sharing the same `tfdt` origin.
#[allow(dead_code)]
pub fn build_multi_audio_hls_master_playlist(
    tracks: &[&AudioStreamInfo],
    video_bandwidth_bps: u64,
    codecs: &str,
    resolution: Option<(u32, u32)>,
) -> String {
    let mut out = String::from("#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-INDEPENDENT-SEGMENTS\n");
    for (i, t) in tracks.iter().enumerate() {
        let lang = t.language.as_deref().unwrap_or("und");
        let name = t.title.as_deref().unwrap_or(&t.display_name).replace('"', "'");
        let is_default = if i == 0 { "YES" } else { "NO" };
        out.push_str(&format!(
            "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio\",NAME=\"{name}\",LANGUAGE=\"{lang}\",DEFAULT={is_default},AUTOSELECT=YES,URI=\"audio_{i}/playlist.m3u8\"\n"
        ));
    }
    let res_attr = match resolution {
        Some((w, h)) if w > 0 && h > 0 => format!(",RESOLUTION={w}x{h}"),
        _ => String::new(),
    };
    out.push_str(&format!(
        "#EXT-X-STREAM-INF:BANDWIDTH={video_bandwidth_bps},CODECS=\"{codecs}\",AUDIO=\"audio\"{res_attr}\nvideo/playlist.m3u8\n"
    ));
    out
}

/// Builds the `-var_stream_map` argument mapping video (`v:0`) and up to 3 audio streams.
#[allow(dead_code)]
pub fn build_multi_audio_var_stream_map(track_count: usize) -> String {
    let mut parts = vec!["v:0,agroup:audio".to_string()];
    for i in 0..track_count {
        parts.push(format!("a:{i},agroup:audio,name:audio_{i}"));
    }
    parts.join(" ")
}

/// Shared fMP4 HLS muxer flags (kept for synthetic MKV A/V sync tests and offline workflows).
/// Never uses `temp_file`: segments are written directly, and live playback uses the
/// RAM-only HTTP `PUT` path in `build_hls_put_output_args`.
#[allow(dead_code)]
pub(crate) fn build_hls_output_args(playlist_path: &Path, segment_pattern: &Path) -> Vec<String> {
    vec![
        "-avoid_negative_ts".to_string(),
        "make_zero".to_string(),
        "-f".to_string(),
        "hls".to_string(),
        "-hls_segment_type".to_string(),
        "fmp4".to_string(),
        "-hls_segment_options".to_string(),
        "movflags=+frag_discont+skip_sidx".to_string(),
        "-hls_playlist_type".to_string(),
        "event".to_string(),
        "-hls_time".to_string(),
        "6".to_string(),
        "-hls_list_size".to_string(),
        "0".to_string(),
        "-hls_flags".to_string(),
        "independent_segments".to_string(),
        "-hls_fmp4_init_filename".to_string(),
        "init.mp4".to_string(),
        "-hls_segment_filename".to_string(),
        segment_pattern
            .to_str()
            .unwrap_or("seg_%05d.m4s")
            .to_string(),
        playlist_path
            .to_str()
            .unwrap_or("playlist.m3u8")
            .to_string(),
    ]
}

/// Adaptive segment duration planner (2s startup chunks -> 6s steady-state).
/// Note: Verified empirically on `ffmpeg 9.1` that `-hls_init_time` is ignored when
/// `-hls_list_size 0` is active (and setting a huge `-hls_list_size` forces every
/// segment to `hls_init_time`). Live fMP4 HLS therefore preserves `-hls_list_size 0`
/// + keyframe-aligned `-hls_time 6` to prevent boundary glitches and eviction.
#[allow(dead_code)]
pub(crate) fn adaptive_segment_duration_seconds(segment_index: u64) -> u64 {
    if segment_index < 3 {
        2
    } else {
        6
    }
}

/// Zero-SSD-wear fMP4 HLS muxer flags targeting our loopback HTTP `PUT` ring buffer.
/// Omits `temp_file` because HTTP `PUT` cannot rename `.tmp` files; `axum` commits
/// each segment atomically into RAM only after the full `PUT` body finishes.
pub(crate) fn build_hls_put_output_args(base_put_url: &str) -> Vec<String> {
    let base = base_put_url.trim_end_matches('/');
    vec![
        "-avoid_negative_ts".to_string(),
        "make_zero".to_string(),
        "-f".to_string(),
        "hls".to_string(),
        "-hls_segment_type".to_string(),
        "fmp4".to_string(),
        "-hls_segment_options".to_string(),
        "movflags=+frag_discont+skip_sidx".to_string(),
        "-hls_playlist_type".to_string(),
        "event".to_string(),
        "-hls_time".to_string(),
        "6".to_string(),
        "-hls_list_size".to_string(),
        "0".to_string(),
        "-hls_flags".to_string(),
        "independent_segments".to_string(),
        "-method".to_string(),
        "PUT".to_string(),
        "-http_persistent".to_string(),
        "0".to_string(),
        "-hls_fmp4_init_filename".to_string(),
        "init.mp4".to_string(),
        "-hls_segment_filename".to_string(),
        format!("{base}/seg_%05d.m4s"),
        format!("{base}/playlist.m3u8"),
    ]
}

/// Multi-audio fMP4 HLS muxer flags using `-var_stream_map` targeting our loopback
/// HTTP `PUT` ring buffer with per-rendition init and segment URLs.
#[allow(dead_code)]
pub(crate) fn build_hls_put_multi_audio_output_args(
    base_put_url: &str,
    var_stream_map: &str,
) -> Vec<String> {
    let base = base_put_url.trim_end_matches('/');
    vec![
        "-avoid_negative_ts".to_string(),
        "make_zero".to_string(),
        "-f".to_string(),
        "hls".to_string(),
        "-hls_segment_type".to_string(),
        "fmp4".to_string(),
        "-hls_segment_options".to_string(),
        "movflags=+frag_discont+skip_sidx".to_string(),
        "-hls_playlist_type".to_string(),
        "event".to_string(),
        "-hls_time".to_string(),
        "6".to_string(),
        "-hls_list_size".to_string(),
        "0".to_string(),
        "-hls_flags".to_string(),
        "independent_segments".to_string(),
        "-method".to_string(),
        "PUT".to_string(),
        "-http_persistent".to_string(),
        "0".to_string(),
        "-master_pl_name".to_string(),
        "master.m3u8".to_string(),
        "-var_stream_map".to_string(),
        var_stream_map.to_string(),
        "-hls_fmp4_init_filename".to_string(),
        "init_%v.mp4".to_string(),
        "-hls_segment_filename".to_string(),
        format!("{base}/seg_%v_%05d.m4s"),
        format!("{base}/stream_%v.m3u8"),
    ]
}

/// Read timeout for upstream HTTP inputs (30s for CDN/Debrid, 60s for sparse P2P).
pub(crate) const HTTP_RW_TIMEOUT_US: &str = "30000000";
pub(crate) const P2P_RW_TIMEOUT_US: &str = "60000000";
/// Bounded reconnect policy shared by all HTTP inputs: retry transient network
/// errors, EOF drops, and transient HTTP statuses with a 5s max delay so a true
/// dead stream still fails cleanly after a bounded number of attempts.
pub(crate) fn http_resilience_args(is_p2p: bool) -> Vec<String> {
    vec![
        "-reconnect".to_string(),
        "1".to_string(),
        "-reconnect_streamed".to_string(),
        "1".to_string(),
        "-reconnect_on_network_error".to_string(),
        "1".to_string(),
        "-reconnect_on_http_error".to_string(),
        "408,429,500,502,503,504".to_string(),
        "-reconnect_delay_max".to_string(),
        "5".to_string(),
        "-reconnect_max_retries".to_string(),
        "8".to_string(),
        "-reconnect_delay_total_max".to_string(),
        "60".to_string(),
        "-rw_timeout".to_string(),
        if is_p2p {
            P2P_RW_TIMEOUT_US.to_string()
        } else {
            HTTP_RW_TIMEOUT_US.to_string()
        },
    ]
}

/// Builds the input + seek + copy/audio arguments for a single-input or offset-audio remux.
/// Exposed as `pub(crate)` for unit testing exact CLI flag generation.
#[cfg(test)]
pub(crate) fn build_remux_input_and_codec_args(cfg: &RemuxConfig<'_>) -> Vec<String> {
    let ca_bundle = discover_ca_bundle();
    build_remux_input_and_codec_args_with_tls(cfg, ca_bundle.as_deref(), false)
}

pub(crate) fn build_remux_input_and_codec_args_with_tls(
    cfg: &RemuxConfig<'_>,
    ca_bundle: Option<&Path>,
    allow_insecure_tls: bool,
) -> Vec<String> {
    let mut args = Vec::new();
    let is_p2p = crate::debrid::is_torrserver_stream_url(cfg.url);
    args.extend(["-hide_banner", "-loglevel", "warning", "-nostdin"].map(String::from));
    if is_p2p {
        args.extend(["-probesize", "8M", "-analyzeduration", "4000000"].map(String::from));
    }

    let push_http_opts = |out: &mut Vec<String>| {
        if is_http_url(cfg.url) {
            if let Some(hdr_str) = format_ffmpeg_headers(cfg.headers) {
                out.push("-headers".to_string());
                out.push(hdr_str);
            }
            out.extend(build_tls_args(cfg.url, ca_bundle, allow_insecure_tls));
            out.extend(http_resilience_args(is_p2p));
        }
    };

    let offset_ms = cfg.audio_offset_ms.clamp(-500, 500);
    let seeking = cfg.seek_seconds > 0.05;

    // Input 0: video (and audio when offset_ms == 0).
    push_http_opts(&mut args);
    if seeking {
        args.push("-ss".to_string());
        args.push(format!("{:.3}", cfg.seek_seconds));
    }
    args.push("-i".to_string());
    args.push(cfg.url.to_string());

    // Optional Input 1: same source with -itsoffset applied strictly to the audio track.
    let use_offset_input = offset_ms != 0 && cfg.audio.is_some();
    if use_offset_input {
        push_http_opts(&mut args);
        if seeking {
            args.push("-ss".to_string());
            args.push(format!("{:.3}", cfg.seek_seconds));
        }
        args.push("-itsoffset".to_string());
        args.push(format!("{:.3}", offset_ms as f64 / 1000.0));
        args.push("-i".to_string());
        args.push(cfg.url.to_string());
    }

    // Keep video and audio anchored cleanly to the same keyframe PTS origin after seeking.
    if seeking {
        args.push("-copyts".to_string());
        args.push("-start_at_zero".to_string());
    }

    args.push("-map".to_string());
    args.push(format!("0:{}", cfg.video.stream_index));
    if let Some(audio) = cfg.audio {
        let input_idx = if use_offset_input { 1 } else { 0 };
        args.push("-map".to_string());
        args.push(format!("{input_idx}:{}", audio.stream_index));
    }
    args.extend(["-sn", "-dn"].map(String::from));

    match cfg.video.remux_strategy.mode {
        VideoRemuxMode::CopyDvDvh1 => {
            args.extend(["-c:v", "copy", "-tag:v", "dvh1", "-strict", "unofficial"].map(String::from));
        }
        VideoRemuxMode::CopyDvP7StripHdr10 | VideoRemuxMode::CopyDvP7ConvertP81 => {
            args.extend(["-c:v", "copy"].map(String::from));
            if cfg.dovi_rpu_available {
                args.extend(["-bsf:v", "dovi_rpu=strip=1"].map(String::from));
            }
            args.extend(["-tag:v", "hvc1"].map(String::from));
        }
        VideoRemuxMode::CopyHdr10Hvc1 | VideoRemuxMode::CopyHlgHvc1 => {
            args.extend(["-c:v", "copy", "-tag:v", "hvc1"].map(String::from));
        }
        VideoRemuxMode::CopyStandard => {
            args.extend(["-c:v", "copy"].map(String::from));
            if let Some(tag) = &cfg.video.remux_strategy.tag {
                args.push("-tag:v".to_string());
                args.push(tag.clone());
            }
        }
        VideoRemuxMode::TranscodeVideoToolbox => {
            let bitrate = if cfg.video.width >= 3800 || cfg.video.height >= 2000 {
                "18M"
            } else if cfg.video.width >= 1900 || cfg.video.height >= 1000 {
                "8M"
            } else {
                "4M"
            };
            args.extend(
                [
                    "-c:v",
                    "hevc_videotoolbox",
                    "-tag:v",
                    "hvc1",
                    "-b:v",
                    bitrate,
                ]
                .map(String::from),
            );
        }
    }

    args.extend(build_audio_args_vec(cfg.audio, cfg.audio_fallback, cfg.night_mode));
    args
}

#[cfg(test)]
pub fn spawn_remux(tools: &ToolPaths, cfg: RemuxConfig<'_>) -> Result<RemuxProcess, ApiError> {
    spawn_remux_with_tls(tools, cfg, false)
}

pub fn spawn_remux_with_tls(
    tools: &ToolPaths,
    cfg: RemuxConfig<'_>,
    allow_insecure_tls: bool,
) -> Result<RemuxProcess, ApiError> {
    let ffmpeg = tools.require_ffmpeg()?;
    let ca_bundle = discover_ca_bundle();
    let output_args = match cfg.output {
        RemuxOutput::Disk(dir) => {
            let playlist_path = dir.join("playlist.m3u8");
            let segment_pattern = dir.join("seg_%05d.m4s");
            build_hls_output_args(&playlist_path, &segment_pattern)
        }
        RemuxOutput::HttpPut(base_url) => build_hls_put_output_args(base_url),
    };

    let use_dovi_pipe = cfg.convert_dv_p7
        && matches!(
            cfg.video.remux_strategy.mode,
            VideoRemuxMode::CopyDvP7ConvertP81 | VideoRemuxMode::CopyDvP7StripHdr10
        )
        && tools.dovi_tool.is_some();

    if use_dovi_pipe {
        return spawn_dv_p7_convert_pipeline(
            ffmpeg,
            tools.dovi_tool.as_deref().unwrap(),
            &cfg,
            output_args,
            ca_bundle.as_deref(),
            allow_insecure_tls,
        );
    }

    let mut cmd = Command::new(ffmpeg);
    apply_tls_env(&mut cmd, ca_bundle.as_deref());
    cmd.args(build_remux_input_and_codec_args_with_tls(
        &cfg,
        ca_bundle.as_deref(),
        allow_insecure_tls,
    ));
    cmd.args(output_args);

    let summary = format_command_summary(ffmpeg, &cmd);
    let log_path = match cfg.output {
        RemuxOutput::Disk(dir) => Some(dir.join("ffmpeg.log")),
        RemuxOutput::HttpPut(_) => None,
    };
    log_ffmpeg_version_once(ffmpeg);
    eprintln!("[ffmpeg] spawned: {summary}");

    cmd.stdin(Stdio::null()).stdout(Stdio::null()).kill_on_drop(true);
    let stderr_lines = Arc::new(StdMutex::new(VecDeque::with_capacity(60)));
    if let Some(ref lp) = log_path {
        cmd.stderr(open_stderr_stdio(lp));
    } else {
        cmd.stderr(Stdio::piped());
    }

    let mut child = cmd.spawn().map_err(|err| {
        ApiError::internal("ffmpeg_spawn_failed", format!("Failed to spawn ffmpeg: {err}"))
    })?;
    if log_path.is_none() {
        spawn_stderr_collector(&mut child, stderr_lines.clone());
    }

    Ok(RemuxProcess {
        children: vec![child],
        log_path,
        stderr_lines,
        command_summary: summary,
    })
}

/// Optional live DV Profile 7 -> Profile 8.1 conversion pipeline when `dovi_tool` is installed:
/// ffmpeg (demux HEVC Annex B) | dovi_tool -m 2 convert --discard - -o - | ffmpeg (mux fMP4 HLS with audio).
fn spawn_dv_p7_convert_pipeline(
    ffmpeg: &Path,
    dovi_tool: &Path,
    cfg: &RemuxConfig<'_>,
    output_args: Vec<String>,
    ca_bundle: Option<&Path>,
    allow_insecure_tls: bool,
) -> Result<RemuxProcess, ApiError> {
    use std::os::unix::io::{FromRawFd, IntoRawFd};

    // Create OS pipes for video flow: demux -> dovi_tool -> mux.
    let (demux_out, dovi_in) = make_pipe()?;
    let (dovi_out, mux_in) = make_pipe()?;

    let log_path = match cfg.output {
        RemuxOutput::Disk(dir) => Some(dir.join("ffmpeg.log")),
        RemuxOutput::HttpPut(_) => None,
    };
    let stderr_lines = Arc::new(StdMutex::new(VecDeque::with_capacity(60)));
    let stderr_for = || match &log_path {
        Some(lp) => open_stderr_stdio(lp),
        None => Stdio::piped(),
    };

    let is_p2p = crate::debrid::is_torrserver_stream_url(cfg.url);

    // Stage 1: demux raw HEVC Annex B from upstream MKV.
    let mut demux = Command::new(ffmpeg);
    apply_tls_env(&mut demux, ca_bundle);
    demux.args(["-hide_banner", "-loglevel", "warning", "-nostdin"]);
    if is_http_url(cfg.url) {
        if let Some(hdr_str) = format_ffmpeg_headers(cfg.headers) {
            demux.args(["-headers", &hdr_str]);
        }
        demux.args(build_tls_args(cfg.url, ca_bundle, allow_insecure_tls));
        demux.args(http_resilience_args(is_p2p));
    }
    if cfg.seek_seconds > 0.05 {
        demux.args(["-ss", &format!("{:.3}", cfg.seek_seconds)]);
    }
    demux.args([
        "-i",
        cfg.url,
        "-map",
        &format!("0:{}", cfg.video.stream_index),
        "-c:v",
        "copy",
        "-bsf:v",
        "hevc_mp4toannexb",
        "-f",
        "hevc",
        "pipe:1",
    ]);

    demux.stdin(Stdio::null())
        .stdout(unsafe { Stdio::from_raw_fd(demux_out.into_raw_fd()) })
        .stderr(stderr_for())
        .kill_on_drop(true);

    // Stage 2: convert DV P7 RPU to P8.1 on the fly (mode 2, discarding EL).
    let mut dovi = Command::new(dovi_tool);
    dovi.args(["-m", "2", "convert", "--discard", "-", "-o", "-"]);
    dovi.stdin(unsafe { Stdio::from_raw_fd(dovi_in.into_raw_fd()) })
        .stdout(unsafe { Stdio::from_raw_fd(dovi_out.into_raw_fd()) })
        .stderr(stderr_for())
        .kill_on_drop(true);

    // Stage 3: mux converted P8.1 HEVC (dvh1) + audio stream into fMP4 HLS.
    let mut mux = Command::new(ffmpeg);
    apply_tls_env(&mut mux, ca_bundle);
    mux.args(["-hide_banner", "-loglevel", "warning", "-nostdin", "-fflags", "+genpts"]);
    if let Some(fps) = &cfg.video.frame_rate {
        mux.args(["-r", fps]);
    }
    mux.args(["-f", "hevc", "-i", "pipe:0"]);

    if cfg.audio.is_some() {
        if is_http_url(cfg.url) {
            if let Some(hdr_str) = format_ffmpeg_headers(cfg.headers) {
                mux.args(["-headers", &hdr_str]);
            }
            mux.args(build_tls_args(cfg.url, ca_bundle, allow_insecure_tls));
            mux.args(http_resilience_args(is_p2p));
        }
        if cfg.seek_seconds > 0.05 {
            mux.args(["-ss", &format!("{:.3}", cfg.seek_seconds)]);
        }
        mux.args(["-i", cfg.url]);
    }

    mux.args(["-map", "0:v:0"]);
    if let Some(audio) = cfg.audio {
        mux.args(["-map", &format!("1:{}", audio.stream_index)]);
    }
    mux.args([
        "-sn",
        "-dn",
        "-c:v",
        "copy",
        "-tag:v",
        "dvh1",
        "-strict",
        "unofficial",
    ]);
    apply_audio_args(&mut mux, cfg.audio, cfg.audio_fallback, cfg.night_mode);
    mux.args(output_args);
    mux.stdin(unsafe { Stdio::from_raw_fd(mux_in.into_raw_fd()) })
        .stdout(Stdio::null())
        .stderr(stderr_for())
        .kill_on_drop(true);

    let mut demux_child = demux.spawn().map_err(|err| {
        ApiError::internal("ffmpeg_spawn_failed", format!("Failed to spawn demux ffmpeg: {err}"))
    })?;
    let mut dovi_child = dovi.spawn().map_err(|err| {
        ApiError::internal("dovi_tool_spawn_failed", format!("Failed to spawn dovi_tool: {err}"))
    })?;
    let mut mux_child = mux.spawn().map_err(|err| {
        ApiError::internal("ffmpeg_spawn_failed", format!("Failed to spawn mux ffmpeg: {err}"))
    })?;
    if log_path.is_none() {
        spawn_stderr_collector(&mut demux_child, stderr_lines.clone());
        spawn_stderr_collector(&mut dovi_child, stderr_lines.clone());
        spawn_stderr_collector(&mut mux_child, stderr_lines.clone());
    }

    Ok(RemuxProcess {
        children: vec![demux_child, dovi_child, mux_child],
        log_path,
        stderr_lines,
        command_summary: "ffmpeg(hevc demux) | dovi_tool -m 2 convert --discard | ffmpeg(dvh1 fMP4 HLS)".to_string(),
    })
}

const AUDIO_SYNC_RESAMPLE_FILTER: &str = "aresample=async=1:first_pts=0";
const NIGHT_MODE_DRC_FILTER: &str =
    "aresample=async=1:first_pts=0,acompressor=threshold=-21dB:ratio=3:attack=15:release=250:makeup=2,loudnorm=I=-16:TP=-1.5:LRA=11";

fn build_audio_args_vec(
    audio: Option<&AudioStreamInfo>,
    fallback: &AudioFallbackMode,
    night_mode: bool,
) -> Vec<String> {
    let Some(track) = audio else {
        return vec!["-an".to_string()];
    };

    let mut out = Vec::new();
    // Night Mode / Dialogue Boost applies gentle DRC + async PTS lock on audio ONLY.
    // Video stays `-c:v copy` (HDR10 / Dolby Vision completely untouched).
    if night_mode {
        out.push("-af".to_string());
        out.push(NIGHT_MODE_DRC_FILTER.to_string());
        match fallback {
            AudioFallbackMode::Eac3 => {
                out.extend(["-c:a", "eac3", "-b:a", "640k"].map(String::from));
                if track.channels > 6 {
                    out.extend(["-ac", "6"].map(String::from));
                }
            }
            AudioFallbackMode::Alac => {
                out.extend(["-c:a", "alac"].map(String::from));
            }
        }
        return out;
    }

    match track.action {
        AudioAction::Copy => {
            // Preserves E-AC-3 (DD+) and E-AC-3 JOC Dolby Atmos bitstreams verbatim.
            // NEVER apply `-af` on the `-c:a copy` passthrough path.
            out.extend(["-c:a", "copy"].map(String::from));
        }
        AudioAction::TranscodeEac3 => {
            out.extend(["-af", AUDIO_SYNC_RESAMPLE_FILTER].map(String::from));
            match fallback {
                AudioFallbackMode::Eac3 => {
                    out.extend(["-c:a", "eac3", "-b:a", "768k"].map(String::from));
                    // FFmpeg's E-AC-3 encoder supports up to 5.1 (6 channels).
                    if track.channels > 6 {
                        out.extend(["-ac", "6"].map(String::from));
                    }
                }
                AudioFallbackMode::Alac => {
                    // Lossless ALAC preserves multichannel PCM cleanly inside fMP4 HLS on Apple platforms.
                    out.extend(["-c:a", "alac"].map(String::from));
                }
            }
        }
        AudioAction::TranscodeAac => {
            out.extend(["-af", AUDIO_SYNC_RESAMPLE_FILTER, "-c:a", "aac", "-b:a", "384k"].map(String::from));
            if track.channels > 6 {
                out.extend(["-ac", "6"].map(String::from));
            }
        }
    }
    out
}

fn apply_audio_args(
    cmd: &mut Command,
    audio: Option<&AudioStreamInfo>,
    fallback: &AudioFallbackMode,
    night_mode: bool,
) {
    cmd.args(build_audio_args_vec(audio, fallback, night_mode));
}

/// Builds the subtitle extraction output arguments with an explicit muxer format and
/// a temp file name that keeps the real extension (`sub_5.part.vtt`), so ffmpeg can
/// always infer the muxer and the atomic rename targets `sub_5.vtt`.
pub(crate) fn subtitle_extract_output_args(stream_index: usize, output_path: &Path) -> (PathBuf, Vec<String>) {
    let ext = output_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("vtt")
        .to_ascii_lowercase();
    let (codec, muxer) = match ext.as_str() {
        "srt" => ("srt", "srt"),
        "ass" => ("ass", "ass"),
        _ => ("webvtt", "webvtt"),
    };
    let temp_ext = match ext.as_str() {
        "srt" | "ass" | "vtt" => ext.as_str(),
        _ => "vtt",
    };
    let stem = output_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("sub");
    let tmp_path = output_path.with_file_name(format!("{stem}.part.{temp_ext}"));
    let args = vec![
        "-map".to_string(),
        format!("0:{stream_index}"),
        "-c:s".to_string(),
        codec.to_string(),
        "-f".to_string(),
        muxer.to_string(),
        tmp_path.to_string_lossy().into_owned(),
    ];
    (tmp_path, args)
}

pub async fn extract_subtitle_vtt(
    tools: &ToolPaths,
    url: &str,
    headers: &HashMap<String, String>,
    stream_index: usize,
    output_path: &Path,
) -> Result<(), ApiError> {
    let ffmpeg = tools.require_ffmpeg()?;
    let (tmp_path, output_args) = subtitle_extract_output_args(stream_index, output_path);

    let mut cmd = Command::new(ffmpeg);
    let ca_bundle = discover_ca_bundle();
    apply_tls_env(&mut cmd, ca_bundle.as_deref());
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"]);
    if is_http_url(url) {
        if let Some(hdr_str) = format_ffmpeg_headers(headers) {
            cmd.args(["-headers", &hdr_str]);
        }
        cmd.args(build_tls_args(url, ca_bundle.as_deref(), false));
        let is_p2p = crate::debrid::is_torrserver_stream_url(url);
        cmd.args(http_resilience_args(is_p2p));
    }
    cmd.args(["-i", url])
        .args(output_args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let output = cmd.output().await.map_err(|err| {
        eprintln!("[subtitles] Warning: failed to spawn ffmpeg for track {stream_index}: {err}");
        ApiError::internal("subtitle_extract_failed", "Subtitle extraction is unavailable.")
    })?;

    if !output.status.success() {
        let _ = tokio::fs::remove_file(&tmp_path).await;
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        eprintln!(
            "[subtitles] Warning: failed to extract subtitle track {stream_index} to {}: {stderr}",
            output_path.display()
        );
        return Err(ApiError::unprocessable(
            "subtitle_extract_failed",
            format!("Subtitle track {stream_index} could not be extracted."),
        ));
    }

    tokio::fs::rename(&tmp_path, output_path).await.map_err(|err| {
        eprintln!(
            "[subtitles] Warning: could not finalize subtitle track {stream_index}: {err}"
        );
        ApiError::internal("subtitle_io_failed", "Could not finalize subtitle file.")
    })?;

    Ok(())
}

fn format_command_summary(bin: &Path, cmd: &Command) -> String {
    let std_cmd = cmd.as_std();
    let mut redact_next = false;
    let args: Vec<String> = std_cmd
        .get_args()
        .map(|a| {
            let s = a.to_string_lossy().to_string();
            if redact_next {
                redact_next = false;
                return redact_ffmpeg_headers(&s);
            }
            if s == "-headers" {
                redact_next = true;
            }
            s
        })
        .collect();
    format!(
        "{} {}",
        bin.display(),
        sanitize_presigned_urls(&args.join(" "))
    )
}

pub fn redact_ffmpeg_headers(raw: &str) -> String {
    raw.split("\r\n")
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            if let Some((k, _)) = line.split_once(':') {
                let kl = k.trim().to_ascii_lowercase();
                if kl.contains("cookie") || kl.contains("auth") || kl.contains("token") || kl.contains("key") {
                    format!("{}: [REDACTED]", k.trim())
                } else {
                    line.to_string()
                }
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\\r\\n")
}

#[cfg(unix)]
fn make_pipe() -> Result<(std::os::unix::io::OwnedFd, std::os::unix::io::OwnedFd), ApiError> {
    use std::os::unix::io::{FromRawFd, OwnedFd};
    extern "C" {
        fn pipe(fds: *mut i32) -> i32;
    }
    let mut fds = [0i32; 2];
    let rc = unsafe { pipe(fds.as_mut_ptr()) };
    if rc != 0 {
        return Err(ApiError::internal(
            "pipe_failed",
            format!("OS pipe() failed: {}", std::io::Error::last_os_error()),
        ));
    }
    let read_end = unsafe { OwnedFd::from_raw_fd(fds[0]) };
    let write_end = unsafe { OwnedFd::from_raw_fd(fds[1]) };
    Ok((write_end, read_end))
}
