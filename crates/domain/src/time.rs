//! Jellyfin-style tick arithmetic.
//!
//! The API reports positions/run-times in 100 ns "ticks". All conversions live here so no crate
//! re-derives the constant.

use std::time::Duration;

/// A position or duration in 100 ns units, as used by the Jellyfin-compatible API.
pub type Ticks = i64;

/// Ticks per second (`10_000_000`).
pub const TICKS_PER_SECOND: i64 = 10_000_000;

/// Converts ticks to a duration, clamping negative values to zero.
pub fn ticks_to_duration(ticks: Ticks) -> Duration {
    let nanos = ticks.max(0) as u128 * 100;
    Duration::from_nanos(nanos.min(u64::MAX as u128) as u64)
}

/// Converts a duration to ticks.
pub fn duration_to_ticks(duration: Duration) -> Ticks {
    let ticks = duration.as_nanos() / 100;
    ticks.min(Ticks::MAX as u128) as Ticks
}

/// Formats a run-time as `1h 42m` (or `42m` under an hour, `0m` when unknown).
pub fn format_runtime(ticks: Ticks) -> String {
    let total_minutes = ticks.max(0) / TICKS_PER_SECOND / 60;
    let hours = total_minutes / 60;
    let minutes = total_minutes % 60;
    if hours > 0 {
        format!("{hours}h {minutes:02}m")
    } else {
        format!("{minutes}m")
    }
}

/// Formats a playback position as `h:mm:ss` / `m:ss`.
pub fn format_position(ticks: Ticks) -> String {
    let total_seconds = ticks.max(0) / TICKS_PER_SECOND;
    let hours = total_seconds / 3600;
    let minutes = (total_seconds % 3600) / 60;
    let seconds = total_seconds % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversions_round_trip() {
        let ticks = 90 * TICKS_PER_SECOND + 5_000_000;
        let duration = ticks_to_duration(ticks);
        assert_eq!(duration.as_millis(), 90_500);
        assert_eq!(duration_to_ticks(duration), ticks);
    }

    #[test]
    fn negative_ticks_are_zero() {
        assert_eq!(ticks_to_duration(-1), Duration::ZERO);
        assert_eq!(format_runtime(-5), "0m");
        assert_eq!(format_position(-5), "0:00");
    }

    #[test]
    fn formats_runtime_and_position() {
        let h = 60 * 60 * TICKS_PER_SECOND;
        assert_eq!(format_runtime(h + 2 * 60 * TICKS_PER_SECOND), "1h 02m");
        assert_eq!(format_runtime(42 * 60 * TICKS_PER_SECOND), "42m");
        assert_eq!(
            format_position(h + 3 * 60 * TICKS_PER_SECOND + 7 * TICKS_PER_SECOND),
            "1:03:07"
        );
        assert_eq!(
            format_position(3 * 60 * TICKS_PER_SECOND + 7 * TICKS_PER_SECOND),
            "3:07"
        );
        assert_eq!(format_runtime(0), "0m");
        assert_eq!(format_position(0), "0:00");
        assert_eq!(duration_to_ticks(Duration::ZERO), 0);
    }
}
