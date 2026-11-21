//! How long the retry loop waits before the next attempt.
//!
//! The delay doubles with every attempt (2 s, 4 s, 8 s, ...) up to a cap, and
//! a little random jitter is added so that many files failing together do
//! not all retry at the same instant.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The most jitter that can be added, as a fraction of the delay (20 %).
const MAX_JITTER_PERCENT: u32 = 20;

/// `min(base * 2^(attempt-1), cap)`, plus `jitter` x 20 % of that.
///
/// `attempt` 0 counts as 1. `jitter` is a fraction in `0.0..=1.0`; values
/// outside that range are clamped. Large attempts saturate at `cap` instead
/// of overflowing.
pub(crate) fn backoff_delay(attempt: u32, base: Duration, cap: Duration, jitter: f64) -> Duration {
    let doublings: u32 = attempt.max(1) - 1;
    // `checked_shl` gives `None` when the shift is 32 or more: far past any cap.
    let delay: Duration = match 1u32.checked_shl(doublings) {
        Some(factor) => base.saturating_mul(factor).min(cap),
        None => cap,
    };

    // Whole thousandths keep the arithmetic in `Duration`, so results are exact.
    let thousandths: u32 = (jitter.clamp(0.0, 1.0) * 1000.0).round() as u32;
    let extra: Duration = delay.saturating_mul(thousandths * MAX_JITTER_PERCENT) / 100_000;
    delay.saturating_add(extra)
}

/// A fraction in `0.0..1.0` taken from the clock: the microsecond part of
/// the current time, divided by 1000.
///
/// Microseconds, not nanoseconds, because Windows' clock ticks in 100 ns steps
/// and the last digits would always be zero.
pub(crate) fn jitter_from_clock() -> f64 {
    let nanos: u32 = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since_epoch| since_epoch.subsec_nanos())
        .unwrap_or(0);
    f64::from((nanos / 1_000) % 1_000) / 1_000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(seconds: u64) -> Duration {
        Duration::from_secs(seconds)
    }

    #[test]
    fn doubles_from_two_seconds_without_jitter() {
        for (attempt, seconds) in [(1, 2), (2, 4), (3, 8), (4, 16), (5, 32)] {
            assert_eq!(
                backoff_delay(attempt, secs(2), secs(60), 0.0),
                secs(seconds)
            );
        }
    }

    #[test]
    fn caps_at_sixty_seconds() {
        for attempt in [6, 40, u32::MAX] {
            assert_eq!(backoff_delay(attempt, secs(2), secs(60), 0.0), secs(60));
        }
    }

    #[test]
    fn jitter_adds_at_most_twenty_percent() {
        assert_eq!(
            backoff_delay(1, secs(2), secs(60), 1.0),
            Duration::from_millis(2400)
        );
        assert_eq!(
            backoff_delay(1, secs(2), secs(60), 0.5),
            Duration::from_millis(2200)
        );
        assert_eq!(backoff_delay(6, secs(2), secs(60), 1.0), secs(72));
    }

    #[test]
    fn attempt_zero_counts_as_the_first_attempt() {
        assert_eq!(backoff_delay(0, secs(2), secs(60), 0.0), secs(2));
    }

    #[test]
    fn clock_jitter_is_a_fraction() {
        let jitter: f64 = jitter_from_clock();
        assert!((0.0..1.0).contains(&jitter), "{jitter}");
    }
}
