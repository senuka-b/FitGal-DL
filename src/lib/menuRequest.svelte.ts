// Asks from the right-click menu to inline UI that lives inside a component: the
// game page's password dialog and a file row's replace-link form. The component
// takes the request when it sees it and clears it.

import type { FileId, GameId } from "./api";

class MenuRequest {
  /** The game whose extraction password dialog should open. */
  password = $state<GameId | null>(null);
  /** The file whose replace-link form should open. */
  replaceFile = $state<FileId | null>(null);
}

export const menuRequest = new MenuRequest();
