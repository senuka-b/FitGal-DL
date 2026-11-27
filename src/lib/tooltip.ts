// A Svelte action that gives an element a text tooltip: `use:tooltip={"text"}`.
// It shows after 400 ms of hover, or at once on keyboard focus, and hides on
// leave, blur and Escape. A visually hidden description keeps it available to
// screen readers through `aria-describedby`.

/** How long the pointer must rest on the element before the tooltip shows. */
const HOVER_DELAY_MS = 400;
/** Gap between the element and the tooltip, in pixels. */
const GAP = 6;
/** Minimum distance kept from the window edge, in pixels. */
const MARGIN = 4;

let nextId = 0;

/** Svelte action: attaches a tooltip showing `text` to `node`. */
export function tooltip(
  node: HTMLElement,
  text: string,
): { update(text: string): void; destroy(): void } {
  const id = `tooltip-${nextId++}`;

  // Read by assistive tech through aria-describedby; the popover is hidden from them.
  const description = document.createElement("span");
  description.id = `${id}-description`;
  description.textContent = text;
  Object.assign(description.style, {
    position: "absolute",
    width: "1px",
    height: "1px",
    overflow: "hidden",
    clip: "rect(0 0 0 0)",
    whiteSpace: "nowrap",
  });
  node.after(description);

  const previousDescribedBy = node.getAttribute("aria-describedby");
  node.setAttribute(
    "aria-describedby",
    previousDescribedBy ? `${previousDescribedBy} ${description.id}` : description.id,
  );

  const popover = document.createElement("div");
  popover.id = id;
  popover.setAttribute("popover", "manual");
  popover.setAttribute("role", "tooltip");
  popover.setAttribute("aria-hidden", "true");
  popover.textContent = text;
  // Inline styles because the element lives outside any component's scoped CSS.
  Object.assign(popover.style, {
    position: "fixed",
    inset: "auto",
    margin: "0",
    padding: "var(--sp-1) var(--sp-2)",
    maxWidth: "280px",
    border: "1px solid var(--rule-strong)",
    borderRadius: "var(--radius)",
    background: "var(--bg-selected)",
    color: "var(--text)",
    fontFamily: "var(--font-body)",
    fontSize: "12px",
    lineHeight: "1.4",
    opacity: "0",
    // --dur-fast is 0 ms under prefers-reduced-motion, so this stops by itself.
    transition: "opacity var(--dur-fast) linear",
    pointerEvents: "none",
  });
  document.body.append(popover);

  let timer: ReturnType<typeof setTimeout> | undefined;

  function place(): void {
    const anchor = node.getBoundingClientRect();
    const box = popover.getBoundingClientRect();
    const above = anchor.top - box.height - GAP;
    const top = above >= MARGIN ? above : anchor.bottom + GAP;
    const centred = anchor.left + anchor.width / 2 - box.width / 2;
    const left = Math.max(MARGIN, Math.min(centred, window.innerWidth - box.width - MARGIN));
    popover.style.top = `${top}px`;
    popover.style.left = `${left}px`;
  }

  function show(): void {
    clearTimeout(timer);
    if (popover.matches(":popover-open")) return;
    popover.showPopover();
    place();
    // Read a layout property so the opacity change below is animated, not skipped.
    void popover.offsetHeight;
    popover.style.opacity = "1";
  }

  function hide(): void {
    clearTimeout(timer);
    if (popover.matches(":popover-open")) popover.hidePopover();
    popover.style.opacity = "0";
  }

  function onEnter(): void {
    clearTimeout(timer);
    timer = setTimeout(show, HOVER_DELAY_MS);
  }

  function onFocus(): void {
    if (node.matches(":focus-visible")) show();
  }

  function onKeydown(event: KeyboardEvent): void {
    if (event.key !== "Escape" || !popover.matches(":popover-open")) return;
    // The Escape that closes a tooltip is spent; nothing else may act on it.
    event.preventDefault();
    hide();
  }

  node.addEventListener("pointerenter", onEnter);
  node.addEventListener("pointerleave", hide);
  node.addEventListener("pointerdown", hide);
  node.addEventListener("focus", onFocus);
  node.addEventListener("blur", hide);
  node.addEventListener("keydown", onKeydown);

  return {
    update(next: string): void {
      popover.textContent = next;
      description.textContent = next;
    },
    destroy(): void {
      clearTimeout(timer);
      node.removeEventListener("pointerenter", onEnter);
      node.removeEventListener("pointerleave", hide);
      node.removeEventListener("pointerdown", hide);
      node.removeEventListener("focus", onFocus);
      node.removeEventListener("blur", hide);
      node.removeEventListener("keydown", onKeydown);
      if (popover.matches(":popover-open")) popover.hidePopover();
      popover.remove();
      description.remove();
      if (previousDescribedBy) node.setAttribute("aria-describedby", previousDescribedBy);
      else node.removeAttribute("aria-describedby");
    },
  };
}
