<!-- Cover: the game's own image (a data URL) when it has one, otherwise a
     generated one: diagonal stripes in two tones of the game colour. While the
     image is still loading, the stripes carry the shared shimmer sweep. The
     "backdrop" variant also fades into the page background at the bottom;
     the "card" variant fills its parent with no fade (the card draws its own
     name strip). -->
<script lang="ts" module>
  /** Counter that gives every cover its own SVG pattern id. */
  let nextId = 0;
</script>

<script lang="ts">
  import { coverPattern } from "../color";

  interface Props {
    name: string;
    variant: "tile" | "backdrop" | "card";
    /** The cover image as a data URL; none draws the generated cover. */
    src?: string | null;
    /** True while the image is being fetched: the stripes shimmer. */
    loading?: boolean;
  }

  let { name, variant, src = null, loading = false }: Props = $props();

  const patternId = `cover-${nextId++}`;
  const pattern = $derived(coverPattern(name));
</script>

<div class="cover {variant}" aria-hidden="true">
  {#if src}
    <img {src} alt="" draggable="false" />
  {:else}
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
  {#if loading}<span class="sweep shimmer"></span>{/if}
  {/if}
</div>

<style>
  .cover {
    position: relative;
    overflow: hidden;
  }

  svg,
  img {
    display: block;
  }

  /* The sweep fills the cover; .shimmer supplies the moving band. */
  .sweep {
    position: absolute;
    inset: 0;
  }

  /* Reduced motion: no sweep (the shared rule), so the stripes dim to show it is pending. */
  @media (prefers-reduced-motion: reduce) {
    .sweep {
      display: block;
      background: var(--bg);
      opacity: 0.4;
    }
  }

  img {
    width: 100%;
    height: 100%;
    object-fit: cover;
  }

  .tile {
    width: 36px;
    height: 46px;
    border-radius: var(--radius);
  }

  .backdrop,
  .card {
    width: 100%;
    height: 100%;
  }

  .backdrop {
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
