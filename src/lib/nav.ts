// Navigation: which main tab a view belongs to, and what the Escape key does.

/** The views of the library window. "library" is one game's page; "dashboard" is the My games grid. */
export type View = "library" | "dashboard" | "settings" | "browse";

/** The two tabs in the header. */
export type MainTab = "games" | "browse";

/** The tab to mark as current for `view`; Settings belongs to neither. */
export function activeTab(view: View): MainTab | null {
  if (view === "dashboard" || view === "library") return "games";
  if (view === "browse") return "browse";
  return null;
}

/** What Escape needs to know to pick its step. */
export interface EscapeState {
  view: View;
  /** Select mode is on, for games or for files. */
  selecting: boolean;
  /** A Browse post is open or opening. */
  postOpen: boolean;
}

/** The one thing Escape does: end select mode, close the post, leave Settings, go to My games, or nothing. */
export type EscapeStep = "end-select" | "close-post" | "leave-settings" | "to-games" | null;

/** Picks the first step that applies, in the order of the spec. Escape never switches between My games and Browse. */
export function escapeStep(state: EscapeState): EscapeStep {
  if (state.selecting) return "end-select";
  if (state.view === "browse" && state.postOpen) return "close-post";
  if (state.view === "settings") return "leave-settings";
  if (state.view === "library") return "to-games";
  return null;
}
