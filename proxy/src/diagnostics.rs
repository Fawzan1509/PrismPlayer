use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use serde::Serialize;

use crate::hls_ring::RingStats;
use crate::probe::ProbeReport;

const MAX_RECENT_ERRORS: usize = 20;

/// Bounded ring buffer of recent backend error messages, redacted on both insert and snapshot.
#[derive(Clone, Default)]
pub struct ErrorLogBuffer {
    inner: Arc<Mutex<VecDeque<String>>>,
}

impl ErrorLogBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&self, raw: impl AsRef<str>) {
        let redacted = redact_secrets(raw.as_ref().trim());
        if redacted.is_empty() {
            return;
        }
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard.len() >= MAX_RECENT_ERRORS {
            guard.pop_front();
        }
        guard.push_back(redacted);
    }

    pub fn snapshot(&self) -> Vec<String> {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.iter().map(|s| redact_secrets(s)).collect()
    }
}

/// Computes required average stream bitrate in bytes/sec from `size_bytes / duration_sec`,
/// falling back to `ffprobe` container `bit_rate / 8.0`.
pub fn estimate_required_bps(probe: &ProbeReport) -> Option<f64> {
    if let (Some(sz), Some(dur)) = (probe.size_bytes, probe.duration_seconds) {
        if sz > 0 && dur.is_finite() && dur > 1.0 {
            return Some(sz as f64 / dur);
        }
    }
    if let Some(bits_per_sec) = probe.bit_rate {
        if bits_per_sec > 0 {
            return Some(bits_per_sec as f64 / 8.0);
        }
    }
    None
}

#[allow(dead_code)]
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct BitrateWatchdogDecision {
    pub required_bps: f64,
    pub target_bps: f64,
    pub live_bps: f64,
    pub escalate_buffer: bool,
    pub recommended_buffer_secs: f64,
    pub warning: Option<String>,
}

/// Evaluates whether live throughput warrants escalating `AVPlayerItem.preferredForwardBufferDuration`
/// from `20.0`s to `45.0`s (triggered when throughput stays below `1.2x` required for `>5s`).
#[allow(dead_code)]
pub fn evaluate_bitrate_watchdog(
    required_bps: f64,
    live_bps: f64,
    below_threshold_secs: u64,
) -> BitrateWatchdogDecision {
    let target_bps = required_bps * 1.5;
    let threshold_bps = required_bps * 1.2;
    let escalate = required_bps > 0.0 && live_bps < threshold_bps && below_threshold_secs > 5;
    let warning = if escalate {
        let req_mb = required_bps / (1024.0 * 1024.0);
        let got_mb = live_bps / (1024.0 * 1024.0);
        Some(format!("Needs ~{req_mb:.1} MB/s • Getting {got_mb:.1} MB/s"))
    } else {
        None
    };

    BitrateWatchdogDecision {
        required_bps,
        target_bps,
        live_bps,
        escalate_buffer: escalate,
        recommended_buffer_secs: if escalate { 45.0 } else { 20.0 },
        warning,
    }
}

/// Bounded automatic crash-recovery policy for unexpected non-zero `ffmpeg` exits.
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct CrashRecoveryPolicy {
    pub max_retries: u32,
    pub retries_used: u32,
}

impl Default for CrashRecoveryPolicy {
    fn default() -> Self {
        Self {
            max_retries: 2,
            retries_used: 0,
        }
    }
}

#[allow(dead_code)]
impl CrashRecoveryPolicy {
    /// Returns `Some(backoff_ms)` if another automatic retry is allowed, or `None` once exhausted.
    pub fn next_retry_backoff_ms(&mut self) -> Option<u64> {
        if self.retries_used >= self.max_retries {
            return None;
        }
        self.retries_used += 1;
        Some(800 * u64::from(self.retries_used))
    }

