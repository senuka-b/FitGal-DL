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

/**
 * The tooltip on the origin line: the line, and for a page the address too.
 * The address never carries the fragment, which holds a paste's secret key.
 */
export function originTooltip(origin: Origin | null, release: string | null): string {
  const line = originLine(origin, release);
  if (origin === null || origin.kind !== "page") return line;
  const address = new URL(origin.url);
  address.hash = "";
  return `${line}\n${address.href}`;
}

function describeOrigin(origin: Origin): string {
  switch (origin.kind) {
    case "pasted":
      return "Pasted by hand";
    case "text_file":
      return `From ${origin.name}`;
    case "page":
      return describePage(origin.url);
    case "local":
      return "Added from disk";
  }
}

/**
 * A paste shows no address (its key is secret); a post shows host and path,
 * without the trailing slash WordPress adds.
 */
function describePage(address: string): string {
  const url = new URL(address);
  if (url.hostname === "paste.fitgirl-repacks.site") return "From a FitGirl paste";
  const path = url.pathname.length > 1 ? url.pathname.replace(/\/$/, "") : url.pathname;
  return `From ${url.hostname}${path}`;
}
