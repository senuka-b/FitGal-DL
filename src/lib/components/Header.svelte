<!-- Top bar of the main area: global speed, active file count, pause and resume all,
     and the Settings toggle. -->
<script lang="ts">
  import * as api from "../api";
  import { formatSpeed } from "../format";
  import type { Run } from "../ui";

  interface Props {
    /** Sum of every file's current speed, bytes per second. */
    speed: number;
    activeFiles: number;
    run: Run;
    settingsOpen: boolean;
    onToggleSettings: () => void;
  }

  let { speed, activeFiles, run, settingsOpen, onToggleSettings }: Props = $props();
</script>

<header>
  <div class="figures">
    <span class="speed num">{formatSpeed(speed)}</span>
    <span class="active num">{activeFiles} active</span>
  </div>
  <div class="actions">
    <button type="button" onclick={() => run(() => api.pause("all"))}>
      <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true" focusable="false">
        <rect x="3.5" y="3" width="3" height="10" fill="currentColor" />
        <rect x="9.5" y="3" width="3" height="10" fill="currentColor" />
      </svg>
      Pause all
    </button>
    <button type="button" onclick={() => run(() => api.start("all"))}>
      <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true" focusable="false">
        <path d="M4.5 3v10l8-5z" fill="currentColor" />
      </svg>
      Resume all
    </button>
    <button type="button" aria-pressed={settingsOpen} onclick={onToggleSettings}>
      <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true" focusable="false">
        <path d="M2 5h5M11 5h3M2 11h2M8 11h6" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="square" />
        <circle cx="9" cy="5" r="2" fill="none" stroke="currentColor" stroke-width="1.5" />
        <circle cx="6" cy="11" r="2" fill="none" stroke="currentColor" stroke-width="1.5" />
      </svg>
      Settings
    </button>
  </div>
</header>

<style>
  header {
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

  .actions {
    display: flex;
    gap: var(--sp-2);
  }

  button {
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

  button:hover {
    color: var(--text);
    border-color: var(--game);
  }

  button[aria-pressed="true"] {
    color: var(--text);
    border-color: var(--game);
  }

  button svg {
    flex: none;
  }
</style>
