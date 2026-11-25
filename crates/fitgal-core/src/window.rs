//! The daily download window: a pure "is it open at this wall-clock time?"
//! question, and the clock that supplies the time.
//!
//! Everything is in local wall-clock time: a weekday and the minutes since
//! midnight. No durations are computed, so a daylight-saving change just moves
//! the boundary. The queue reads the clock again and again instead of setting
//! timers, so it also recovers by itself after the computer sleeps.

use chrono::{Datelike, Local, Timelike};
use serde::{Deserialize, Serialize};

/// The last valid minute since midnight (23:59).
pub const LAST_MINUTE: u16 = 1439;

/// A point in the week, in local time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WallTime {
    /// The day of the week, 0 = Monday to 6 = Sunday.
    pub weekday: u8,
    /// Minutes since local midnight, 0 to 1439.
    pub minute: u16,
}

/// The daily window in which scheduled games may download.
///
/// A window belongs to the day it *starts* on. When `start_minute` is later
/// than `end_minute` it crosses midnight: it runs from the start until the
/// end on the next morning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Schedule {
    /// Whether the window gates scheduled games at all.
    pub enabled: bool,
    /// When the window opens, in minutes since midnight (0 to 1439).
    pub start_minute: u16,
    /// When the window closes, in minutes since midnight (0 to 1439).
    pub end_minute: u16,
    /// The days a window starts on; index 0 is Monday.
    pub days: [bool; 7],
}

impl Default for Schedule {
    /// Disabled, 00:00 to 05:00, every day.
    fn default() -> Schedule {
        Schedule {
            enabled: false,
            start_minute: 0,
            end_minute: 300,
            days: [true; 7],
        }
    }
}

impl Schedule {
    /// True if the window is open at `now`. Ignores `enabled`: that switch is
    /// the caller's business.
    ///
    /// A window with `start_minute == end_minute`, or with no day selected,
    /// is empty and never open. The start minute is inside the window, the
    /// end minute is not.
    pub fn is_open(&self, now: WallTime) -> bool {
        if self.start_minute == self.end_minute {
            return false;
        }
        let today: usize = usize::from(now.weekday % 7);
        let yesterday: usize = (today + 6) % 7;
        if self.start_minute < self.end_minute {
            // Same-day window.
            return self.days[today]
                && now.minute >= self.start_minute
                && now.minute < self.end_minute;
        }
        // Crosses midnight: the evening part belongs to today's window, the
        // morning part to the window that started yesterday.
        let evening: bool = self.days[today] && now.minute >= self.start_minute;
        let morning: bool = self.days[yesterday] && now.minute < self.end_minute;
        evening || morning
    }

    /// The same schedule with both minutes forced into 0 to 1439.
    pub fn clamped(self) -> Schedule {
        Schedule {
            start_minute: self.start_minute.min(LAST_MINUTE),
            end_minute: self.end_minute.min(LAST_MINUTE),
            ..self
        }
    }
}

/// Where the queue reads the current local time from.
pub trait Clock: Send + Sync {
    /// The current local weekday and minute.
    fn now(&self) -> WallTime;
}

