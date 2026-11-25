<!-- Generated cover: diagonal stripes in two tones of the game colour. The
     "backdrop" variant also fades into the page background at the bottom. -->
<script lang="ts" module>
  /** Counter that gives every cover its own SVG pattern id. */
  let nextId = 0;
</script>

<script lang="ts">
  import { coverPattern } from "../color";

  interface Props {
    name: string;
    variant: "tile" | "backdrop";
  }

  let { name, variant }: Props = $props();

  const patternId = `cover-${nextId++}`;
  const pattern = $derived(coverPattern(name));
</script>

<div class="cover {variant}" aria-hidden="true">
  <svg width="100%" height="100%">
    <defs>
      <pattern
        id={patternId}
        width={pattern.stripe * 2}
        height={pattern.stripe * 2}
        patternUnits="userSpaceOnUse"
        patternTransform="rotate({pattern.angle})"
      >
        <rect width={pattern.stripe * 2} height={pattern.stripe} fill={pattern.light} />
        <rect y={pattern.stripe} width={pattern.stripe * 2} height={pattern.stripe} fill={pattern.dark} />
      </pattern>
    </defs>
    <rect width="100%" height="100%" fill="url(#{patternId})" />
  </svg>
</div>

<style>
  .cover {
    position: relative;
    overflow: hidden;
  }

  svg {
    display: block;
  }

  .tile {
    width: 36px;
    height: 46px;
    border-radius: var(--radius);
  }

  .backdrop {
    width: 100%;
    height: 100%;
    opacity: 0.35;
  }

  /* The one allowed linear fade: the cover melts into the page background. */
  .backdrop::after {
    content: "";
    position: absolute;
    inset: 0;
    background: linear-gradient(to bottom, transparent 0%, var(--bg) 100%);
  }
</style>
