# Header icons plan

Spec: `docs/specs/2026-11-27-header-icons.md`.

## Task 1: Icons in `src/lib/components/Header.svelte`

- Put a 14 px inline `<svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true" focusable="false">` before the label in each of the three buttons.
  - Pause all: `<rect x="3.5" y="3" width="3" height="10" fill="currentColor"/>` and `<rect x="9.5" y="3" width="3" height="10" fill="currentColor"/>`.
  - Resume all: `<path d="M4.5 3v10l8-5z" fill="currentColor"/>`.
  - Settings: `<path d="M2 5h5M11 5h3M2 11h2M8 11h6" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="square"/>` plus `<circle cx="9" cy="5" r="2" .../>` and `<circle cx="6" cy="11" r="2" .../>` (fill none, stroke currentColor, 1.5).
- Button CSS: `display: inline-flex; align-items: center; gap: var(--sp-2);`. SVG `flex: none`.
- Button text and handlers unchanged.
- Check: `pnpm check`, `pnpm test`. No new tests (spec decision 5).
- Commit only `Header.svelte`.
