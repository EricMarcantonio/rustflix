//! Progress pacing and throughput estimation.
//!
//! Both values are computed from an explicit `Instant`, so the estimators are unit-testable
//! without sleeping.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use rustflix_domain::DownloadProgress;

/// Width of the rolling window used for the throughput estimate.
pub const SPEED_WINDOW: Duration = Duration::from_secs(2);

/// Minimum spacing between two progress callbacks emitted by a transfer.
pub const PROGRESS_INTERVAL: Duration = Duration::from_millis(150);

/// Throughput over a rolling window of `(instant, cumulative bytes)` samples.
#[derive(Debug)]
pub struct SpeedMeter {
    window: Duration,
    samples: VecDeque<(Instant, u64)>,
}

impl SpeedMeter {
    pub fn new(window: Duration) -> Self {
        Self {
            window,
            samples: VecDeque::with_capacity(8),
        }
    }

    /// Records a cumulative byte count and returns the current estimate in bytes/second.
    pub fn record(&mut self, now: Instant, cumulative_bytes: u64) -> u64 {
        self.samples.push_back((now, cumulative_bytes));
        while self.samples.len() > 2 {
            let Some((oldest, _)) = self.samples.front() else {
                break;
            };
            if now.saturating_duration_since(*oldest) > self.window {
                self.samples.pop_front();
            } else {
                break;
            }
        }
        let Some((first_at, first_bytes)) = self.samples.front() else {
            return 0;
        };
        let Some((last_at, last_bytes)) = self.samples.back() else {
            return 0;
        };
        let elapsed = last_at.saturating_duration_since(*first_at);
        if elapsed.is_zero() || last_bytes <= first_bytes {
            return 0;
        }
        let seconds = elapsed.as_secs_f64();
        if seconds <= 0.0 {
            return 0;
        }
        let rate = (*last_bytes - *first_bytes) as f64 / seconds;
        rate.round().max(0.0) as u64
    }

    /// Emits a progress value carrying the current throughput estimate.
    pub fn progress(
        &mut self,
        now: Instant,
        downloaded_bytes: u64,
        total_bytes: Option<u64>,
    ) -> DownloadProgress {
        let bytes_per_second = self.record(now, downloaded_bytes);
        DownloadProgress {
            downloaded_bytes,
            total_bytes,
            bytes_per_second: Some(bytes_per_second),
        }
    }
}

impl Default for SpeedMeter {
    fn default() -> Self {
        Self::new(SPEED_WINDOW)
    }
}

/// Rate limiter for progress callbacks.
#[derive(Debug)]
pub struct ProgressThrottle {
    interval: Duration,
    last_emit: Option<Instant>,
}

impl ProgressThrottle {
    pub fn new(interval: Duration) -> Self {
        Self {
            interval,
            last_emit: None,
        }
    }

    /// Whether a callback should be emitted at `now`; the first call always returns `true`.
    pub fn should_emit(&mut self, now: Instant) -> bool {
        match self.last_emit {
            None => {
                self.last_emit = Some(now);
                true
            }
            Some(last) if now.saturating_duration_since(last) >= self.interval => {
                self.last_emit = Some(now);
                true
            }
            Some(_) => false,
        }
    }

    /// Forces the next call to [`Self::should_emit`] to return `true`.
    pub fn reset(&mut self) {
        self.last_emit = None;
    }
}

impl Default for ProgressThrottle {
    fn default() -> Self {
        Self::new(PROGRESS_INTERVAL)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_is_zero_until_two_samples_exist() {
        let mut meter = SpeedMeter::new(SPEED_WINDOW);
        let start = Instant::now();
        assert_eq!(meter.record(start, 0), 0);
        assert_eq!(meter.record(start, 1024), 0);
    }

    #[test]
    fn speed_uses_the_rolling_window() {
        let mut meter = SpeedMeter::new(Duration::from_secs(1));
        let start = Instant::now();
        meter.record(start, 0);
        meter.record(start + Duration::from_millis(500), 1_000);
        assert_eq!(
            meter.record(start + Duration::from_millis(1000), 2_000),
            2_000
        );
        // Samples older than the window are dropped, so a stalled transfer reports 0 again.
        assert_eq!(meter.record(start + Duration::from_secs(30), 2_000), 0);
    }

    #[test]
    fn speed_never_counts_backwards() {
        let mut meter = SpeedMeter::new(SPEED_WINDOW);
        let start = Instant::now();
        meter.record(start, 5_000);
        assert_eq!(meter.record(start + Duration::from_secs(1), 1_000), 0);
    }

    #[test]
    fn progress_carries_total_and_estimate() {
        let mut meter = SpeedMeter::new(SPEED_WINDOW);
        let start = Instant::now();
        meter.record(start, 0);
        let progress = meter.progress(start + Duration::from_secs(1), 4_096, Some(8_192));
        assert_eq!(progress.downloaded_bytes, 4_096);
        assert_eq!(progress.total_bytes, Some(8_192));
        assert_eq!(progress.bytes_per_second, Some(4_096));
        assert_eq!(progress.fraction(), Some(0.5));
    }

    #[test]
    fn throttle_emits_first_then_respects_the_interval() {
        let mut throttle = ProgressThrottle::new(Duration::from_millis(100));
        let start = Instant::now();
        assert!(throttle.should_emit(start));
        assert!(!throttle.should_emit(start + Duration::from_millis(50)));
        assert!(throttle.should_emit(start + Duration::from_millis(100)));
        throttle.reset();
        assert!(throttle.should_emit(start + Duration::from_millis(101)));
    }
}
