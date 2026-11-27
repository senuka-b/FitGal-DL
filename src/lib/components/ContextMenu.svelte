<!-- The right-click menu: a popover in the top layer, placed at a point and kept
     inside the window. It only draws and runs the items it is given (see menus.ts).
     Focus starts on the first item; Up, Down, Home and End move, Enter and Space
     run, Esc closes and gives focus back. A press outside, a scroll, a resize or
     the window losing focus close it. -->
<script lang="ts">
  import { onMount } from "svelte";
  import type { MenuItem } from "../menus";

  interface Props {
    items: MenuItem[];
    /** Viewport position of the pointer (or of the focused element's bottom-left corner). */
    x: number;
    y: number;
    /** Runs the chosen item; called before `onClose`. */
    onRun: (id: string) => void;
    onClose: () => void;
  }

  let { items, x, y, onRun, onClose }: Props = $props();

  /** The distance kept between the menu and the window edge. */
  const MARGIN = 8;

  let menu: HTMLDivElement | undefined = $state();
  /** The element that had focus when the menu opened. */
  const opener = document.activeElement;

  function enabled(): HTMLElement[] {
    return menu ? [...menu.querySelectorAll<HTMLElement>('[role^="menuitem"]:not(:disabled)')] : [];
  }

  /** Gives focus back to where it was before the menu. */
  function restore(): void {
    if (opener instanceof HTMLElement) opener.focus({ preventScroll: true });
  }

  function choose(id: string): void {
    restore();
    onRun(id);
    onClose();
  }

  function onKeydown(event: KeyboardEvent): void {
    // The menu owns the keyboard while it is open: nothing reaches App's shortcuts or a dialog's cancel.
    event.stopPropagation();
    const list = enabled();
    const at = list.indexOf(document.activeElement as HTMLElement);
    let next: HTMLElement | undefined;
    switch (event.key) {
      case "Escape":
      case "Tab":
        event.preventDefault();
        restore();
        onClose();
        return;
      case "ArrowDown":
        next = list[(at + 1) % list.length];
        break;
      case "ArrowUp":
        next = list[(at <= 0 ? list.length : at) - 1];
        break;
      case "Home":
        next = list[0];
        break;
      case "End":
        next = list[list.length - 1];
        break;
      default:
        return;
    }
    event.preventDefault();
    next?.focus({ preventScroll: true });
  }

  onMount(() => {
    const element = menu;
    if (!element) return;
    element.showPopover();
    const box = element.getBoundingClientRect();
    element.style.left = `${Math.max(MARGIN, Math.min(x, window.innerWidth - box.width - MARGIN))}px`;
    element.style.top = `${Math.max(MARGIN, Math.min(y, window.innerHeight - box.height - MARGIN))}px`;
    enabled()[0]?.focus({ preventScroll: true });

    const outside = (event: PointerEvent) => {
      if (!(event.target instanceof Node) || !element.contains(event.target)) onClose();
    };
    window.addEventListener("pointerdown", outside, true);
    window.addEventListener("scroll", onClose, true);
    window.addEventListener("resize", onClose);
    window.addEventListener("blur", onClose);
    return () => {
      window.removeEventListener("pointerdown", outside, true);
      window.removeEventListener("scroll", onClose, true);
      window.removeEventListener("resize", onClose);
      window.removeEventListener("blur", onClose);
    };
  });
</script>

<div
  bind:this={menu}
  popover="manual"
  role="menu"
  tabindex="-1"
  class="menu"
  style="left: {x}px; top: {y}px"
  onkeydown={onKeydown}
  onpointerdown={(event) => event.stopPropagation()}
  onclick={(event) => event.stopPropagation()}
>
  {#each items as item}
    {#if item.kind === "separator"}
      <div class="sep" role="separator"></div>
    {:else if item.kind === "check"}
      <button
        type="button"
        role="menuitemcheckbox"
        aria-checked={item.checked}
        tabindex="-1"
        onclick={() => choose(item.id)}
      >
        <span class="mark" aria-hidden="true">{item.checked ? "✓" : ""}</span>
        {item.label}
      </button>
    {:else}
      <button
        type="button"
        role="menuitem"
        class:danger={item.danger}
        tabindex="-1"
        disabled={item.disabled}
        onclick={() => choose(item.id)}
      >
        {item.label}
      </button>
    {/if}
  {/each}
</div>

<style>
  .menu {
    position: fixed;
    inset: auto;
    margin: 0;
    min-width: 200px;
    max-width: calc(100vw - 2 * var(--sp-2));
    padding: var(--sp-1) 0;
    border: 1px solid var(--game-edge);
    border-radius: var(--radius);
    background: var(--bg-selected);
    color: var(--text);
    font-family: var(--font-body);
    box-shadow: 0 8px 24px rgb(0 0 0 / 0.4);
    animation: open var(--dur-fast) linear;
  }

  .menu:focus {
    outline: none;
  }

  button {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    width: 100%;
    min-height: 32px;
    padding: var(--sp-1) var(--sp-4);
    border: 0;
    border-radius: 0;
    background: none;
    color: inherit;
    font: inherit;
    text-align: left;
    white-space: nowrap;
    cursor: default;
  }

  button:hover:not(:disabled),
  button:focus-visible {
    background: color-mix(in srgb, var(--text) 10%, transparent);
  }

  button:focus-visible {
    outline: 2px solid var(--focus);
    outline-offset: -2px;
  }

  button:disabled {
    color: var(--text-faint);
  }

  button.danger {
    color: var(--st-failed-text);
  }

  .mark {
    flex: none;
    width: 1em;
  }

  .sep {
    height: 1px;
    margin: var(--sp-1) 0;
    background: var(--rule-strong);
  }

  @keyframes open {
    from {
      opacity: 0;
    }
  }
</style>
