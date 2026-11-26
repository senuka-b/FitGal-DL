// Pure state of the library sidebar's collapsed/expanded rail.
//
// The user's own choice (`preferred`) applies to the library and settings
// views. The Dashboard collapses the sidebar by default; a manual toggle while
// the Dashboard is open is kept in `override` until the user leaves it, and
// never touches `preferred`, so leaving restores the earlier state.

/** Whether the sidebar is collapsed, as the user left it and as the Dashboard changed it. */
export interface SidebarState {
  /** The collapsed choice for the library and settings views. */
  preferred: boolean;
  /** The user's choice made while the Dashboard is open; null until they make one. */
  override: boolean | null;
}

/** Expanded, with no Dashboard override. */
export const INITIAL_SIDEBAR: SidebarState = { preferred: false, override: null };

/** Whether the sidebar is drawn as a narrow rail. */
export function isCollapsed(state: SidebarState, onDashboard: boolean): boolean {
  return onDashboard ? (state.override ?? true) : state.preferred;
}

/** The state after the user presses the collapse/expand toggle. */
export function toggled(state: SidebarState, onDashboard: boolean): SidebarState {
  const next = !isCollapsed(state, onDashboard);
  return onDashboard ? { ...state, override: next } : { ...state, preferred: next };
}

/** The state after the Dashboard is left: its override is dropped. */
export function leftDashboard(state: SidebarState): SidebarState {
  return state.override === null ? state : { ...state, override: null };
}

/** The accessible name of a game's rail tile: name, status, and the failed note when there is one. */
export function railLabel(name: string, status: string, failedNote?: string | null): string {
  return failedNote ? `${name}, ${status}, ${failedNote}` : `${name}, ${status}`;
}
