//! Pure helpers for closing a dialog on a click outside it.

/** A box in viewport coordinates, as `getBoundingClientRect()` returns it. */
export interface Box {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

/** Whether the point (x, y) lies outside `rect`; the edges and corners count as inside. */
export function isOutside(rect: Box, x: number, y: number): boolean {
  return x < rect.left || x > rect.right || y < rect.top || y > rect.bottom;
}

/**
 * Whether a click should close the dialog. Both the press and the release must
 * be outside, so a text selection dragged from inside onto the backdrop (press
 * inside, release outside) leaves the dialog open.
 */
export function closesOnRelease(pressedOutside: boolean, releasedOutside: boolean): boolean {
  return pressedOutside && releasedOutside;
}
