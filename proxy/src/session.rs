use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::body::Bytes;
use serde::Serialize;
use tokio::sync::{Mutex, RwLock};

use crate::error::ApiError;
use crate::ffmpeg::{
    extract_subtitle_vtt, is_https_url, sanitize_presigned_urls, spawn_remux_with_tls,
    RemuxConfig, RemuxOutput, RemuxProcess, ToolPaths,
};
use crate::hls_proxy::encode_query;
use crate::hls_ring::{HlsRingBuffer, RingConfig, RingStats};
use crate::probe::{
    classify_playback_mode, probe_url_with_tls, PlaybackMode, ProbeCache, ProbeReport,
    NO_VIDEO_STREAM_MESSAGE,
};
use crate::store::AudioFallbackMode;

static SESSION_COUNTER: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Serialize)]
pub struct SessionResponse {
    pub session_id: String,
    pub generation: u64,
    pub playlist_url: String,
    pub stable_playlist_url: String,
    pub seek_offset_seconds: f64,
    pub selected_audio_stream_index: Option<usize>,
    pub night_mode: bool,
    pub dv_p7_convert: bool,
    pub audio_offset_ms: i32,
    pub playback_mode: String, // "direct" | "remux" | "transcode"
    pub reused_buffer: bool,
    pub dovi_rpu_available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub required_bps: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_bps: Option<f64>,
    pub probe: ProbeReport,
    pub ffmpeg_command: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ring_stats: Option<RingStats>,
}

struct SessionInner {
    id: String,
    url: String,
    headers: HashMap<String, String>,
    sub_dir: PathBuf,
    probe: ProbeReport,
    playback_mode: PlaybackMode,
    generation: u64,
    seek_offset_seconds: f64,
    selected_audio_stream_index: Option<usize>,
    audio_fallback: AudioFallbackMode,
    night_mode: bool,
    dv_p7_convert: bool,
    audio_offset_ms: i32,
    process: Option<RemuxProcess>,
    rings: HashMap<u64, Arc<HlsRingBuffer>>,
    ffmpeg_command: String,
    sub_locks: HashMap<usize, Arc<Mutex<()>>>,
    /// In-memory converted WebVTT subtitles (zero disk temp files, dropped on session close).
    ram_subtitles: HashMap<String, Bytes>,
}

impl SessionInner {
    fn active_ring(&self) -> Option<Arc<HlsRingBuffer>> {
        self.rings.get(&self.generation).cloned()
    }
}

#[derive(Clone)]
pub struct SessionManager {
    tools: ToolPaths,
    probe_cache: ProbeCache,
    root_temp_dir: PathBuf,
    sessions: Arc<Mutex<HashMap<String, Arc<Mutex<SessionInner>>>>>,
    upstream_meters: Arc<Mutex<HashMap<String, crate::upstream_meter::SharedSpeedMeter>>>,
    base_url: Arc<Mutex<String>>,
    ingest_base_url: Arc<Mutex<String>>,
    ring_config: Arc<RwLock<RingConfig>>,
    allow_insecure_tls_fallback: Arc<AtomicBool>,
}

impl SessionManager {
    pub fn new(
        tools: ToolPaths,
        base_url: String,
        probe_cache: ProbeCache,
    ) -> Result<Self, std::io::Error> {
        let pid = std::process::id();
        let root_temp_dir = std::env::temp_dir().join(format!("mkv-remux-proxy-{pid}"));
        // Only created on demand when embedded subtitles are extracted; avoid empty temp dirs on disk.
        Ok(Self {
            tools,
            probe_cache,
            root_temp_dir,
            sessions: Arc::new(Mutex::new(HashMap::new())),
            upstream_meters: Arc::new(Mutex::new(HashMap::new())),
            base_url: Arc::new(Mutex::new(base_url.clone())),
            ingest_base_url: Arc::new(Mutex::new(base_url)),
            ring_config: Arc::new(RwLock::new(RingConfig::default())),
            allow_insecure_tls_fallback: Arc::new(AtomicBool::new(false)),
        })
    }

    pub fn set_allow_insecure_tls_fallback(&self, enabled: bool) {
        self.allow_insecure_tls_fallback
            .store(enabled, Ordering::Relaxed);
    }

    pub fn allow_insecure_tls_fallback(&self) -> bool {
        self.allow_insecure_tls_fallback.load(Ordering::Relaxed)
    }

    /// Probes a URL with strict TLS by default. If `ffprobe`'s OpenSSL trust store fails
    /// with `tls_verify_failed` on an `https://` URL, automatically retries via the local
    /// `/proxy/stream` endpoint (backed by `reqwest`/rustls native/webpki roots).
    pub async fn probe_with_tls_fallback(
        &self,
        raw_url: &str,
        headers: &HashMap<String, String>,
    ) -> Result<ProbeReport, ApiError> {
        let allow_insecure = self.allow_insecure_tls_fallback();
        match probe_url_with_tls(&self.tools, raw_url, headers, allow_insecure).await {
            Ok(report) => Ok(report),
            Err(err) if err.code == "tls_verify_failed" && is_https_url(raw_url) => {
                let safe_url = sanitize_presigned_urls(raw_url);
                eprintln!(
                    "[probe] OpenSSL TLS verify failed for {safe_url}; retrying via reqwest/rustls loopback proxy"
                );
                let base_url = self.base_url.lock().await.clone();
                let mut proxy_probe_url =
                    format!("{base_url}/proxy/stream?url={}", encode_query(raw_url));
                if !headers.is_empty() {
                    if let Ok(hdr_json) = serde_json::to_string(headers) {
                        proxy_probe_url.push_str("&headers=");
                        proxy_probe_url.push_str(&encode_query(&hdr_json));
                    }
                }
                let mut report = probe_url_with_tls(
                    &self.tools,
                    &proxy_probe_url,
                    &HashMap::new(),
                    false,
                )
                .await
                .inspect_err(|fb_err| {
                    eprintln!(
                        "[probe] rustls proxy fallback also failed for {safe_url} (code={}): {}",
                        fb_err.code,
                        sanitize_presigned_urls(&fb_err.message)
                    );
                })?;
                report.url = raw_url.to_string();
                Ok(report)
            }
            Err(err) => Err(err),
        }
    }

    #[allow(dead_code)]
    pub async fn ring_config_snapshot(&self) -> RingConfig {
        self.ring_config.read().await.clone()
    }

