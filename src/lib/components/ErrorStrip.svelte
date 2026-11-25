<!-- A strip under the header that shows the last command error until dismissed. -->
<script lang="ts">
  interface Props {
    message: string;
    onDismiss: () => void;
  }

  let { message, onDismiss }: Props = $props();
</script>

<div class="strip" role="alert">
  <span class="message">{message}</span>
  <button type="button" onclick={onDismiss}>Dismiss</button>
</div>

<style>
  .strip {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--sp-4);
    padding: var(--sp-2) var(--sp-5);
    border-bottom: 1px solid var(--st-failed);
    color: var(--st-failed-text);
    font-size: var(--fs-small);
  }

  .message {
    overflow-wrap: anywhere;
  }

  button {
    flex: none;
    padding: var(--sp-1) var(--sp-2);
    border: 1px solid var(--st-failed);
    border-radius: var(--radius);
    color: var(--st-failed-text);
  }
</style>
