<!-- Confirmation before removing a file, a game, or a set of checked files or
     games. The "also delete files" box starts unchecked every time the dialog
     opens, and Cancel has focus first. -->
<script lang="ts">
  import * as api from "../api";
  import {
    bulkDeleteSwitch,
    bulkRemoveText,
    coversWholeGame,
    filesOf,
    gamesOf,
    libraryHasState,
    removeText,
  } from "../ui";
  import { libraryStore } from "../library.svelte";
  import { selectStore } from "../select.svelte";
  import type { RemoveRequest, Run } from "../ui";
  import type { GameId, Target } from "../api";
  import Modal from "./Modal.svelte";

  interface Props {
    /** What to remove; `null` keeps the dialog closed. */
    request: RemoveRequest | null;
    /** Ids of the games that exist now; a game-set request drops ids that left since it was made. */
    liveGames: GameId[];
    /** Ids of the live games added from disk; they have nothing downloaded to delete. */
    localGames?: GameId[];
    run: Run;
    onClose: () => void;
  }

  let { request, liveGames, localGames = [], run, onClose }: Props = $props();

  let deleteFiles = $state(false);
  /** True while the remove command runs, so a second click cannot send it twice. */
  let busy = $state(false);

  /** The ids of a file-set request, else null. */
  const fileSet = $derived(request === null ? null : filesOf(request.target));
  /** The ids of a game-set request that still exist, else null. */
  const gameSet = $derived.by(() => {
    const ids = request === null ? null : gamesOf(request.target);
    if (ids === null) return null;
    const live = new Set(liveGames);
    return ids.filter((id) => live.has(id));
  });
  /** How many of the game-set request's games were added from disk. */
  const localCount = $derived(gameSet === null ? 0 : gameSet.filter((id) => localGames.includes(id)).length);
  /** The one game a plain game target names, when it was added from disk. */
  const localSingle = $derived(
    request !== null &&
      typeof request.target === "object" &&
      "game" in request.target &&
      localGames.includes(request.target.game),
  );

  // A new request always starts with the box unchecked.
  $effect(() => {
    if (request !== null) deleteFiles = false;
  });

  /** Removes the target, then closes. A failure shows in the error strip. */
  async function confirm(): Promise<void> {
    if (request === null || busy) return;
    const { target } = request;
    const files = fileSet;
    const games = gameSet;
    if (games !== null && games.length === 0) return;
    busy = true;
    try {
      if (games !== null) {
        const ok = await run(() => api.bulkAction({ remove: { delete_files: deleteFiles } }, { games }));
        if (ok) selectStore.endGames();
      } else {
        await run(() =>
          files !== null
            ? api.bulkAction({ remove: { delete_files: deleteFiles } }, { files })
            : api.remove(target as Target, deleteFiles),
        );
      }
    } finally {
      busy = false;
    }
    close();
  }

  /** Closes the dialog with the switch put back off, so it cannot stay on between opens. */
  function close(): void {
    deleteFiles = false;
    onClose();
  }
</script>

<Modal open={request !== null} label="Remove" onClose={close}>
  {#if request}
    <div class="form">
      {#if gameSet}
        {@const text = bulkRemoveText(
          gameSet.length,
          gameSet.filter((id) => libraryHasState(libraryStore.views[id])).length,
          localCount,
        )}
        {@const switchLabel = bulkDeleteSwitch(gameSet.length, localCount)}
        <h2>{text.title}</h2>
        {#if text.note}
          <p class="note">{text.note}</p>
        {/if}
        {#if switchLabel}
          <label class="check">
            <input type="checkbox" bind:checked={deleteFiles} />
            <span>{switchLabel}</span>
          </label>
        {/if}
      {:else if fileSet && request.game}
        {@const text = removeText(
          fileSet.length,
          coversWholeGame(fileSet.length, request.game.fileCount()),
          request.game.name,
          request.name,
          libraryHasState(libraryStore.views[request.game.id]),
        )}
        <h2>{text.title}</h2>
        {#if text.warning}
          <p class="note">{text.warning}</p>
        {/if}
        <label class="check">
          <input type="checkbox" bind:checked={deleteFiles} />
          <span>Also delete the files from disk</span>
        </label>
        <p class="note" aria-live="polite">{deleteFiles ? text.deletes : text.keeps}</p>
      {:else if localSingle}
        {@const text = removeText(0, true, request.name, "", false, true)}
        <h2>{text.title}</h2>
        <p class="note">{text.note}</p>
      {:else}
        <h2>Remove {request.name}?</h2>
        <label class="check">
          <input type="checkbox" bind:checked={deleteFiles} />
          <span>Also delete downloaded files</span>
        </label>
      {/if}

      <div class="buttons">
        <!-- svelte-ignore a11y_autofocus -->
        <button type="button" class="secondary" autofocus onclick={close}>Cancel</button>
        <button
          type="button"
          class="danger"
          disabled={busy || (gameSet !== null && gameSet.length === 0)}
          onclick={() => void confirm()}
        >
          Remove
        </button>
      </div>
    </div>
  {/if}
</Modal>

<style>
  .form {
    display: flex;
    flex-direction: column;
    gap: var(--sp-4);
  }

  h2 {
    margin: 0;
    font-family: var(--font-display);
    font-size: 22px;
    font-weight: 600;
    letter-spacing: 0.04em;
    overflow-wrap: anywhere;
  }

  .check {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    color: var(--text-muted);
  }

  .note {
    margin: 0;
    color: var(--text-muted);
  }

  .buttons {
    display: flex;
    justify-content: flex-end;
    gap: var(--sp-2);
  }

  .danger {
    padding: var(--sp-2) var(--sp-4);
    border: 1px solid var(--rule-strong);
    border-radius: var(--radius);
    color: var(--text-muted);
    transition: color var(--dur-fast) linear, border-color var(--dur-fast) linear;
  }

  .danger {
    border-color: var(--st-failed);
    color: var(--st-failed-text);
  }

  .danger:disabled {
    border-color: var(--rule-strong);
    color: var(--text-faint);
  }
</style>