    /// Live hot-reload of the RAM ring config for every active session ring.
    pub async fn set_ring_config(&self, mut config: RingConfig) -> RingConfig {
        config.max_bytes = config
            .max_bytes
            .clamp(128 * 1024 * 1024, 4096 * 1024 * 1024);
        config.rewind_percent = config.rewind_percent.clamp(5, 35);
        config.forward_buffer_sec = config.forward_buffer_sec.clamp(15, 180);
        *self.ring_config.write().await = config.clone();
        let arcs: Vec<Arc<Mutex<SessionInner>>> =
            self.sessions.lock().await.values().cloned().collect();
        for arc in arcs {
            let guard = arc.lock().await;
            for ring in guard.rings.values() {
                ring.update_config(config.clone()).await;
            }
        }
        config
    }

    /// macOS memory-pressure guard for all active HLS ring buffers.
    pub async fn set_memory_pressure(&self, active: bool) {
        let arcs: Vec<Arc<Mutex<SessionInner>>> =
            self.sessions.lock().await.values().cloned().collect();
        for arc in arcs {
            let guard = arc.lock().await;
            for ring in guard.rings.values() {
                ring.set_memory_pressure(active).await;
            }
        }
    }

    pub async fn set_ingest_base_url(&self, ingest_base_url: String) {
        *self.ingest_base_url.lock().await = ingest_base_url;
    }

    #[cfg(test)]
    pub async fn register_test_ring(
        &self,
        session_id: &str,
        gen: u64,
    ) -> (String, Arc<HlsRingBuffer>) {
        let cfg = self.ring_config.read().await.clone();
        let ring = HlsRingBuffer::new(cfg);
        let token = ring.token().to_string();
        let mut rings = HashMap::new();
        rings.insert(gen, ring.clone());
        let inner = Arc::new(Mutex::new(SessionInner {
            id: session_id.to_string(),
            url: "http://127.0.0.1/test.mkv".to_string(),
            headers: HashMap::new(),
            sub_dir: self.root_temp_dir.join(session_id),
            probe: ProbeReport {
                url: "http://127.0.0.1/test.mkv".to_string(),
                format_name: Some("matroska".to_string()),
                duration_seconds: Some(4.0),
                size_bytes: None,
                bit_rate: None,
                video: None,
                audio_streams: Vec::new(),
                subtitle_streams: Vec::new(),
                chapters: Vec::new(),
                warnings: Vec::new(),
            },
            playback_mode: PlaybackMode::Remux,
            generation: gen,
            seek_offset_seconds: 0.0,
            selected_audio_stream_index: None,
            audio_fallback: AudioFallbackMode::Eac3,
            night_mode: false,
            dv_p7_convert: false,
            audio_offset_ms: 0,
            process: None,
            rings,
            ffmpeg_command: String::new(),
            sub_locks: HashMap::new(),
            ram_subtitles: HashMap::new(),
        }));
        self.sessions
            .lock()
            .await
            .insert(session_id.to_string(), inner);
        (token, ring)
    }

    pub fn tools(&self) -> &ToolPaths {
        &self.tools
    }

    #[allow(dead_code)]
    pub fn probe_cache(&self) -> &ProbeCache {
        &self.probe_cache
    }

    pub async fn set_base_url(&self, base_url: String) {
        *self.base_url.lock().await = base_url;
    }

    pub async fn active_count(&self) -> usize {
        self.sessions.lock().await.len()
    }

    pub async fn active_p2p_count(&self) -> usize {
        let arcs: Vec<Arc<Mutex<SessionInner>>> =
            self.sessions.lock().await.values().cloned().collect();
        let mut count = 0;
        for arc in arcs {
            let guard = arc.lock().await;
            if crate::debrid::is_torrserver_stream_url(&guard.url) {
                count += 1;
            }
        }
        count
    }

    /// Returns a snapshot of the most recent active session for Diagnostics export.
    pub async fn session_stats(
        &self,
        session_id: &str,
        active_hardware_profile: String,
        p2p: Option<crate::debrid::P2PStatsResponse>,
    ) -> Result<crate::diagnostics::SessionStatsResponse, ApiError> {
        let arc = self.find_session(session_id).await?;
        let meter = self.upstream_meters.lock().await.get(session_id).cloned();
        let guard = arc.lock().await;
        let video = guard.probe.video.as_ref();
        let audio = guard
            .selected_audio_stream_index
            .and_then(|idx| guard.probe.audio_streams.iter().find(|a| a.stream_index == idx))
            .or_else(|| guard.probe.audio_streams.first());
        let audio_mode = audio.map(|a| {
            if guard.night_mode {
                "night_mode".to_string()
            } else if matches!(a.action, crate::probe::AudioAction::Copy) {
                "passthrough".to_string()
            } else {
                "transcoded".to_string()
            }
        });
        let estimated_bitrate_bps = crate::diagnostics::estimate_required_bps(&guard.probe);
        let target_speed_bps = estimated_bitrate_bps.map(|b| b * 1.5);
        let upstream_http_bps = meter.as_ref().map(|m| m.sample_bps());
        let (speed_source, upstream_speed_bps) = crate::diagnostics::select_speed_source(
            &guard.url,
            guard.playback_mode == PlaybackMode::Direct,
            p2p.as_ref(),
            upstream_http_bps,
        );

        let ring_buffer = if guard.playback_mode == PlaybackMode::Direct {
            None
        } else if let Some(ring) = guard.active_ring() {
            let st = ring.stats().await;
            Some(crate::diagnostics::RingBufferStatsSnapshot {
                buffered_segments: st.buffered_segments,
                buffer_ram_bytes: st.total_bytes,
                buffer_ram_limit_bytes: st.buffer_limit_bytes,
                ram_buffered_seconds: st.ram_buffered_seconds,
                preload_percent: st.preload_percent,
                remux_pacing_state: crate::diagnostics::remux_pacing_state_label(&st).to_string(),
                avplayer_segment_index: st.highest_requested_seg,
                ffmpeg_latest_segment_index: st.highest_committed_seg,
                memory_pressure: st.memory_pressure,
                full_waits: st.full_waits,
                empty_waits: st.empty_waits,
                overflow_evictions: st.overflow_evictions,
            })
        } else {
            None
        };

        Ok(crate::diagnostics::SessionStatsResponse {
            session_id: guard.id.clone(),
            playback_mode: guard.playback_mode.as_str().to_string(),
            active_hardware_profile,
            video_codec: video.map(|v| v.codec.clone()),
            hdr_format: video.map(crate::diagnostics::format_hdr_label),
            width: video.map(|v| v.width),
            height: video.map(|v| v.height),
            fps: video.and_then(|v| v.frame_rate.clone()),
            audio_codec: audio.map(|a| a.codec.clone()),
            audio_channels: audio.map(|a| a.channels),
            audio_mode,
            estimated_bitrate_bps,
            target_speed_bps,
            ring_buffer,
            p2p: p2p.filter(|p| p.active),
            upstream_speed_bps,
            speed_source: speed_source.to_string(),
        })
    }

