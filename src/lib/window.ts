// Pure helpers for the download window: time text, weekday toggles and the
// one-line summary the settings screen shows. The rules for when the window
// is open live in the core (`crates/fitgal-core/src/window.rs`); the UI only
// words the setting and spots a window that can never open.

import type { Schedule } from "./api";

/** Short weekday names, Monday first (the same order as `Schedule.days`). */
export const DAY_NAMES: string[] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

/** Minutes since midnight as `HH:MM`, e.g. 305 gives `05:05`. */
export function minutesToTime(minutes: number): string {
  const hours = Math.floor(minutes / 60);
  const rest = minutes % 60;
  return `${String(hours).padStart(2, "0")}:${String(rest).padStart(2, "0")}`;
}

/** `HH:MM` as minutes since midnight, or `null` when the text is not a valid time. */
export function timeToMinutes(text: string): number | null {
  const match = /^(\d{2}):(\d{2})$/.exec(text);
  if (match === null) return null;
  const hours = Number(match[1]);
  const rest = Number(match[2]);
  if (hours > 23 || rest > 59) return null;
  return hours * 60 + rest;
}

/** A copy of `days` with one weekday flipped (index 0 is Monday). */
export function toggleDay(days: boolean[], index: number): boolean[] {
  return days.map((on, position) => (position === index ? !on : on));
}

/** True when the window can never open: start equals end, or no day is selected. */
export function isEmptyWindow(schedule: Schedule): boolean {
  return schedule.start_minute === schedule.end_minute || !schedule.days.some((on) => on);
}

/** The window as a short label, e.g. `00:00–05:00`. */
export function windowLabel(schedule: Schedule): string {
  return `${minutesToTime(schedule.start_minute)}–${minutesToTime(schedule.end_minute)}`;
}

/**
 * The next opening to show next to "waiting for schedule": the bare time when it
 * is later today, `Fri 22:00` when it is on another day, `null` when the window
 * is off or can never open. `now` is the local time (a parameter so tests can set it).
 */
export function opensAtText(schedule: Schedule, now: Date = new Date()): string | null {
  if (!schedule.enabled || isEmptyWindow(schedule)) return null;
  const time = minutesToTime(schedule.start_minute);
  const today = (now.getDay() + 6) % 7; // 0 = Monday, like `days`
  const minuteNow = now.getHours() * 60 + now.getMinutes();

  for (let offset = 0; offset <= 7; offset += 1) {
    const day = (today + offset) % 7;
    if (!schedule.days[day]) continue;
    if (offset === 0) {
      if (schedule.start_minute > minuteNow) return time;
    } else {
      return `${DAY_NAMES[day]} ${time}`;
    }
  }
  // Offset 7 is the same weekday next week, so a selected day is always found above.
  return null;
}

/** One line under the settings fields, e.g. `Runs 00:00 to 05:00, every day.` */
export function windowSummary(schedule: Schedule): string {
  if (schedule.start_minute === schedule.end_minute) return "Never opens: pick different times.";
  if (!schedule.days.some((on) => on)) return "Never opens: pick at least one day.";

  const start = minutesToTime(schedule.start_minute);
  const end = minutesToTime(schedule.end_minute);
  const span =
    schedule.start_minute < schedule.end_minute
      ? `${start} to ${end}`
      : `${start} until ${end} the next morning`;
  const everyDay = schedule.days.every((on) => on);
  const days = everyDay
    ? "every day"
    : `on ${DAY_NAMES.filter((_, index) => schedule.days[index]).join(", ")}`;
  return `Runs ${span}, ${days}.`;
}