/// The real clock: local time from the operating system.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> WallTime {
        let local = Local::now();
        // `hour()` is 0 to 23 and `minute()` 0 to 59, so this fits a `u16`.
        let minute: u16 = (local.hour() * 60 + local.minute()) as u16;
        WallTime {
            weekday: local.weekday().num_days_from_monday() as u8,
            minute,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MONDAY: u8 = 0;
    const FRIDAY: u8 = 4;
    const SATURDAY: u8 = 5;

    fn minutes(hour: u16, minute: u16) -> u16 {
        hour * 60 + minute
    }

    fn at(weekday: u8, hour: u16, minute: u16) -> WallTime {
        WallTime {
            weekday,
            minute: minutes(hour, minute),
        }
    }

    fn window(start: (u16, u16), end: (u16, u16)) -> Schedule {
        Schedule {
            enabled: true,
            start_minute: minutes(start.0, start.1),
            end_minute: minutes(end.0, end.1),
            days: [true; 7],
        }
    }

    #[test]
    fn a_same_day_window_is_open_inside_and_closed_outside() {
        let schedule = window((1, 0), (5, 0));
        assert!(schedule.is_open(at(MONDAY, 3, 0)));
        assert!(!schedule.is_open(at(MONDAY, 0, 30)));
        assert!(!schedule.is_open(at(MONDAY, 12, 0)));
    }

    #[test]
    fn the_start_minute_is_open_and_the_end_minute_is_closed() {
        let schedule = window((1, 0), (5, 0));
        assert!(!schedule.is_open(at(MONDAY, 0, 59)));
        assert!(schedule.is_open(at(MONDAY, 1, 0)));
        assert!(schedule.is_open(at(MONDAY, 4, 59)));
        assert!(!schedule.is_open(at(MONDAY, 5, 0)));
    }

    #[test]
    fn a_window_crossing_midnight_is_open_on_both_sides_of_midnight() {
        let schedule = window((22, 0), (5, 0));
        assert!(schedule.is_open(at(MONDAY, 23, 0)));
        assert!(schedule.is_open(at(MONDAY, 22, 0)));
        assert!(schedule.is_open(at(MONDAY, 0, 0)));
        assert!(schedule.is_open(at(MONDAY, 4, 59)));
        assert!(!schedule.is_open(at(MONDAY, 5, 0)));
        assert!(!schedule.is_open(at(MONDAY, 12, 0)));
        assert!(!schedule.is_open(at(MONDAY, 21, 59)));
    }

    #[test]
    fn an_overnight_friday_window_is_open_saturday_morning_and_closed_friday_morning() {
        let mut schedule = window((22, 0), (5, 0));
        schedule.days = [false, false, false, false, true, false, false];

        assert!(schedule.is_open(at(FRIDAY, 22, 30)));
        assert!(schedule.is_open(at(SATURDAY, 2, 0)));
        assert!(!schedule.is_open(at(FRIDAY, 2, 0)));
        assert!(!schedule.is_open(at(SATURDAY, 22, 30)));
    }

    #[test]
    fn the_sunday_night_window_runs_into_monday_morning() {
        let mut schedule = window((22, 0), (5, 0));
        schedule.days = [false, false, false, false, false, false, true];

        assert!(schedule.is_open(at(MONDAY, 2, 0)));
        assert!(!schedule.is_open(at(MONDAY, 23, 0)));
    }

    #[test]
    fn a_same_day_window_only_opens_on_the_selected_days() {
        let mut schedule = window((1, 0), (5, 0));
        schedule.days = [true, false, false, false, false, false, false];

        assert!(schedule.is_open(at(MONDAY, 3, 0)));
        assert!(!schedule.is_open(at(FRIDAY, 3, 0)));
    }

    #[test]
    fn a_window_with_equal_start_and_end_is_never_open() {
        let schedule = window((3, 0), (3, 0));
        for hour in 0..24 {
            assert!(!schedule.is_open(at(MONDAY, hour, 0)), "{hour}:00");
        }
    }

    #[test]
    fn a_window_with_no_days_is_never_open() {
        let mut schedule = window((22, 0), (5, 0));
        schedule.days = [false; 7];
        for hour in 0..24 {
            assert!(!schedule.is_open(at(MONDAY, hour, 0)), "{hour}:00");
        }
    }

    #[test]
    fn is_open_ignores_the_enabled_switch() {
        let mut schedule = window((1, 0), (5, 0));
        schedule.enabled = false;
        assert!(schedule.is_open(at(MONDAY, 3, 0)));
    }

    #[test]
    fn clamped_forces_the_minutes_into_a_day() {
        let schedule = Schedule {
            start_minute: 5000,
            end_minute: 1440,
            ..Schedule::default()
        };
        let fixed = schedule.clamped();
        assert_eq!(fixed.start_minute, 1439);
        assert_eq!(fixed.end_minute, 1439);
        assert_eq!(fixed.days, schedule.days);
    }

    #[test]
    fn clamped_keeps_valid_values() {
        let schedule = window((22, 0), (5, 0));
        assert_eq!(schedule.clamped(), schedule);
    }

    #[test]
    fn the_default_is_disabled_midnight_to_five_every_day() {
        let schedule = Schedule::default();
        assert!(!schedule.enabled);
        assert_eq!(schedule.start_minute, 0);
        assert_eq!(schedule.end_minute, 300);
        assert_eq!(schedule.days, [true; 7]);
    }

    #[test]
    fn a_partial_schedule_in_json_fills_the_rest_from_the_default() {
        let schedule: Schedule = serde_json::from_str(r#"{"enabled":true}"#).unwrap();
        assert_eq!(
            schedule,
            Schedule {
                enabled: true,
                ..Schedule::default()
            }
        );
    }

    #[test]
    fn the_system_clock_gives_a_valid_wall_time() {
        let now = SystemClock.now();
        assert!(now.weekday < 7);
        assert!(now.minute <= LAST_MINUTE);
    }
}