    pub async fn session_source_is_p2p(&self, session_id: &str) -> Result<bool, ApiError> {
        let arc = self.find_session(session_id).await?;
        let guard = arc.lock().await;
        Ok(crate::debrid::is_torrserver_stream_url(&guard.url))
    }

    pub async fn primary_session_diagnostics(&self) -> Option<SessionResponse> {
        let arc = {
            let map = self.sessions.lock().await;
            map.values().next().cloned()
        }?;
        let guard = arc.lock().await;
        let ring_stats = match guard.active_ring() {
            Some(r) => Some(r.stats().await),
            None => None,
        };
        let base_url = self.base_url.lock().await.clone();
        Some(build_session_response(
            &base_url,
            &guard.id,
            &guard.url,
            &guard.headers,
            guard.generation,
            guard.seek_offset_seconds,
            guard.selected_audio_stream_index,
            guard.night_mode,
            guard.dv_p7_convert,
            guard.audio_offset_ms,
            guard.playback_mode,
            false,
            self.tools.dovi_rpu_available,
            guard.probe.clone(),
            guard.ffmpeg_command.clone(),
            ring_stats,
        ))
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create_session(
        &self,
        raw_url: &str,
        headers: HashMap<String, String>,
        audio_stream_index: Option<usize>,
        seek_seconds: f64,
        dv_p7_convert: bool,
        audio_fallback: AudioFallbackMode,
        night_mode: bool,
        audio_offset_ms: i32,
        replace_existing: bool,
        preferred_audio_lang: &str,
    ) -> Result<SessionResponse, ApiError> {
        let probe = match self.probe_cache.get(raw_url).await {
            Some(cached) => cached,
            None => {
                let fresh = self.probe_with_tls_fallback(raw_url, &headers).await?;
                self.probe_cache.put(raw_url, &fresh).await;
                fresh
            }
        };
        let url = probe.url.clone();

        if replace_existing {
            self.cleanup_all().await;
        }

        let selected_audio_stream_index =
            pick_audio_index(&probe, audio_stream_index, preferred_audio_lang);
        let seek_clamped = seek_seconds.max(0.0);
        let clamped_offset_ms = audio_offset_ms.clamp(-500, 500);

        let video = probe.video.as_ref().ok_or_else(|| {
            ApiError::unprocessable("no_video_stream", NO_VIDEO_STREAM_MESSAGE)
        })?;
        let audio = selected_audio_stream_index
            .and_then(|idx| probe.audio_streams.iter().find(|a| a.stream_index == idx));

        let playback_mode = classify_playback_mode(
            &url,
            probe.format_name.as_deref(),
            video,
            audio,
            night_mode,
            clamped_offset_ms,
        );

        let session_id = next_session_id();
        let sub_dir = self.root_temp_dir.join(&session_id);
        let gen = 1u64;
        let base_url = self.base_url.lock().await.clone();

        // Direct-play bypass: skip ffmpeg completely for Apple-native containers + codecs.
        if playback_mode == PlaybackMode::Direct {
            self.upstream_meters.lock().await.remove(&session_id);
            let inner = Arc::new(Mutex::new(SessionInner {
                id: session_id.clone(),
                url: url.clone(),
                headers: headers.clone(),
                sub_dir,
                probe: probe.clone(),
                playback_mode,
                generation: gen,
                seek_offset_seconds: 0.0,
                selected_audio_stream_index,
                audio_fallback,
                night_mode,
                dv_p7_convert,
                audio_offset_ms: clamped_offset_ms,
                process: None,
                rings: HashMap::new(),
                ffmpeg_command: "direct_play_bypass (ffmpeg skipped)".to_string(),
                sub_locks: HashMap::new(),
                ram_subtitles: HashMap::new(),
            }));
            self.sessions.lock().await.insert(session_id.clone(), inner);

            return Ok(build_session_response(
                &base_url,
                &session_id,
                &url,
                &headers,
                gen,
                0.0,
                selected_audio_stream_index,
                night_mode,
                dv_p7_convert,
                clamped_offset_ms,
                playback_mode,
                false,
                self.tools.dovi_rpu_available,
                probe,
                "direct_play_bypass (ffmpeg skipped)".to_string(),
                None,
            ));
        }

        // Ensure ffmpeg exists for remux/transcode paths.
        self.tools.require_ffmpeg()?;

        let ring = HlsRingBuffer::new(self.ring_config.read().await.clone());
        ring.set_stream_bitrate(crate::diagnostics::estimate_required_bps(&probe))
            .await;
        let ingest_base = self.ingest_base_url.lock().await.clone();
        let put_base = format!(
            "{ingest_base}/internal/hls/{session_id}/g/{gen}/{}",
            ring.token()
        );
        // Route remote HTTP/Debrid remux inputs through the local byte-counting pass-through
        // so session stats report real upstream throughput, not localhost RAM speed.
        let input_url = remux_input_url(&base_url, &url, &session_id, gen, ring.token());
        let _ = self.install_upstream_meter(&session_id).await;

        let mut rings = HashMap::new();
        rings.insert(gen, ring.clone());

        let inner = Arc::new(Mutex::new(SessionInner {
            id: session_id.clone(),
            url: url.clone(),
            headers: headers.clone(),
            sub_dir,
            probe: probe.clone(),
            playback_mode,
            generation: gen,
            seek_offset_seconds: seek_clamped,
            selected_audio_stream_index,
            audio_fallback: audio_fallback.clone(),
            night_mode,
            dv_p7_convert,
            audio_offset_ms: clamped_offset_ms,
            process: None,
            rings,
            ffmpeg_command: String::new(),
            sub_locks: HashMap::new(),
            ram_subtitles: HashMap::new(),
        }));

        // Register BEFORE spawning ffmpeg so incoming HTTP PUT requests resolve immediately.
        self.sessions
            .lock()
            .await
            .insert(session_id.clone(), inner.clone());

        let mut proc = match spawn_remux_with_tls(
            &self.tools,
            RemuxConfig {
                url: &input_url,
                headers: &headers,
                output: RemuxOutput::HttpPut(&put_base),
                seek_seconds: seek_clamped,
                video,
                audio,
                audio_fallback: &audio_fallback,
                night_mode,
                convert_dv_p7: dv_p7_convert,
                dovi_rpu_available: self.tools.dovi_rpu_available,
                audio_offset_ms: clamped_offset_ms,
            },
            self.allow_insecure_tls_fallback(),
        ) {
            Ok(p) => p,
            Err(err) => {
                self.sessions.lock().await.remove(&session_id);
                self.upstream_meters.lock().await.remove(&session_id);
                ring.clear_and_cancel().await;
                return Err(err);
            }
        };

        let startup_timeout = if crate::debrid::is_torrserver_stream_url(&url) {
            Duration::from_secs(75)
        } else {
            Duration::from_secs(30)
        };
        if let Err(err) = wait_for_initial_hls_ring(&ring, &mut proc, startup_timeout).await {
            proc.kill_all().await;
            self.sessions.lock().await.remove(&session_id);
            self.upstream_meters.lock().await.remove(&session_id);
            ring.clear_and_cancel().await;
            // Invalidate cached probe if ffmpeg failed to open upstream (e.g. rotated/expired URL).
            self.probe_cache.invalidate(raw_url).await;
            return Err(err);
        }

        let ffmpeg_command = proc.command_summary.clone();
        {
            let mut guard = inner.lock().await;
            guard.ffmpeg_command = ffmpeg_command.clone();
            guard.process = Some(proc);
        }
        let ring_stats = Some(ring.stats().await);

        Ok(build_session_response(
            &base_url,
            &session_id,
            &url,
            &headers,
            gen,
            seek_clamped,
            selected_audio_stream_index,
            night_mode,
            dv_p7_convert,
            clamped_offset_ms,
            playback_mode,
            false,
            self.tools.dovi_rpu_available,
            probe,
            ffmpeg_command,
            ring_stats,
        ))
    }

    pub async fn get_session(&self, session_id: &str) -> Result<SessionResponse, ApiError> {
        let arc = self.find_session(session_id).await?;
        let guard = arc.lock().await;
        let ring_stats = match guard.active_ring() {
            Some(r) => Some(r.stats().await),
            None => None,
        };
        let base_url = self.base_url.lock().await.clone();
        Ok(build_session_response(
            &base_url,
            &guard.id,
            &guard.url,
            &guard.headers,
            guard.generation,
            guard.seek_offset_seconds,
            guard.selected_audio_stream_index,
            guard.night_mode,
            guard.dv_p7_convert,
            guard.audio_offset_ms,
            guard.playback_mode,
            false,
            self.tools.dovi_rpu_available,
            guard.probe.clone(),
            guard.ffmpeg_command.clone(),
            ring_stats,
        ))
    }

    pub async fn check_process_health(
        &self,
        session_id: &str,
    ) -> Result<crate::diagnostics::SessionHealthResponse, ApiError> {
        let meter = self.upstream_meters.lock().await.get(session_id).cloned();
        let arc = self.find_session(session_id).await?;
        let mut guard = arc.lock().await;
        let (alive, error, failure_kind) = if let Some(ref mut proc) = guard.process {
            match proc.try_exit_code() {
                Some(status) if !status.success() => {
                    // `try_exit_code` already reaped the child, so read the stderr
                    // tail directly and classify the exact failure reason.
                    let tail = proc.read_stderr_tail(500);
                    let kind = crate::diagnostics::classify_ffmpeg_failure(status.code(), &tail);
                    let detail = if tail.is_empty() {
                        format!("ffmpeg exited with {status}")
                    } else {
                        format!("ffmpeg exited with {status}: {tail}")
                    };
                    (false, Some(format!("{kind} — {detail}")), Some(kind))
                }
                Some(_) => (true, None, None), // clean EOF finish
                None => (true, None, None),
            }
        } else {
            (true, None, None) // direct play bypass
        };
        let ring_stats = match guard.active_ring() {
            Some(r) => Some(r.stats().await),
            None => None,
        };
        let preload_percent = ring_stats.as_ref().map(|s| s.preload_percent);
        let upstream_speed_bps = meter
            .map(|m| m.sample_bps())
            .filter(|v| v.is_finite() && *v > 0.0);
        Ok(crate::diagnostics::SessionHealthResponse {
            alive,
            error,
            failure_kind,
            playback_mode: guard.playback_mode.as_str().to_string(),
            seek_offset_seconds: guard.seek_offset_seconds,
            ring_stats,
            preload_percent,
            upstream_speed_bps,
        })
    }

    pub async fn seek_or_switch_track(
        &self,
        session_id: &str,
        position_seconds: f64,
        audio_stream_index: Option<usize>,
        dv_p7_convert: Option<bool>,
        night_mode: Option<bool>,
        audio_offset_ms: Option<i32>,
    ) -> Result<SessionResponse, ApiError> {
        let arc = self.find_session(session_id).await?;
        let base_url = self.base_url.lock().await.clone();

        // Determine whether we can satisfy this seek from the in-memory ring buffer without restarting ffmpeg.
        let (
            seek_clamped,
            new_audio_idx,
            new_dv_convert,
            new_night_mode,
            new_audio_offset_ms,
            new_playback_mode,
            next_gen,
            url,
            headers,
            audio_fallback,
            probe,
            new_ring,
            old_ring,
        ) = {
            let mut guard = arc.lock().await;
            let seek_clamped = position_seconds.max(0.0);
            let new_audio_idx = match audio_stream_index {
                Some(idx) => pick_audio_index(&guard.probe, Some(idx), ""),
                None => guard.selected_audio_stream_index,
            };
            let new_dv_convert = dv_p7_convert.unwrap_or(guard.dv_p7_convert);
            let new_night_mode = night_mode.unwrap_or(guard.night_mode);
            let new_audio_offset_ms = audio_offset_ms
                .unwrap_or(guard.audio_offset_ms)
                .clamp(-500, 500);

            let track_changed = new_audio_idx != guard.selected_audio_stream_index
                || new_dv_convert != guard.dv_p7_convert
                || new_night_mode != guard.night_mode
                || new_audio_offset_ms != guard.audio_offset_ms;

            // In-buffer instant seek when already remuxing and target timestamp is in RAM.
            if !track_changed && guard.playback_mode != PlaybackMode::Direct {
                if let Some(ring) = guard.active_ring() {
                    if ring
                        .contains_timestamp(seek_clamped, guard.seek_offset_seconds)
                        .await
                    {
                        let stats = Some(ring.stats().await);
                        return Ok(build_session_response(
                            &base_url,
                            &guard.id,
                            &guard.url,
                            &guard.headers,
                            guard.generation,
                            guard.seek_offset_seconds,
                            guard.selected_audio_stream_index,
                            guard.night_mode,
                            guard.dv_p7_convert,
                            guard.audio_offset_ms,
                            guard.playback_mode,
                            true,
                            self.tools.dovi_rpu_available,
                            guard.probe.clone(),
                            guard.ffmpeg_command.clone(),
                            stats,
                        ));
                    }
                }
            }

            let video = guard.probe.video.as_ref().ok_or_else(|| {
                ApiError::unprocessable("no_video_stream", NO_VIDEO_STREAM_MESSAGE)
            })?;
            let audio = new_audio_idx
                .and_then(|idx| guard.probe.audio_streams.iter().find(|a| a.stream_index == idx));
            let new_playback_mode = classify_playback_mode(
                &guard.url,
                guard.probe.format_name.as_deref(),
                video,
                audio,
                new_night_mode,
                new_audio_offset_ms,
            );

            // Kill previous ffmpeg and cancel its ring buffer immediately so PUT backpressure unblocks.
            if let Some(mut old_proc) = guard.process.take() {
                old_proc.kill_all().await;
            }
            let cur_gen = guard.generation;
            let old_ring = guard.rings.remove(&cur_gen);
            if let Some(ref r) = old_ring {
                r.clear_and_cancel().await;
            }

            if new_playback_mode == PlaybackMode::Direct {
                self.upstream_meters.lock().await.remove(session_id);
                guard.generation += 1;
                guard.playback_mode = PlaybackMode::Direct;
                guard.seek_offset_seconds = 0.0;
                guard.selected_audio_stream_index = new_audio_idx;
                guard.night_mode = new_night_mode;
                guard.dv_p7_convert = new_dv_convert;
                guard.audio_offset_ms = new_audio_offset_ms;
                guard.ffmpeg_command = "direct_play_bypass (ffmpeg skipped)".to_string();
                return Ok(build_session_response(
                    &base_url,
                    &guard.id,
                    &guard.url,
                    &guard.headers,
                    guard.generation,
                    0.0,
                    guard.selected_audio_stream_index,
                    guard.night_mode,
                    guard.dv_p7_convert,
                    guard.audio_offset_ms,
                    PlaybackMode::Direct,
                    false,
                    self.tools.dovi_rpu_available,
                    guard.probe.clone(),
                    guard.ffmpeg_command.clone(),
                    None,
                ));
            }

            self.tools.require_ffmpeg()?;

            let next_gen = guard.generation + 1;
            let new_ring = HlsRingBuffer::new(self.ring_config.read().await.clone());
            guard.rings.insert(next_gen, new_ring.clone());

            (
                seek_clamped,
                new_audio_idx,
                new_dv_convert,
                new_night_mode,
                new_audio_offset_ms,
                new_playback_mode,
                next_gen,
                guard.url.clone(),
                guard.headers.clone(),
                guard.audio_fallback.clone(),
                guard.probe.clone(),
                new_ring,
                old_ring,
            )
        };
        drop(old_ring);
        new_ring
            .set_stream_bitrate(crate::diagnostics::estimate_required_bps(&probe))
            .await;

        let video = probe.video.as_ref().ok_or_else(|| {
            ApiError::unprocessable("no_video_stream", NO_VIDEO_STREAM_MESSAGE)
        })?;
        let audio = new_audio_idx
            .and_then(|idx| probe.audio_streams.iter().find(|a| a.stream_index == idx));

        let ingest_base = self.ingest_base_url.lock().await.clone();
        let put_base = format!(
            "{ingest_base}/internal/hls/{session_id}/g/{next_gen}/{}",
            new_ring.token()
        );
        let next_input_url = remux_input_url(&base_url, &url, session_id, next_gen, new_ring.token());
        let _ = self.install_upstream_meter(session_id).await;
        let mut new_proc = spawn_remux_with_tls(
            &self.tools,
            RemuxConfig {
                url: &next_input_url,
                headers: &headers,
                output: RemuxOutput::HttpPut(&put_base),
                seek_seconds: seek_clamped,
                video,
                audio,
                audio_fallback: &audio_fallback,
                night_mode: new_night_mode,
                convert_dv_p7: new_dv_convert,
                dovi_rpu_available: self.tools.dovi_rpu_available,
                audio_offset_ms: new_audio_offset_ms,
            },
            self.allow_insecure_tls_fallback(),
        )?;

        let startup_timeout = if crate::debrid::is_torrserver_stream_url(&url) {
            Duration::from_secs(75)
        } else {
            Duration::from_secs(30)
        };
        if let Err(err) =
            wait_for_initial_hls_ring(&new_ring, &mut new_proc, startup_timeout).await
        {
            new_proc.kill_all().await;
            new_ring.clear_and_cancel().await;
            self.upstream_meters.lock().await.remove(session_id);
            let mut guard = arc.lock().await;
            guard.rings.remove(&next_gen);
            return Err(err);
        }

        let ffmpeg_command = new_proc.command_summary.clone();
        let ring_stats = Some(new_ring.stats().await);
        {
            let mut guard = arc.lock().await;
            guard.generation = next_gen;
            guard.playback_mode = new_playback_mode;
            guard.seek_offset_seconds = seek_clamped;
            guard.selected_audio_stream_index = new_audio_idx;
            guard.night_mode = new_night_mode;
            guard.dv_p7_convert = new_dv_convert;
            guard.audio_offset_ms = new_audio_offset_ms;
            guard.ffmpeg_command = ffmpeg_command.clone();
            guard.process = Some(new_proc);
        }

        Ok(build_session_response(
            &base_url,
            session_id,
            &url,
            &headers,
            next_gen,
            seek_clamped,
            new_audio_idx,
            new_night_mode,
            new_dv_convert,
            new_audio_offset_ms,
            new_playback_mode,
            false,
            self.tools.dovi_rpu_available,
            probe,
            ffmpeg_command,
            ring_stats,
        ))
    }

    pub async fn get_ring_for_put(
        &self,
        session_id: &str,
        generation: u64,
        token: &str,
    ) -> Result<Arc<HlsRingBuffer>, ApiError> {
        let arc = self.find_session(session_id).await?;
        let guard = arc.lock().await;
        let ring = guard.rings.get(&generation).cloned().ok_or_else(|| {
            ApiError::not_found("ring_not_found", "HLS ring generation not active.")
        })?;
        if !ring.verify_token(token) {
            return Err(ApiError::forbidden("invalid_ring_token", "Invalid internal PUT token."));
        }
        Ok(ring)
    }

    async fn install_upstream_meter(
        &self,
        session_id: &str,
    ) -> crate::upstream_meter::SharedSpeedMeter {
        let meter = Arc::new(crate::upstream_meter::UpstreamSpeedMeter::new());
        self.upstream_meters
            .lock()
            .await
            .insert(session_id.to_string(), meter.clone());
        meter
    }

    /// Validates a generation ring token and returns the session's upstream byte meter.
    pub async fn upstream_meter_for(
        &self,
        session_id: &str,
        generation: u64,
        token: &str,
    ) -> Result<crate::upstream_meter::SharedSpeedMeter, ApiError> {
        let _ring = self.get_ring_for_put(session_id, generation, token).await?;
        let mut map = self.upstream_meters.lock().await;
        Ok(map
            .entry(session_id.to_string())
            .or_insert_with(|| Arc::new(crate::upstream_meter::UpstreamSpeedMeter::new()))
            .clone())
    }

    #[allow(dead_code)]
    pub async fn get_hls_bytes(
        &self,
        session_id: &str,
        generation: Option<u64>,
        filename: &str,
    ) -> Result<Bytes, ApiError> {
        self.get_hls_bytes_wait(session_id, generation, filename, Duration::ZERO)
            .await
    }

    /// Reads an in-memory HLS asset. For a missing segment, waits up to `wait` for
    /// ffmpeg to commit it instead of returning an immediate 404 to AVPlayer.
    pub async fn get_hls_bytes_wait(
        &self,
        session_id: &str,
        generation: Option<u64>,
        filename: &str,
        wait: Duration,
    ) -> Result<Bytes, ApiError> {
        if !is_safe_hls_filename(filename) {
            return Err(ApiError::bad_request(
                "invalid_filename",
                "Requested HLS filename is not allowed.",
            ));
        }
        let arc = self.find_session(session_id).await?;
        let (ring, still_active_gen, url, bit_rate, resolution) = {
            let guard = arc.lock().await;
            let gen = generation.unwrap_or(guard.generation);
            let res = guard.probe.video.as_ref().map(|v| (v.width, v.height));
            (
                guard.rings.get(&gen).cloned(),
                gen == guard.generation,
                guard.url.clone(),
                guard.probe.bit_rate.unwrap_or(8_000_000),
                res,
            )
        };
        let ring = ring.ok_or_else(|| {
            ApiError::not_found("ring_not_found", "HLS ring buffer is not available.")
        })?;

        if filename == "trick.m3u8" || filename == "iframes.m3u8" {
            let is_p2p = crate::debrid::is_torrserver_stream_url(&url);
            if !crate::hls_playlist::should_emit_iframe_playlist(&url, is_p2p, false) {
                return Err(ApiError::not_found(
                    "trick_play_disabled",
                    "I-frame trick play is skipped for single-connection or P2P origins.",
                ));
            }
            if filename == "trick.m3u8" {
                let master = crate::hls_playlist::synthesize_trick_play_master(
                    "playlist.m3u8",
                    "iframes.m3u8",
                    bit_rate,
                    resolution,
                    true,
                )
                .ok_or_else(|| {
                    ApiError::not_found("trick_play_disabled", "I-frame trick play unavailable.")
                })?;
                return Ok(Bytes::from(master));
            }
            let pl = ring.get_file_wait("playlist.m3u8", wait).await.ok_or_else(|| {
                ApiError::not_found("playlist_not_ready", "Media playlist is not ready yet.")
            })?;
            let iframe_pl =
                crate::hls_playlist::build_iframe_media_playlist(&String::from_utf8_lossy(&pl))
                    .ok_or_else(|| {
                        ApiError::not_found(
                            "iframe_playlist_unavailable",
                            "No segments committed yet for I-frame playlist.",
                        )
                    })?;
            return Ok(Bytes::from(iframe_pl));
        }

        ring.get_file_wait(filename, wait).await.ok_or_else(|| {
            if still_active_gen && !ring.is_cancelled() && filename.ends_with(".m4s") {
                // Segment is still being produced: tell AVPlayer to retry instead of
                // treating the stream as permanently gone.
                ApiError::service_unavailable(
                    "segment_not_ready",
                    format!("HLS segment '{filename}' is still buffering."),
                )
            } else {
                ApiError::not_found(
                    "segment_not_found",
                    format!("HLS asset '{filename}' is not available in memory yet."),
                )
            }
        })
    }

    /// Stores a converted WebVTT subtitle strictly in RAM inside the active session.
    pub async fn store_ram_subtitle(
        &self,
        session_id: &str,
        sub_id: &str,
        bytes: Bytes,
    ) -> Result<(), ApiError> {
        let arc = self.find_session(session_id).await?;
        let mut guard = arc.lock().await;
        // Bound RAM subtitles per session to prevent unbounded growth on repeated drops.
        if guard.ram_subtitles.len() >= 12 {
            if let Some(oldest) = guard.ram_subtitles.keys().next().cloned() {
                guard.ram_subtitles.remove(&oldest);
            }
        }
        guard.ram_subtitles.insert(sub_id.to_string(), bytes);
        Ok(())
    }

    pub async fn get_ram_subtitle(
        &self,
        session_id: &str,
        sub_id: &str,
    ) -> Result<Bytes, ApiError> {
        let arc = self.find_session(session_id).await?;
        let guard = arc.lock().await;
        guard.ram_subtitles.get(sub_id).cloned().ok_or_else(|| {
            ApiError::not_found("ram_subtitle_not_found", "In-memory subtitle not found.")
        })
    }

    pub async fn get_or_extract_subtitle_vtt(
        &self,
        session_id: &str,
        stream_index: usize,
    ) -> Result<PathBuf, ApiError> {
        let arc = self.find_session(session_id).await?;
        let (url, headers, output_path, sub_lock) = {
            let mut guard = arc.lock().await;
            let track = guard
                .probe
                .subtitle_streams
                .iter()
                .find(|s| s.stream_index == stream_index)
                .ok_or_else(|| {
                    ApiError::not_found(
                        "subtitle_not_found",
                        format!("Subtitle stream {stream_index} does not exist."),
                    )
                })?;
            if !track.is_text_based {
                return Err(ApiError::unprocessable(
                    "image_subtitle_unsupported",
                    format!(
                        "Subtitle codec '{}' is image-based (e.g. PGS/VobSub) and cannot be converted directly to WebVTT.",
                        track.codec
                    ),
                ));
            }
            let _ = std::fs::create_dir_all(&guard.sub_dir);
            let output_path = guard.sub_dir.join(format!("sub_{stream_index}.vtt"));
            let lock = guard
                .sub_locks
                .entry(stream_index)
                .or_insert_with(|| Arc::new(Mutex::new(())))
                .clone();
            (guard.url.clone(), guard.headers.clone(), output_path, lock)
        };

        let _sub_guard = sub_lock.lock().await;
        if tokio::fs::try_exists(&output_path).await.unwrap_or(false) {
            return Ok(output_path);
        }

        extract_subtitle_vtt(&self.tools, &url, &headers, stream_index, &output_path).await?;
        Ok(output_path)
    }

    pub async fn delete_session(&self, session_id: &str) -> Result<(), ApiError> {
        let maybe_arc = self.sessions.lock().await.remove(session_id);
        let Some(arc) = maybe_arc else {
            return Err(ApiError::not_found(
                "session_not_found",
                format!("No active session '{session_id}'."),
            ));
        };
        self.upstream_meters.lock().await.remove(session_id);
        Self::teardown_session(arc).await;
        Ok(())
    }

    pub async fn cleanup_all(&self) {
        let drained: Vec<Arc<Mutex<SessionInner>>> = {
            let mut map = self.sessions.lock().await;
            map.drain().map(|(_, v)| v).collect()
        };
        self.upstream_meters.lock().await.clear();
        for arc in drained {
            Self::teardown_session(arc).await;
        }
    }

    pub async fn remove_root_temp_dir(&self) {
        self.cleanup_all().await;
        let _ = tokio::fs::remove_dir_all(&self.root_temp_dir).await;
    }

    async fn find_session(&self, session_id: &str) -> Result<Arc<Mutex<SessionInner>>, ApiError> {
        self.sessions
            .lock()
            .await
            .get(session_id)
            .cloned()
            .ok_or_else(|| {
                ApiError::not_found(
                    "session_not_found",
                    format!("No active session '{session_id}'."),
                )
            })
    }

    async fn teardown_session(arc: Arc<Mutex<SessionInner>>) {
        let (rings, sub_dir) = {
            let mut guard = arc.lock().await;
            if let Some(mut proc) = guard.process.take() {
                proc.kill_all().await;
            }
            let rings: Vec<Arc<HlsRingBuffer>> = guard.rings.drain().map(|(_, r)| r).collect();
            (rings, guard.sub_dir.clone())
        };
        for ring in rings {
            ring.clear_and_cancel().await;
        }
        let _ = tokio::fs::remove_dir_all(sub_dir).await;
    }
}

fn next_session_id() -> String {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let seq = SESSION_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("s{ts:x}-{seq}")
}

fn lang_family(tag: &str) -> &str {
    match tag {
        "en" | "eng" | "english" => "en",
        "ja" | "jpn" | "jp" | "japanese" => "ja",
        "es" | "spa" | "spanish" => "es",
        "fr" | "fre" | "fra" | "french" => "fr",
        "de" | "ger" | "deu" | "german" => "de",
        "hi" | "hin" | "hindi" => "hi",
        "ar" | "ara" | "arabic" => "ar",
        "pt" | "por" | "portuguese" => "pt",
        "it" | "ita" | "italian" => "it",
        "ko" | "kor" | "korean" => "ko",
        "zh" | "chi" | "zho" | "chinese" => "zh",
        "ru" | "rus" | "russian" => "ru",
        "tr" | "tur" | "turkish" => "tr",
        "pl" | "pol" | "polish" => "pl",
        "nl" | "dut" | "nld" | "dutch" => "nl",
        "sv" | "swe" | "swedish" => "sv",
        "no" | "nor" | "nb" | "nob" | "norwegian" => "no",
        "da" | "dan" | "danish" => "da",
        "fi" | "fin" | "finnish" => "fi",
        "cs" | "cze" | "ces" | "czech" => "cs",
        "el" | "gre" | "ell" | "greek" => "el",
        "he" | "heb" | "hebrew" => "he",
        "th" | "tha" | "thai" => "th",
        "vi" | "vie" | "vietnamese" => "vi",
        "uk" | "ukr" | "ukrainian" => "uk",
        "ro" | "rum" | "ron" | "romanian" => "ro",
        "hu" | "hun" | "hungarian" => "hu",
        other => other,
    }
}

fn audio_matches_language(audio: &crate::probe::AudioStreamInfo, preferred: &str) -> bool {
    let pref = preferred.trim().to_ascii_lowercase();
    if pref.is_empty() || pref == "any" {
        return false;
    }
    let Some(lang) = audio.language.as_deref() else {
        return false;
    };
    let lang = lang.trim().to_ascii_lowercase();
    if lang.is_empty() {
        return false;
    }
    lang == pref || lang_family(&lang) == lang_family(&pref)
}

fn pick_best_audio<'a>(
    streams: impl Iterator<Item = &'a crate::probe::AudioStreamInfo>,
) -> Option<usize> {
    let streams: Vec<&crate::probe::AudioStreamInfo> = streams.collect();
    if let Some(a) = streams
        .iter()
        .find(|a| a.is_default && a.is_atmos && a.codec == "eac3")
    {
        return Some(a.stream_index);
    }
    if let Some(a) = streams.iter().find(|a| a.is_atmos && a.codec == "eac3") {
        return Some(a.stream_index);
    }
    if let Some(a) = streams.iter().find(|a| a.is_default) {
        return Some(a.stream_index);
    }
    streams.first().map(|a| a.stream_index)
}

