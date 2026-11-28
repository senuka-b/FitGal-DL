// Display formatters for sizes, speeds, durations and percentages shown in the UI.

/** Placeholder shown wherever a value is unknown or invalid. */
export const DASH = "—";

const UNITS = ["B", "KB", "MB", "GB", "TB"];

/** Formats a byte count with decimal units (1 KB = 1000 B), e.g. `1536` -> `"1.5 KB"`. */
export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return DASH;

  let unit = 0;
  let value = bytes;
  // One decimal below 100, whole numbers from 100. Rounding is done first so
  // that a value like 999.96 KB moves up to "1.0 MB" instead of "1000 KB".
  let rounded = Math.round(value * 10) / 10;
  while (rounded >= 1000 && unit < UNITS.length - 1) {
    value /= 1000;
    unit += 1;
    rounded = Math.round(value * 10) / 10;
  }

  if (unit === 0) return `${Math.round(value)} B`;
  const text = rounded < 100 ? rounded.toFixed(1) : Math.round(value).toString();
  return `${text} ${UNITS[unit]}`;
}

/** Formats a transfer rate, e.g. `3_200_000` -> `"3.2 MB/s"`. */
export function formatSpeed(bytesPerSecond: number): string {
  return `${formatBytes(bytesPerSecond)}/s`;
}

/** Formats a remaining time in seconds as `"45 s"`, `"27 min"`, `"1 h 5 min"` or `"1 d 1 h"`. */
export function formatDuration(seconds: number | null): string {
  if (seconds === null || !Number.isFinite(seconds) || seconds < 0) return DASH;
  if (seconds < 1) return "<1 s";
  if (seconds < 60) return `${Math.floor(seconds)} s`;
  if (seconds < 3600) return `${Math.floor(seconds / 60)} min`;

  if (seconds < 86400) {
    const hours = Math.floor(seconds / 3600);
    const minutes = Math.floor((seconds % 3600) / 60);
    return minutes === 0 ? `${hours} h` : `${hours} h ${minutes} min`;
  }

  const days = Math.floor(seconds / 86400);
  const hours = Math.floor((seconds % 86400) / 3600);
  return `${days} d ${hours} h`;
}

/** Formats a 0–1 fraction as a whole percent (floored, clamped to 0–100), e.g. `0.623` -> `"62%"`. */
export function formatPercent(fraction: number): string {
  if (!Number.isFinite(fraction)) return DASH;
  const percent = Math.floor(fraction * 100);
  return `${Math.min(100, Math.max(0, percent))}%`;
}
