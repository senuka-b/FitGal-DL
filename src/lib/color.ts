// Game colour and cover pattern: one hash of the game name decides a hue in
// OKLCH, which is converted to a hex colour. Hues near the status colours
// (error red, warning amber) are avoided so a game never looks like a status.

/** A colour in OKLCH: lightness 0–1, chroma ≥ 0, hue in degrees 0–360. */
export interface Oklch {
  l: number;
  c: number;
  h: number;
}

/** Lightness of every game accent. */
export const ACCENT_L = 0.74;
/** Chroma of every game accent. */
export const ACCENT_C = 0.12;
/** Half the width, in degrees, of each hue band reserved for status colours. */
export const BAND_HALF_WIDTH = 15;

const RAD = Math.PI / 180;

/** sRGB gamma-encoded channel (0–1) to linear light. */
function toLinear(channel: number): number {
  return channel <= 0.04045 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4;
}

/** Linear light to sRGB gamma-encoded channel. */
function toGamma(linear: number): number {
  return linear <= 0.0031308 ? linear * 12.92 : 1.055 * linear ** (1 / 2.4) - 0.055;
}

/** Parses `#rrggbb` into linear-light RGB channels. */
function hexToLinear(hex: string): [number, number, number] {
  const value = parseInt(hex.slice(1), 16);
  return [(value >> 16) & 255, (value >> 8) & 255, value & 255].map((v) =>
    toLinear(v / 255),
  ) as [number, number, number];
}

/** Converts a `#rrggbb` colour to OKLCH (Björn Ottosson's OKLab matrices). */
export function hexToOklch(hex: string): Oklch {
  const [r, g, b] = hexToLinear(hex);
  const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
  const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
  const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
  const lab = {
    l: 0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
    a: 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
    b: 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s,
  };
  const h = Math.atan2(lab.b, lab.a) / RAD;
  return { l: lab.l, c: Math.hypot(lab.a, lab.b), h: (h + 360) % 360 };
}

/** Linear RGB for an OKLCH colour; channels may fall outside 0–1 (out of gamut). */
function oklchToLinear({ l, c, h }: Oklch): [number, number, number] {
  const a = c * Math.cos(h * RAD);
  const b = c * Math.sin(h * RAD);
  const lp = (l + 0.3963377774 * a + 0.2158037573 * b) ** 3;
  const mp = (l - 0.1055613458 * a - 0.0638541728 * b) ** 3;
  const sp = (l - 0.0894841775 * a - 1.291485548 * b) ** 3;
  return [
    4.0767416621 * lp - 3.3077115913 * mp + 0.2309699292 * sp,
    -1.2684380046 * lp + 2.6097574011 * mp - 0.3413193965 * sp,
    -0.0041960863 * lp - 0.7034186147 * mp + 1.707614701 * sp,
  ];
}

/** True when every linear channel fits in sRGB (with a hair of rounding slack). */
function inGamut(rgb: [number, number, number]): boolean {
  return rgb.every((v) => v >= -1e-4 && v <= 1 + 1e-4);
}

/**
 * Converts OKLCH to lowercase `#rrggbb`. A colour outside sRGB has its chroma
 * lowered until it fits, so the hue and lightness are kept.
 */
export function oklchToHex(color: Oklch): string {
  let rgb = oklchToLinear(color);
  if (!inGamut(rgb)) {
    let low = 0;
    let high = color.c;
    for (let i = 0; i < 24; i++) {
      const mid = (low + high) / 2;
      if (inGamut(oklchToLinear({ ...color, c: mid }))) low = mid;
      else high = mid;
    }
    rgb = oklchToLinear({ ...color, c: low });
  }
  return (
    "#" +
    rgb
      .map((v) => {
        const byte = Math.round(toGamma(Math.min(1, Math.max(0, v))) * 255);
        return byte.toString(16).padStart(2, "0");
      })
      .join("")
  );
}

/** WCAG 2 contrast ratio between two `#rrggbb` colours (1–21). */
export function contrastRatio(a: string, b: string): number {
  const luminance = (hex: string) => {
    const [r, g, bl] = hexToLinear(hex);
    return 0.2126 * r + 0.7152 * g + 0.0722 * bl;
  };
  const la = luminance(a);
  const lb = luminance(b);
  return (Math.max(la, lb) + 0.05) / (Math.min(la, lb) + 0.05);
}

/** 32-bit FNV-1a hash over the UTF-16 code units of `text`, as an unsigned number. */
export function fnv1a(text: string): number {
  let hash = 0x811c9dc5;
  for (let i = 0; i < text.length; i++) {
    hash ^= text.charCodeAt(i);
    hash = Math.imul(hash, 0x01000193);
  }
  return hash >>> 0;
}

/** Hue ranges that game accents must stay out of: the error and warning colours. */
export const EXCLUDED_BANDS: { center: number; halfWidth: number }[] = [
  { center: hexToOklch("#e06a6a").h, halfWidth: BAND_HALF_WIDTH },
  { center: hexToOklch("#e0a84a").h, halfWidth: BAND_HALF_WIDTH },
];

/** Signed shortest angle from `from` to `to`, in (-180, 180]. */
function signedHueDelta(from: number, to: number): number {
  return ((((to - from) % 360) + 540) % 360) - 180;
}

/** The accent hue (degrees) for a game name, pushed out of any status band. */
export function accentHue(name: string): number {
  let hue = fnv1a(name) % 360;
  for (const band of EXCLUDED_BANDS) {
    const delta = signedHueDelta(band.center, hue);
    if (Math.abs(delta) < band.halfWidth) {
      // Move to the nearer edge of the band (ties go up).
      const edge = delta < 0 ? -band.halfWidth : band.halfWidth;
      hue = (band.center + edge + 360) % 360;
    }
  }
  return hue;
}

/** The accent colour of a game. The only place that decides a game's colour. */
export function gameAccent(game: { name: string }): string {
  return oklchToHex({ l: ACCENT_L, c: ACCENT_C, h: accentHue(game.name) });
}

/** Stripe pattern drawn behind a game's cover when it has no artwork. */
export interface CoverPattern {
  /** Stripe angle in degrees, an integer in ±[20, 70]. */
  angle: number;
  /** Stripe width in px, an integer 6–18. */
  stripe: number;
  /** Light stripe colour (the game accent). */
  light: string;
  /** Dark stripe colour (same hue, lower lightness and chroma). */
  dark: string;
}

/** Builds the cover pattern for a game name; the same name always gives the same pattern. */
export function coverPattern(name: string): CoverPattern {
  // A second hash (different seed text) so angle and stripe do not depend on the hue's bits.
  const bits = fnv1a(`${name}\u0000cover`);
  const magnitude = 20 + (bits % 51);
  const angle = (bits >>> 8) & 1 ? magnitude : -magnitude;
  const stripe = 6 + ((bits >>> 16) % 13);
  return {
    angle,
    stripe,
    light: gameAccent({ name }),
    dark: oklchToHex({ l: 0.38, c: 0.07, h: accentHue(name) }),
  };
}
