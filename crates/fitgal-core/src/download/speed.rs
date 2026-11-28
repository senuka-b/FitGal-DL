//! A rolling download speed and the time left, for progress reports.
//!
//! The speed is measured over the last 3 seconds only, so it follows the
//! connection as it speeds up or slows down instead of averaging the whole
//! download.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// How far back the speed looks.
const WINDOW: Duration = Duration::from_secs(3);

/// Remembers recent `(time, bytes on disk)` samples and turns them into a speed.
pub(crate) struct SpeedMeter {
    samples: VecDeque<(Instant, u64)>,
}

impl SpeedMeter {
    /// A meter with no samples.
    pub(crate) fn new() -> SpeedMeter {
        SpeedMeter {
            samples: VecDeque::new(),
        }
    }

    /// Adds a sample and drops samples more than 3 seconds older than `now`.
    pub(crate) fn record(&mut self, now: Instant, bytes_done: u64) {
        self.samples.push_back((now, bytes_done));
        while let Some(&(oldest, _)) = self.samples.front() {
            if now.saturating_duration_since(oldest) > WINDOW {
                self.samples.pop_front();
            } else {
                break;
            }
        }
    }

    /// Bytes per second between the oldest and the newest sample.
    ///
    /// `0.0` with fewer than 2 samples, or when no time passed between them.
    pub(crate) fn bytes_per_second(&self) -> f64 {
        let (Some(&(first_time, first_bytes)), Some(&(last_time, last_bytes))) =
            (self.samples.front(), self.samples.back())
        else {
            return 0.0;
        };
        let seconds: f64 = last_time
            .saturating_duration_since(first_time)
            .as_secs_f64();
        if seconds == 0.0 {
            return 0.0;
        }
        last_bytes.saturating_sub(first_bytes) as f64 / seconds
    }

    /// `(total - done) / speed`. `None` if the total is unknown or the speed is 0.
    pub(crate) fn seconds_left(&self, bytes_done: u64, bytes_total: Option<u64>) -> Option<f64> {
        let total: u64 = bytes_total?;
        let speed: f64 = self.bytes_per_second();
        if speed == 0.0 {
            return None;
        }
        Some(total.saturating_sub(bytes_done) as f64 / speed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn after(start: Instant, seconds: u64) -> Instant {
        start + Duration::from_secs(seconds)
    }

    #[test]
    fn steady_rate_gives_that_speed() {
        let t0 = Instant::now();
        let mut meter = SpeedMeter::new();
        meter.record(t0, 0);
        meter.record(after(t0, 1), 1000);
        meter.record(after(t0, 2), 2000);
        assert_eq!(meter.bytes_per_second(), 1000.0);
    }

    #[test]
    fn samples_older_than_three_seconds_are_dropped() {
        let t0 = Instant::now();
        let mut meter = SpeedMeter::new();
        meter.record(t0, 0);
        meter.record(after(t0, 1), 10_000);
        meter.record(after(t0, 5), 11_000);
        meter.record(after(t0, 6), 12_000);
        assert_eq!(meter.bytes_per_second(), 1000.0);
    }

    #[test]
    fn one_sample_means_zero_speed() {
        let mut meter = SpeedMeter::new();
        meter.record(Instant::now(), 500);
        assert_eq!(meter.bytes_per_second(), 0.0);
    }

    #[test]
    fn seconds_left_needs_a_total_and_a_speed() {
        let t0 = Instant::now();
        let mut meter = SpeedMeter::new();
        meter.record(t0, 0);
        assert_eq!(meter.seconds_left(0, Some(5000)), None);

        meter.record(after(t0, 1), 1000);
        meter.record(after(t0, 2), 2000);
        assert_eq!(meter.seconds_left(2000, Some(5000)), Some(3.0));
        assert_eq!(meter.seconds_left(2000, None), None);
    }
}
