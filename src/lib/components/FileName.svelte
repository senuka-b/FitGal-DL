<!-- A filename on one line. When it has to be shortened, the ellipsis goes in
     the middle so the end that tells parts apart (".part07.rar", or just the
     extension) stays visible. The full name is in `title`. -->
<script lang="ts">
  interface Props {
    name: string;
  }

  let { name }: Props = $props();

  /** Index where the kept end starts: an optional `.partNN` plus the extension; -1 if none. */
  const cut = $derived(name.search(/(\.part\d+)?\.\w+$/));
</script>

<span class="filename" title={name}>
  {#if cut > 0}
    <span class="head">{name.slice(0, cut)}</span><span class="tail">{name.slice(cut)}</span>
  {:else}
    <span class="head">{name}</span>
  {/if}
</span>

<style>
  .filename {
    display: flex;
    min-width: 0;
    overflow: hidden;
    white-space: nowrap;
  }

  .head {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .tail {
    flex: none;
  }
</style>
