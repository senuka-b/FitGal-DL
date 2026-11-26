<!-- The settings form: loads the saved settings, saves them, and shows the
     values the backend actually kept (it clamps out-of-range numbers). -->
<script lang="ts">
  import { onMount } from "svelte";
  import * as api from "../api";
  import type { Schedule, Settings } from "../api";
  import {
    DAY_NAMES,
    isEmptyWindow,
    minutesToTime,
    timeToMinutes,
    toggleDay,
    windowSummary,
  } from "../window";

  interface Props {
    /** Back to the library. */
    onClose: () => void;
    /** Called with the window setting the backend kept after a save. */
    onSaved: (schedule: Schedule) => void;
  }

  let { onClose, onSaved }: Props = $props();

  let settings: Settings | null = $state(null);
  let errorText = $state("");
  let saved = $state(false);
  let saving = $state(false);

  onMount(() => {
    api.getSettings().then(
      (loaded) => (settings = loaded),
      (error) => (errorText = api.errorMessage(error)),
    );
  });

  /** An empty text box means "not set". */
  function blankToNull(text: string): string | null {
    return text.trim() === "" ? null : text;
  }

  /** Any edit hides the old "Saved" line. */
  function touched(): void {
    saved = false;
  }

  /** Sets the window's start or end from a time input; an unfinished time is ignored. */
  function setMinute(field: "start_minute" | "end_minute", text: string): void {
    const minutes = timeToMinutes(text);
    if (settings && minutes !== null) settings.schedule[field] = minutes;
  }

  /** Flips one weekday button. */
  function flipDay(index: number): void {
    if (!settings) return;
    settings.schedule.days = toggleDay(settings.schedule.days, index);
    touched();
  }

  /** Lets the user choose the download root in the system folder dialog. */
  async function pickRoot(): Promise<void> {
    try {
      const chosen = await api.pickFolder();
      if (chosen !== null && settings) {
        settings.download_root = chosen;
        touched();
      }
    } catch (error) {
      errorText = api.errorMessage(error);
    }
  }

  /** Sends the form to the backend and shows what it kept. */
  async function save(): Promise<void> {
    if (!settings || saving) return;
    saving = true;
    saved = false;
    errorText = "";
    try {
      settings = await api.setSettings({ ...settings });
      // A plain copy: App shares it, so later unsaved edits here must not leak into it.
      onSaved($state.snapshot(settings.schedule));
      saved = true;
    } catch (error) {
      errorText = api.errorMessage(error);
    } finally {
      saving = false;
    }
  }
</script>

