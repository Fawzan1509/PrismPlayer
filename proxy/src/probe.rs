use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tokio::process::Command;
use tokio::sync::RwLock;
use url::Url;

use crate::error::ApiError;
use crate::ffmpeg::{format_ffmpeg_headers, ToolPaths};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackMode {
    Direct,
    Remux,
    Transcode,
}

impl PlaybackMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            PlaybackMode::Direct => "direct",
            PlaybackMode::Remux => "remux",
            PlaybackMode::Transcode => "transcode",
        }
    }
}

/// Classifies a probed stream into `direct` (skip ffmpeg), `remux` (-c:v copy fMP4 HLS),
/// or `transcode` (Apple Silicon VideoToolbox hardware encode).
pub fn classify_playback_mode(
    url: &str,
    format_name: Option<&str>,
    video: &VideoStreamInfo,
    audio: Option<&AudioStreamInfo>,
    night_mode: bool,
    audio_offset_ms: i32,
) -> PlaybackMode {
    // 1. Incompatible video codecs always fall back to hardware VideoToolbox transcode.
    if !matches!(video.codec.as_str(), "hevc" | "h264" | "av1") {
        return PlaybackMode::Transcode;
    }

    // 2. Active audio processing, sync offset, or DV P7 stripping requires ffmpeg.
    if night_mode || audio_offset_ms != 0 {
        return PlaybackMode::Remux;
    }
    if video.dolby_vision.as_ref().is_some_and(|dv| dv.profile == 7) {
        return PlaybackMode::Remux;
    }

    // 3. Direct-play bypass only for Apple-native containers + codecs.
    let url_path = url
        .split('?')
        .next()
        .unwrap_or(url)
        .to_ascii_lowercase();
    let container_ok_by_ext = url_path.ends_with(".m3u8")
        || url_path.ends_with(".mp4")
        || url_path.ends_with(".mov");
    let fmt_lc = format_name.unwrap_or("").to_ascii_lowercase();
    let container_ok_by_fmt = !fmt_lc.contains("matroska")
        && !fmt_lc.contains("webm")
        && (fmt_lc.contains("hls")
            || fmt_lc.contains("applehttp")
            || fmt_lc.contains("mov")
            || fmt_lc.contains("mp4"));
    let video_direct_ok = matches!(video.codec.as_str(), "hevc" | "h264");
    let audio_direct_ok = audio
        .map(|a| matches!(a.codec.as_str(), "aac" | "eac3" | "ac3"))
        .unwrap_or(true);

    if (container_ok_by_ext || container_ok_by_fmt) && video_direct_ok && audio_direct_ok {
        return PlaybackMode::Direct;
    }

    PlaybackMode::Remux
}

/// Canonical cache key for `ffprobe` metadata:
/// - TorrServer P2P URLs key strictly by `p2p:<infoHash>:<index>`
/// - HTTP/HTTPS URLs strip ephemeral auth/signature query params
pub fn canonical_probe_key(raw_url: &str) -> String {
    let trimmed = raw_url.trim();
    if crate::debrid::is_torrserver_stream_url(trimmed) {
        if let Ok(parsed) = Url::parse(trimmed) {
            let link_param = parsed
                .query_pairs()
                .find(|(k, _)| k.eq_ignore_ascii_case("link"))
                .map(|(_, v)| v.to_string())
                .unwrap_or_else(|| trimmed.to_string());
            if let Some(hash) = crate::debrid::extract_info_hash_from_magnet(&link_param) {
                let idx = parsed
                    .query_pairs()
                    .find(|(k, _)| k.eq_ignore_ascii_case("index"))
                    .map(|(_, v)| v.to_string())
                    .unwrap_or_else(|| "1".to_string());
                return format!("p2p:{hash}:{idx}");
            }
        }
    }

    if let Ok(mut parsed) = Url::parse(trimmed) {
        let kept: Vec<(String, String)> = parsed
            .query_pairs()
            .filter(|(k, _)| !is_ephemeral_query_param(k))
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        if kept.is_empty() {
            parsed.set_query(None);
        } else {
            let mut pairs = parsed.query_pairs_mut();
            pairs.clear();
            for (k, v) in kept {
                pairs.append_pair(&k, &v);
            }
        }
        return parsed.to_string();
    }

    trimmed.to_string()
}

fn is_ephemeral_query_param(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    matches!(
        k.as_str(),
        "token"
            | "access_token"
            | "sig"
            | "signature"
            | "expires"
            | "expire"
            | "exp"
            | "policy"
            | "key-pair-id"
            | "hdnea"
            | "hdnts"
            | "auth"
            | "apikey"
            | "api_key"
            | "pass"
            | "t"
            | "st"
            | "e"
    ) || k.starts_with("x-amz-")
        || k.starts_with("x-goog-")
}

