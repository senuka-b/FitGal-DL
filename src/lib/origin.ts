// Where a batch of links came from, and the line that says so. Pure rules, so
// the add dialog and the focus panel share them and tests can pin them down.

import type { Origin } from "./api";

/** Something that happens in the add dialog and may change where the batch came from. */
export type SourceEvent =
  | { kind: "paste" }
  | { kind: "import"; name: string }
  | { kind: "type" }
  | { kind: "reset" };

/**
 * The batch source after an event. A paste or a reset means pasted by hand; a
 * `.txt` import means that file (only its name is kept); typing keeps whatever
 * the source was.
 */
export function nextSource(current: Origin, event: SourceEvent): Origin {
  switch (event.kind) {
    case "paste":
    case "reset":
      return { kind: "pasted" };
    case "import":
      return { kind: "text_file", name: event.name };
    case "type":
      return current;
  }
}

/**
 * The focus panel's origin line. `null` means the game was saved before origins
 * were recorded (or with a kind this version does not know).
 */
export function originLine(origin: Origin | null, release: string | null): string {
  const source = origin === null ? "Origin not recorded" : describeOrigin(origin);
  return release === null ? source : `${source} · FitGirl release: ${release}`;
}

function describeOrigin(origin: Origin): string {
  switch (origin.kind) {
    case "pasted":
      return "Pasted by hand";
    case "text_file":
      return `From ${origin.name}`;
    case "page":
      return describePage(origin.url);
  }
}

/** A paste shows no address (its key is secret); a post shows host and path. */
function describePage(address: string): string {
  const url = new URL(address);
  return url.hostname === "paste.fitgirl-repacks.site"
    ? "From a FitGirl paste"
    : `From ${url.hostname}${url.pathname}`;
}
