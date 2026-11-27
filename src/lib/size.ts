// Sizes the FitGirl posts print ("from 37.3 GB"): read them into bytes, add
// them up for the add dialog's total, and word the facts line under a game's
// title. Pure rules, so tests pin them down without a webview.

import type { PostCard } from "./api";
import { formatBytes } from "./format";
import { fileCount } from "./pages";

/** A size read from post text; `atLeast` when the text says "from". */
export interface ParsedSize {
  bytes: number;
  atLeast: boolean;
}

/** The sum of several sizes: `unknown` counts the ones that could not be read. */
export interface SizeTotal {
  bytes: number;
  atLeast: boolean;
  unknown: number;
}

const SIZE = /(\d+(?:[.,]\d+)?)\s*(KB|MB|GB|TB)/i;
const POWERS: Record<string, number> = { KB: 1e3, MB: 1e6, GB: 1e9, TB: 1e12 };

/**
 * Reads the first size in `text` (decimal units; a comma works as the decimal
 * point). `null` when there is none or it is zero.
 */
export function parseSize(text: string | null): ParsedSize | null {
  if (!text) return null;
  const match = SIZE.exec(text);
  if (!match) return null;
  const bytes = Math.round(Number(match[1].replace(",", ".")) * POWERS[match[2].toUpperCase()]);
  if (!Number.isFinite(bytes) || bytes <= 0) return null;
  return { bytes, atLeast: /\bfrom\b/i.test(text) };
}

/** Adds up the readable sizes; the others are counted in `unknown`. */
export function sizeTotal(sizes: (string | null)[]): SizeTotal {
  const total: SizeTotal = { bytes: 0, atLeast: false, unknown: 0 };
  for (const text of sizes) {
    const size = parseSize(text);
    if (size === null) {
      total.unknown += 1;
      continue;
    }
    total.bytes += size.bytes;
    if (size.atLeast) total.atLeast = true;
  }
  return total;
}

/**
 * The line above the buttons: `About 52.1 GB to download`, with the games of
 * unknown size and the files left out noted. `null` when no size is known.
 */
export function totalLine(total: SizeTotal, leftOut: number): string | null {
  if (total.bytes <= 0) return null;
  let line = `${total.atLeast ? "At least" : "About"} ${formatBytes(total.bytes)} to download`;
  if (total.unknown > 0) {
    line += ` plus ${total.unknown} ${total.unknown === 1 ? "game" : "games"} of unknown size`;
  }
  if (leftOut > 0) {
    line += ` (${fileCount(leftOut)} left out, so less than this)`;
  }
  return line;
}

/** `Repack from 37.3 GB · Original 65.4 GB · 63 files` under a game's title. */
export function factsLine(card: PostCard | null, files: number): string {
  const parts: string[] = [];
  const repack = parseSize(card?.repack_size ?? null);
  const original = parseSize(card?.original_size ?? null);
  if (repack) parts.push(`Repack ${repack.atLeast ? "from " : ""}${formatBytes(repack.bytes)}`);
  if (original) parts.push(`Original ${original.atLeast ? "from " : ""}${formatBytes(original.bytes)}`);
  if (parts.length === 0) parts.push("Size unknown");
  parts.push(fileCount(files));
  return parts.join(" · ");
}
