import { describe, it, expect } from "vitest";
import type { Schedule } from "./api";
import {
  isEmptyWindow,
  minutesToTime,
  opensAtText,
  timeToMinutes,
  toggleDay,
  windowLabel,
  windowSummary,
} from "./window";

const ALL_DAYS: boolean[] = [true, true, true, true, true, true, true];

function schedule(startMinute: number, endMinute: number, days: boolean[] = ALL_DAYS): Schedule {
  return { enabled: true, start_minute: startMinute, end_minute: endMinute, days };
}

describe("minutesToTime and timeToMinutes", () => {
  it("writes minutes since midnight as HH:MM with leading zeros", () => {
    expect(minutesToTime(0)).toBe("00:00");
    expect(minutesToTime(305)).toBe("05:05");
    expect(minutesToTime(1439)).toBe("23:59");
  });
  it("reads HH:MM back to minutes", () => {
    expect(timeToMinutes("00:00")).toBe(0);
    expect(timeToMinutes("05:05")).toBe(305);
    expect(timeToMinutes("23:59")).toBe(1439);
  });
  it("round-trips every minute of the day", () => {
    for (let minute = 0; minute < 1440; minute += 1) {
      expect(timeToMinutes(minutesToTime(minute))).toBe(minute);
    }
  });
  it("returns null for text that is not a time", () => {
    expect(timeToMinutes("")).toBeNull();
    expect(timeToMinutes("5:00")).toBeNull();
    expect(timeToMinutes("24:00")).toBeNull();
    expect(timeToMinutes("12:60")).toBeNull();
    expect(timeToMinutes("noon")).toBeNull();
  });
});

describe("toggleDay", () => {
  it("flips one day and leaves the others", () => {
    const next = toggleDay(ALL_DAYS, 2);
    expect(next).toEqual([true, true, false, true, true, true, true]);
    expect(toggleDay(next, 2)).toEqual(ALL_DAYS);
  });
  it("does not change the array it was given", () => {
    const days = [...ALL_DAYS];
    toggleDay(days, 0);
    expect(days).toEqual(ALL_DAYS);
  });
});

describe("isEmptyWindow", () => {
  it("is empty when start equals end", () => {
    expect(isEmptyWindow(schedule(300, 300))).toBe(true);
  });
  it("is empty when no day is selected", () => {
    expect(isEmptyWindow(schedule(0, 300, Array(7).fill(false)))).toBe(true);
  });
  it("is not empty for a same-day or an overnight window", () => {
    expect(isEmptyWindow(schedule(0, 300))).toBe(false);
    expect(isEmptyWindow(schedule(1320, 300))).toBe(false);
  });
});

describe("windowLabel", () => {
  it("shows start and end with an en dash", () => {
    expect(windowLabel(schedule(0, 300))).toBe("00:00–05:00");
    expect(windowLabel(schedule(1320, 360))).toBe("22:00–06:00");
  });
});

describe("opensAtText", () => {
  // 2026-11-24 is a Tuesday; months are zero-based in `Date`.
  const tuesdayNoon = new Date(2026, 10, 24, 12, 0);
  const thursdayMorning = new Date(2026, 10, 26, 6, 0);
  const saturdayAfterMidnight = new Date(2026, 10, 28, 2, 0);
  const fridayOnly = [false, false, false, false, true, false, false];

  it("is the bare time when the window opens later today", () => {
    expect(opensAtText(schedule(1320, 300), tuesdayNoon)).toBe("22:00");
  });
  it("names the day when the window opens on another day", () => {
    expect(opensAtText(schedule(300, 600), tuesdayNoon)).toBe("Wed 05:00");
  });
  it("names the day for a Friday-only window seen on a Tuesday", () => {
    expect(opensAtText(schedule(1320, 300, fridayOnly), tuesdayNoon)).toBe("Fri 22:00");
  });
  it("skips today when its start time has passed", () => {
    expect(opensAtText(schedule(300, 600), thursdayMorning)).toBe("Fri 05:00");
  });
  it("looks past midnight of an overnight window to the next start", () => {
    expect(opensAtText(schedule(1320, 300), saturdayAfterMidnight)).toBe("22:00");
    expect(opensAtText(schedule(1320, 300, fridayOnly), saturdayAfterMidnight)).toBe("Fri 22:00");
  });
  it("is null while the window is off", () => {
    expect(opensAtText({ ...schedule(300, 600), enabled: false }, tuesdayNoon)).toBeNull();
  });
  it("is null for a window that never opens", () => {
    expect(opensAtText(schedule(300, 300), tuesdayNoon)).toBeNull();
  });
});

describe("windowSummary", () => {
  it("describes a same-day window on every day", () => {
    expect(windowSummary(schedule(0, 300))).toBe("Runs 00:00 to 05:00, every day.");
  });
  it("says the next morning for a window that crosses midnight", () => {
    expect(windowSummary(schedule(1320, 300))).toBe(
      "Runs 22:00 until 05:00 the next morning, every day.",
    );
  });
  it("lists the days of a subset", () => {
    const weekdays = [true, true, true, true, true, false, false];
    expect(windowSummary(schedule(0, 300, weekdays))).toBe(
      "Runs 00:00 to 05:00, on Mon, Tue, Wed, Thu, Fri.",
    );
  });
  it("lists the start days for an overnight subset", () => {
    const friday = [false, false, false, false, true, false, false];
    expect(windowSummary(schedule(1320, 300, friday))).toBe(
      "Runs 22:00 until 05:00 the next morning, on Fri.",
    );
  });
  it("says an equal start and end never opens", () => {
    expect(windowSummary(schedule(300, 300))).toBe("Never opens: pick different times.");
  });
  it("says no selected day never opens", () => {
    expect(windowSummary(schedule(0, 300, Array(7).fill(false)))).toBe(
      "Never opens: pick at least one day.",
    );
  });
});
