// A Svelte action for lazy loading: runs a callback the first time a node
// comes near the viewport.

/** Calls `onVisible` once, when the node first enters (or nears) the viewport. */
export function whenVisible(node: HTMLElement, onVisible: () => void): { destroy: () => void } | void {
  if (typeof IntersectionObserver === "undefined") {
    onVisible();
    return;
  }
  const observer = new IntersectionObserver(
    (entries) => {
      if (entries.some((entry) => entry.isIntersecting)) {
        observer.disconnect();
        onVisible();
      }
    },
    { rootMargin: "200px" },
  );
  observer.observe(node);
  return { destroy: () => observer.disconnect() };
}
