<!-- A modal dialog on the native <dialog> element. showModal() makes the rest of
     the page inert, which traps focus; closing puts focus back where it was. -->
<script lang="ts">
  import type { Snippet } from "svelte";
  import { closesOnRelease, isOutside } from "../outsideClick";
  import { cornerOf, isMenuKey, runTextAction, suppressNativeMenu, textMenuAt } from "../menuDom";
  import type { TextMenu } from "../menuDom";
  import { menuItems } from "../menus";
  import type { MenuItem } from "../menus";
  import ContextMenu from "./ContextMenu.svelte";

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
    pressedOutside = event.button === 0 && isOutside(dialog.getBoundingClientRect(), event.clientX, event.clientY);
  }

  /** A click on the backdrop closes like Esc, unless a drag began inside the dialog. A keyboard click (detail 0) never counts. */
  function onClick(event: MouseEvent): void {
    if (!dialog) return;
    const releasedOutside = isOutside(dialog.getBoundingClientRect(), event.clientX, event.clientY);
    if (event.detail !== 0 && closesOnRelease(pressedOutside, releasedOutside)) onClose();
    pressedOutside = false;
  }

  /** The dialog's own menu: text fields and selected text only. */
  let menu = $state.raw<{ items: MenuItem[]; x: number; y: number; text: TextMenu } | null>(null);

  function openMenu(element: Element | null, x: number, y: number): void {
    const text = textMenuAt(element);
    const items = text ? menuItems(text.target, true) : [];
    menu = text && items.length > 0 ? { items, x, y, text } : null;
  }

  /** The page's listener ignores events inside a dialog, so this one cancels the webview's menu itself. */
  function onContextmenu(event: MouseEvent): void {
    if (!suppressNativeMenu(event)) return;
    event.stopPropagation();
    openMenu(event.target instanceof Element ? event.target : null, event.clientX, event.clientY);
  }

  /** The Menu key and Shift+F10 open the menu of the focused field. */
  function onKeydown(event: KeyboardEvent): void {
    if (!isMenuKey(event)) return;
    event.preventDefault();
    event.stopPropagation();
    const focused = document.activeElement;
    if (focused === null) return;
    const corner = cornerOf(focused);
    openMenu(focused, corner.x, corner.y);
  }

  /** The last menu action's failure, shown at the bottom of the dialog. */
  let clipboardError: string | null = $state(null);

  function runMenuItem(id: string): void {
    clipboardError = null;
    const current = menu;
    if (!current) return;
    runTextAction(id, current.text.field, current.text.text).catch((error: unknown) => {
      console.error(error);
      clipboardError = "The clipboard could not be used.";
    });
  }
</script>

<dialog
  bind:this={dialog}
  class:large={size === "large"}
  aria-label={label}
  oncancel={onCancel}
  onpointerdown={onPointerDown}
  onclick={onClick}
  oncontextmenu={onContextmenu}
  onkeydown={onKeydown}
>
  {#if open}
    {@render children()}
  {/if}
  {#if clipboardError}
    <p class="clipboard-error" role="alert">{clipboardError}</p>
  {/if}
  {#key menu}
    {#if menu}
      <ContextMenu items={menu.items} x={menu.x} y={menu.y} onRun={runMenuItem} onClose={() => (menu = null)} />
    {/if}
  {/key}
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

  .clipboard-error {
    margin: var(--sp-3) 0 0;
    padding: 0 var(--sp-5) var(--sp-3);
    color: var(--st-failed-text);
    font-size: var(--fs-small);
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