<section class="settings">
  <div class="top">
    <h1>Settings</h1>
    <button type="button" onclick={onClose}>Close</button>
  </div>

  {#if errorText}
    <p class="error" role="alert">{errorText}</p>
  {/if}

  {#if settings}
    <form
      onsubmit={(event) => {
        event.preventDefault();
        void save();
      }}
      oninput={touched}
    >
      <div class="field">
        <label for="max-concurrent">Concurrent downloads</label>
        <input
          id="max-concurrent"
          class="num"
          type="number"
          min="1"
          max="8"
          bind:value={settings.max_concurrent}
        />
        <p class="hint">1 to 8. Applies now.</p>
      </div>

      <div class="field">
        <label for="download-root">Download root</label>
        <div class="row">
          <input
            id="download-root"
            type="text"
            value={settings.download_root ?? ""}
            oninput={(event) => {
              if (settings) settings.download_root = blankToNull(event.currentTarget.value);
            }}
          />
          <button type="button" onclick={() => void pickRoot()}>Pick…</button>
        </div>
        <p class="hint">Empty means not set. Applies to the next game you add.</p>
      </div>

      <div class="field">
        <label for="token-wait">Wait time for the check (seconds)</label>
        <input
          id="token-wait"
          class="num"
          type="number"
          min="1"
          max="120"
          bind:value={settings.token_wait_secs}
        />
        <p class="hint">1 to 120. Applies at the next browser launch.</p>
      </div>

      <div class="field">
        <label for="browser-path">Browser path</label>
        <input
          id="browser-path"
          type="text"
          value={settings.browser_path ?? ""}
          oninput={(event) => {
            if (settings) settings.browser_path = blankToNull(event.currentTarget.value);
          }}
        />
        <p class="hint">Empty means not set. Applies at the next browser launch.</p>
      </div>

      <div class="field">
        <label class="check">
          <input type="checkbox" bind:checked={settings.show_browser} />
          Show browser
        </label>
        <p class="hint">Applies at the next browser launch.</p>
      </div>

      <div class="field">
        <label class="check">
          <input type="checkbox" bind:checked={settings.notifications} />
          Notifications
        </label>
        <p class="hint">Applies now.</p>
      </div>

      <div class="field">
        <label class="check">
          <input type="checkbox" bind:checked={settings.auto_extract} />
          Extract automatically when downloads finish
        </label>
        <p class="hint">Needs 7-Zip installed. Applies to games that finish from now on.</p>
      </div>

      <fieldset>
        <legend>Extract into</legend>
        <label class="check">
          <input type="radio" name="extract-target" value="subfolder" bind:group={settings.extract_target} />
          A subfolder (extracted)
        </label>
        <label class="check">
          <input type="radio" name="extract-target" value="in_place" bind:group={settings.extract_target} />
          The game folder itself
        </label>
        <p class="hint">The game folder mode leaves partial files after a crash. Applies to the next extraction.</p>
      </fieldset>

      <fieldset>
        <legend>Download window</legend>
        <label class="check">
          <input type="checkbox" bind:checked={settings.schedule.enabled} />
          Use a download window
        </label>
        <div class="times">
          <label>
            From
            <input
              type="time"
              value={minutesToTime(settings.schedule.start_minute)}
              disabled={!settings.schedule.enabled}
              oninput={(event) => setMinute("start_minute", event.currentTarget.value)}
            />
          </label>
          <label>
            To
            <input
              type="time"
              value={minutesToTime(settings.schedule.end_minute)}
              disabled={!settings.schedule.enabled}
              oninput={(event) => setMinute("end_minute", event.currentTarget.value)}
            />
          </label>
        </div>
        <div class="days" role="group" aria-label="Days the window opens">
          {#each DAY_NAMES as day, index (day)}
            <button
              type="button"
              aria-pressed={settings.schedule.days[index]}
              disabled={!settings.schedule.enabled}
              onclick={() => flipDay(index)}
            >
              {day}
            </button>
          {/each}
        </div>
        <p class="hint" class:never={settings.schedule.enabled && isEmptyWindow(settings.schedule)} role="status">
          {#if settings.schedule.enabled}
            {windowSummary(settings.schedule)}
          {:else}
            Off: games run whenever you start them.
          {/if}
        </p>
        <p class="hint">Applies now.</p>
      </fieldset>

      <div class="actions">
        <button type="submit" class="save" disabled={saving}>Save</button>
        {#if saved}
          <span class="saved" role="status">Saved</span>
        {/if}
      </div>
    </form>
  {:else if !errorText}
    <p class="hint">Loading settings…</p>
  {/if}
</section>

<style>
  .settings {
    flex: 1;
    min-height: 0;
    padding: var(--sp-5);
    overflow-y: auto;
  }

  .top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    max-width: 560px;
    margin-bottom: var(--sp-4);
  }

  h1 {
    margin: 0;
    font-family: var(--font-display);
    font-size: var(--fs-stat);
    font-weight: 700;
    text-transform: uppercase;
  }

  form {
    display: flex;
    flex-direction: column;
    gap: var(--sp-4);
    max-width: 560px;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: var(--sp-1);
  }

  label {
    font-size: var(--fs-body);
  }

  .check {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
  }

  .row {
    display: flex;
    gap: var(--sp-2);
  }

  .row input {
    flex: 1;
    min-width: 0;
  }

  /* Field borders reach 3:1 on the page background (WCAG 1.4.11). */
  input[type="text"],
  input[type="number"] {
    padding: var(--sp-2) var(--sp-3);
    border: 1px solid var(--text-faint);
    border-radius: var(--radius);
    background: var(--bg);
    color: var(--text);
    font-size: var(--fs-body);
  }

  input[type="number"] {
    width: 96px;
  }

  .num {
    font-family: var(--font-figures);
    font-variant-numeric: tabular-nums;
  }

  .hint {
    margin: 0;
    color: var(--text-muted);
    font-size: var(--fs-small);
  }

  .error {
    max-width: 560px;
    margin: 0 0 var(--sp-4);
    padding: var(--sp-2) var(--sp-3);
    border: 1px solid var(--st-failed);
    border-radius: var(--radius);
    color: var(--st-failed-text);
    font-size: var(--fs-small);
    overflow-wrap: anywhere;
  }

  .actions {
    display: flex;
    align-items: center;
    gap: var(--sp-3);
  }

  .saved {
    color: var(--st-done-text);
    font-size: var(--fs-small);
  }

  fieldset {
    display: flex;
    flex-direction: column;
    gap: var(--sp-2);
    margin: 0;
    padding: 0;
    border: 0;
  }

  legend {
    padding: 0;
    margin-bottom: var(--sp-2);
    font-size: var(--fs-body);
  }

  .times {
    display: flex;
    flex-wrap: wrap;
    gap: var(--sp-4);
  }

  .times label {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
  }

  input[type="time"] {
    padding: var(--sp-2) var(--sp-3);
    border: 1px solid var(--text-faint);
    border-radius: var(--radius);
    background: var(--bg);
    color: var(--text);
    font-family: var(--font-figures);
    font-size: var(--fs-body);
    font-variant-numeric: tabular-nums;
  }

  input:disabled {
    opacity: 0.5;
  }

  input:focus {
    border-color: var(--game-edge);
  }

  .days {
    display: flex;
    flex-wrap: wrap;
    gap: var(--sp-1);
  }

  .days button {
    min-width: 48px;
    padding: var(--sp-2) var(--sp-3);
    font-family: var(--font-display);
    font-weight: 600;
    letter-spacing: 0.06em;
  }

  .days button[aria-pressed="true"] {
    border-color: var(--st-scheduled);
    color: var(--st-scheduled-text);
  }

  button:disabled {
    opacity: 0.5;
  }

  .never {
    color: var(--st-failed-text);
  }

  button {
    padding: var(--sp-2) var(--sp-4);
    border: 1px solid var(--game-edge);
    border-radius: var(--radius);
    color: var(--text-muted);
    transition:
      color var(--dur-fast) linear,
      border-color var(--dur-fast) linear,
      background-color var(--dur-fast) linear;
  }

  button:hover:not(:disabled) {
    color: var(--text);
    border-color: var(--game);
  }

  /* Filled like every primary action. */
  .save,
  .save:hover:not(:disabled) {
    border-color: var(--text);
    background: var(--text);
    color: var(--bg);
  }

  .save:hover:not(:disabled) {
    background: color-mix(in oklab, var(--text) 85%, var(--bg));
  }
</style>
