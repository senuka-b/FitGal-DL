# Header icons (B9)

Owner request, 2026-11-27: the top-right **Pause all** and **Resume all** buttons get icons. Backlog item B9 in requirements §11.1. Small, front-end only, no new behaviour.

## Decisions

1. **Icon plus visible label.** The text stays on the button, so the accessible name is unchanged and no tooltip is needed. An icon-only button would need a tooltip and `aria-label` and would be less clear for "all".
2. **Settings gets an icon too.** Two icon buttons next to a bare text button look unfinished, so all three match. Settings uses a small "sliders" glyph (a gear is too detailed at 14 px).
3. **Inline SVG in `Header.svelte`.** No icon library (AGENTS.md: no UI kit libraries), no emoji. The three icons are short enough to write inline.
4. **Look.** 14 px, `currentColor` so the icon follows the button's hover and pressed colour with the text. Pause and play are solid shapes (console style: two bars, one triangle). Sliders is a 1.5 px stroke with square caps. The icon sits left of the label with a `--sp-2` gap, centred on the text with `inline-flex` and `align-items: center`. `aria-hidden="true"` and `focusable="false"` on each `<svg>`.
5. **No tests.** The change is markup and CSS only. The repo has no component test setup, and a test of markup would guard nothing a user sees. The accessible names are unchanged by construction.

## Out of scope

Icons elsewhere (focus panel PAUSE / OPEN FOLDER / REMOVE buttons keep their text-only console style).

## Verification

`pnpm check`, `pnpm test`, and a live screenshot of the header.