    pub fn reset(&mut self) {
        self.retries_used = 0;
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct RingBufferStatsSnapshot {
    pub buffered_segments: usize,
    pub buffer_ram_bytes: usize,
    pub buffer_ram_limit_bytes: usize,
    pub ram_buffered_seconds: f64,
    pub preload_percent: f64,
    pub remux_pacing_state: String, // "active" | "paused_ahead" | "complete"
    pub avplayer_segment_index: u64,
    pub ffmpeg_latest_segment_index: Option<u64>,
    pub memory_pressure: bool,
    pub full_waits: u64,
    pub empty_waits: u64,
    pub overflow_evictions: u64,
}

pub const SPEED_SOURCE_P2P: &str = "p2p";
pub const SPEED_SOURCE_UPSTREAM_HTTP: &str = "upstream_http";
pub const SPEED_SOURCE_LOCAL_FILE: &str = "local_file";
pub const SPEED_SOURCE_DIRECT_PLAYER: &str = "direct_player";

/// Returns true for local filesystem media paths (`file://...` or absolute paths),
/// as opposed to HTTP(S) URLs (including localhost media servers).
pub fn is_local_file_url(raw_url: &str) -> bool {
    let trimmed = raw_url.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("file://") {
        return true;
    }
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return false;
    }
    trimmed.starts_with('/') || !lower.contains("://")
}

/// Selects the real throughput readout source for `GET /session/stats`:
/// - P2P (TorrServer): smoothed TorrServer `download_speed_bps`
/// - Local file: `local_file` with no network speed
/// - Direct Play (remote URL fetched by AVPlayer): `direct_player` (SwiftUI uses access-log bitrate)
/// - HTTP/Debrid remux: `upstream_http` with the measured pass-through byte rate
pub fn select_speed_source(
    raw_url: &str,
    is_direct_play: bool,
    p2p: Option<&crate::debrid::P2PStatsResponse>,
    upstream_http_bps: Option<f64>,
) -> (&'static str, Option<f64>) {
    if crate::debrid::is_torrserver_stream_url(raw_url) {
        let speed = p2p
            .and_then(|p| p.download_speed_bps)
            .filter(|v| v.is_finite())
            .map(|v| v.max(0.0));
        return (SPEED_SOURCE_P2P, speed);
    }
    if is_local_file_url(raw_url) {
        return (SPEED_SOURCE_LOCAL_FILE, None);
    }
    if is_direct_play {
        return (SPEED_SOURCE_DIRECT_PLAYER, None);
    }
    let speed = upstream_http_bps
        .filter(|v| v.is_finite())
        .map(|v| v.max(0.0));
    (SPEED_SOURCE_UPSTREAM_HTTP, speed)
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionStatsResponse {
    pub session_id: String,
    pub playback_mode: String, // "direct" | "remux" | "transcode"
    pub active_hardware_profile: String,
    pub video_codec: Option<String>,
    pub hdr_format: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<String>,
    pub audio_codec: Option<String>,
    pub audio_channels: Option<u32>,
    pub audio_mode: Option<String>, // "passthrough" | "transcoded" | "night_mode"
    pub estimated_bitrate_bps: Option<f64>,
    pub target_speed_bps: Option<f64>,
    pub ring_buffer: Option<RingBufferStatsSnapshot>,
    pub p2p: Option<crate::debrid::P2PStatsResponse>,
    /// Real upstream throughput in bytes/sec (3-sample moving average).
    pub upstream_speed_bps: Option<f64>,
    /// "p2p" | "upstream_http" | "local_file" | "direct_player"
    pub speed_source: String,
}

pub fn format_hdr_label(video: &crate::probe::VideoStreamInfo) -> String {
    match video.dynamic_range {
        crate::probe::DynamicRange::DolbyVision => match video.dolby_vision.as_ref().map(|d| d.profile) {
            Some(7) if matches!(video.remux_strategy.mode, crate::probe::VideoRemuxMode::CopyDvP7StripHdr10) => {
                "DV P7 -> HDR10".to_string()
            }
            Some(7) if matches!(video.remux_strategy.mode, crate::probe::VideoRemuxMode::CopyDvP7ConvertP81) => {
                "DV P7 -> P8.1".to_string()
            }
            Some(p) => format!("Dolby Vision P{p}"),
            None => "Dolby Vision".to_string(),
        },
        crate::probe::DynamicRange::Hdr10 => "HDR10".to_string(),
        crate::probe::DynamicRange::Hlg => "HLG".to_string(),
        crate::probe::DynamicRange::Sdr => "SDR".to_string(),
    }
}

pub fn remux_pacing_state_label(stats: &RingStats) -> &'static str {
    if stats.endlist_received {
        "complete"
    } else if stats.paused_ahead {
        "paused_ahead"
    } else {
        "active"
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionHealthResponse {
    pub alive: bool,
    pub error: Option<String>,
    /// Classified reason for a dead remux process (for diagnostics/reconnect UI).
    pub failure_kind: Option<String>,
    pub playback_mode: String,
    pub seek_offset_seconds: f64,
    pub ring_stats: Option<RingStats>,
    /// 0...100 startup preload progress from the active RAM ring (None for direct play).
    pub preload_percent: Option<f64>,
    /// Live upstream byte-meter speed in bytes/sec when available.
    pub upstream_speed_bps: Option<f64>,
}

/// Classifies a non-zero ffmpeg exit into a clear reconnect reason using the exit
/// code and recent stderr tail (upstream timeout, HTTP status, connection drop).
pub fn classify_ffmpeg_failure(exit_code: Option<i32>, stderr_tail: &str) -> String {
    let code_note = match exit_code {
        Some(code) => format!("ffmpeg exit code {code}"),
        None => "ffmpeg terminated by signal".to_string(),
    };
    let lower = stderr_tail.to_ascii_lowercase();
    let category = if lower.contains("timed out")
        || lower.contains("timeout")
        || lower.contains("connection timeout")
    {
        "upstream timeout"
    } else if lower.contains("server returned 5")
        || lower.contains("http error 5")
        || lower.contains("503 service")
        || lower.contains("502 bad gateway")
        || lower.contains("504 gateway")
    {
        "upstream HTTP 5xx"
    } else if lower.contains("server returned 4") || lower.contains("http error 4") {
        "upstream HTTP 4xx"
    } else if lower.contains("connection reset")
        || lower.contains("broken pipe")
        || lower.contains("connection refused")
        || lower.contains("input/output error")
        || lower.contains("end of file")
        || lower.contains("connection closed")
    {
        "upstream connection dropped"
    } else {
        return code_note;
    };
    format!("{category} ({code_note})")
}

#[derive(Debug, Clone, Serialize)]
pub struct DiagnosticsResponse {
    pub app: String,
    pub version: String,
    pub arch: String,
    pub os: String,
    pub ffmpeg_version: Option<String>,
    pub dovi_rpu_available: bool,
    pub dovi_tool_available: bool,
    pub active_sessions: usize,
    pub hardware_profile: Option<String>,
    pub playback_mode: Option<String>,
    pub dynamic_range: Option<String>,
    pub dv_profile: Option<u32>,
    pub last_ffmpeg_command: Option<String>,
    pub ring_stats: Option<RingStats>,
    pub torrserver_state: String,
    pub torrserver_port: Option<u16>,
    pub torrserver_running: bool,
    pub torrserver_binary_source: Option<String>,
    pub p2p_speed: Option<String>,
    pub p2p_seeders: Option<u64>,
    pub p2p_peers: Option<u64>,
    pub p2p_preload_percent: Option<f64>,
    pub p2p_health: Option<String>,
    pub recent_errors: Vec<String>,
}

/// Strictly redacts API keys, OAuth tokens, Debrid tokens, `Authorization` headers,
/// internal ring PUT tokens, and sensitive query parameters from diagnostic text.
pub fn redact_secrets(input: &str) -> String {
    let mut out = input.to_string();

    // 1. Redact internal ring PUT secret tokens: /internal/hls/<sid>/g/<gen>/<token>/<file>
    while let Some(start) = out.find("/internal/hls/") {
        let rest = &out[start + "/internal/hls/".len()..];
        let parts: Vec<&str> = rest.splitn(5, '/').collect();
        if parts.len() >= 5 && parts[1] == "g" && parts[3] != "[REDACTED]" {
            let token_offset = start
                + "/internal/hls/".len()
                + parts[0].len()
                + 1
                + parts[1].len()
                + 1
                + parts[2].len()
                + 1;
            let token_end = token_offset + parts[3].len();
            out.replace_range(token_offset..token_end, "[REDACTED]");
        } else {
            break;
        }
    }

    // 2. Redact Authorization: Bearer <tok> / Basic <tok>
    let mut rebuilt = String::with_capacity(out.len());
    for line in out.lines() {
        let lc = line.to_ascii_lowercase();
        if let Some(idx) = lc.find("authorization:") {
            let prefix = &line[..idx + "authorization:".len()];
            rebuilt.push_str(prefix);
            rebuilt.push_str(" [REDACTED]");
        } else {
            rebuilt.push_str(&redact_query_and_kv(line));
        }
        rebuilt.push('\n');
    }
    if !out.ends_with('\n') && rebuilt.ends_with('\n') {
        rebuilt.pop();
    }
    // 3. Strip any remaining presigned URL query strings (e.g. Cloudflare R2 / S3 / CDN tokens).
    crate::ffmpeg::sanitize_presigned_urls(&rebuilt)
}

fn redact_query_and_kv(line: &str) -> String {
    const SENSITIVE_KEYS: &[&str] = &[
        "api_key",
        "apikey",
        "token",
        "access_token",
        "refresh_token",
        "client_secret",
        "auth",
        "authorization",
        "cookie",
        "sig",
        "signature",
        "pass",
        "password",
        "hdnea",
        "x-amz-signature",
        "x-amz-credential",
    ];
    let mut result = line.to_string();
    for key in SENSITIVE_KEYS {
        for sep in ['=', ':'] {
            let needle = format!("{key}{sep}");
            let mut search_from = 0;
            loop {
                let slice_lc = result[search_from..].to_ascii_lowercase();
                let Some(rel) = slice_lc.find(&needle) else {
                    break;
                };
                let abs_key = search_from + rel;
                // Ensure key boundary isn't part of a longer word (like "monkeys=")
                let valid_prefix = abs_key == 0 || {
                    let prev = result.as_bytes()[abs_key - 1];
                    !prev.is_ascii_alphanumeric() && prev != b'_'
                };
                let val_start = abs_key + needle.len();
                if !valid_prefix {
                    search_from = val_start;
                    continue;
                }
                let rest = &result[val_start..];
                let ws_skip = rest.bytes().take_while(|b| *b == b' ' || *b == b'"').count();
                let real_start = val_start + ws_skip;
                if result[real_start..].starts_with("[REDACTED]") {
                    search_from = real_start + "[REDACTED]".len();
                    continue;
                }
                let end_rel = result[real_start..]
                    .find(['&', ' ', '"', '\'', ',', ';', ')', '}'])
                    .unwrap_or(result.len() - real_start);
                if end_rel > 0 {
                    result.replace_range(real_start..real_start + end_rel, "[REDACTED]");
                    search_from = real_start + "[REDACTED]".len();
                } else {
                    search_from = real_start + 1;
                }
            }
        }
    }
    result
}
