<script lang="ts">
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";

  // Placeholder page: shows what the `snapshot` command returns.
  let snapshotText = $state("loading…");

  onMount(async () => {
    try {
      const snapshot = await invoke("snapshot");
      snapshotText = JSON.stringify(snapshot, null, 2);
    } catch (error) {
      snapshotText = `snapshot failed: ${JSON.stringify(error)}`;
    }
  });
</script>

<h1>FitGal-DL</h1>
<pre>{snapshotText}</pre>