pub(crate) fn pick_audio_index(
    probe: &ProbeReport,
    requested: Option<usize>,
    preferred_lang: &str,
) -> Option<usize> {
    if let Some(req) = requested {
        if probe.audio_streams.iter().any(|a| a.stream_index == req) {
            return Some(req);
        }
    }
    if let Some(idx) = pick_best_audio(
        probe
            .audio_streams
            .iter()
            .filter(|a| audio_matches_language(a, preferred_lang)),
    ) {
        return Some(idx);
    }
    pick_best_audio(probe.audio_streams.iter())
}

#[allow(clippy::too_many_arguments)]
fn build_session_response(
    base_url: &str,
    session_id: &str,
    upstream_url: &str,
    headers: &HashMap<String, String>,
    generation: u64,
    seek_offset_seconds: f64,
    selected_audio_stream_index: Option<usize>,
    night_mode: bool,
    dv_p7_convert: bool,
    audio_offset_ms: i32,
    playback_mode: PlaybackMode,
    reused_buffer: bool,
    dovi_rpu_available: bool,
    probe: ProbeReport,
    ffmpeg_command: String,
    ring_stats: Option<RingStats>,
) -> SessionResponse {
    let (playlist_url, stable_playlist_url) = if playback_mode == PlaybackMode::Direct {
        let direct = if headers.is_empty() {
            upstream_url.to_string()
        } else {
            let hdr_json = serde_json::to_string(headers).unwrap_or_default();
            format!(
                "{base_url}/hls-proxy?url={}&headers={}",
                encode_query(upstream_url),
                encode_query(&hdr_json)
            )
        };
        (direct.clone(), direct)
    } else {
        (
            format!("{base_url}/hls/{session_id}/g/{generation}/playlist.m3u8"),
            format!("{base_url}/hls/{session_id}/playlist.m3u8"),
        )
    };

    let required_bps = crate::diagnostics::estimate_required_bps(&probe);
    let target_bps = required_bps.map(|b| b * 1.5);

    SessionResponse {
        session_id: session_id.to_string(),
        generation,
        playlist_url,
        stable_playlist_url,
        seek_offset_seconds,
        selected_audio_stream_index,
        night_mode,
        dv_p7_convert,
        audio_offset_ms,
        playback_mode: playback_mode.as_str().to_string(),
        reused_buffer,
        dovi_rpu_available,
        required_bps,
        target_bps,
        probe,
        ffmpeg_command,
        ring_stats,
    }
}

