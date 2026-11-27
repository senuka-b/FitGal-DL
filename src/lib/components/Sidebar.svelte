<!-- Library sidebar: brand row with the collapse toggle, the Dashboard entry, one
     entry per game, and the paste button. Collapsed, it is a narrow rail of cover tiles. -->
<script lang="ts">
  import type { GameId, GameView } from "../api";
  import { gameAccent } from "../color";
  import { untrack } from "svelte";
  import { completionStage, gameCompleted, prefersReducedMotion, staggerDelayMs } from "../motion";
  import { barSegments, gamePercent, gameSidebarLine, type Speeds } from "../status";
  import { railLabel } from "../sidebar";
  import Cover from "./Cover.svelte";
  import { libraryLine } from "../library";
  import { coverCache, libraryStore } from "../library.svelte";
  import ProgressBar from "./ProgressBar.svelte";
  import * as api from "../api";
  import { allState, applyClick, gameBulk, indeterminate, prune, setAll } from "../checks";
  import type { Run } from "../ui";

  interface Props {
    games: GameView[];
    selectedId: GameId | null;
    speeds: Speeds;
    /** Opening time of the download window (`HH:MM`), or null when it is off. */
    opensAt: string | null;
    run: Run;
    onSelect: (id: GameId) => void;
    onPaste: () => void;
    /** Whether the Dashboard is the open view. */
    dashboardOpen: boolean;
    onDashboard: () => void;
    /** Whether the Browse view is open. */
    browseOpen: boolean;
    onBrowse: () => void;
    /** Drawn as a narrow rail: no names, tiles and bars only. */
    collapsed: boolean;
    onToggleCollapsed: () => void;
  }

  let {
    games,
    selectedId,
    speeds,
    opensAt,
    run,
    onSelect,
    onPaste,
    dashboardOpen,
    onDashboard,
    browseOpen,
    onBrowse,
    collapsed,
    onToggleCollapsed,
  }: Props = $props();

  // Last completion stage seen per game. A game with no entry here (first
  // render, snapshot load, newly added) has no previous stage and never flashes.
  const stages = new Map<GameId, number>();
  let flashing = $state(new Set<GameId>());
  $effect(() => {
    const finished: GameId[] = [];
    const present = new Set<GameId>();
    for (const game of games) {
      const next = completionStage(game);
      if (gameCompleted(stages.get(game.id) ?? null, next)) finished.push(game.id);
      stages.set(game.id, next);
      present.add(game.id);
    }
    for (const id of stages.keys()) if (!present.has(id)) stages.delete(id);
    if (finished.length > 0 && !prefersReducedMotion()) {
      untrack(() => (flashing = new Set([...flashing, ...finished])));
    }
  });

  /** Clears an entry's flash class once its animation has played. */
  function endFlash(event: AnimationEvent, id: GameId): void {
    if (event.animationName !== "flash") return;
    const rest = new Set(flashing);
    rest.delete(id);
    flashing = rest;
  }

  // Checked games: the check boxes' state, kept apart from the opened game.
  let checked = $state(new Set<GameId>());
  let anchor: GameId | null = null;
  const order = $derived(games.map((game) => game.id));
  const allChecked = $derived(allState(order, checked));
  const bulk = $derived(gameBulk(games.filter((game) => checked.has(game.id))));

  // Drop checks for games that left the list.
  $effect(() => {
    const kept = prune(checked, order);
    if (kept.size !== checked.size) checked = kept;
  });

  /** A game's box was toggled; with `shift` the range from the anchor takes the box's new state. */
  function check(id: GameId, shift: boolean): void {
    ({ checked, anchor } = applyClick(checked, anchor, order, id, shift));
  }

  // Set by Shift+Space so the click the browser then sends on key release is ignored.
  let skipClick = false;

  /** Plain click or Shift-click on a game's box. */
  function click(id: GameId, event: MouseEvent & { currentTarget: HTMLInputElement }): void {
    if (skipClick) {
      skipClick = false;
      // The key release toggled the box again; put it back to the state kept here.
      event.currentTarget.checked = checked.has(id);
      return;
    }
    check(id, event.shiftKey);
  }

  /** Shift+Space extends the range like Shift-click; a bare Space is the native toggle. */
  function keydown(id: GameId, event: KeyboardEvent): void {
    if (event.key !== " " || !event.shiftKey) return;
    event.preventDefault();
    skipClick = true;
    check(id, true);
  }

  /** The click for a Space press comes right after its key release; drop the flag once it has passed. */
  function keyup(event: KeyboardEvent): void {
    if (event.key === " " && skipClick) setTimeout(() => (skipClick = false), 0);
  }

  function checkAll(): void {
    checked = setAll(order, allChecked !== "all");
    anchor = null;
  }

  function bulkRun(action: "pause" | "start"): void {
    const games = order.filter((id) => checked.has(id));
    void run(() => api.bulkAction(action, { games }));
  }
