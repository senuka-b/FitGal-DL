<!-- Progress bar split by status. The done part uses the game colour, the
     other parts use their status colours. -->
<script lang="ts">
  import type { BarSegment } from "../status";

  interface Props {
    segments: BarSegment[];
    /** Game colour, used for the `done` segment. */
    accent: string;
    size: "thin" | "thick";
    /** Whole progress for screen readers, 0–100. */
    percent: number;
    /** Accessible name of the bar. */
    label: string;
  }

  let { segments, accent, size, percent, label }: Props = $props();

  /** Fill colour of a segment. */
  function fill(segment: BarSegment): string {
    return segment.key === "done" ? accent : `var(--st-${segment.key})`;
  }
</script>

<div
  class="bar {size}"
  role="progressbar"
  aria-label={label}
  aria-valuemin="0"
  aria-valuemax="100"
  aria-valuenow={Math.floor(percent)}
>
  {#each segments as segment (segment.key)}
    <div
      class="segment"
      class:mark={segment.minMark}
      style="width: {segment.fraction * 100}%; background: {fill(segment)}"
    ></div>
  {/each}
</div>

<style>
  /* Segments sit apart, so a done part in a game colour close to a status
     colour never merges with the part next to it. */
  .bar {
    display: flex;
    width: 100%;
    background: var(--rule-strong);
    border-radius: var(--radius);
    overflow: hidden;
  }

  .thin {
    height: 2px;
    gap: 1px;
  }

  .thick {
    height: 10px;
    gap: 2px;
  }

  .segment {
    flex: none;
    height: 100%;
    transition: width var(--dur-fast) linear;
  }

  /* A failed file with no bytes still leaves a visible mark. */
  .mark {
    min-width: 2px;
  }
</style>