/// Builds the ffmpeg input URL. Remote HTTP/Debrid URLs route through the local
/// byte-counting pass-through; local files and TorrServer P2P stay direct because
/// their throughput comes from filesystem reads / TorrServer stats instead.
pub fn remux_input_url(
    base_url: &str,
    raw_url: &str,
    session_id: &str,
    generation: u64,
    token: &str,
) -> String {
    if crate::diagnostics::is_local_file_url(raw_url)
        || crate::debrid::is_torrserver_stream_url(raw_url)
        || !crate::probe::is_http_url(raw_url)
    {
        raw_url.to_string()
    } else {
        format!(
            "{base_url}/internal/upstream/{session_id}/g/{generation}/{token}?url={}",
            encode_query(raw_url)
        )
    }
}

pub async fn wait_for_initial_hls_ring(
    ring: &HlsRingBuffer,
    proc: &mut RemuxProcess,
    timeout: Duration,
) -> Result<(), ApiError> {
    let deadline = tokio::time::Instant::now() + timeout;
    let cancel = ring.cancel_token();

    tokio::select! {
        _ = ring.wait_until_ready() => Ok(()),
        _ = cancel.cancelled() => Err(ApiError::bad_gateway(
            "remux_cancelled",
            "Remux session was cancelled before initial fMP4 HLS segments arrived.",
        )),
        maybe_status = proc.wait_for_exit() => {
            if let Some(status) = maybe_status {
                if status.success() {
                    // Brief grace window for in-flight loopback PUT handlers to finish committing.
                    let drain = tokio::time::timeout(
                        Duration::from_secs(3),
                        ring.wait_until_ready(),
                    )
                    .await;
                    if drain.is_ok() {
                        return Ok(());
                    }
                    let committed = ring.committed_filenames().await;
                    let tail = sanitize_presigned_urls(&proc.read_stderr_tail(600));
                    let reason = if tail.is_empty() {
                        format!("ffmpeg exited cleanly ({status}) before emitting initial fMP4 HLS segments (committed={committed:?}).")
                    } else {
                        format!("ffmpeg exited cleanly ({status}) before emitting initial fMP4 HLS segments (committed={committed:?}): {tail}")
                    };
                    proc.log_failure_context(&reason);
                    return Err(ApiError::bad_gateway("ffmpeg_failed", reason));
                }
                // Let the async stderr collector drain any final lines written just before exit.
                tokio::time::sleep(Duration::from_millis(50)).await;
                let tail = sanitize_presigned_urls(&proc.read_stderr_tail(600));
                let reason = if tail.is_empty() {
                    format!("ffmpeg exited with {status}")
                } else {
                    format!("ffmpeg exited with {status}: {tail}")
                };
                proc.log_failure_context(&reason);
                return Err(ApiError::bad_gateway("ffmpeg_failed", reason));
            }
            let reason = "ffmpeg child process terminated unexpectedly before emitting segments.".to_string();
            proc.log_failure_context(&reason);
            Err(ApiError::bad_gateway("ffmpeg_failed", reason))
        }
        _ = tokio::time::sleep_until(deadline) => {
            let tail = sanitize_presigned_urls(&proc.read_stderr_tail(600));
            let reason = if tail.is_empty() {
                "Timed out waiting for ffmpeg to emit the first fMP4 HLS segments into memory.".to_string()
            } else {
                format!("Timed out waiting for ffmpeg to emit the first fMP4 HLS segments into memory: {tail}")
            };
            proc.log_failure_context(&reason);
            Err(ApiError::bad_gateway("remux_startup_timeout", reason))
        }
    }
}

pub fn is_safe_hls_filename(name: &str) -> bool {
    if name.is_empty() || name.contains("..") || name.contains('/') || name.contains('\\') {
        return false;
    }
    let allowed_ext = name.ends_with(".m3u8") || name.ends_with(".m4s") || name.ends_with(".mp4");
    allowed_ext
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}
