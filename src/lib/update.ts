// What the update dialog shows for each state of the update. Pure, so the copy
// is tested without a component.

import type { UpdateView } from "./api";
import { formatBytes } from "./format";

/** Download progress: whole percent (null while the total is unknown) and the bytes text. */
export interface UpdateProgress {
  percent: number | null;
  text: string;
}

/** The dialog's content. A missing button is not drawn. */
export interface UpdateDialogView {
  title: string;
  body?: string;
  note?: string;
  primary?: string;
  secondary?: string;
  progress?: UpdateProgress;
}

/** Whole percent downloaded, or null while the total is unknown. */
function percentOf(view: UpdateView): number | null {
  if (view.total === null || view.total <= 0) return null;
  return Math.min(100, Math.floor((view.received / view.total) * 100));
}

/** Copy and buttons for `view`; `resumable` is how many downloads the restart interrupts. */
export function updateDialogView(view: UpdateView, resumable: number): UpdateDialogView {
  const version = view.version === null ? "" : ` v${view.version}`;
  switch (view.state) {
    case "downloading":
      return {
        title: `Downloading update${version}`,
        progress: {
          percent: percentOf(view),
          text:
            view.total === null
              ? formatBytes(view.received)
              : `${formatBytes(view.received)} / ${formatBytes(view.total)}`,
        },
        secondary: "Hide",
      };
    case "ready":
      return {
        title: "Restart to update",
        note:
          resumable > 0
            ? `${resumable} ${resumable === 1 ? "download" : "downloads"} will pause and continue after the restart.`
            : undefined,
        primary: "Restart now",
        secondary: "Later",
      };
    case "failed":
      return {
        title: "The update could not be downloaded",
        body: view.message ?? "The download failed.",
        primary: "Retry",
        secondary: "Later",
      };
    case "installing":
      return { title: "Updating", body: "Saving and restarting…" };
    case "none":
    case "available":
      return {
        title: `Update to${version}`,
        body: view.notes ?? undefined,
        note: view.kind === "manual" ? "This install can't update itself." : undefined,
        primary: view.kind === "manual" ? "Open download page" : "Update",
        secondary: "Later",
      };
  }
}

/** The header mark's text: `UPDATE`, with the percentage while downloading. */
export function updateMarkText(view: UpdateView): string {
  const percent = view.state === "downloading" ? percentOf(view) : null;
  return percent === null ? "UPDATE" : `UPDATE ${percent}%`;
}