const PROBE_CACHE_MAX_ENTRIES: usize = 200;
const PROBE_CACHE_TTL_SECS: u64 = 7 * 24 * 60 * 60; // 7 days

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ProbeCacheEntry {
    key: String,
    stored_at_unix: u64,
    report: ProbeReport,
}

#[derive(Clone)]
pub struct ProbeCache {
    path: PathBuf,
    max_entries: usize,
    ttl_secs: u64,
    entries: Arc<RwLock<VecDeque<ProbeCacheEntry>>>,
}

impl ProbeCache {
    pub fn load_default() -> Self {
        let path = resolve_probe_cache_path();
        Self::load_from_path(path, PROBE_CACHE_MAX_ENTRIES, PROBE_CACHE_TTL_SECS)
    }

    pub fn load_from_path(path: PathBuf, max_entries: usize, ttl_secs: u64) -> Self {
        let mut loaded: VecDeque<ProbeCacheEntry> = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let now = now_unix();
        loaded.retain(|e| now.saturating_sub(e.stored_at_unix) < ttl_secs);
        while loaded.len() > max_entries {
            loaded.pop_front();
        }
        Self {
            path,
            max_entries: max_entries.max(1),
            ttl_secs,
            entries: Arc::new(RwLock::new(loaded)),
        }
    }

    pub async fn get(&self, raw_url: &str) -> Option<ProbeReport> {
        let key = canonical_probe_key(raw_url);
        let now = now_unix();
        let mut guard = self.entries.write().await;
        let pos = guard.iter().position(|e| e.key == key)?;
        let entry = guard.remove(pos)?;
        if now.saturating_sub(entry.stored_at_unix) >= self.ttl_secs {
            return None;
        }
        let mut report = entry.report.clone();
        // Always reflect the freshest playable URL for this session (e.g. rotated auth token).
        report.url = raw_url.trim().to_string();
        guard.push_back(entry);
        Some(report)
    }

    pub async fn put(&self, raw_url: &str, report: &ProbeReport) {
        let key = canonical_probe_key(raw_url);
        let entry = ProbeCacheEntry {
            key: key.clone(),
            stored_at_unix: now_unix(),
            report: report.clone(),
        };
        let snapshot = {
            let mut guard = self.entries.write().await;
            guard.retain(|e| e.key != key);
            guard.push_back(entry);
            while guard.len() > self.max_entries {
                guard.pop_front();
            }
            guard.clone()
        };
        let path = self.path.clone();
        if let Ok(bytes) = serde_json::to_vec(&snapshot) {
            tokio::spawn(async move {
                if let Some(parent) = path.parent() {
                    let _ = tokio::fs::create_dir_all(parent).await;
                }
                let tmp = path.with_extension("json.tmp");
                if tokio::fs::write(&tmp, &bytes).await.is_ok() {
                    let _ = tokio::fs::rename(&tmp, &path).await;
                }
            });
        }
    }

    pub async fn invalidate(&self, raw_url: &str) {
        let key = canonical_probe_key(raw_url);
        let mut guard = self.entries.write().await;
        guard.retain(|e| e.key != key);
    }

    #[cfg(test)]
    pub async fn len(&self) -> usize {
        self.entries.read().await.len()
    }
}