</script>

<aside aria-label="Library" class:collapsed class:any={checked.size > 0}>
  <div class="inner">
  <div class="brand">
    {#if !collapsed}
      <span class="id">
        <span class="logo">FITGAL</span>
        <span class="all">
          {#if games.length > 0}
            <input
              type="checkbox"
              class="selall"
              aria-label="Select all games"
              checked={allChecked === "all"}
              use:indeterminate={allChecked === "some"}
              onclick={checkAll}
            />
          {/if}
          <span class="count num">{games.length} {games.length === 1 ? "game" : "games"}</span>
        </span>
      </span>
    {/if}
    <button
      type="button"
      class="collapse"
      aria-expanded={!collapsed}
      aria-label={collapsed ? "Expand library" : "Collapse library"}
      title={collapsed ? "Expand library" : "Collapse library"}
      onclick={onToggleCollapsed}
    >
      <span class="panel-mark" aria-hidden="true"></span>
    </button>
  </div>

  <div class="dash-row">
    <button
      type="button"
      class="dash"
      class:selected={dashboardOpen}
      aria-pressed={dashboardOpen}
      aria-label="Dashboard"
      title="Dashboard"
      onclick={onDashboard}
    >
      {#if collapsed}
        <span class="grid-mark" aria-hidden="true"><i></i><i></i><i></i><i></i></span>
      {:else}
        <span class="name">Dashboard</span>
      {/if}
    </button>
  </div>

  <div class="dash-row">
    <button
      type="button"
      class="dash"
      class:selected={browseOpen}
      aria-pressed={browseOpen}
      aria-label="Browse"
      title="Browse"
      onclick={onBrowse}
    >
      {#if collapsed}
        <span class="search-mark" aria-hidden="true"></span>
      {:else}
        <span class="name">Browse</span>
      {/if}
    </button>
  </div>

  <ul aria-label="Games" class:any={checked.size > 0}>
    {#each games as game, index (game.id)}
      {@const line = gameSidebarLine(game, speeds, opensAt)}
      {@const lib = libraryLine(libraryStore.views[game.id], game.extraction.state === "done")}
      {@const accent = gameAccent(game)}
      <li class="fade-up" style="--delay: {staggerDelayMs(index)}ms">
        <label class="check">
          <input
            type="checkbox"
            aria-label="Select {game.name}"
            checked={checked.has(game.id)}
            onclick={(event) => click(game.id, event)}
            onkeydown={(event) => keydown(game.id, event)}
            onkeyup={keyup}
          />
        </label>
        <button
          type="button"
          class="entry"
          class:selected={game.id === selectedId}
          class:rail={collapsed}
          class:waiting={line.key === "waiting"}
          class:flash={flashing.has(game.id)}
          aria-current={game.id === selectedId ? "true" : undefined}
          data-game-id={game.id}
          aria-label={collapsed ? railLabel(game.name, lib?.text ?? line.text, line.failedNote) : undefined}
          title={collapsed ? game.name : undefined}
          style="--game: {accent}; --flash: {accent}; --tile-edge: var({lib?.tone === 'amber' ? '--st-waiting' : `--st-${line.key}`})"
          onclick={() => onSelect(game.id)}
          onanimationend={(event) => endFlash(event, game.id)}
        >
          <Cover name={game.name} variant="tile" src={coverCache[game.id]} />
          {#if collapsed}
            <span class="rail-bar">
              <ProgressBar
                segments={barSegments(game.files)}
                {accent}
                size="thin"
                percent={gamePercent(game.files) * 100}
                label="{game.name} progress"
              />
            </span>
          {:else}
            <span class="text">
              <span class="name" title={game.name}>{game.name}</span>
              <span class="line num">
                {#if lib}
                  <span style="color: {lib.tone === 'amber' ? 'var(--st-waiting-text)' : 'var(--text-muted)'}">{lib.text}</span>
                {:else}
                  <span style="color: var(--st-{line.key}-text)">{line.text}</span>
                {/if}
                {#if line.failedNote}
                  <span style="color: var(--st-failed-text)"> · {line.failedNote}</span>
                {/if}
              </span>
              <ProgressBar
                segments={barSegments(game.files)}
                {accent}
                size="thin"
                percent={gamePercent(game.files) * 100}
                label="{game.name} progress"
              />
            </span>
          {/if}
        </button>
      </li>
    {/each}
  </ul>

  <!-- Always rendered, so the live region is announced when it first fills. -->
  <span class="sr-only" aria-live="polite">{checked.size > 0 ? `${checked.size} selected` : ""}</span>
  {#if checked.size > 0}
    <div class="bar">
      <span class="picked num" aria-hidden="true">{collapsed ? checked.size : `${checked.size} selected`}</span>
      {#if bulk.pause}
        <button type="button" onclick={() => bulkRun("pause")}>Pause</button>
      {/if}
      {#if bulk.start}
        <button type="button" onclick={() => bulkRun("start")}>Resume</button>
      {/if}
      <button type="button" onclick={() => (checked = new Set())}>Clear</button>
    </div>
  {/if}

  <button type="button" class="paste" aria-label="Paste links" title="Paste links (Ctrl V)" onclick={onPaste}>
    <span>{collapsed ? "+" : "+ Paste links"}</span>
    {#if !collapsed}<kbd>Ctrl V</kbd>{/if}
  </button>
  </div>
</aside>

<style>
  aside {
    display: flex;
    flex-direction: column;
    flex: none;
    width: var(--sidebar-width);
    min-height: 0;
    overflow: hidden;
    background: var(--bg-sidebar);
    border-right: 1px solid var(--rule);
    transition: width var(--dur-slow) var(--ease-out);
  }

  aside.collapsed {
    width: var(--sidebar-rail);
  }

  /* Fixed at the open width, so the text does not reflow while the aside animates and clips it. */
  .inner {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-height: 0;
    width: var(--sidebar-width);
  }

  .collapsed .inner {
    width: var(--sidebar-rail);
  }

  .brand {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: var(--sp-3) var(--sp-3) var(--sp-3) var(--sp-4);
  }

  .collapsed .brand {
    justify-content: center;
    padding: var(--sp-3) 0;
  }

  .id {
    display: flex;
    align-items: baseline;
    gap: var(--sp-3);
    min-width: 0;
  }

  .logo {
    font-family: var(--font-display);
    font-weight: 700;
    font-size: 20px;
    letter-spacing: 0.08em;
  }

  .count {
    font-size: var(--fs-small);
    color: var(--text-muted);
  }

  ul {
    flex: 1;
    min-height: 0;
    margin: 0;
    padding: 6px;
    list-style: none;
    overflow-y: auto;
    overflow-x: hidden;
  }

  /* The frame and glow are one box-shadow list, so selecting fades both in. */
  .entry {
    position: relative;
    display: flex;
    align-items: center;
    gap: var(--sp-3);
    width: 100%;
    padding: var(--sp-2) calc(var(--sp-4) - 6px);
    box-shadow:
      inset 0 0 0 1px transparent,
      0 0 18px -4px transparent;
    transition:
      background-color var(--dur-fast) linear,
      box-shadow var(--dur-mid) var(--ease-out);
  }

  .entry:hover {
    background: var(--bg-selected);
  }

  .entry.waiting {
    background: color-mix(in srgb, var(--st-waiting) 10%, transparent);
  }

  /* Selected: a 1px frame in the game edge colour (inset, so the list's scroll clip keeps it) and a soft game-colour glow. */
  .entry.selected {
    background: var(--bg-selected);
    box-shadow:
      inset 0 0 0 1px var(--game-edge),
      0 0 18px -4px var(--game);
  }

  /* A waiting entry is amber, so its frame and glow are too: never a game-colour edge on amber. */
  .entry.selected.waiting {
    background: color-mix(in srgb, var(--st-waiting) 14%, var(--bg-selected));
    box-shadow:
      inset 0 0 0 1px var(--st-waiting),
      0 0 18px -4px var(--st-waiting);
  }

  /* Completion flash: an overlay in the game colour that fades out once. */
  .entry.flash::after {
    content: "";
    position: absolute;
    inset: 0;
    pointer-events: none;
    animation: flash var(--dur-slow) var(--ease-out);
  }

  /* Selection stripe in the game colour; amber on a waiting entry. */
  .entry.selected::before {
    content: "";
    position: absolute;
    left: 0;
    top: 0;
    bottom: 0;
    width: 3px;
    background: var(--game);
  }

  .entry.selected.waiting::before {
    background: var(--st-waiting);
  }

  /* The cover tile's outline is the game's status colour; dimmer when not selected. */
  .entry :global(.tile) {
    flex: none;
    box-shadow: 0 0 0 1px color-mix(in srgb, var(--tile-edge) 70%, transparent);
  }

  .entry.selected :global(.tile) {
    box-shadow: 0 0 0 1px var(--tile-edge);
  }

  .text {
    display: flex;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
    flex: 1;
  }

  .name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--text);
  }

  /* Wraps rather than clipping: "waiting for schedule · Fri 01:26" must keep its time. */
  .line {
    font-size: var(--fs-small);
    overflow-wrap: anywhere;
  }

  /* Game check boxes: hidden until the row is hovered or focused, or while any game is checked. */
  li {
    position: relative;
  }

  .check {
    position: absolute;
    left: 2px;
    top: 50%;
    z-index: 1;
    display: flex;
    padding: 3px;
    transform: translateY(-50%);
    background: var(--bg-sidebar);
    opacity: 0;
    transition: opacity var(--dur-fast) linear;
  }

  li:hover .check,
  li:focus-within .check,
  ul.any .check {
    opacity: 1;
  }

  input[type="checkbox"] {
    accent-color: var(--text);
    cursor: pointer;
  }

  .all {
    display: flex;
    align-items: center;
    gap: var(--sp-3);
  }

  /* Select-all follows the row boxes' reveal rule: hover, focus, or any game checked. */
  .selall {
    opacity: 0;
    transition: opacity var(--dur-fast) linear;
  }

  .brand:hover .selall,
  .brand:focus-within .selall,
  aside.any .selall {
    opacity: 1;
  }

  .bar {
    display: flex;
    align-items: center;
    gap: var(--sp-3);
    margin: 0 var(--sp-4);
    padding: var(--sp-2) 0;
    border-top: 1px solid var(--rule);
    font-size: var(--fs-small);
    animation: bar-in var(--dur-fade) var(--ease-out);
  }

  @keyframes bar-in {
    from {
      opacity: 0;
    }
  }

  .bar .picked {
    flex: 1;
    color: var(--text-muted);
  }

  .bar button {
    color: var(--text-muted);
    text-transform: uppercase;
    letter-spacing: 0.08em;
    transition: color var(--dur-fast) linear;
  }

  .bar button:hover {
    color: var(--text);
  }

  /* In the rail the bar stacks: the count over its actions, centred in the narrow column. */
  .collapsed .bar {
    flex-direction: column;
    gap: var(--sp-1);
    margin: 0 6px;
    text-align: center;
  }

  .collapsed .bar .picked {
    flex: none;
  }

  .collapsed .bar button {
    letter-spacing: 0.02em;
    font-size: 11px;
  }

  .paste {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin: var(--sp-3) var(--sp-4) var(--sp-4);
    padding: var(--sp-3);
    border: 1px dashed var(--text-faint);
    border-radius: var(--radius);
    color: var(--text-muted);
    transition: color var(--dur-fast) linear, border-color var(--dur-fast) linear;
  }

  .paste:hover {
    color: var(--text);
    border-color: var(--text-muted);
  }

  kbd {
    font-family: var(--font-body);
    font-size: var(--fs-small);
    color: var(--text-faint);
  }

  /* The collapse toggle: a small panel drawn in CSS, its left bar marking the sidebar. */
  .collapse {
    display: grid;
    place-items: center;
    flex: none;
    width: 32px;
    min-height: 32px;
    border: 1px solid var(--rule-strong);
    border-radius: var(--radius);
    color: var(--text-muted);
    transition: color var(--dur-fast) linear, border-color var(--dur-fast) linear;
  }

  .collapse:hover {
    color: var(--text);
    border-color: var(--text-faint);
  }

  .panel-mark {
    position: relative;
    width: 14px;
    height: 12px;
    border: 1.5px solid currentColor;
    border-radius: 1px;
  }

  .panel-mark::before {
    content: "";
    position: absolute;
    left: 0;
    top: 0;
    bottom: 0;
    width: 4px;
    background: currentColor;
  }

  /* The Dashboard entry: a plain full-width row, selected with a neutral stripe. */
  .dash-row {
    padding: 0 6px;
  }

  .dash {
    position: relative;
    display: flex;
    align-items: center;
    width: 100%;
    min-height: 32px;
    padding: var(--sp-1) calc(var(--sp-4) - 6px);
    color: var(--text-muted);
    box-shadow: inset 0 0 0 1px transparent;
    transition:
      color var(--dur-fast) linear,
      background-color var(--dur-fast) linear,
      box-shadow var(--dur-mid) var(--ease-out);
  }

  .collapsed .dash {
    justify-content: center;
    padding-inline: 0;
  }

  .dash .name {
    color: inherit;
  }

  .dash:hover {
    color: var(--text);
    background: var(--bg-selected);
  }

  .dash.selected {
    color: var(--text);
    background: var(--bg-selected);
    box-shadow: inset 0 0 0 1px var(--text-faint);
  }

  .dash.selected::before {
    content: "";
    position: absolute;
    left: 0;
    top: 0;
    bottom: 0;
    width: 3px;
    background: var(--text-muted);
  }

  /* Four small squares: the rail's mark for the Dashboard. */
  .grid-mark {
    display: grid;
    grid-template-columns: repeat(2, 5px);
    gap: 2px;
  }

  .grid-mark i {
    height: 5px;
    background: currentColor;
  }

  /* A magnifier drawn in CSS: the lens and its handle. */
  .search-mark {
    position: relative;
    width: 12px;
    height: 12px;
    border: 2px solid currentColor;
    border-radius: 50%;
  }

  .search-mark::after {
    content: "";
    position: absolute;
    left: 8px;
    top: 8px;
    width: 6px;
    height: 2px;
    background: currentColor;
    transform-origin: 0 50%;
    transform: rotate(45deg);
  }

  /* Rail entries: the tile over its thin bar, centred. */
  .entry.rail {
    flex-direction: column;
    gap: 6px;
    padding: var(--sp-2) 0;
  }

  .rail-bar {
    width: 36px;
  }

  .collapsed .paste {
    justify-content: center;
    margin: var(--sp-3) 6px var(--sp-4);
    padding: var(--sp-3) 0;
  }
</style>
