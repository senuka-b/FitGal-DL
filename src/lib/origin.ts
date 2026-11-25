// Where a batch of links came from, and the line that says so. Pure rules, so
// the add dialog and the focus panel share them and tests can pin them down.

import type { Origin } from "./api";

/** The source after links were pasted (a paste event or Ctrl V). */
export function sourceAfterPaste(): Origin {
  return { kind: "pasted" };
}

/** The source after a `.txt` file replaced the text box. Only the name is kept. */
export function sourceAfterImport(fileName: string): Origin {
  return { kind: "text_file", name: fileName };
}

/**
 * The focus panel's origin line. `null` means the game was saved before origins
 * were recorded (or with a kind this version does not know).
 */
export function originLine(origin: Origin | null, release: string | null): string {
  const source =
    origin === null
      ? "Origin not recorded"
      : origin.kind === "pasted"
        ? "Pasted by hand"
        : `From ${origin.name}`;
  return release === null ? source : `${source} · FitGirl release: ${release}`;
}