fn resolve_probe_cache_path() -> PathBuf {
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("MkvPlayer")
            .join("probe_cache.json");
    }
    std::env::temp_dir().join("prismplayer-probe-cache.json")
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChapterInfo {
    pub id: i64,
    pub title: String,
    pub start_seconds: f64,
    pub end_seconds: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProbeReport {
    pub url: String,
    pub format_name: Option<String>,
    pub duration_seconds: Option<f64>,
    pub size_bytes: Option<u64>,
    pub bit_rate: Option<u64>,
    pub video: Option<VideoStreamInfo>,
    pub audio_streams: Vec<AudioStreamInfo>,
    pub subtitle_streams: Vec<SubtitleStreamInfo>,
    #[serde(default)]
    pub chapters: Vec<ChapterInfo>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoStreamInfo {
    pub stream_index: usize,
    pub codec: String,
    pub profile: Option<String>,
    pub codec_tag: Option<String>,
    pub width: u32,
    pub height: u32,
    pub pix_fmt: Option<String>,
    pub frame_rate: Option<String>,
    pub color_space: Option<String>,
    pub color_transfer: Option<String>,
    pub color_primaries: Option<String>,
    pub dynamic_range: DynamicRange,
    pub dolby_vision: Option<DolbyVisionInfo>,
    pub remux_strategy: VideoRemuxStrategy,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DynamicRange {
    DolbyVision,
    Hdr10,
    Hlg,
    Sdr,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DolbyVisionInfo {
    pub profile: u32,
    pub level: Option<u32>,
    pub bl_compat_id: u32,
    pub rpu_present: bool,
    pub el_present: bool,
    pub bl_present: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoRemuxStrategy {
    pub mode: VideoRemuxMode,
    pub tag: Option<String>,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum VideoRemuxMode {
    CopyDvDvh1,
    CopyDvP7ConvertP81,
    CopyDvP7StripHdr10,
    CopyHdr10Hvc1,
    CopyHlgHvc1,
    CopyStandard,
    TranscodeVideoToolbox,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioStreamInfo {
    pub stream_index: usize,
    pub audio_order: usize,
    pub codec: String,
    pub profile: Option<String>,
    pub channels: u32,
    pub channel_layout: Option<String>,
    pub sample_rate: Option<u32>,
    pub bit_rate: Option<u64>,
    pub language: Option<String>,
    pub title: Option<String>,
    pub is_default: bool,
    pub is_atmos: bool,
    pub action: AudioAction,
    pub display_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AudioAction {
    Copy,
    TranscodeEac3,
    TranscodeAac,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubtitleStreamInfo {
    pub stream_index: usize,
    pub codec: String,
    pub language: Option<String>,
    pub title: Option<String>,
    pub is_default: bool,
    pub is_forced: bool,
    pub is_text_based: bool,
    pub display_name: String,
}

// Raw ffprobe JSON schema (only fields we read).
#[derive(Debug, Deserialize)]
struct FfprobeOutput {
    format: Option<FfprobeFormat>,
    #[serde(default)]
    streams: Vec<FfprobeStream>,
    #[serde(default)]
    chapters: Vec<FfprobeChapter>,
}

#[derive(Debug, Deserialize)]
struct FfprobeChapter {
    #[serde(default)]
    id: i64,
    start_time: Option<String>,
    end_time: Option<String>,
    tags: Option<HashMap<String, String>>,
}

#[derive(Debug, Deserialize)]
struct FfprobeFormat {
    format_name: Option<String>,
    duration: Option<String>,
    size: Option<String>,
    bit_rate: Option<String>,
}

#[derive(Debug, Deserialize)]
struct FfprobeStream {
    index: usize,
    codec_type: Option<String>,
    codec_name: Option<String>,
    profile: Option<String>,
    codec_tag_string: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    pix_fmt: Option<String>,
    avg_frame_rate: Option<String>,
    r_frame_rate: Option<String>,
    color_space: Option<String>,
    color_transfer: Option<String>,
    color_primaries: Option<String>,
    channels: Option<u32>,
    channel_layout: Option<String>,
    sample_rate: Option<String>,
    bit_rate: Option<String>,
    disposition: Option<FfprobeDisposition>,
    tags: Option<std::collections::HashMap<String, String>>,
    #[serde(default)]
    side_data_list: Vec<FfprobeSideData>,
}

#[derive(Debug, Deserialize, Default)]
struct FfprobeDisposition {
    #[serde(default)]
    default: i32,
    #[serde(default)]
    forced: i32,
    #[serde(default)]
    attached_pic: i32,
}

#[derive(Debug, Deserialize)]
struct FfprobeSideData {
    side_data_type: Option<String>,
    dv_profile: Option<u32>,
    dv_level: Option<u32>,
    dv_bl_signal_compatibility_id: Option<u32>,
    rpu_present_flag: Option<u32>,
    el_present_flag: Option<u32>,
    bl_present_flag: Option<u32>,
}

pub fn validate_stream_url(raw: &str) -> Result<String, ApiError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ApiError::bad_request("empty_url", "Stream URL is required."));
    }
    let lower = trimmed.to_ascii_lowercase();
    let allowed = lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("file://")
        || trimmed.starts_with('/');
    if !allowed {
        return Err(ApiError::bad_request(
            "invalid_url_scheme",
            "Only http://, https://, file://, or local file paths are supported.",
        ));
    }
    Ok(trimmed.to_string())
}

pub const NO_VIDEO_STREAM_MESSAGE: &str =
    "Source returned no video stream yet — try another stream.";

fn is_cover_art_codec(codec: &str) -> bool {
    matches!(codec, "mjpeg" | "png" | "bmp" | "webp" | "gif" | "tiff")
}

#[allow(dead_code)]
pub async fn probe_url(
    tools: &ToolPaths,
    raw_url: &str,
    headers: &HashMap<String, String>,
) -> Result<ProbeReport, ApiError> {
    probe_url_with_tls(tools, raw_url, headers, false).await
}

pub async fn probe_url_with_tls(
    tools: &ToolPaths,
    raw_url: &str,
    headers: &HashMap<String, String>,
    allow_insecure_tls: bool,
) -> Result<ProbeReport, ApiError> {
    let url = validate_stream_url(raw_url)?;
    let ffprobe = tools.ffprobe.as_ref().ok_or_else(|| {
        ApiError::service_unavailable(
            "missing_ffprobe",
            "ffprobe was not found on PATH or /opt/homebrew/bin. Install it with: brew install ffmpeg",
        )
    })?;

    let is_p2p = crate::debrid::is_torrserver_stream_url(&url);
    // Retry transient/non-video responses (HTML error pages, 0-byte reads, slow P2P
    // initial probes) with deeper analysis before failing with an actionable message.
    let attempts: [(&str, &str, u64); 3] = if is_p2p {
        [
            ("4000000", "8000000", 0),
            ("10000000", "16000000", 1200),
            ("20000000", "32000000", 2500),
        ]
    } else {
        [
            ("10000000", "16000000", 0),
            ("20000000", "32000000", 400),
            ("30000000", "48000000", 900),
        ]
    };

    let mut last_error: Option<ApiError> = None;
    for (index, (analyzeduration, probesize, delay_ms)) in attempts.iter().enumerate() {
        if *delay_ms > 0 {
            tokio::time::sleep(Duration::from_millis(*delay_ms)).await;
        }
        match run_ffprobe_once(
            ffprobe,
            &url,
            headers,
            analyzeduration,
            probesize,
            allow_insecure_tls,
        )
        .await
        {
            Ok(parsed) => {
                let has_video = parsed.streams.iter().any(|s| {
                    s.codec_type.as_deref() == Some("video")
                        && !s.disposition.as_ref().is_some_and(|d| d.attached_pic == 1)
                        && !is_cover_art_codec(s.codec_name.as_deref().unwrap_or(""))
                });
                let has_audio = parsed
                    .streams
                    .iter()
                    .any(|s| s.codec_type.as_deref() == Some("audio"));
                // Fast P2P probe can return video before the audio track is demuxed; retry deeper.
                if is_p2p && index == 0 && has_video && !has_audio {
                    last_error = Some(ApiError::unprocessable(
                        "no_video_stream",
                        NO_VIDEO_STREAM_MESSAGE,
                    ));
                    continue;
                }
                match build_report(
                    url.clone(),
                    parsed,
                    tools.dovi_tool.is_some(),
                    tools.dovi_rpu_available,
                ) {
                    Ok(report) => return Ok(report),
                    Err(err) => last_error = Some(err),
                }
            }
            Err(err) => {
                if matches!(
                    err.code,
                    "missing_ffprobe" | "ffprobe_spawn_failed" | "tls_verify_failed"
                ) {
                    return Err(err);
                }
                last_error = Some(err);
            }
        }
    }

    let err = last_error.unwrap_or_else(|| {
        ApiError::unprocessable("no_video_stream", NO_VIDEO_STREAM_MESSAGE)
    });
    eprintln!(
        "[probe] Exhausted probe retries for source ({code}): {message}",
        code = err.code,
        message = err.message
    );
    match err.code {
        "no_video_stream" | "probe_timeout" | "ffprobe_parse_failed" | "upstream_unreachable" => {
            Err(ApiError::unprocessable(
                "no_video_stream",
                NO_VIDEO_STREAM_MESSAGE,
            ))
        }
        _ => Err(err),
    }
}

async fn run_ffprobe_once(
    ffprobe: &std::path::Path,
    url: &str,
    headers: &HashMap<String, String>,
    analyzeduration: &str,
    probesize: &str,
    allow_insecure_tls: bool,
) -> Result<FfprobeOutput, ApiError> {
    let ca_bundle = crate::ffmpeg::discover_ca_bundle();
    let mut cmd = Command::new(ffprobe);
    crate::ffmpeg::apply_tls_env(&mut cmd, ca_bundle.as_deref());
    cmd.args([
        "-v",
        "error",
        "-print_format",
        "json",
        "-show_format",
        "-show_streams",
        "-show_chapters",
        "-analyzeduration",
        analyzeduration,
        "-probesize",
        probesize,
    ]);
    if is_http_url(url) {
        if let Some(hdr_str) = format_ffmpeg_headers(headers) {
            cmd.args(["-headers", &hdr_str]);
        }
        cmd.args(crate::ffmpeg::build_tls_args(
            url,
            ca_bundle.as_deref(),
            allow_insecure_tls,
        ));
        let rw_timeout = if crate::debrid::is_torrserver_stream_url(url) {
            "45000000"
        } else {
            "15000000"
        };
        cmd.args([
            "-reconnect",
            "1",
            "-reconnect_streamed",
            "1",
            "-reconnect_delay_max",
            "3",
            "-rw_timeout",
            rw_timeout,
        ]);
    }
    cmd.args(["-i", url])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let probe_timeout = if crate::debrid::is_torrserver_stream_url(url) {
        Duration::from_secs(45)
    } else {
        Duration::from_secs(25)
    };
    let output = tokio::time::timeout(probe_timeout, cmd.output())
        .await
        .map_err(|_| {
            ApiError::bad_gateway(
                "probe_timeout",
                format!(
                    "Timed out after {}s while probing the upstream stream URL.",
                    probe_timeout.as_secs()
                ),
            )
        })?
        .map_err(|err| {
            ApiError::internal(
                "ffprobe_spawn_failed",
                format!("Failed to launch ffprobe: {err}"),
            )
        })?;

    if !output.status.success() {
        let raw_stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stderr = crate::ffmpeg::sanitize_presigned_urls(&raw_stderr);
        if crate::ffmpeg::is_tls_verify_error(&raw_stderr) {
            let ca_desc = ca_bundle
                .as_deref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "none".to_string());
            eprintln!(
                "[probe] TLS verify failed (code=tls_verify_failed, ca_bundle={ca_desc}, allow_insecure={allow_insecure_tls}): {stderr}"
            );
            return Err(ApiError::bad_gateway(
                "tls_verify_failed",
                format!(
                    "TLS certificate verification failed (CA bundle: {ca_desc}): {stderr}"
                ),
            ));
        }
        let detail = if stderr.is_empty() {
            format!("ffprobe exited with status {}", output.status)
        } else {
            stderr
        };
        return Err(ApiError::bad_gateway(
            "upstream_unreachable",
            format!("Unable to open or probe stream: {detail}"),
        ));
    }

    serde_json::from_slice(&output.stdout).map_err(|err| {
        ApiError::internal(
            "ffprobe_parse_failed",
            format!("Could not parse ffprobe JSON output: {err}"),
        )
    })
}

fn build_report(
    url: String,
    parsed: FfprobeOutput,
    has_dovi_tool: bool,
    has_dovi_rpu: bool,
) -> Result<ProbeReport, ApiError> {
    let mut warnings = Vec::new();
    let mut video: Option<VideoStreamInfo> = None;
    let mut audio_streams = Vec::new();
    let mut subtitle_streams = Vec::new();

    for s in parsed.streams {
        let codec_type = s.codec_type.as_deref().unwrap_or("");
        match codec_type {
            "video" if video.is_none() => {
                // Skip attached album art / cover images.
                let codec = s.codec_name.clone().unwrap_or_else(|| "unknown".to_string());
                if s.disposition.as_ref().is_some_and(|d| d.attached_pic == 1)
                    || is_cover_art_codec(&codec)
                {
                    continue;
                }
                let dv = extract_dolby_vision(&s);
                let dynamic_range = detect_dynamic_range(&s, dv.as_ref());
                let strategy = choose_video_strategy(&codec, &dynamic_range, dv.as_ref(), has_dovi_tool, has_dovi_rpu);

                if matches!(strategy.mode, VideoRemuxMode::CopyDvP7StripHdr10) {
                    if has_dovi_rpu {
                        warnings.push(
                            "Dolby Vision Profile 7 detected: AVPlayer does not decode P7. Stripping cleanly to HDR10 base layer (hvc1) via dovi_rpu=strip=1."
                                .to_string(),
                        );
                    } else {
                        warnings.push(
                            "Dolby Vision Profile 7 detected, but installed ffmpeg lacks the dovi_rpu bitstream filter. Colors may appear tinted; upgrade ffmpeg or install dovi_tool."
                                .to_string(),
                        );
                    }
                } else if matches!(strategy.mode, VideoRemuxMode::CopyDvP7ConvertP81) {
                    warnings.push(
                        "Dolby Vision Profile 7 detected: converting RPU on the fly to Profile 8.1 via dovi_tool."
                            .to_string(),
                    );
                }

                if matches!(strategy.mode, VideoRemuxMode::TranscodeVideoToolbox) {
                    warnings.push(format!(
                        "Video codec '{codec}' is incompatible with AVPlayer direct playback. Transcoding with Apple Silicon VideoToolbox (HEVC)."
                    ));
                }

                let frame_rate = normalize_frame_rate(
                    s.avg_frame_rate.as_deref(),
                    s.r_frame_rate.as_deref(),
                );

                video = Some(VideoStreamInfo {
                    stream_index: s.index,
                    codec,
                    profile: s.profile,
                    codec_tag: s.codec_tag_string,
                    width: s.width.unwrap_or(0),
                    height: s.height.unwrap_or(0),
                    pix_fmt: s.pix_fmt,
                    frame_rate,
                    color_space: s.color_space,
                    color_transfer: s.color_transfer,
                    color_primaries: s.color_primaries,
                    dynamic_range,
                    dolby_vision: dv,
                    remux_strategy: strategy,
                });
            }
            "audio" => {
                let codec = s.codec_name.clone().unwrap_or_else(|| "unknown".to_string());
                let profile = s.profile.clone();
                let channels = s.channels.unwrap_or(2);
                let language = get_tag(&s.tags, "language");
                let title = get_tag(&s.tags, "title");
                let is_atmos = detect_atmos(&codec, profile.as_deref(), title.as_deref());
                let action = choose_audio_action(&codec);

                if matches!(action, AudioAction::TranscodeEac3) {
                    if is_atmos {
                        warnings.push(format!(
                            "Track '{}' is {codec} Atmos; AVPlayer cannot decode TrueHD Atmos directly. Transcoding to 768 kbps E-AC-3 (Atmos object metadata is not preserved).",
                            title.as_deref().or(language.as_deref()).unwrap_or("audio")
                        ));
                    } else if matches!(codec.as_str(), "truehd" | "dts" | "dca") {
                        warnings.push(format!(
                            "Track '{}' uses {codec}; transcoding to 768 kbps E-AC-3 for native AVPlayer playback.",
                            title.as_deref().or(language.as_deref()).unwrap_or("audio")
                        ));
                    }
                }

                let disp = s.disposition.unwrap_or_default();
                let audio_order = audio_streams.len();
                let display_name = build_audio_display_name(
                    &codec,
                    is_atmos,
                    channels,
                    language.as_deref(),
                    title.as_deref(),
                );

                audio_streams.push(AudioStreamInfo {
                    stream_index: s.index,
                    audio_order,
                    codec,
                    profile,
                    channels,
                    channel_layout: s.channel_layout,
                    sample_rate: s.sample_rate.as_deref().and_then(|v| v.parse().ok()),
                    bit_rate: s.bit_rate.as_deref().and_then(|v| v.parse().ok()),
                    language,
                    title,
                    is_default: disp.default == 1,
                    is_atmos,
                    action,
                    display_name,
                });
            }
            "subtitle" => {
                let codec = s.codec_name.clone().unwrap_or_else(|| "unknown".to_string());
                let language = get_tag(&s.tags, "language");
                let title = get_tag(&s.tags, "title");
                let disp = s.disposition.unwrap_or_default();
                let is_text_based = matches!(
                    codec.as_str(),
                    "subrip" | "srt" | "ass" | "ssa" | "webvtt" | "mov_text" | "text"
                );
                let display_name = build_subtitle_display_name(
                    &codec,
                    language.as_deref(),
                    title.as_deref(),
                    disp.forced == 1,
                    is_text_based,
                );
                subtitle_streams.push(SubtitleStreamInfo {
                    stream_index: s.index,
                    codec,
                    language,
                    title,
                    is_default: disp.default == 1,
                    is_forced: disp.forced == 1,
                    is_text_based,
                    display_name,
                });
            }
            _ => {}
        }
    }

    let video = video.ok_or_else(|| {
        ApiError::unprocessable("no_video_stream", NO_VIDEO_STREAM_MESSAGE)
    })?;

    let chapters = parse_chapters(parsed.chapters);

    let format = parsed.format;
    Ok(ProbeReport {
        url,
        format_name: format.as_ref().and_then(|f| f.format_name.clone()),
        duration_seconds: format
            .as_ref()
            .and_then(|f| f.duration.as_deref())
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v > 0.0),
        size_bytes: format
            .as_ref()
            .and_then(|f| f.size.as_deref())
            .and_then(|v| v.parse::<u64>().ok()),
        bit_rate: format
            .as_ref()
            .and_then(|f| f.bit_rate.as_deref())
            .and_then(|v| v.parse::<u64>().ok()),
        video: Some(video),
        audio_streams,
        subtitle_streams,
        chapters,
        warnings,
    })
}

fn parse_chapters(raw: Vec<FfprobeChapter>) -> Vec<ChapterInfo> {
    raw.into_iter()
        .enumerate()
        .filter_map(|(i, c)| {
            let start = c
                .start_time
                .as_deref()?
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())?;
            let clamped_start = start.max(0.0);
            let end = c
                .end_time
                .as_deref()
                .and_then(|v| v.trim().parse::<f64>().ok())
                .filter(|v| v.is_finite())
                .unwrap_or(clamped_start);
            let title = get_tag(&c.tags, "title")
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| format!("Chapter {}", i + 1));
            Some(ChapterInfo {
                id: c.id,
                title,
                start_seconds: clamped_start,
                end_seconds: end.max(clamped_start),
            })
        })
        .collect()
}

#[cfg(test)]
pub(crate) fn parse_chapters_from_json(json: &str) -> Result<Vec<ChapterInfo>, serde_json::Error> {
    let parsed: FfprobeOutput = serde_json::from_str(json)?;
    Ok(parse_chapters(parsed.chapters))
}

fn extract_dolby_vision(stream: &FfprobeStream) -> Option<DolbyVisionInfo> {
    for sd in &stream.side_data_list {
        let is_dv = sd
            .side_data_type
            .as_deref()
            .map(|t| t.to_ascii_lowercase().contains("dovi configuration record"))
            .unwrap_or(false);
        if is_dv {
            if let Some(profile) = sd.dv_profile {
                return Some(DolbyVisionInfo {
                    profile,
                    level: sd.dv_level,
                    bl_compat_id: sd.dv_bl_signal_compatibility_id.unwrap_or(0),
                    rpu_present: sd.rpu_present_flag.unwrap_or(1) == 1,
                    el_present: sd.el_present_flag.unwrap_or(0) == 1,
                    bl_present: sd.bl_present_flag.unwrap_or(1) == 1,
                });
            }
        }
    }
    None
}

fn detect_dynamic_range(stream: &FfprobeStream, dv: Option<&DolbyVisionInfo>) -> DynamicRange {
    if dv.is_some() {
        return DynamicRange::DolbyVision;
    }
    let tag = stream.codec_tag_string.as_deref().unwrap_or("");
    if matches!(tag, "dvh1" | "dvhe" | "dav1" | "dva1") {
        return DynamicRange::DolbyVision;
    }
    match stream.color_transfer.as_deref() {
        Some("smpte2084") => DynamicRange::Hdr10,
        Some("arib-std-b67") => DynamicRange::Hlg,
        _ => DynamicRange::Sdr,
    }
}

fn choose_video_strategy(
    codec: &str,
    dr: &DynamicRange,
    dv: Option<&DolbyVisionInfo>,
    has_dovi_tool: bool,
    has_dovi_rpu: bool,
) -> VideoRemuxStrategy {
    if codec == "hevc" {
        if matches!(dr, DynamicRange::DolbyVision) {
            return match dv.map(|d| d.profile) {
                Some(5) => VideoRemuxStrategy {
                    mode: VideoRemuxMode::CopyDvDvh1,
                    tag: Some("dvh1".to_string()),
                    note: "Dolby Vision Profile 5 copied natively with dvh1 tag.".to_string(),
                },
                Some(8) => VideoRemuxStrategy {
                    mode: VideoRemuxMode::CopyDvDvh1,
                    tag: Some("dvh1".to_string()),
                    note: "Dolby Vision Profile 8 copied natively with dvh1 tag.".to_string(),
                },
                Some(7) => {
                    if has_dovi_tool {
                        VideoRemuxStrategy {
                            mode: VideoRemuxMode::CopyDvP7StripHdr10,
                            tag: Some("hvc1".to_string()),
                            note: "Dolby Vision Profile 7 defaults to HDR10 base layer (hvc1). dovi_tool is installed: pass dv_p7_convert=true to attempt live P8.1 conversion."
                                .to_string(),
                        }
                    } else if has_dovi_rpu {
                        VideoRemuxStrategy {
                            mode: VideoRemuxMode::CopyDvP7StripHdr10,
                            tag: Some("hvc1".to_string()),
                            note: "Dolby Vision Profile 7 stripped to HDR10 base layer (hvc1) via dovi_rpu=strip=1."
                                .to_string(),
                        }
                    } else {
                        VideoRemuxStrategy {
                            mode: VideoRemuxMode::CopyDvP7StripHdr10,
                            tag: Some("hvc1".to_string()),
                            note: "Dolby Vision Profile 7 detected (dovi_rpu filter unavailable in ffmpeg; output tagged hvc1)."
                                .to_string(),
                        }
                    }
                }
                _ => VideoRemuxStrategy {
                    mode: VideoRemuxMode::CopyDvDvh1,
                    tag: Some("dvh1".to_string()),
                    note: "Dolby Vision stream copied with dvh1 tag.".to_string(),
                },
            };
        }

        if matches!(dr, DynamicRange::Hdr10) {
            return VideoRemuxStrategy {
                mode: VideoRemuxMode::CopyHdr10Hvc1,
                tag: Some("hvc1".to_string()),
                note: "HDR10 HEVC stream copied with hvc1 tag.".to_string(),
            };
        }

        if matches!(dr, DynamicRange::Hlg) {
            return VideoRemuxStrategy {
                mode: VideoRemuxMode::CopyHlgHvc1,
                tag: Some("hvc1".to_string()),
                note: "HLG HEVC stream copied with hvc1 tag.".to_string(),
            };
        }

        return VideoRemuxStrategy {
            mode: VideoRemuxMode::CopyStandard,
            tag: Some("hvc1".to_string()),
            note: "SDR HEVC stream copied with hvc1 tag.".to_string(),
        };
    }

    if matches!(codec, "h264" | "av1") {
        return VideoRemuxStrategy {
            mode: VideoRemuxMode::CopyStandard,
            tag: None,
            note: format!("{codec} stream copied directly."),
        };
    }

    VideoRemuxStrategy {
        mode: VideoRemuxMode::TranscodeVideoToolbox,
        tag: Some("hvc1".to_string()),
        note: format!("{codec} transcoded with Apple Silicon VideoToolbox (hevc_videotoolbox)."),
    }
}

fn choose_audio_action(codec: &str) -> AudioAction {
    match codec {
        // Native Apple AVPlayer passthrough (preserves E-AC-3 JOC Dolby Atmos / Spatial Audio).
        "eac3" | "ac3" | "aac" | "alac" | "mp3" => AudioAction::Copy,
        // High-bitrate E-AC-3 transcode for formats AVPlayer cannot natively decode.
        "truehd" | "mlp" | "dts" | "dca" | "flac" | "opus" | "vorbis" => AudioAction::TranscodeEac3,
        c if c.starts_with("pcm_") => AudioAction::TranscodeEac3,
        _ => AudioAction::TranscodeAac,
    }
}

fn detect_atmos(codec: &str, profile: Option<&str>, title: Option<&str>) -> bool {
    let profile_lc = profile.unwrap_or("").to_ascii_lowercase();
    let title_lc = title.unwrap_or("").to_ascii_lowercase();
    if profile_lc.contains("atmos") || profile_lc.contains("joc") {
        return true;
    }
    if matches!(codec, "eac3" | "truehd") && title_lc.contains("atmos") {
        return true;
    }
    false
}

fn get_tag(tags: &Option<std::collections::HashMap<String, String>>, key: &str) -> Option<String> {
    let map = tags.as_ref()?;
    map.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn normalize_frame_rate(avg: Option<&str>, raw: Option<&str>) -> Option<String> {
    let candidate = avg
        .filter(|s| *s != "0/0" && !s.is_empty())
        .or_else(|| raw.filter(|s| *s != "0/0" && !s.is_empty()))?;
    if let Some((num_s, den_s)) = candidate.split_once('/') {
        let num = num_s.parse::<f64>().ok()?;
        let den = den_s.parse::<f64>().ok()?;
        if den > 0.0 && num > 0.0 {
            let fps = num / den;
            return Some(format!("{fps:.3}")
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_string());
        }
    }
    Some(candidate.to_string())
}

fn build_audio_display_name(
    codec: &str,
    is_atmos: bool,
    channels: u32,
    language: Option<&str>,
    title: Option<&str>,
) -> String {
    let codec_label = match codec {
        "eac3" if is_atmos => "E-AC-3 Atmos",
        "eac3" => "E-AC-3 (DD+)",
        "ac3" => "AC-3 (DD)",
        "truehd" if is_atmos => "TrueHD Atmos",
        "truehd" => "TrueHD",
        "dts" | "dca" => "DTS",
        "aac" => "AAC",
        "flac" => "FLAC",
        other => other,
    };
    let ch_label = match channels {
        1 => "1.0".to_string(),
        2 => "2.0".to_string(),
        6 => "5.1".to_string(),
        8 => "7.1".to_string(),
        n => format!("{n}ch"),
    };
    let lang = language.unwrap_or("und").to_ascii_uppercase();
    if let Some(t) = title {
        format!("{lang} · {codec_label} {ch_label} ({t})")
    } else {
        format!("{lang} · {codec_label} {ch_label}")
    }
}

fn build_subtitle_display_name(
    codec: &str,
    language: Option<&str>,
    title: Option<&str>,
    is_forced: bool,
    is_text_based: bool,
) -> String {
    let lang = language.unwrap_or("und").to_ascii_uppercase();
    let forced = if is_forced { " [Forced]" } else { "" };
    let unsupported = if is_text_based { "" } else { " [Image]" };
    let fmt = codec.to_ascii_uppercase();
    if let Some(t) = title {
        format!("{lang} · {t} ({fmt}){forced}{unsupported}")
    } else {
        format!("{lang} ({fmt}){forced}{unsupported}")
    }
}

pub fn is_http_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}
