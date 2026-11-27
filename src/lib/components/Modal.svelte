<!-- A modal dialog on the native <dialog> element. showModal() makes the rest of
     the page inert, which traps focus; closing puts focus back where it was. -->
<script lang="ts">
  import type { Snippet } from "svelte";
  import { closesOnRelease, isOutside } from "../outsideClick";

  interface Props {
    open: boolean;
    /** Accessible name of the dialog. */
    label: string;
    onClose: () => void;
    /** `large` is a wide, tall dialog whose content manages its own scrolling. */
    size?: "large";
    children: Snippet;
  }

  let { open, label, onClose, size, children }: Props = $props();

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

  /** Whether the last pointer press landed outside the dialog box (on the backdrop). */
  let pressedOutside = false;

  function onPointerDown(event: PointerEvent): void {
    if (!dialog) return;
    pressedOutside = isOutside(dialog.getBoundingClientRect(), event.clientX, event.clientY);
  }

  /** A click on the backdrop closes like Esc, unless a drag began inside the dialog. */
  function onClick(event: MouseEvent): void {
    if (!dialog) return;
    const releasedOutside = isOutside(dialog.getBoundingClientRect(), event.clientX, event.clientY);
    if (closesOnRelease(pressedOutside, releasedOutside)) onClose();
    pressedOutside = false;
  }
</script>

<dialog
  bind:this={dialog}
  class:large={size === "large"}
  aria-label={label}
  oncancel={onCancel}
  onpointerdown={onPointerDown}
  onclick={onClick}
>
  {#if open}
    {@render children()}
  {/if}
</dialog>

<style>
  dialog {
    width: min(640px, calc(100vw - var(--sp-6)));
    max-height: calc(100vh - var(--sp-6));
    padding: var(--sp-5);
    border: 1px solid var(--game-edge);
    border-radius: var(--radius);
    background: var(--bg-selected);
    color: var(--text);
    overflow: auto;
  }

  dialog::backdrop {
    background: rgb(0 0 0 / 0.6);
  }

  /* The large dialog is a column that fills the height, so one child can scroll
     while its header and footer stay in view. */
  dialog.large {
    width: min(960px, calc(100vw - var(--sp-6)));
    height: calc(100vh - var(--sp-6));
    padding: 0;
    overflow: hidden;
  }

  dialog.large[open] {
    display: flex;
    flex-direction: column;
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
