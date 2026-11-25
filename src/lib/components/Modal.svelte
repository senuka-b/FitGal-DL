<!-- A modal dialog on the native <dialog> element. showModal() makes the rest of
     the page inert, which traps focus; closing puts focus back where it was. -->
<script lang="ts">
  import type { Snippet } from "svelte";

  interface Props {
    open: boolean;
    /** Accessible name of the dialog. */
    label: string;
    onClose: () => void;
    children: Snippet;
  }

  let { open, label, onClose, children }: Props = $props();

  let dialog: HTMLDialogElement | undefined = $state();
  /** The element that had focus before the dialog opened. */
  let opener: Element | null = null;

  $effect(() => {
    if (!dialog) return;
    if (open && !dialog.open) {
      opener = document.activeElement;
      dialog.showModal();
    } else if (!open && dialog.open) {
      dialog.close();
      if (opener instanceof HTMLElement) opener.focus();
      opener = null;
    }
  });

  /** Escape fires `cancel`: let the owner decide by closing through `open`. */
  function onCancel(event: Event): void {
    event.preventDefault();
    onClose();
  }
</script>

<dialog bind:this={dialog} aria-label={label} oncancel={onCancel}>
  {#if open}
    {@render children()}
  {/if}
</dialog>

<style>
  dialog {
    width: min(640px, calc(100vw - var(--sp-6)));
    max-height: calc(100vh - var(--sp-6));
    padding: var(--sp-5);
    border: 1px solid var(--rule-strong);
    border-radius: var(--radius);
    background: var(--bg-selected);
    color: var(--text);
    overflow: auto;
  }

  dialog::backdrop {
    background: rgb(0 0 0 / 0.6);
  }

  dialog[open] {
    animation: open var(--dur-fast) linear;
  }

  @keyframes open {
    from {
      opacity: 0;
    }
  }
</style>
