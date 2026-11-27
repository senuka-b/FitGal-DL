<!-- The library window: sidebar with the games, main area with the header and
     the selected game's focus panel, the Dashboard or the settings view, plus the
     paste and remove dialogs. -->
<script lang="ts">
  import { flushSync, onMount, untrack } from "svelte";
  import * as api from "./lib/api";
  import type { GameId, GameView, Schedule } from "./lib/api";
  import { gameAccent } from "./lib/color";
  import { focusPlace, shortcutFor } from "./lib/keys";
  import { Queue } from "./lib/queue.svelte";
  import { browseStore } from "./lib/browse.svelte";
  import { libraryStore, startLibrary, syncCovers } from "./lib/library.svelte";
  import { pickSelection } from "./lib/selection";
  import { INITIAL_SIDEBAR, isCollapsed, leftDashboard, toggled } from "./lib/sidebar";
  import { activeFileCount, primaryAction, totalSpeed } from "./lib/status";
  import type { RemoveRequest, Run } from "./lib/ui";
  import { escapeStep, type View } from "./lib/nav";
  import { selectStore } from "./lib/select.svelte";
  import { opensAtText } from "./lib/window";
  import FocusPanel from "./lib/components/FocusPanel.svelte";
  import ErrorStrip from "./lib/components/ErrorStrip.svelte";
  import BrowseView from "./lib/components/BrowseView.svelte";
  import Dashboard from "./lib/components/Dashboard.svelte";
  import Header from "./lib/components/Header.svelte";
  import PasteDialog from "./lib/components/PasteDialog.svelte";
  import RemoveDialog from "./lib/components/RemoveDialog.svelte";
  import SettingsView from "./lib/components/SettingsView.svelte";
  import Sidebar from "./lib/components/Sidebar.svelte";

  let errorText = $state("");
  let pasteOpen = $state(false);
  let pasteDialog: PasteDialog | undefined = $state();
  /** The game the add dialog adds to; `null` starts a new game. */
  let addTo: { id: GameId; name: string } | null = $state(null);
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

  onMount(() => {
    let stopLibrary = () => {};
    void startLibrary(showError).then((stop) => (stopLibrary = stop));
    void queue.connect();
    api.getSettings().then(
      (loaded) => (schedule = loaded.schedule),
      (error) => showError(error),
    );
    // The opening time depends on the clock; refresh it twice a minute.
    const clock = setInterval(() => (now = new Date()), 30_000);
    return () => {
      clearInterval(clock);
      stopLibrary();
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

  /** The one keyboard listener: maps the key to a shortcut and performs it. */
  function onKeydown(event: KeyboardEvent): void {
    const shortcut = shortcutFor({
      key: event.key,
      ctrl: event.ctrlKey,
      meta: event.metaKey,
      alt: event.altKey,
      place: focusPlace(event.target),
      dialogOpen: pasteOpen || removeRequest !== null,
      view,
    });
    if (shortcut === null) return;

    const game = selectedGame;
    if (shortcut === "paste") {
      // The browser's own paste does not reach the dialog, so read the clipboard.
      event.preventDefault();
      flushSync(() => openPaste(null));
      void pasteDialog?.pasteClipboard();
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
    } else if (shortcut === "toggle") {
      togglePrimary(game);
    } else if (shortcut === "retry") {
      void run(() => api.retry({ game: game.id }));
    } else {
      removeRequest = { target: { game: game.id }, name: game.name };
    }
    event.preventDefault();
  }
</script>

<svelte:window onkeydown={onKeydown} />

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
            onAddLinks={(target) => openPaste(target)}
          />
        {/key}
      {/if}
    </main>
  </div>

  <PasteDialog
    bind:this={pasteDialog}
    open={pasteOpen}
    {addTo}
    onClose={() => (pasteOpen = false)}
    onAdded={(id) => (pendingId = id)}
    {schedule}
  />

  <RemoveDialog
    request={removeRequest}
    liveGames={queue.games.map((game) => game.id)}
    {run}
    onClose={() => (removeRequest = null)}
  />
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
</style>
