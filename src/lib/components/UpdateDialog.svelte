<!-- The update dialog: what was found, the download, the restart. It follows the
     update state; the buttons only send commands and the state moves the dialog.
     The release notes come from the network, so they are shown as plain text. -->
<script lang="ts">
  import * as api from "../api";
  import type { UpdateView } from "../api";
  import { updateDialogView } from "../update";
  import type { Run } from "../ui";
  import Modal from "./Modal.svelte";
  import ProgressBar from "./ProgressBar.svelte";

  interface Props {
    open: boolean;
    view: UpdateView;
    /** Files an update restart pauses and resumes. */
    resumable: number;
    run: Run;
    onClose: () => void;
  }

  let { open, view, resumable, run, onClose }: Props = $props();

  const content = $derived(updateDialogView(view, resumable));
  /** True while a command runs, so a second click cannot send it twice. */
  let busy = $state(false);

  /** Esc and a click outside do nothing while the app is closing to install. */
  function close(): void {
    if (view.state !== "installing") onClose();
  }

  /** Runs the primary button's command; the update state then moves the dialog. */
  async function primary(): Promise<void> {
    if (busy) return;
    busy = true;
    try {
      if (view.state === "ready") {
        await run(() => api.installUpdate());
      } else if (view.state === "available" && view.kind === "manual") {
        if (await run(() => api.openReleasePage())) onClose();
      } else {
        await run(() => api.downloadUpdate());
      }
    } finally {
      busy = false;
    }
  }
</script>

<Modal {open} label="Update" onClose={close}>
  <div class="form">
    <h2>{content.title}</h2>

    {#if content.progress}
      <div class="progress">
        <ProgressBar
          segments={content.progress.percent === null
            ? []
            : [{ key: "downloading", fraction: content.progress.percent / 100, minMark: false }]}
          accent="var(--game)"
          size="thick"
          percent={content.progress.percent ?? 0}
          label="Update download"
        />
        <p class="figures num">{content.progress.text}</p>
      </div>
    {/if}

    {#if content.body}
      {#if view.state === "failed"}
        <p class="error" role="alert">{content.body}</p>
      {:else if view.state === "installing"}
        <p class="note" aria-live="polite">{content.body}</p>
      {:else}
        <pre class="notes">{content.body}</pre>
      {/if}
    {/if}

    {#if content.note}
      <p class="note">{content.note}</p>
    {/if}

    {#if content.primary || content.secondary}
      <div class="buttons">
        {#if content.secondary}
          <!-- svelte-ignore a11y_autofocus -->
          <button type="button" class="secondary" autofocus onclick={onClose}>{content.secondary}</button>
        {/if}
        {#if content.primary}
          <button type="button" class="primary" disabled={busy} onclick={() => void primary()}>
            {content.primary}
          </button>
        {/if}
      </div>
    {/if}
  </div>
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

  .progress {
    display: flex;
    flex-direction: column;
    gap: var(--sp-2);
  }

  .figures {
    margin: 0;
    font-family: var(--font-figures);
    color: var(--text-muted);
  }

  /* Plain text, as sent: line breaks kept, long lines wrapped, a tall list scrolls. */
  .notes {
    margin: 0;
    max-height: 40vh;
    overflow: auto;
    padding: var(--sp-3);
    border: 1px solid var(--rule);
    border-radius: var(--radius);
    font: inherit;
    color: var(--text-muted);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .note {
    margin: 0;
    color: var(--text-muted);
  }

  .error {
    margin: 0;
    color: var(--st-failed-text);
    overflow-wrap: anywhere;
  }

  .buttons {
    display: flex;
    justify-content: flex-end;
    gap: var(--sp-2);
  }

  /* Filled like every primary action; neutral, because status colours mark state, not actions. */
  .primary {
    flex: none;
    padding: var(--sp-2) var(--sp-4);
    border: 1px solid var(--text);
    border-radius: var(--radius);
    background: var(--text);
    color: var(--bg);
    transition:
      color var(--dur-fast) linear,
      border-color var(--dur-fast) linear,
      background-color var(--dur-fast) linear;
  }

  .primary:hover:not(:disabled) {
    background: color-mix(in oklab, var(--text) 85%, var(--bg));
  }

  .primary:disabled {
    border-color: var(--rule-strong);
    background: none;
    color: var(--text-faint);
  }
</style>
