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

  interface Props {
    games: GameView[];
    selectedId: GameId | null;
    speeds: Speeds;
    /** Opening time of the download window (`HH:MM`), or null when it is off. */
    opensAt: string | null;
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
</script>

<aside aria-label="Library" class:collapsed>
  <div class="inner">
  <div class="brand">
    {#if !collapsed}
      <span class="id">
        <span class="logo">FITGAL</span>
        <span class="count num">{games.length} {games.length === 1 ? "game" : "games"}</span>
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

  <ul aria-label="Games">
    {#each games as game, index (game.id)}
      {@const line = gameSidebarLine(game, speeds, opensAt)}
      {@const lib = libraryLine(libraryStore.views[game.id], game.extraction.state === "done")}
      {@const accent = gameAccent(game)}
      <li class="fade-up" style="--delay: {staggerDelayMs(index)}ms">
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
