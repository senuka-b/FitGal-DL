<!-- Per-game run settings: runner, own prefix, launch arguments, environment.
     Collapsed until the user opens it; the runner scan runs on the first open.
     Errors from the backend show through `run`'s strip; env text problems show
     inline in muted red. -->
<script lang="ts">
  import * as api from "../api";
  import type { LibraryView, RunnerReport } from "../api";
  import {
    describeLaunch,
    formatEnvText,
    launchChanged,
    parseEnvText,
    pickFromKey,
    runnerKey,
    runnerOptions,
  } from "../launch";
  import type { Run } from "../ui";

  interface Props {
    view: LibraryView;
    run: Run;
  }

  let { view, run }: Props = $props();

  /** Wine and Proton exist on Linux only; the webview exposes the system in its user agent. */
  const onLinux = navigator.userAgent.includes("Linux");

  const saved = $derived(view.launch);
  const savedKey = $derived(
    `${runnerKey(saved.runner)}|${saved.own_prefix}|${saved.args}|${formatEnvText(saved.env)}`,
  );

  // svelte-ignore state_referenced_locally
  let runner = $state(runnerKey(view.launch.runner));
  // svelte-ignore state_referenced_locally
  let ownPrefix = $state(view.launch.own_prefix);
  // svelte-ignore state_referenced_locally
  let args = $state(view.launch.args);
  // svelte-ignore state_referenced_locally
  let envText = $state(formatEnvText(view.launch.env));

  let report: RunnerReport | null = $state(null);
  let scanned = false;
  let saving = $state(false);

  // Take the saved values again whenever they change (after a save, or from elsewhere).
  let lastSaved = "";
  $effect(() => {
    if (savedKey === lastSaved) return;
    lastSaved = savedKey;
    runner = runnerKey(saved.runner);
    ownPrefix = saved.own_prefix;
    args = saved.args;
    envText = formatEnvText(saved.env);
  });

  const parsed = $derived(parseEnvText(envText));
  const edited = $derived({
    runner: onLinux ? pickFromKey(runner) : saved.runner,
    own_prefix: onLinux ? ownPrefix : saved.own_prefix,
    args,
    env: parsed.env,
  });
  const changed = $derived(launchChanged(saved, edited));
  const options = $derived(runnerOptions(report, saved.runner));
  const summary = $derived(describeLaunch(saved));

  /** The first open scans for Wine and Proton; a failed scan leaves the list short. */
  function toggled(event: Event): void {
    if (!(event.currentTarget as HTMLDetailsElement).open || scanned || !onLinux) return;
    scanned = true;
    api.libraryRunners().then(
      (found) => (report = found),
      () => (scanned = false),
    );
  }

  async function save(): Promise<void> {
    if (saving || !changed || parsed.errors.length > 0) return;
    saving = true;
    try {
      const launch = $state.snapshot(edited);
      await run(() => api.librarySetLaunch(view.game, launch));
    } finally {
      saving = false;
    }
  }
</script>

<details class="launch" ontoggle={toggled}>
  <summary>
    <span class="title">Run settings</span>
    {#if summary}<span class="summary">{summary}</span>{/if}
  </summary>

  <form
    onsubmit={(event) => {
      event.preventDefault();
      void save();
    }}
  >
    {#if onLinux}
      <div class="field">
        <label for="launch-runner-{view.game}">Runner</label>
        <select id="launch-runner-{view.game}" bind:value={runner}>
          {#each options as option (option.key)}
            <option value={option.key}>{option.label}</option>
          {/each}
        </select>
      </div>

      <div class="field">
        <label class="check">
          <input type="checkbox" bind:checked={ownPrefix} />
          Own Wine prefix for this game
        </label>
        <p class="hint">
          Applies to setup and play. A game already installed in the shared prefix starts in a fresh
          prefix after you switch.
        </p>
      </div>
    {/if}

    <div class="field">
      <label for="launch-args-{view.game}">Launch arguments</label>
      <input id="launch-args-{view.game}" type="text" bind:value={args} />
    </div>

    <div class="field">
      <label for="launch-env-{view.game}">Environment variables</label>
      <textarea
        id="launch-env-{view.game}"
        rows="3"
        spellcheck="false"
        placeholder="DXVK_HUD=1"
        aria-describedby={parsed.errors.length > 0 ? `launch-env-errors-${view.game}` : undefined}
        bind:value={envText}
      ></textarea>
      <p class="hint">One NAME=value per line.</p>
      {#if parsed.errors.length > 0}
        <ul class="errors" id="launch-env-errors-{view.game}">
          {#each parsed.errors as error (error)}
            <li>{error}</li>
          {/each}
        </ul>
      {/if}
    </div>

    <div class="actions">
      <button type="submit" disabled={!changed || parsed.errors.length > 0 || saving}>SAVE</button>
    </div>
  </form>
</details>

<style>
  .launch {
    padding-left: var(--sp-3);
    border-left: 2px solid var(--rule-strong);
  }

  summary {
    display: flex;
    align-items: baseline;
    gap: var(--sp-3);
    min-height: 32px;
    cursor: pointer;
  }

  summary:focus-visible,
  button:focus-visible,
  input:focus-visible,
  select:focus-visible,
  textarea:focus-visible {
    outline: 2px solid var(--game);
    outline-offset: 2px;
  }

  .title {
    font-size: var(--fs-body);
  }

  .summary {
    min-width: 0;
    overflow: hidden;
    color: var(--text-muted);
    font-size: var(--fs-small);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  form {
    display: flex;
    flex-direction: column;
    gap: var(--sp-3);
    padding: var(--sp-2) 0;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: var(--sp-1);
  }

  label {
    font-size: var(--fs-small);
    color: var(--text-muted);
  }

  .check {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    min-height: 32px;
    color: var(--text);
    font-size: var(--fs-body);
  }

  input[type="text"],
  select,
  textarea {
    min-height: 32px;
    padding: var(--sp-2) var(--sp-3);
    border: 1px solid var(--text-faint);
    border-radius: var(--radius);
    background: var(--bg);
    color: var(--text);
    font-size: var(--fs-body);
  }

  textarea {
    resize: vertical;
    font-family: var(--font-figures);
  }

  .hint {
    margin: 0;
    color: var(--text-muted);
    font-size: var(--fs-small);
  }

  .errors {
    margin: 0;
    padding: 0;
    color: var(--st-failed-text);
    font-size: var(--fs-small);
    list-style: none;
    overflow-wrap: anywhere;
  }

  button {
    min-height: 32px;
    padding: var(--sp-2) var(--sp-4);
    border: 1px solid var(--game);
    border-radius: var(--radius);
    background: var(--game);
    color: var(--bg);
    font-family: var(--font-display);
    font-weight: 600;
    letter-spacing: 0.06em;
    transition:
      color var(--dur-fast) linear,
      border-color var(--dur-fast) linear,
      background-color var(--dur-fast) linear;
  }

  button:hover:not(:disabled) {
    background: color-mix(in oklab, var(--game) 82%, var(--text));
  }

  button:disabled {
    border-color: var(--rule-strong);
    background: none;
    color: var(--text-faint);
    cursor: not-allowed;
  }
</style>
