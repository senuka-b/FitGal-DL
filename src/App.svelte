<!-- The library window: sidebar with the games, main area with the header and
     the selected game's focus panel, the Dashboard or the settings view, plus the
     paste and remove dialogs. -->
<script lang="ts">
  import { flushSync, onMount, untrack } from "svelte";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import * as api from "./lib/api";
  import type { FileView, GameId, GameView, Schedule, UpdateView } from "./lib/api";
  import { gameAccent } from "./lib/color";
  import { focusPlace, shortcutFor } from "./lib/keys";
  import { dropTarget } from "./lib/localAdd";
  import { Queue } from "./lib/queue.svelte";
  import { browseStore } from "./lib/browse.svelte";
  import { libraryStore, startLibrary, syncCovers } from "./lib/library.svelte";
  import { isLocal } from "./lib/library";
  import { pickSelection } from "./lib/selection";
  import { INITIAL_SIDEBAR, isCollapsed, leftDashboard, toggled } from "./lib/sidebar";
  import { activeFileCount, primaryAction, resumableFileCount, showDeleteSwitch, totalSpeed } from "./lib/status";
  import { gameBulk, linkCopyText, linksText } from "./lib/checks";
  import { menuItems } from "./lib/menus";
  import type { PaletteGame, PaletteItem } from "./lib/palette";
  import { canMoveFolder, parentOf } from "./lib/move";
  import type { MoveRequest } from "./lib/move";
  import type { MenuItem, MenuTarget } from "./lib/menus";
  import { cornerOf, isMenuKey, runTextAction, suppressNativeMenu, textMenuAt } from "./lib/menuDom";
  import type { TextField } from "./lib/menuDom";
  import { menuRequest } from "./lib/menuRequest.svelte";
  import type { RemoveRequest, Run } from "./lib/ui";
  import { escapeStep, type View } from "./lib/nav";
  import { selectStore } from "./lib/select.svelte";
  import { opensAtText } from "./lib/window";
  import FocusPanel from "./lib/components/FocusPanel.svelte";
  import CommandPalette from "./lib/components/CommandPalette.svelte";
  import ErrorStrip from "./lib/components/ErrorStrip.svelte";
  import BrowseView from "./lib/components/BrowseView.svelte";
  import Dashboard from "./lib/components/Dashboard.svelte";
  import AddLocalDialog from "./lib/components/AddLocalDialog.svelte";
  import Header from "./lib/components/Header.svelte";
  import PasteDialog from "./lib/components/PasteDialog.svelte";
  import ContextMenu from "./lib/components/ContextMenu.svelte";
  import RemoveDialog from "./lib/components/RemoveDialog.svelte";
  import EditFiles from "./lib/components/EditFiles.svelte";
  import MoveDialog from "./lib/components/MoveDialog.svelte";
  import SettingsView from "./lib/components/SettingsView.svelte";
  import Sidebar from "./lib/components/Sidebar.svelte";
  import UpdateDialog from "./lib/components/UpdateDialog.svelte";

  let errorText = $state("");
  let pasteOpen = $state(false);
  let paletteOpen = $state(false);
  let pasteDialog: PasteDialog | undefined = $state();
  /** The add-existing-game dialog: open, and what it starts with (a dropped program or folder). */
  let localOpen = $state(false);
  let localStart: { kind: "exe" | "folder"; path: string } | null = $state(null);
  /** True while files are dragged over the window and no dialog is open. */
  let dragging = $state(false);
  /** The game the add dialog adds to; `null` starts a new game. */
  let addTo: { id: GameId; name: string } | null = $state(null);
  /** The game whose file checklist is open; `null` keeps it closed. */
  let editGameId: GameId | null = $state(null);
  let view = $state<View>("dashboard");
  /** The view Settings returns to. */
  let settingsReturn: View = "dashboard";
  /** The sidebar's collapsed choice; the Dashboard view collapses it until the user leaves. */
  let sidebar = $state(INITIAL_SIDEBAR);
  const sidebarCollapsed = $derived(isCollapsed(sidebar, view === "dashboard"));
  $effect(() => {
    if (view !== "dashboard") untrack(() => (sidebar = leftDashboard(sidebar)));
  });
  /** The download window setting; kept here because the sidebar, focus panel and add dialog read it. */
  let schedule: Schedule = $state({
    enabled: false,
    start_minute: 0,
    end_minute: 300,
    days: [true, true, true, true, true, true, true],
  });
  /** The current time, refreshed by a timer, so "opens Fri 22:00" stays right. */
  let now: Date = $state(new Date());
  const opensAt = $derived(opensAtText(schedule, now));
  let removeRequest: RemoveRequest | null = $state(null);
  /** The folder move waiting in its dialog, or null. */
  let moveRequest: MoveRequest | null = $state(null);
  /** The update as the backend last reported it; null before the first answer. */
  let update: UpdateView | null = $state(null);
  let updateOpen = $state(false);
  /** The dialog opens by itself once per start, when an update is first found. */
  let offered = false;

  let selectedId: GameId | null = $state(null);
  /** A game just added; it is selected as soon as it appears in the list. */
  let pendingId: GameId | null = $state(null);
  /** Where the selected game sat in the list, to pick a neighbour if it is removed. */
  let lastIndex = 0;

  /** Shows a failure in the error strip: the message only, never the error kind (spec). */
  function showError(error: unknown): void {
    errorText = api.errorMessage(error);
  }

  const queue = new Queue(
    {
      snapshot: api.snapshot,
      onQueueEvent: api.onQueueEvent,
      onQueueResync: api.onQueueResync,
    },
    showError,
  );

  /** Runs a command for a component: clears the error strip on success, shows the error otherwise. */
  const run: Run = async (action) => {
    try {
      await action();
      errorText = "";
      return true;
    } catch (error) {
      showError(error);
      return false;
    }
  };

  /** Takes the backend's update state; opens the dialog the first time one is found, and while installing. */
  function applyUpdate(next: UpdateView): void {
    update = next;
    if (next.state === "available" && !offered) {
      offered = true;
      updateOpen = true;
    } else if (next.state === "installing") {
      updateOpen = true;
    }
  }

  onMount(() => {
    let stopLibrary = () => {};
    let stopUpdate = () => {};
    let stopDrop = () => {};
    let gone = false;
    void startLibrary(showError).then((stop) => (stopLibrary = stop));
    void queue.connect();
    api.getSettings().then(
      (loaded) => (schedule = loaded.schedule),
      (error) => showError(error),
    );
    // Listen first, then ask: the check may finish before the listener is attached.
    // A reply that arrives after an event is older than it, so it is dropped.
    let eventSeen = false;
    api
      .onUpdateEvent((next) => {
        eventSeen = true;
        applyUpdate(next);
      })
      .then(
        (stop) => {
          if (gone) stop();
          else stopUpdate = stop;
          return api.updateStatus().then((reply) => {
            if (!eventSeen) applyUpdate(reply);
          });
        },
        (error) => showError(error),
      )
      .catch((error) => showError(error));
    // Dropping a program or folder on the window opens the add-existing-game dialog; other drops are ignored.
    getCurrentWebview()
      .onDragDropEvent((event) => {
        const payload = event.payload;
        if (payload.type === "enter" || payload.type === "over") {
          dragging = document.querySelector("dialog[open]") === null;
        } else if (payload.type === "leave") {
          dragging = false;
        } else {
          dragging = false;
          if (document.querySelector("dialog[open]") !== null) return;
          const paths = payload.paths;
          void api.pathKinds(paths).then((kinds) => {
            if (document.querySelector("dialog[open]") !== null) return;
            const dirs = new Set(paths.filter((_, index) => kinds[index] === "dir"));
            const target = dropTarget(paths, (path) => dirs.has(path));
            if (target !== null) openLocal(target);
          }, showError);
        }
      })
      .then(
        (stop) => (gone ? stop() : (stopDrop = stop)),
        (error) => showError(error),
      );
    // The opening time depends on the clock; refresh it twice a minute.
    const clock = setInterval(() => (now = new Date()), 30_000);
    return () => {
      gone = true;
      clearInterval(clock);
      stopUpdate();
      stopLibrary();
      stopDrop();
      queue.disconnect();
    };
  });

  // Re-pick the selection whenever the list of games changes.
  $effect(() => {
    const ids = queue.games.map((game) => game.id);
    untrack(() => {
      const next = pickSelection(ids, { selected: selectedId, pending: pendingId, lastIndex });
      selectedId = next;
      if (next !== null) lastIndex = ids.indexOf(next);
      if (next === pendingId) pendingId = null;
    });
  });

  // Fetch a cover when a game gains one; drop it when a game loses it.
  $effect(() => {
    syncCovers(libraryStore.views);
  });

  const selectedGame = $derived(queue.games.find((game) => game.id === selectedId) ?? null);
  const glow = $derived(selectedGame ? gameAccent(selectedGame) : null);
  const editGame = $derived(editGameId === null ? null : (queue.games.find((game) => game.id === editGameId) ?? null));
  // A game removed while its checklist is open closes the checklist.
  $effect(() => {
    if (editGameId !== null && editGame === null) editGameId = null;
  });
  /** The context game colour for edges: the selected game's, or neutral grey with none. */
  const contextGame = $derived(glow ?? "#8a9299");

  function select(id: GameId): void {
    selectedId = id;
    view = "library";
    lastIndex = queue.games.findIndex((game) => game.id === id);
  }

  /** Moves the selection by `step` games and focuses that game's sidebar button; the view stays. */
  function move(step: number): void {
    const games = queue.games;
    if (games.length === 0) return;
    const index = selectedId === null ? -1 : games.findIndex((game) => game.id === selectedId);
    const next = games[Math.min(games.length - 1, Math.max(0, index + step))];
    const keep = view;
    select(next.id);
    view = keep;
    document.querySelector<HTMLElement>(`[data-game-id="${CSS.escape(String(next.id))}"]`)?.focus();
  }

  /** Runs the selected game's main action (pause, resume or retry). */
  function togglePrimary(game: GameView): void {
    const target = { game: game.id };
    const action = primaryAction(game.files);
    // While the folder moves only a pause goes through, as on the panel.
    if (game.moving && action !== "pause") return;
    if (action === "pause") void run(() => api.pause(target));
    else if (action === "resume") void run(() => api.start(target));
    else if (action === "retry") void run(() => api.retry(target));
  }

  /** The Browse FitGirl tab: opens Browse, or closes the open post when already there. */
  function showBrowse(): void {
    if (view === "browse") browseStore.closePost();
    else view = "browse";
  }

  /** Opens Settings, remembering the view to come back to, or leaves it when already open. */
  function toggleSettings(): void {
    if (view === "settings") {
      leaveSettings();
    } else {
      settingsReturn = view;
      view = "settings";
    }
  }

  /** Returns from Settings to the view before it; a game's page that is gone falls back to My games. */
  function leaveSettings(): void {
    view = settingsReturn === "library" && selectedGame === null ? "dashboard" : settingsReturn;
  }

  // The last game goes away while its page is open: show My games and its empty state.
  $effect(() => {
    if (queue.games.length === 0 && view === "library") view = "dashboard";
  });

  /** Opens the add dialog: for a new game, or for more links in `target`. */
  function openPaste(target: { id: GameId; name: string } | null): void {
    addTo = target;
    pasteOpen = true;
  }

  /** Browse's Download button: opens the add dialog with the post's address. */
  function downloadPost(url: string): void {
    flushSync(() => openPaste(null));
    void pasteDialog?.openWith(url);
  }

  /** Opens the add-existing-game dialog, empty or with a dropped program or folder. */
  function openLocal(target: { kind: "exe" | "folder"; path: string } | null): void {
    localStart = target;
    localOpen = true;
  }

  /** The games for the palette, in the sidebar's order. Play follows the rule of the Play button; pause and resume the bulk rule. */
  const paletteGames: PaletteGame[] = $derived(
    queue.games.map((game) => {
      const library = libraryStore.views[game.id];
      const bulk = gameBulk([game]);
      return {
        id: game.id,
        name: game.name,
        canPlay: library?.install.state === "installed" && !library.playing,
        canPause: bulk.pause,
        canMove: canMoveFolder(game, library).ok,
        canEdit: game.origin?.kind !== "local" && game.moving === null,
        canResume: bulk.start,
      };
    }),
  );

  /** Asks for the folder to move a game into, then opens the confirmation. Nothing happens when the picker is dismissed. */
  function startMove(game: GameView): void {
    // A move already running: reopen its dialog on the progress.
    if (game.moving) {
      moveRequest = { game: game.id, parent: parentOf(game.moving.to) };
      return;
    }
    if (!canMoveFolder(game, libraryStore.views[game.id]).ok) return;
    void run(async () => {
      const parent = await api.pickFolder(parentOf(game.folder));
      if (parent === null) return;
      queue.clearMove(game.id);
      moveRequest = { game: game.id, parent };
    });
  }

  /** Closes the move dialog. A result it showed is forgotten; a move still running keeps going and its end is reported by the effect below. */
  function closeMove(): void {
    const request = moveRequest;
    moveRequest = null;
    if (request && !queue.games.find((game) => game.id === request.game)?.moving) queue.clearMove(request.game);
  }

  // A move that ends while its dialog is closed has nobody to tell the user: the error strip does.
  $effect(() => {
    for (const [id, result] of Object.entries(queue.lastMove)) {
      if (moveRequest?.game === id) continue;
      if (!result.ok) errorText = result.reason;
      else if (result.warning !== null) errorText = result.warning;
      queue.clearMove(id);
    }
  });

  /** Runs a palette row with the code the matching button already calls, then closes the palette. */
  function runPaletteItem(item: PaletteItem): void {
    paletteOpen = false;
    if (item.kind === "fitgirl") {
      view = "browse";
      browseStore.search(item.query);
    } else if (item.kind === "action") {
      switch (item.action) {
        case "games":
          view = "dashboard";
          break;
        case "browse":
          showBrowse();
          break;
        case "add":
          openPaste(null);
          break;
        case "add-local":
          openLocal(null);
          break;
        case "settings":
          toggleSettings();
          break;
        case "pause-all":
          void run(() => api.pause("all"));
          break;
        case "resume-all":
          void run(() => api.start("all"));
          break;
        default: {
          const never: never = item;
          throw new Error(`unhandled palette action ${JSON.stringify(never)}`);
        }
      }
    } else {
      const games = [item.gameId];
      switch (item.action) {
        case "open":
          select(item.gameId);
          break;
        case "play":
          void run(() => api.libraryPlay(item.gameId));
          break;
        case "folder":
          void run(() => api.openFolder(item.gameId));
          break;
        case "move-folder": {
          const game = queue.games.find((candidate) => candidate.id === item.gameId);
          if (game) startMove(game);
          break;
        }
        case "choose-files":
          editGameId = item.gameId;
          break;
        case "pause":
          void run(() => api.bulkAction("pause", { games }));
          break;
        case "resume":
          void run(() => api.bulkAction("start", { games }));
          break;
      }
    }
  }

  /** The one keyboard listener: maps the key to a shortcut and performs it. */
  function onKeydown(event: KeyboardEvent): void {
    if (isMenuKey(event)) {
      // A dialog's own menu handles the key inside it.
      const focused = document.activeElement;
      if (focused?.closest("dialog[open]")) return;
      event.preventDefault();
      if (focused === null || focused === document.body) openMenuFor(document.body, 0, 0);
      else openMenuFor(focused, cornerOf(focused).x, cornerOf(focused).y);
      return;
    }
    const shortcut = shortcutFor({
      key: event.key,
      ctrl: event.ctrlKey,
      meta: event.metaKey,
      alt: event.altKey,
      place: focusPlace(event.target),
      dialogOpen:
        pasteOpen || removeRequest !== null || moveRequest !== null || document.querySelector("dialog[open]") !== null,
      view,
    });
    if (shortcut === null) return;

    const game = selectedGame;
    if (shortcut === "paste") {
      // The browser's own paste does not reach the dialog, so read the clipboard.
      event.preventDefault();
      flushSync(() => openPaste(null));
      void pasteDialog?.pasteClipboard();
    } else if (shortcut === "palette") {
      // Open only: a press while the palette is open never reaches here (it closes itself).
      paletteOpen = true;
    } else if (shortcut === "escape") {
      // A menu or tooltip that already used this Escape keeps it.
      if (event.defaultPrevented) return;
      const step = escapeStep({
        view,
        selecting: selectStore.active,
        postOpen: browseStore.detail !== null || browseStore.opening,
      });
      if (step === null) return;
      if (step === "end-select") selectStore.end();
      else if (step === "close-post") browseStore.closePost();
      else if (step === "leave-settings") leaveSettings();
      else view = "dashboard";
    } else if (shortcut === "up" || shortcut === "down") {
      move(shortcut === "up" ? -1 : 1);
    } else if (game === null) {
      return;
    } else if (game.moving && shortcut !== "toggle") {
      // The folder is moving: retry and remove wait, as on the panel's buttons.
      return;
    } else if (shortcut === "toggle") {
      togglePrimary(game);
    } else if (shortcut === "retry") {
      void run(() => api.retry({ game: game.id }));
    } else {
      removeRequest = { target: { game: game.id }, name: game.name };
    }
    event.preventDefault();
  }

  /** An open right-click menu: what it is for, its items and where it sits. */
  interface OpenMenu {
    target: MenuTarget;
    items: MenuItem[];
    x: number;
    y: number;
    /** The text field a text menu acts on. */
    field: TextField | null;
    /** The selected page text a selection menu copies. */
    text: string;
  }

  let menu = $state.raw<OpenMenu | null>(null);

  /** What a right-click on `element` is about: selected text or a field, else the surface that carries `data-menu`, else the app. */
  function menuTargetAt(element: Element): Pick<OpenMenu, "target" | "field" | "text"> {
    const found = { field: null, text: "" };
    const textual = textMenuAt(element);
    if (textual) return textual;

    const holder = element.closest<HTMLElement>("[data-menu]");
    const id = holder?.dataset.menuId ?? "";
    const kind = holder?.dataset.menu;
    if (kind === "game" || kind === "game-page") {
      const game = queue.games.find((candidate) => candidate.id === id);
      if (game) {
        const onCard = kind === "game" && selectStore.gamesOn && element.closest("aside") === null;
        if (onCard) {
          if (!selectStore.games.has(id)) selectStore.clickGame(id, [id], false);
          const games = queue.games.filter((candidate) => selectStore.games.has(candidate.id));
          return { ...found, target: { kind: "game-selection", games } };
        }
        const page = kind === "game-page";
        const target: MenuTarget = {
          kind: "game",
          game,
          view: libraryStore.views[game.id],
          onOwnPage: page || (view === "library" && selectedId === game.id),
          scheduleLocked: !schedule.enabled && !game.scheduled,
          canDeleteSwitch: showDeleteSwitch(game),
          selectable: !page,
        };
        return { ...found, target };
      }
    } else if (kind === "file") {
      const file = queue.games.flatMap((candidate) => candidate.files).find((candidate) => candidate.id === id);
      if (file) {
        if (selectStore.filesOn && selectStore.files.has(file.id)) {
          const owner = queue.games.find((candidate) => candidate.id === file.game_id);
          const files = (owner?.files ?? []).filter((candidate) => selectStore.files.has(candidate.id));
          return { ...found, target: { kind: "file-selection", files } };
        }
        return { ...found, target: { kind: "file", file } };
      }
    } else if (kind === "browse-card") {
      return { ...found, target: { kind: "browse-card", url: id } };
    } else if (kind === "browse-post" && browseStore.detail !== null) {
      return { ...found, target: { kind: "browse-post", detail: browseStore.detail } };
    }
    return { ...found, target: { kind: "app" } };
  }

  /** Opens the page's menu for `element` at (x, y); a target with no items opens nothing. */
  function openMenuFor(element: Element, x: number, y: number): void {
    const found = menuTargetAt(element);
    const items = menuItems(found.target, false);
    menu = items.length === 0 ? null : { ...found, items, x, y };
  }

  /** Right-click: always cancels the webview's menu, then opens ours unless the click is inside a dialog (which has its own). */
  function onContextmenu(event: MouseEvent): void {
    if (!suppressNativeMenu(event)) return;
    if (!(event.target instanceof Element) || event.target.closest("dialog[open]")) return;
    openMenuFor(event.target, event.clientX, event.clientY);
  }

  /** Runs a game menu item: the same calls as the visible controls. */
  function runGameItem(id: string, game: GameView): void {
    const target = { game: game.id };
    switch (id) {
      case "open":
        select(game.id);
        break;
      case "play":
        void run(() => api.libraryPlay(game.id));
        break;
      case "pause":
        void run(() => api.pause(target));
        break;
      case "resume":
        void run(() => api.start(target));
        break;
      case "retry":
        void run(() => api.retry(target));
        break;
      case "extract":
      case "retry-extract":
        void run(() => api.extract(game.id, null));
        break;
      case "cancel-extract":
        void run(() => api.cancelExtract(game.id));
        break;
      case "password":
        menuRequest.password = game.id;
        select(game.id);
        break;
      case "open-folder":
        void run(() => api.openFolder(game.id));
        break;
      case "add-links":
        openPaste({ id: game.id, name: game.name });
        break;
      case "copy-links":
        void run(() => api.copyText(linksText(game.files)));
        break;
      case "scheduled":
        void run(() => api.setGameScheduled(game.id, !game.scheduled));
        break;
      case "delete-archives":
        void run(() => api.setGameDeleteArchives(game.id, !game.delete_archives));
        break;
      case "select":
        selectStore.startGames(game.id);
        view = "dashboard";
        break;
      case "move-folder":
        startMove(game);
        break;
      case "choose-files":
        editGameId = game.id;
        break;
      case "remove":
        removeRequest = { target, name: game.name };
        break;
    }
  }

  /** Runs a file menu item: the same calls as the row's buttons. */
  function runFileItem(id: string, file: FileView): void {
    const target = { file: file.id };
    switch (id) {
      case "start":
        void run(() => api.start(target));
        break;
      case "pause":
        void run(() => api.pause(target));
        break;
      case "retry":
        void run(() => api.retry(target));
        break;
      case "redownload":
        void run(() => api.redownload(target));
        break;
      case "copyLink":
        void run(() => api.copyText(linkCopyText(file)));
        break;
      case "replaceLink":
        menuRequest.replaceFile = file.id;
        break;
      case "copyError":
        void run(() => api.copyText(file.last_error ?? ""));
        break;
      case "remove":
        removeRequest = { target: { files: [file.id] }, name: file.filename };
        break;
    }
  }

  /** Runs the chosen item of the open page menu. */
  function runMenuItem(id: string): void {
    const current = menu;
    if (!current) return;
    const target = current.target;
    switch (target.kind) {
      case "text":
      case "selection":
        void run(() => runTextAction(id, current.field, current.text));
        break;
      case "game":
        runGameItem(id, target.game);
        break;
      case "game-selection": {
        const games = target.games.map((game) => game.id);
        if (id === "bulk-pause") void run(() => api.bulkAction("pause", { games }));
        else if (id === "bulk-start") void run(() => api.bulkAction("start", { games }));
        else if (id === "bulk-remove") removeRequest = { target: { games }, name: "" };
        break;
      }
      case "file":
        runFileItem(id, target.file);
        break;
      case "file-selection": {
        const files = target.files.map((file) => file.id);
        if (id === "bulk-pause") void run(() => api.bulkAction("pause", { files }));
        else if (id === "bulk-start") void run(() => api.bulkAction("start", { files }));
        else if (id === "bulk-retry") void run(() => api.bulkAction("retry", { files }));
        else if (id === "bulk-remove") {
          const name = files.length === 1 ? target.files[0].filename : `${files.length} files`;
          removeRequest = { target: { files }, name };
        }
        break;
      }
      case "browse-card":
        if (id === "view") void browseStore.openPost(target.url);
        else if (id === "download") downloadPost(target.url);
        else if (id === "copy-address") void run(() => api.copyText(target.url));
        break;
      case "browse-post":
        if (id === "download") downloadPost(target.detail.card.url);
        else if (id === "back") browseStore.closePost();
        else if (id === "copy-address") void run(() => api.copyText(target.detail.card.url));
        break;
      case "app":
        if (id === "paste-links") openPaste(null);
        else if (id === "games") view = "dashboard";
        else if (id === "browse") showBrowse();
        else if (id === "settings") toggleSettings();
        else if (id === "pause-all") void run(() => api.pause("all"));
        else if (id === "resume-all") void run(() => api.start("all"));
        break;
    }
  }
