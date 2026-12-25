use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::body::Bytes;
use serde::Serialize;
use tokio::sync::{Notify, RwLock};

/// Lightweight cancellation token built on `AtomicBool` + `Notify` so we do not
/// need extra `tokio-util` features for offline builds.
#[derive(Clone, Default)]
pub struct CancelToken {
    cancelled: Arc<AtomicBool>,
    notify: Arc<Notify>,
}

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        if !self.cancelled.swap(true, Ordering::SeqCst) {
            self.notify.notify_waiters();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    pub async fn cancelled(&self) {
        loop {
            let notified = self.notify.notified();
            if self.is_cancelled() {
                return;
            }
            notified.await;
        }
    }
}

/// RAM-budget-driven ring configuration.
#[derive(Debug, Clone)]
pub struct RingConfig {
    /// Total RAM budget for the in-memory HLS ring (segments + pinned init/playlists).
    pub max_bytes: usize,
    /// Percentage (5..=35) of the RAM ring kept behind the playhead for instant rewind.
    pub rewind_percent: u8,
    /// AVPlayer preferred forward buffer duration (seconds) mirrored for diagnostics.
    pub forward_buffer_sec: u64,
    /// Keep filling the RAM ring while the player is paused until the budget is full.
    pub prebuffer_while_paused: bool,
}

impl Default for RingConfig {
    fn default() -> Self {
        Self {
            max_bytes: 1024 * 1024 * 1024, // 1024 MB per session
            rewind_percent: 15,
            forward_buffer_sec: 90,
            prebuffer_while_paused: true,
        }
    }
}

/// Forward pacing starts to pause once buffered bytes reach this share of the budget.
pub const RAM_PACING_FILL_PERCENT: usize = 92;
/// Once paused for a full ring, ingest resumes promptly once usage drops to this share
/// (prevents `Full`/`Empty` thrashing around the 92% threshold).
pub const RAM_PACING_RESUME_PERCENT: usize = 78;
/// Generous segment safety cap so low-bitrate streams can fill the user's RAM budget.
pub const MAX_RING_SEGMENTS: usize = 600;
/// Safe minimum footprint for dynamically sized rings (bytes).
#[cfg(test)]
pub const MIN_DYNAMIC_RING_BYTES: usize = 64 * 1024 * 1024;
/// Target buffered seconds used to scale the active ring budget from probed bitrate.
#[cfg(test)]
pub const DYNAMIC_RING_TARGET_SECONDS: f64 = 90.0;

/// Scales the active RAM ring budget from the probed stream bitrate (bytes/sec),
/// strictly clamped between [`MIN_DYNAMIC_RING_BYTES`] and the user's configured
/// RAM buffer cap. Unknown/invalid bitrate falls back to the configured cap.
#[cfg(test)]
pub fn compute_dynamic_ring_target_bytes(
    bitrate_bytes_per_sec: Option<f64>,
    configured_cap_bytes: usize,
) -> usize {
    let cap = configured_cap_bytes;
    if cap == 0 {
        return 0;
    }
    let floor = MIN_DYNAMIC_RING_BYTES.min(cap);
    let Some(bps) = bitrate_bytes_per_sec else {
        return cap;
    };
    if !bps.is_finite() || bps <= 0.0 {
        return cap;
    }
    let desired = bps * DYNAMIC_RING_TARGET_SECONDS;
    if !desired.is_finite() || desired <= floor as f64 {
        return floor;
    }
    if desired >= cap as f64 {
        return cap;
    }
    desired as usize
}
/// Minimum completed segments kept behind the playhead for instant rewind and
/// to cover AVPlayer prefetching slightly out of order.
pub const MIN_REWIND_SEGMENTS: usize = 2;
/// Minimum buffered segments ahead of the playhead before RAM pacing or memory
/// pressure is allowed to pause new ffmpeg PUTs (~36s at 6s segments).
pub const MIN_FORWARD_SEGMENTS: usize = 6;
/// Startup preload target: buffered seconds needed for a smooth first frame.
pub const STARTUP_TARGET_BUFFER_SECONDS: f64 = 12.0;

