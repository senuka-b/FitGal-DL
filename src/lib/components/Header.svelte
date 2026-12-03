<!-- Top bar of the main area: the My games and Browse FitGirl tabs on the left;
     on the right the global speed, active file count, the UPDATE mark while an
     update is known, pause and resume all, the Settings toggle and the search
     field look-alike that opens the palette. -->
<script lang="ts">
  import * as api from "../api";
  import { formatSpeed } from "../format";
  import { activeTab, type View } from "../nav";
  import { onMac } from "../platform";
  import { tooltip } from "../tooltip";
  import type { UpdateView } from "../api";
  import { updateMarkText } from "../update";
  import type { Run } from "../ui";

  interface Props {
    view: View;
    onGames: () => void;
    onBrowse: () => void;
    /** Sum of every file's current speed, bytes per second. */
    speed: number;
    activeFiles: number;
    run: Run;
    settingsOpen: boolean;
    onToggleSettings: () => void;
    onSearch: () => void;
    /** The update, or null before the first answer. The mark shows for any state but `none`. */
    update: UpdateView | null;
    /** Reopens the update dialog. */
    onUpdate: () => void;
  }

  let { view, onGames, onBrowse, speed, activeFiles, run, settingsOpen, onToggleSettings, onSearch, update, onUpdate }: Props = $props();
  const tab = $derived(activeTab(view));
</script>

<header>
  <nav aria-label="Main" class="tabs">
    <button type="button" class="tab" aria-current={tab === "games" ? "page" : undefined} onclick={onGames}>
      <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" focusable="false">
        <path d="M2 2h5v5H2zM9 2h5v5H9zM2 9h5v5H2zM9 9h5v5H9z" fill="currentColor" />
      </svg>
      My games
    </button>
    <button type="button" class="tab" aria-current={tab === "browse" ? "page" : undefined} onclick={onBrowse}>
      <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" focusable="false">
        <circle cx="6.5" cy="6.5" r="4" fill="none" stroke="currentColor" stroke-width="1.5" />
        <path d="M9.5 9.5L14 14" fill="none" stroke="currentColor" stroke-width="1.5" />
      </svg>
      Browse FitGirl
    </button>
  </nav>
  <div class="right">
    <div class="figures">
      <span class="speed num">{formatSpeed(speed)}</span>
      <span class="active num">{activeFiles} active</span>
    </div>
    <div class="actions">
    {#if update && update.state !== "none"}
      <button type="button" class="update num" onclick={onUpdate}>
        {updateMarkText(update)}
      </button>
    {/if}
    <button type="button" aria-label="Pause all" use:tooltip={"Pause all"} onclick={() => run(() => api.pause("all"))}>
      <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true" focusable="false">
        <rect x="3.5" y="3" width="3" height="10" fill="currentColor" />
        <rect x="9.5" y="3" width="3" height="10" fill="currentColor" />
      </svg>
      <span class="label">Pause all</span>
    </button>
    <button type="button" aria-label="Resume all" use:tooltip={"Resume all"} onclick={() => run(() => api.start("all"))}>
      <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true" focusable="false">
        <path d="M4.5 3v10l8-5z" fill="currentColor" />
      </svg>
      <span class="label">Resume all</span>
    </button>
    <button type="button" aria-label="Settings" use:tooltip={"Settings"} aria-pressed={settingsOpen} onclick={onToggleSettings}>
      <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true" focusable="false">
        <path d="M2 5h5M11 5h3M2 11h2M8 11h6" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="square" />
        <circle cx="9" cy="5" r="2" fill="none" stroke="currentColor" stroke-width="1.5" />
        <circle cx="6" cy="11" r="2" fill="none" stroke="currentColor" stroke-width="1.5" />
      </svg>
      <span class="label">Settings</span>
    </button>
    <button type="button" class="search" aria-label="Search" use:tooltip={"Search"} aria-keyshortcuts={onMac ? "Meta+K" : "Control+K"} onclick={onSearch}>
      <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true" focusable="false">
        <circle cx="6.5" cy="6.5" r="4" fill="none" stroke="currentColor" stroke-width="1.5" />
        <path d="M9.5 9.5L14 14" fill="none" stroke="currentColor" stroke-width="1.5" />
      </svg>
      <span class="label">Search</span>
      <kbd>{onMac ? "⌘K" : "Ctrl K"}</kbd>
    </button>
  </div>
  </div>
</header>

<style>
  header {
    /* The header's own width decides when the buttons shrink to icons. */
    container: topbar / inline-size;
    white-space: nowrap;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--sp-4);
    padding: var(--sp-3) var(--sp-5);
    border-bottom: 1px solid var(--rule);
  }

  .figures {
    display: flex;
    align-items: baseline;
    gap: var(--sp-4);
  }

  .speed {
    font-family: var(--font-figures);
    font-weight: 600;
    font-size: var(--fs-body);
    color: var(--text);
  }

  .active {
    font-size: var(--fs-small);
    color: var(--text-muted);
  }

  .right {
    display: flex;
    align-items: center;
    gap: var(--sp-5);
  }

  .actions {
    display: flex;
    gap: var(--sp-2);
  }

  .actions button {
    display: inline-flex;
    align-items: center;
    gap: var(--sp-2);
    min-height: 32px;
    padding: var(--sp-1) var(--sp-3);
    border: 1px solid var(--game-edge);
    border-radius: var(--radius);
    font-size: var(--fs-small);
    color: var(--text-muted);
    transition: color var(--dur-fast) linear, border-color var(--dur-fast) linear;
  }

  .actions button:hover {
    color: var(--text);
    border-color: var(--game);
  }

  .actions button[aria-pressed="true"] {
    color: var(--text);
    border-color: var(--game);
  }

  .actions button.update {
    border-color: var(--text-muted);
    color: var(--text);
    font-weight: 600;
    letter-spacing: 0.06em;
  }

  .actions button svg {
    flex: none;
  }

  /* A quiet field: a recessed surface with a faint edge, not a button face. */
  .actions button.search {
    min-width: 180px;
    background: var(--bg-sidebar);
    border-color: var(--rule-strong);
  }

  .actions button.search:hover {
    border-color: var(--game-edge);
  }

  .actions button.search kbd {
    margin-left: auto;
    font: inherit;
    font-size: var(--fs-small);
    color: var(--text-faint);
  }

  /* Narrow bar (sidebar open on a small window): icon-only buttons, Search keeps its key cap. */
  @container topbar (max-width: 1000px) {
    .actions button .label {
      display: none;
    }

    .actions button {
      justify-content: center;
      min-width: 32px;
      padding: var(--sp-1) var(--sp-2);
    }

    .actions button.search {
      min-width: 0;
      padding: var(--sp-1) var(--sp-3);
    }

    .actions button.search kbd {
      margin-left: 0;
    }
  }

  @container topbar (max-width: 720px) {
    .right {
      gap: var(--sp-3);
    }

    .figures {
      gap: var(--sp-2);
    }
  }
</style>
