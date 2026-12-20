use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Instant;

/// Converts a byte delta over an elapsed window into bytes/sec.
pub fn window_bps(bytes_delta: u64, elapsed_secs: f64) -> f64 {
    if elapsed_secs > 0.0 && elapsed_secs.is_finite() && bytes_delta > 0 {
        bytes_delta as f64 / elapsed_secs
    } else {
        0.0
    }
}

/// Pushes one window sample into a 3-sample moving average and returns the average.
pub fn update_speed_history(
    history: &mut VecDeque<f64>,
    bytes_delta: u64,
    elapsed_secs: f64,
) -> f64 {
    let sample = window_bps(bytes_delta, elapsed_secs);
    crate::debrid::smooth_speed_3sample(history, sample)
}

struct MeterState {
    last_bytes: u64,
    last_at: Instant,
    history: VecDeque<f64>,
    last_average: f64,
}

/// Counts bytes read from the real upstream network through the local
/// pass-through handler and returns a 3-sample moving average in bytes/sec.
pub struct UpstreamSpeedMeter {
    bytes: AtomicU64,
    state: StdMutex<MeterState>,
}

impl Default for UpstreamSpeedMeter {
    fn default() -> Self {
        Self::new()
    }
}

impl UpstreamSpeedMeter {
    pub fn new() -> Self {
        Self {
            bytes: AtomicU64::new(0),
            state: StdMutex::new(MeterState {
                last_bytes: 0,
                last_at: Instant::now(),
                history: VecDeque::with_capacity(3),
                last_average: 0.0,
            }),
        }
    }

    pub fn record_bytes(&self, n: u64) {
        if n > 0 {
            self.bytes.fetch_add(n, Ordering::Relaxed);
        }
    }

    #[allow(dead_code)]
    pub fn reset(&self) {
        self.bytes.store(0, Ordering::Relaxed);
        if let Ok(mut st) = self.state.lock() {
            st.last_bytes = 0;
            st.last_at = Instant::now();
            st.history.clear();
            st.last_average = 0.0;
        }
    }

    #[allow(dead_code)]
    pub fn total_bytes(&self) -> u64 {
        self.bytes.load(Ordering::Relaxed)
    }

    /// Samples the total byte counter; updates the 3-sample average at most once
    /// per 200 ms window and returns the current smoothed value.
    pub fn sample_bps(&self) -> f64 {
        let Ok(mut st) = self.state.lock() else {
            return 0.0;
        };
        let now = Instant::now();
        let elapsed = now.duration_since(st.last_at).as_secs_f64();
        let total = self.bytes.load(Ordering::Relaxed);
        if elapsed >= 0.2 {
            let delta = total.saturating_sub(st.last_bytes);
            st.last_bytes = total;
            st.last_at = now;
            st.last_average = update_speed_history(&mut st.history, delta, elapsed);
        }
        st.last_average
    }
}

/// Shared handle stored per session.
pub type SharedSpeedMeter = Arc<UpstreamSpeedMeter>;