/// Startup preload percentage: `buffered_seconds / target_seconds`, clamped 0...100.
pub fn compute_startup_preload_percent(buffered_seconds: f64, target_seconds: f64) -> f64 {
    if !buffered_seconds.is_finite()
        || buffered_seconds <= 0.0
        || !target_seconds.is_finite()
        || target_seconds <= 0.0
    {
        return 0.0;
    }
    ((buffered_seconds / target_seconds) * 100.0).clamp(0.0, 100.0)
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct RingStats {
    pub buffered_segments: usize,
    pub init_bytes: usize,
    pub total_bytes: usize,
    pub buffer_limit_bytes: usize,
    pub ram_buffered_seconds: f64,
    pub startup_target_seconds: f64,
    pub preload_percent: f64,
    pub prebuffer_while_paused: bool,
    pub paused_ahead: bool,
    pub memory_pressure: bool,
    pub highest_requested_seg: u64,
    pub highest_committed_seg: Option<u64>,
    pub pacing_pauses: u64,
    pub evicted_segments: u64,
    pub full_waits: u64,
    pub empty_waits: u64,
    pub overflow_evictions: u64,
    pub committed_segments: u64,
    pub endlist_received: bool,
}

struct RingInner {
    config: RingConfig,
    inits: HashMap<String, Bytes>,
    playlists: HashMap<String, Bytes>,
    /// Keyed by filename (`seg_00000.m4s`, `seg_0_00000.m4s`, `seg_audio_0_00000.m4s`)
    /// so single-stream and multi-audio `-var_stream_map` segments never collide.
    segments: HashMap<String, (u64, Bytes)>,
    highest_requested_seg: u64,
    has_client_request: bool,
    total_bytes: usize,
    endlist_received: bool,
    pacing_pauses: u64,
    pacing_waiters: usize,
    evicted_segments: u64,
    full_waits: u64,
    empty_waits: u64,
    overflow_evictions: u64,
    committed_segments: u64,
    stream_bitrate_bps: Option<f64>,
    target_max_bytes: usize,
    paused_for_full: bool,
    logged_first_init: bool,
    memory_pressure: bool,
}

impl RingInner {
    fn new(config: RingConfig) -> Self {
        // Respect the user's explicit RAM Buffer cap directly rather than silently
        // shrinking it down to 90s of bitrate (e.g. 217 MB on a 20.3 Mbps stream).
        let target_max_bytes = config.max_bytes;
        Self {
            config,
            inits: HashMap::new(),
            playlists: HashMap::new(),
            segments: HashMap::new(),
            highest_requested_seg: 0,
            has_client_request: false,
            total_bytes: 0,
            endlist_received: false,
            pacing_pauses: 0,
            pacing_waiters: 0,
            evicted_segments: 0,
            full_waits: 0,
            empty_waits: 0,
            overflow_evictions: 0,
            committed_segments: 0,
            stream_bitrate_bps: None,
            target_max_bytes,
            paused_for_full: false,
            logged_first_init: false,
            memory_pressure: false,
        }
    }
}

pub struct HlsRingBuffer {
    token: String,
    inner: RwLock<RingInner>,
    notify: Notify,
    cancel: CancelToken,
}

impl HlsRingBuffer {
    pub fn new(config: RingConfig) -> Arc<Self> {
        Arc::new(Self {
            token: generate_secret_token(),
            inner: RwLock::new(RingInner::new(config)),
            notify: Notify::new(),
            cancel: CancelToken::new(),
        })
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    #[allow(dead_code)]
    pub fn cancel_token(&self) -> CancelToken {
        self.cancel.clone()
    }

    pub fn verify_token(&self, candidate: &str) -> bool {
        constant_time_eq(self.token.as_bytes(), candidate.as_bytes())
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    #[allow(dead_code)]
    pub async fn config(&self) -> RingConfig {
        self.inner.read().await.config.clone()
    }

    /// Records the probed stream bitrate (bytes/sec) for diagnostics while strictly
    /// honoring the user's explicit configured RAM buffer cap (`config.max_bytes`).
    pub async fn set_stream_bitrate(&self, bitrate_bytes_per_sec: Option<f64>) {
        let mut inner = self.inner.write().await;
        inner.stream_bitrate_bps = bitrate_bytes_per_sec;
        inner.target_max_bytes = inner.config.max_bytes;
        self.evict_locked(&mut inner);
        drop(inner);
        self.notify.notify_waiters();
    }

    /// Live hot-reload: replaces the RAM budget / rewind percentage and immediately
    /// evicts excess behind-playhead segments, then wakes any paused `ffmpeg` PUT waiter.
    pub async fn update_config(&self, new_config: RingConfig) {
        let mut inner = self.inner.write().await;
        inner.target_max_bytes = new_config.max_bytes;
        inner.config = new_config;
        self.evict_locked(&mut inner);
        drop(inner);
        self.notify.notify_waiters();
    }

    /// macOS memory-pressure guard: pauses ahead-buffering and trims behind-playhead
    /// segments down to the minimum safe window. Resume with `active = false`.
    pub async fn set_memory_pressure(&self, active: bool) {
        let mut inner = self.inner.write().await;
        inner.memory_pressure = active;
        if active {
            self.evict_locked(&mut inner);
        }
        drop(inner);
        self.notify.notify_waiters();
    }

    pub async fn clear_and_cancel(&self) {
        self.cancel.cancel();
        let mut inner = self.inner.write().await;
        inner.inits.clear();
        inner.playlists.clear();
        inner.segments.clear();
        inner.total_bytes = 0;
        self.notify.notify_waiters();
    }

    pub async fn stats(&self) -> RingStats {
        let inner = self.inner.read().await;
        let buffered_seconds = buffered_seconds_locked(&inner);
        RingStats {
            buffered_segments: inner.segments.len(),
            init_bytes: inner.inits.values().map(|b| b.len()).sum(),
            total_bytes: inner.total_bytes,
            buffer_limit_bytes: inner.target_max_bytes,
            ram_buffered_seconds: buffered_seconds,
            startup_target_seconds: STARTUP_TARGET_BUFFER_SECONDS,
            preload_percent: compute_startup_preload_percent(
                buffered_seconds,
                STARTUP_TARGET_BUFFER_SECONDS,
            ),
            prebuffer_while_paused: inner.config.prebuffer_while_paused,
            paused_ahead: inner.pacing_waiters > 0,
            memory_pressure: inner.memory_pressure,
            highest_requested_seg: inner.highest_requested_seg,
            highest_committed_seg: inner.segments.values().map(|(idx, _)| *idx).max(),
            pacing_pauses: inner.pacing_pauses,
            evicted_segments: inner.evicted_segments,
            full_waits: inner.full_waits,
            empty_waits: inner.empty_waits,
            overflow_evictions: inner.overflow_evictions,
            committed_segments: inner.committed_segments,
            endlist_received: inner.endlist_received,
        }
    }

    /// RAM-budget-driven backpressure with hysteresis and behind-playhead eviction first.
    ///
    /// Before pausing ingest or incrementing `full_waits`, evicts already-consumed
    /// segments behind `highest_requested_seg` down to `MIN_REWIND_SEGMENTS`. Pauses
    /// only when the segment is ahead of the playhead, at least `MIN_FORWARD_SEGMENTS`
    /// are buffered ahead, and either memory pressure is active or usage exceeds the
    /// high-water mark (`92%`). Once paused, resumes promptly at `<= 78%` or when the
    /// forward cushion dips below `MIN_FORWARD_SEGMENTS`.
    pub async fn wait_for_backpressure(&self, filename: &str) -> bool {
        let Some(seg_idx) = parse_segment_index(filename) else {
            return !self.cancel.is_cancelled();
        };

        let mut counted = false;
        loop {
            let notified = self.notify.notified();
            if self.cancel.is_cancelled() {
                if counted {
                    let mut inner = self.inner.write().await;
                    inner.pacing_waiters = inner.pacing_waiters.saturating_sub(1);
                    if inner.pacing_waiters == 0 {
                        inner.paused_for_full = false;
                    }
                }
                return false;
            }
            let should_wait = {
                let mut inner = self.inner.write().await;
                // Always free already-played segments behind `read_cursor` before pausing.
                self.evict_locked(&mut inner);

                let high_water =
                    inner.target_max_bytes.saturating_mul(RAM_PACING_FILL_PERCENT) / 100;
                let low_water =
                    inner.target_max_bytes.saturating_mul(RAM_PACING_RESUME_PERCENT) / 100;
                let ahead_of_player = seg_idx > inner.highest_requested_seg;
                let ahead_segments = inner
                    .segments
                    .values()
                    .filter(|(idx, _)| *idx > inner.highest_requested_seg)
                    .count();

                let over_cap = inner.total_bytes >= high_water
                    || inner.segments.len() >= MAX_RING_SEGMENTS;
                let below_resume = inner.total_bytes <= low_water
                    && inner.segments.len() < MAX_RING_SEGMENTS;

                if !ahead_of_player || ahead_segments < MIN_FORWARD_SEGMENTS {
                    inner.paused_for_full = false;
                    false
                } else if inner.memory_pressure {
                    true
                } else if inner.paused_for_full {
                    if below_resume {
                        inner.paused_for_full = false;
                        false
                    } else {
                        true
                    }
                } else if over_cap {
                    inner.paused_for_full = true;
                    true
                } else {
                    false
                }
            };
            if !should_wait {
                if counted {
                    let mut inner = self.inner.write().await;
                    inner.pacing_waiters = inner.pacing_waiters.saturating_sub(1);
                }
                return true;
            }
            if !counted {
                counted = true;
                let mut inner = self.inner.write().await;
                inner.pacing_waiters += 1;
                inner.pacing_pauses += 1;
                inner.full_waits += 1;
            }
            tokio::select! {
                _ = notified => {}
                _ = self.cancel.cancelled() => {
                    let mut inner = self.inner.write().await;
                    inner.pacing_waiters = inner.pacing_waiters.saturating_sub(1);
                    if inner.pacing_waiters == 0 {
                        inner.paused_for_full = false;
                    }
                    return false;
                }
                _ = tokio::time::sleep(Duration::from_millis(200)) => {}
            }
        }
    }

    /// Atomically commits a completed `PUT`/`POST` payload (`init*.mp4`, `*.m4s`, or `*.m3u8`).
    pub async fn commit_file(&self, filename: &str, data: Bytes) -> bool {
        if self.cancel.is_cancelled() {
            return false;
        }
        let mut inner = self.inner.write().await;
        if self.cancel.is_cancelled() {
            return false;
        }

        if filename.ends_with(".mp4") {
            if !inner.logged_first_init && !data.is_empty() {
                inner.logged_first_init = true;
                eprintln!("[hls-ring] received init segment: {filename} ({} bytes)", data.len());
            }
            if let Some(old) = inner.inits.insert(filename.to_string(), data.clone()) {
                inner.total_bytes = inner.total_bytes.saturating_sub(old.len());
            }
            inner.total_bytes = inner.total_bytes.saturating_add(data.len());
        } else if filename.ends_with(".m3u8") {
            let normalized = normalize_put_playlist(&data);
            if normalized
                .windows(14)
                .any(|w| w == b"#EXT-X-ENDLIST")
            {
                inner.endlist_received = true;
            }
            if let Some(old) = inner.playlists.insert(filename.to_string(), normalized.clone()) {
                inner.total_bytes = inner.total_bytes.saturating_sub(old.len());
            }
            inner.total_bytes = inner.total_bytes.saturating_add(normalized.len());
        } else if let Some(seg_idx) = parse_segment_index(filename) {
            if let Some((_, old)) = inner.segments.insert(filename.to_string(), (seg_idx, data.clone())) {
                inner.total_bytes = inner.total_bytes.saturating_sub(old.len());
            }
            inner.total_bytes = inner.total_bytes.saturating_add(data.len());
            inner.committed_segments += 1;
            self.evict_locked(&mut inner);
        } else {
            return false;
        }

        drop(inner);
        self.notify.notify_waiters();
        true
    }

    /// Reads an asset from memory, advancing `highest_requested_seg`, evicting old
    /// behind-playhead segments, and releasing waiting backpressure `PUT`s when
    /// `AVPlayer` advances and frees played segments.
    pub async fn get_file(&self, filename: &str) -> Option<Bytes> {
        if filename.ends_with(".mp4") {
            return self.inner.read().await.inits.get(filename).cloned();
        }
        if filename.ends_with(".m3u8") {
            let inner = self.inner.read().await;
            return inner.playlists.get(filename).cloned().or_else(|| {
                if filename == "playlist.m3u8" {
                    inner
                        .playlists
                        .get("master.m3u8")
                        .or_else(|| inner.playlists.get("stream_0.m3u8"))
                        .cloned()
                } else {
                    None
                }
            });
        }

        let mut inner = self.inner.write().await;
        let (seg_idx, data) = inner
            .segments
            .get(filename)
            .map(|(i, b)| (*i, b.clone()))?;

        let prev = inner.highest_requested_seg;
        let prev_evicted = inner.evicted_segments;
        inner.has_client_request = true;
        if seg_idx > inner.highest_requested_seg {
            inner.highest_requested_seg = seg_idx;
        }
        self.evict_locked(&mut inner);
        let should_notify = inner.highest_requested_seg > prev || inner.evicted_segments > prev_evicted;
        drop(inner);
        if should_notify {
            self.notify.notify_waiters();
        }
        Some(data)
    }

    /// Like `get_file`, but waits up to `wait` for a not-yet-committed segment to
    /// arrive from ffmpeg instead of returning `None` immediately. This prevents
    /// transient 404s to AVPlayer when upstream throughput dips briefly. Returns
    /// `None` on timeout, ring cancellation, or unknown/non-segment filename.
    pub async fn get_file_wait(&self, filename: &str, wait: Duration) -> Option<Bytes> {
        if let Some(bytes) = self.get_file(filename).await {
            return Some(bytes);
        }
        let seg_idx = parse_segment_index(filename)?;
        // If a newer segment of the same renditions already exists, this older
        // one was evicted from the rewind window: waiting cannot bring it back.
        let family = segment_family(filename);
        {
            let mut inner = self.inner.write().await;
            inner.empty_waits += 1;
            let newest_same_family = inner
                .segments
                .iter()
                .filter(|(name, _)| segment_family(name) == family)
                .map(|(_, (idx, _))| *idx)
                .max();
            if let Some(newest) = newest_same_family {
                if seg_idx < newest {
                    return None;
                }
            }
        }
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            let notified = self.notify.notified();
            if let Some(bytes) = self.get_file(filename).await {
                return Some(bytes);
            }
            if self.cancel.is_cancelled() {
                return None;
            }
            if tokio::time::Instant::now() >= deadline {
                return None;
            }
            tokio::select! {
                _ = notified => {}
                _ = self.cancel.cancelled() => return None,
                _ = tokio::time::sleep_until(deadline) => {
                    return self.get_file(filename).await;
                }
            }
        }
    }

    /// Returns `true` as soon as at least one `init*.mp4` file, at least one `.m3u8`
    /// playlist, and at least 1 completed `.m4s` segment are committed in memory.
    pub async fn is_initially_ready(&self) -> bool {
        let inner = self.inner.read().await;
        let has_init = inner.inits.values().any(|b| !b.is_empty());
        if !has_init {
            return false;
        }
        if inner.playlists.is_empty() {
            return false;
        }
        inner.segments.values().any(|(_, b)| !b.is_empty())
    }

    /// Returns once the ring reaches initial readiness (used inside `tokio::select!`).
    pub async fn wait_until_ready(&self) {
        loop {
            let notified = self.notify.notified();
            if self.is_initially_ready().await {
                return;
            }
            notified.await;
        }
    }

    /// Lists all committed filenames currently in memory (for diagnostics & tests).
    #[allow(dead_code)]
    pub async fn committed_filenames(&self) -> Vec<String> {
        let inner = self.inner.read().await;
        let mut names: Vec<String> = Vec::new();
        names.extend(inner.inits.keys().cloned());
        names.extend(inner.playlists.keys().cloned());
        names.extend(inner.segments.keys().cloned());
        names.sort();
        names
    }

    /// Returns `true` if `target_sec` falls inside a segment currently retained in memory
    /// (so `AVPlayer` can seek directly without restarting `ffmpeg`).
    pub async fn contains_timestamp(&self, target_sec: f64, seek_offset_sec: f64) -> bool {
        if target_sec < seek_offset_sec - 0.05 {
            return false;
        }
        let inner = self.inner.read().await;
        if inner.inits.is_empty() {
            return false;
        }
        let Some(pl) = inner
            .playlists
            .get("playlist.m3u8")
            .or_else(|| inner.playlists.get("stream_0.m3u8"))
        else {
            return false;
        };
        let local_target = (target_sec - seek_offset_sec).max(0.0);
        let text = String::from_utf8_lossy(pl);
        let mut cursor = 0.0f64;
        let mut pending_dur: Option<f64> = None;

        for raw in text.lines() {
            let line = raw.trim();
            if let Some(rest) = line.strip_prefix("#EXTINF:") {
                let num = rest.split(',').next().unwrap_or("").trim();
                pending_dur = num.parse::<f64>().ok().filter(|d| *d > 0.0 && d.is_finite());
            } else if !line.is_empty() && !line.starts_with('#') && line.ends_with(".m4s") {
                let dur = pending_dur.take().unwrap_or(6.0);
                let seg_start = cursor;
                let seg_end = cursor + dur;
                cursor = seg_end;
                if local_target >= seg_start - 0.01 && local_target < seg_end {
                    return inner.segments.contains_key(line);
                }
            }
        }
        false
    }

    /// Keeps `init*.mp4` pinned, retains up to `rewind_percent` of the RAM budget behind
    /// `read_cursor` for instant rewinds, and aggressively evicts already-played segments
    /// down to `MIN_REWIND_SEGMENTS` (~12s) whenever approaching the budget so ingest
    /// doesn't pause unnecessarily.
    ///
    /// **Critical invariant:** Under normal playback (`!memory_pressure`), this function
    /// NEVER evicts unread forward segments (`idx > active_idx`). Only macOS memory
    /// pressure may shed farthest-ahead segments as a last resort after behind-playhead
    /// segments are exhausted.
    fn evict_locked(&self, inner: &mut RingInner) {
        let max_bytes = inner.target_max_bytes;
        let threshold = max_bytes.saturating_mul(RAM_PACING_FILL_PERCENT) / 100;
        let active_idx = inner.highest_requested_seg;

        // 1. Evict already-consumed segments behind `read_cursor`.
        if inner.has_client_request {
            let behind_budget_pct = if inner.memory_pressure {
                0
            } else {
                inner.config.rewind_percent as usize
            };
            let behind_budget_bytes = max_bytes.saturating_mul(behind_budget_pct) / 100;
            let min_keep_behind = if inner.memory_pressure {
                1
            } else {
                MIN_REWIND_SEGMENTS
            };
            while let Some(key) = inner
                .segments
                .iter()
                .filter(|(_, (idx, _))| *idx < active_idx)
                .min_by_key(|(_, (idx, _))| *idx)
                .map(|(k, _)| k.clone())
            {
                let behind_bytes: usize = inner
                    .segments
                    .values()
                    .filter(|(i, _)| *i < active_idx)
                    .map(|(_, b)| b.len())
                    .sum();
                let behind_count = inner
                    .segments
                    .values()
                    .filter(|(i, _)| *i < active_idx)
                    .count();
                let can_trim = behind_count > min_keep_behind;
                let over_rewind_budget = can_trim && behind_bytes > behind_budget_bytes;
                // When nearing the ring limit, ALWAYS free played segments down to
                // `min_keep_behind` so unread forward playback never stalls!
                let approaching_limit = can_trim && inner.total_bytes >= threshold;
                let pressure_trim = inner.memory_pressure && behind_count > 1;
                if !(over_rewind_budget || approaching_limit || pressure_trim) {
                    break;
                }
                if let Some((_, b)) = inner.segments.remove(&key) {
                    inner.total_bytes = inner.total_bytes.saturating_sub(b.len());
                    inner.evicted_segments += 1;
                    if inner.memory_pressure {
                        inner.overflow_evictions += 1;
                    }
                }
            }
        }

        // 2. Hard memory cap: ALWAYS evict behind-playhead segments first.
        //    Under normal playback, NEVER drop unread forward segments (`idx > active_idx`) —
        //    let `wait_for_backpressure` pause ingest instead of discarding data AVPlayer needs!
        while inner.total_bytes > max_bytes && inner.segments.len() > 1 {
            let behind = inner
                .segments
                .iter()
                .filter(|(_, (idx, _))| *idx < active_idx)
                .min_by_key(|(_, (idx, _))| *idx)
                .map(|(k, _)| k.clone());
            let candidate = if inner.memory_pressure {
                behind.or_else(|| {
                    inner
                        .segments
                        .iter()
                        .filter(|(_, (idx, _))| *idx > active_idx)
                        .max_by_key(|(_, (idx, _))| *idx)
                        .map(|(k, _)| k.clone())
                })
            } else {
                behind
            };
            let Some(k) = candidate else { break };
            if let Some((_, b)) = inner.segments.remove(&k) {
                inner.total_bytes = inner.total_bytes.saturating_sub(b.len());
                inner.evicted_segments += 1;
                inner.overflow_evictions += 1;
            } else {
                break;
            }
        }
    }
}

/// Sums the durations of playlist segments currently retained in memory.
fn buffered_seconds_locked(inner: &RingInner) -> f64 {
    let Some(pl) = inner
        .playlists
        .get("playlist.m3u8")
        .or_else(|| inner.playlists.get("stream_0.m3u8"))
    else {
        return 0.0;
    };
    let text = String::from_utf8_lossy(pl);
    let mut total = 0.0f64;
    let mut pending_dur: Option<f64> = None;
    for raw in text.lines() {
        let line = raw.trim();
        if let Some(rest) = line.strip_prefix("#EXTINF:") {
            let num = rest.split(',').next().unwrap_or("").trim();
            pending_dur = num.parse::<f64>().ok().filter(|d| *d > 0.0 && d.is_finite());
        } else if !line.is_empty() && !line.starts_with('#') && line.ends_with(".m4s") {
            let dur = pending_dur.take().unwrap_or(6.0);
            if inner.segments.contains_key(line) {
                total += dur;
            }
        }
    }
    total
}

/// Returns the rendition prefix before the trailing segment number, e.g.
/// `seg_00012.m4s` -> `seg_`, `seg_audio_0_00003.m4s` -> `seg_audio_0_`.
fn segment_family(filename: &str) -> &str {
    match filename.strip_suffix(".m4s") {
        Some(stem) => stem.trim_end_matches(|c: char| c.is_ascii_digit()),
        None => filename,
    }
}

/// Parses trailing digits from names like `seg_00012.m4s` -> `Some(12)`.
pub fn parse_segment_index(filename: &str) -> Option<u64> {
    let stem = filename.strip_suffix(".m4s")?;
    let digits_rev: String = stem
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if digits_rev.is_empty() {
        return None;
    }
    let digits: String = digits_rev.chars().rev().collect();
    digits.parse::<u64>().ok()
}

/// Ensures playlists written by `ffmpeg -method PUT` always reference bare relative
/// filenames (`init.mp4`, `seg_00000.m4s`) even if `ffmpeg` embeds full internal PUT URLs.
fn normalize_put_playlist(raw: &Bytes) -> Bytes {
    let text = String::from_utf8_lossy(raw);
    if !text.contains("/internal/hls/") {
        return raw.clone();
    }
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        if let Some(pos) = line.find("URI=\"") {
            let start = pos + 5;
            if let Some(end_rel) = line[start..].find('"') {
                let end = start + end_rel;
                let uri = &line[start..end];
                let bare = uri.rsplit('/').next().unwrap_or(uri);
                out.push_str(&line[..start]);
                out.push_str(bare);
                out.push_str(&line[end..]);
                out.push('\n');
                continue;
            }
        }
        let trimmed = line.trim();
        if !trimmed.starts_with('#') && trimmed.contains("/internal/hls/") {
            let bare = trimmed.rsplit('/').next().unwrap_or(trimmed);
            out.push_str(bare);
            out.push('\n');
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    Bytes::from(out)
}

fn generate_secret_token() -> String {
    let mut buf = [0u8; 16];
    #[cfg(unix)]
    {
        if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
            use std::io::Read;
            let _ = f.read_exact(&mut buf);
            return buf.iter().map(|b| format!("{b:02x}")).collect();
        }
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let ptr = buf.as_ptr() as usize as u128;
    let mixed = nanos ^ (ptr << 17) ^ 0x9e37_79b9_7f4a_7c15_u128;
    format!("{mixed:032x}")
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}
