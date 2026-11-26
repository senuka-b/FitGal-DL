<!-- Asks for an archive password. The value lives only in this field: it is
     cleared when the dialog closes or submits, never saved, logged or shown. -->
<script lang="ts">
  import * as api from "../api";
  import type { GameView } from "../api";
  import type { Run } from "../ui";
  import Modal from "./Modal.svelte";

  interface Props {
    open: boolean;
    game: GameView;
    run: Run;
    onClose: () => void;
  }

  let { open, game, run, onClose }: Props = $props();

  let password = $state("");

  const wrong = $derived(game.extraction.state === "failed" && game.extraction.reason === "wrong_password");

  // Whatever way the dialog closes, nothing typed stays behind.
  $effect(() => {
    if (!open) password = "";
  });

  /** Clears the field, then closes. */
  function close(): void {
    password = "";
    onClose();
  }

  /** Hands the password to the backend, clearing it here first. */
  function submit(): void {
    const value = password;
    if (value === "") return;
    password = "";
    onClose();
    void run(() => api.extract(game.id, value));
  }
</script>

<Modal {open} label="Archive password" onClose={close}>
  <form
    onsubmit={(event) => {
      event.preventDefault();
      submit();
    }}
  >
    <h2>Archive password</h2>
    <p class="note" title={game.name}>{game.name}</p>

    <label for="archive-password">
      {wrong ? "That password did not work. Try again." : "These archives are protected. Enter the password."}
    </label>
    <!-- svelte-ignore a11y_autofocus -->
    <input
      id="archive-password"
      type="password"
      autocomplete="off"
      autocapitalize="off"
      spellcheck="false"
      autofocus
      bind:value={password}
    />

    <div class="buttons">
      <button type="button" class="secondary" onclick={close}>Cancel</button>
      <button type="submit" class="primary" disabled={password === ""}>Extract</button>
    </div>
  </form>
</Modal>

<style>
  form {
    display: flex;
    flex-direction: column;
    gap: var(--sp-3);
  }

  h2 {
    margin: 0;
    font-family: var(--font-display);
    font-size: 22px;
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
  }

  .note {
    margin: 0;
    overflow: hidden;
    color: var(--text-muted);
    font-size: var(--fs-small);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  label {
    font-size: var(--fs-body);
  }

  /* Field border reaches 3:1 on the dialog and input backgrounds (WCAG 1.4.11). */
  input {
    width: 100%;
    padding: var(--sp-2);
    border: 1px solid var(--text-faint);
    border-radius: var(--radius);
    background: var(--bg);
    color: var(--text);
    font: inherit;
    font-size: var(--fs-body);
  }

  .buttons {
    display: flex;
    justify-content: flex-end;
    gap: var(--sp-2);
  }

  .secondary,
  .primary {
    flex: none;
    padding: var(--sp-2) var(--sp-4);
    border: 1px solid var(--rule-strong);
    border-radius: var(--radius);
    color: var(--text-muted);
    transition:
      color var(--dur-fast) linear,
      border-color var(--dur-fast) linear,
      background-color var(--dur-fast) linear;
  }

  .secondary:hover {
    color: var(--text);
    border-color: var(--text-faint);
  }

  /* Filled like every primary action; neutral, because status colours mark state, not actions. */
  .primary {
    border-color: var(--text);
    background: var(--text);
    color: var(--bg);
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
