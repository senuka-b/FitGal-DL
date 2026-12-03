<!-- Moves a game's folder: confirm the target, watch the copy, see how it ended.
     Esc or a click outside closes the dialog without cancelling a running move
     (the panel and sidebar keep showing it); only Cancel move stops it. -->
<script lang="ts">
  import * as api from "../api";
  import type { GameView } from "../api";
  import { gameAccent } from "../color";
  import { isActive } from "../status";
  import { moveDialogView, moveTarget } from "../move";
  import type { MoveDialogState, MoveRequest } from "../move";
  import type { MoveResult } from "../queue.svelte";
  import Modal from "./Modal.svelte";
  import ProgressBar from "./ProgressBar.svelte";

  interface Props {
    /** The move to confirm; `null` keeps the dialog closed. */
    request: MoveRequest | null;
    /** The game of the request; `undefined` once it is gone. */
    game: GameView | undefined;
    /** How the game's last move ended, if it just did. */
    result: MoveResult | undefined;
    /** Closes the dialog; the owner forgets a result that was shown. */
    onClose: () => void;
  }

  let { request, game, result, onClose }: Props = $props();

  /** The backend refused the move: its message, shown while the dialog stays on confirm. */
  let refusal: string | null = $state(null);
  /** True from the click until the backend answers, so a second click cannot send it twice. */
  let busy = $state(false);
  /** True once the backend accepted the move: the dialog waits for progress or the end. */
  let started = $state(false);

  // Every new request starts on confirm.
  $effect(() => {
    if (request !== null) {
      refusal = null;
      busy = false;
      started = false;
    }
  });

  // A game that left the queue has nothing to move.
  $effect(() => {
    if (request !== null && game === undefined) onClose();
  });

  const step = $derived.by((): MoveDialogState | null => {
    if (request === null || game === undefined) return null;
    if (result) {
      return result.ok ? { step: "done", warning: result.warning } : { step: "failed", reason: result.reason };
    }
    if (game.moving || started) {
      return { step: "moving", bytesDone: game.moving?.bytes_done ?? 0, bytesTotal: game.moving?.bytes_total ?? 0 };
    }
    return {
      step: "confirm",
      target: moveTarget(game.folder, request.parent),
      downloading: game.files.some((file) => isActive(file.status)),
    };
  });
  const view = $derived(step === null || game === undefined ? null : moveDialogView(game.name, step));

  /** Starts the move. A refusal shows its message and leaves the dialog on confirm. */
  async function confirm(): Promise<void> {
    if (request === null || busy) return;
    busy = true;
    refusal = null;
    try {
      await api.moveGameFolder(request.game, request.parent);
      started = true;
    } catch (error) {
      refusal = api.errorMessage(error);
    } finally {
      busy = false;
    }
  }

  /** Stops the running move; the end arrives as a failed result. */
  async function cancelMove(): Promise<void> {
    if (request === null || busy) return;
    busy = true;
    try {
      await api.cancelMove(request.game);
    } catch (error) {
      refusal = api.errorMessage(error);
    } finally {
      busy = false;
    }
  }
</script>

<Modal open={request !== null} label="Move folder" {onClose}>
  {#if view && step}
    <div class="form" style="--game: {game ? gameAccent(game) : 'var(--text)'}">
      <h2>{view.title}</h2>
      {#if view.body}
        <p class="body" class:error={step.step === "failed"}>{view.body}</p>
      {/if}
      {#if view.progress}
        <ProgressBar
          segments={view.progress.percent === null
            ? []
            : [{ key: "extracting", fraction: view.progress.percent / 100, minMark: false }]}
          accent="var(--game)"
          size="thick"
          percent={view.progress.percent ?? 0}
          label="Move progress"
        />
        <p class="note num" aria-live="polite">{view.progress.text}</p>
      {/if}
      {#if view.note}
        <p class="note">{view.note}</p>
      {/if}
      {#if refusal}
        <p class="error" role="alert">{refusal}</p>
      {/if}

      <div class="buttons">
        {#if view.secondary}
          <!-- svelte-ignore a11y_autofocus -->
          <button
            type="button"
            class="secondary"
            autofocus={step.step === "confirm"}
            disabled={step.step === "moving" && busy}
            onclick={step.step === "moving" ? () => void cancelMove() : onClose}
          >
            {view.secondary}
          </button>
        {/if}
        {#if view.primary}
          <button
            type="button"
            class="primary"
            disabled={busy}
            onclick={step.step === "confirm" ? () => void confirm() : onClose}
          >
            {view.primary}
          </button>
        {/if}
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
    text-transform: uppercase;
  }

  .body,
  .note,
  .error {
    margin: 0;
    overflow-wrap: anywhere;
  }

  .note {
    color: var(--text-muted);
  }

  .error {
    color: var(--st-failed-text);
  }

  .buttons {
    display: flex;
    justify-content: flex-end;
    gap: var(--sp-2);
  }

  /* The game colour marks the action, as on the panel's primary button. */
  .primary {
    flex: none;
    padding: var(--sp-2) var(--sp-4);
    border: 1px solid var(--game);
    border-radius: var(--radius);
    background: var(--game);
    color: var(--bg);
    font-family: var(--font-display);
    font-weight: 600;
    letter-spacing: 0.06em;
    transition: background-color var(--dur-fast) linear;
  }

  .primary:hover:not(:disabled) {
    background: color-mix(in oklab, var(--game) 82%, var(--text));
  }

  .primary:disabled {
    border-color: var(--rule-strong);
    background: none;
    color: var(--text-faint);
  }

  @media (prefers-reduced-motion: reduce) {
    .primary {
      transition: none;
    }
  }
</style>
