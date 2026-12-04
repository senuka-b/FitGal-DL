<!-- Confirmation before the checklist deletes files from disk. Cancel has focus
     first and returns to the checklist unchanged; Delete files is the only
     danger button. -->
<script lang="ts">
  import type { confirmText } from "../editFiles";
  import Modal from "./Modal.svelte";

  interface Props {
    /** What to say; `null` keeps the dialog closed. */
    text: ReturnType<typeof confirmText> | null;
    /** True while the edit runs, so a second click cannot send it twice. */
    busy: boolean;
    onCancel: () => void;
    onConfirm: () => void;
  }

  let { text, busy, onCancel, onConfirm }: Props = $props();
</script>

<Modal open={text !== null} label="Remove files" onClose={onCancel}>
  {#if text}
    <div class="form">
      <h2>{text.title}</h2>
      <p class="plain">{text.body}</p>
      <ul>
        {#each text.names as name (name)}
          <li>{name}</li>
        {/each}
      </ul>
      {#if text.more}<p class="note">{text.more}</p>{/if}
      {#if text.downloaded}<p class="note">{text.downloaded}</p>{/if}

      <div class="buttons">
        <!-- svelte-ignore a11y_autofocus -->
        <button type="button" class="secondary" autofocus disabled={busy} onclick={onCancel}>Cancel</button>
        <button type="button" class="danger" disabled={busy} onclick={onConfirm}>Delete files</button>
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

  p {
    margin: 0;
  }

  ul {
    margin: 0;
    padding-left: var(--sp-5);
    overflow-wrap: anywhere;
  }

  .note {
    color: var(--text-muted);
  }

  .buttons {
    display: flex;
    justify-content: flex-end;
    gap: var(--sp-2);
  }

  .danger {
    padding: var(--sp-2) var(--sp-4);
    border: 1px solid var(--st-failed);
    border-radius: var(--radius);
    color: var(--st-failed-text);
    transition: color var(--dur-fast) linear, border-color var(--dur-fast) linear;
  }

  .danger:disabled {
    border-color: var(--rule-strong);
    color: var(--text-faint);
  }
</style>