</script>

<svelte:window onkeydown={onKeydown} oncontextmenu={onContextmenu} />

<div class="context" style="--game: {contextGame}">
  <div class="layout">
    <Sidebar
      games={queue.games}
      {selectedId}
      speeds={queue.speeds}
      {opensAt}
      onSelect={select}
      onPaste={() => openPaste(null)}
      collapsed={sidebarCollapsed}
      onToggleCollapsed={() => (sidebar = toggled(sidebar, view === "dashboard"))}
    />

    <main style={glow ? `--glow: ${glow}` : undefined} class:glowing={glow !== null}>
      <Header
        {view}
        onGames={() => (view = "dashboard")}
        onBrowse={showBrowse}
        speed={totalSpeed(queue.speeds)}
        activeFiles={activeFileCount(queue.games)}
        {run}
        settingsOpen={view === "settings"}
        onToggleSettings={toggleSettings}
        onSearch={() => (paletteOpen = true)}
        {update}
        onUpdate={() => (updateOpen = true)}
      />
      {#if errorText}
        <ErrorStrip message={errorText} onDismiss={() => (errorText = "")} />
      {/if}

      {#if view === "settings"}
        <SettingsView onClose={leaveSettings} onSaved={(saved) => (schedule = saved)} />
      {:else if view === "browse"}
        <BrowseView onDownload={downloadPost} />
      {:else if view === "dashboard"}
        <Dashboard
          games={queue.games}
          speeds={queue.speeds}
          {run}
          onOpen={select}
          {selectedId}
          onRemove={(request) => (removeRequest = request)}
          onBrowse={() => (view = "browse")}
          onPaste={() => openPaste(null)}
          onAddLocal={() => openLocal(null)}
        />
      {:else if selectedGame}
        {#key selectedGame.id}
          <FocusPanel
            game={selectedGame}
            speeds={queue.speeds}
            {schedule}
            {opensAt}
            {run}
            onRemove={(request) => (removeRequest = request)}
            onMove={() => startMove(selectedGame)}
            onAddLinks={(target) => openPaste(target)}
            onEditFiles={(id) => (editGameId = id)}
          />
        {/key}
      {/if}
    </main>
  </div>

  <CommandPalette
    open={paletteOpen}
    games={paletteGames}
    onRun={runPaletteItem}
    onClose={() => (paletteOpen = false)}
  />

  <PasteDialog
    bind:this={pasteDialog}
    open={pasteOpen}
    {addTo}
    onClose={() => (pasteOpen = false)}
    onAdded={(id) => (pendingId = id)}
    {schedule}
  />

  <AddLocalDialog open={localOpen} start={localStart} onClose={() => (localOpen = false)} />

  {#if update}
    <UpdateDialog
      open={updateOpen}
      view={update}
      resumable={resumableFileCount(queue.games)}
      {run}
      onClose={() => (updateOpen = false)}
    />
  {/if}

  <RemoveDialog
    request={removeRequest}
    liveGames={queue.games.map((game) => game.id)}
    localGames={queue.games.filter(isLocal).map((game) => game.id)}
    {run}
    onClose={() => (removeRequest = null)}
  />

  <EditFiles game={editGame} onClose={() => (editGameId = null)} {run} />

  <MoveDialog
    request={moveRequest}
    game={moveRequest ? queue.games.find((game) => game.id === moveRequest?.game) : undefined}
    result={moveRequest ? queue.lastMove[moveRequest.game] : undefined}
    onClose={closeMove}
  />

  {#key menu}
    {#if menu}
      <ContextMenu items={menu.items} x={menu.x} y={menu.y} onRun={runMenuItem} onClose={() => (menu = null)} />
    {/if}
  {/key}

  {#if dragging}
    <div class="drop" aria-hidden="true">
      <p>Drop a game's .exe or folder</p>
    </div>
  {/if}
</div>

<style>
  /* Carries --game to the main area and the dialogs without adding a box. */
  .context {
    display: contents;
  }

  .layout {
    display: grid;
    grid-template-columns: auto 1fr;
    height: 100vh;
  }

  main {
    position: relative;
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    overflow: hidden;
    isolation: isolate;
  }

  /* The one radial glow, in the selected game's colour, behind everything in main. */
  main.glowing::before {
    content: "";
    position: absolute;
    inset: 0;
    z-index: -1;
    background: radial-gradient(
      ellipse 60% 50% at 70% 0%,
      color-mix(in srgb, var(--glow) 12%, transparent),
      transparent 70%
    );
    pointer-events: none;
  }

  /* The quiet full-window target while files are dragged over. It never fades, so reduced motion needs no special case. */
  .drop {
    position: fixed;
    inset: 0;
    z-index: 10;
    display: flex;
    align-items: center;
    justify-content: center;
    border: 2px dashed var(--rule-strong);
    background: color-mix(in srgb, var(--bg) 85%, transparent);
    pointer-events: none;
  }

  .drop p {
    margin: 0;
    font-family: var(--font-display);
    font-size: var(--fs-stat);
    letter-spacing: 0.04em;
    color: var(--text-muted);
  }
</style>
