<!-- The settings form: loads the saved settings, saves them, and shows the
     values the backend actually kept (it clamps out-of-range numbers). -->
<script lang="ts" module>
  import type { SettingsTab } from "../settingsTabs";

  /** The tab last shown; module level so it outlives the component for the app run. */
  let lastTab: SettingsTab = "downloads";
</script>
<script lang="ts">
  import { onMount, tick } from "svelte";
  import * as api from "../api";
  import type { RunnerReport, Schedule, Settings } from "../api";
  import { onLinux } from "../platform";
  import { APPLIES_NOTES, blankToNull, saveState, settingsDirty } from "../settingsForm";
  import { TAB_LABELS, dirtyTabs, tabsFor } from "../settingsTabs";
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

  const tabs = tabsFor(onLinux);
  /** The remembered tab survives leaving and reopening the view, for the app run. */
  let tab: SettingsTab = $state(lastTab);
  $effect(() => {
    lastTab = tab;
  });

  /** Left, Right, Home and End move between the tabs and select the one reached. */
  function tabKey(event: KeyboardEvent): void {
    const at = tabs.indexOf(tab);
    let next: number;
    if (event.key === "ArrowRight") next = (at + 1) % tabs.length;
    else if (event.key === "ArrowLeft") next = (at - 1 + tabs.length) % tabs.length;
    else if (event.key === "Home") next = 0;
    else if (event.key === "End") next = tabs.length - 1;
    else return;
    event.preventDefault();
    tab = tabs[next];
    document.getElementById(`tab-${tab}`)?.focus();
  }

  let settings: Settings | null = $state(null);
  let errorText = $state("");
  let saved = $state(false);
  let saving = $state(false);
  let failed = $state(false);
  /** The last loaded or saved settings, as plain data; "dirty" compares against it. */
  let baseline: Settings | null = $state(null);
  const dirtySet = $derived(
    settings !== null && baseline !== null ? dirtyTabs(settings, baseline) : new Set<SettingsTab>(),
  );

  const dirty = $derived(settings !== null && baseline !== null && settingsDirty(settings, baseline));
  const saveLine = $derived(saveState({ dirty, saving, saved, failed }));

  /** The detected-Proton select's value for its "Browse..." entry. */
  const BROWSE = "::browse::";

  let report: RunnerReport | null = $state(null);

  onMount(() => {
    api.getSettings().then(
      (loaded) => {
        settings = loaded;
        baseline = $state.snapshot(loaded) as Settings;
      },
      (error) => (errorText = api.errorMessage(error)),
    );
    // A failed scan only leaves the list of detected folders empty.
    if (onLinux) api.libraryRunners().then((found) => (report = found), () => {});
  });

  /** Applies a choice of the detected-Proton select: None, a detected folder, or the dialog. */
  function chooseProton(value: string): void {
    if (!settings) return;
    if (value === BROWSE) {
      void pickPath("proton_path");
    } else {
      settings.proton_path = value === "" ? null : value;
      touched();
    }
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

  /** Lets the user choose the Wine or Proton folder in the system folder dialog. */
  async function pickPath(field: "wine_prefix" | "proton_path"): Promise<void> {
    try {
      const chosen = await api.pickFolder();
      if (chosen !== null && settings) {
        settings[field] = chosen;
        touched();
      }
    } catch (error) {
      errorText = api.errorMessage(error);
    }
  }

  /** Empties the Wine or Proton folder (the default applies). */
  function clearPath(field: "wine_prefix" | "proton_path"): void {
    if (!settings) return;
    settings[field] = null;
    touched();
  }

  /** Sends the form to the backend and shows what it kept. */
  async function save(): Promise<void> {
    if (!settings || saving) return;
    saving = true;
    saved = false;
    failed = false;
    errorText = "";
    try {
      settings = await api.setSettings({ ...settings });
      baseline = $state.snapshot(settings) as Settings;
      // A plain copy: App shares it, so later unsaved edits here must not leak into it.
      onSaved($state.snapshot(settings.schedule));
      saved = true;
    } catch (error) {
      errorText = api.errorMessage(error);
      failed = true;
    } finally {
      saving = false;
    }
  }

  /** A control that fails its check on a hidden tab shows no bubble, so open its tab and report it there. */
  function revealInvalid(event: Event): void {
    const target = event.target;
    if (!(target instanceof HTMLInputElement)) return;
    const panel = target.closest("[role=tabpanel]");
    const owner = tabs.find((name) => `panel-${name}` === panel?.id);
    if (owner === undefined || owner === tab) return;
    tab = owner;
    void tick().then(() => target.reportValidity());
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
      oninvalidcapture={revealInvalid}
    >
      <div class="tabs tablist" role="tablist" aria-label="Settings sections">
        {#each tabs as name (name)}
          <button
            type="button"
            class="tab"
            role="tab"
            id="tab-{name}"
            aria-selected={tab === name}
            aria-controls="panel-{name}"
            tabindex={tab === name ? 0 : -1}
            onclick={() => (tab = name)}
            onkeydown={tabKey}
          >
            {TAB_LABELS[name]}
            {#if dirtySet.has(name)}
              <span class="dot" aria-hidden="true"></span><span class="sr">(unsaved changes)</span>
            {/if}
          </button>
        {/each}
      </div>

      <div class="panels">
      <div class="group" role="tabpanel" id="panel-downloads" aria-labelledby="tab-downloads" hidden={tab !== "downloads"}>
        <div class="field">
          <div class="line">
            <label for="max-concurrent">Concurrent downloads</label>
            <span class="note">{APPLIES_NOTES.max_concurrent}</span>
          </div>
          <input
            id="max-concurrent"
            class="num"
            type="number"
            min="1"
            max="8"
            bind:value={settings.max_concurrent}
          />
          <p class="hint">1 to 8.</p>
        </div>

        <div class="field">
          <div class="line">
            <label for="download-root">Download root</label>
            <span class="note">{APPLIES_NOTES.download_root}</span>
          </div>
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
          <p class="hint">Empty means not set.</p>
        </div>

        <div class="field">
          <div class="line">
            <label class="check">
              <input type="checkbox" bind:checked={settings.notifications} />
              Notifications
            </label>
            <span class="note">{APPLIES_NOTES.notifications}</span>
          </div>
        </div>
      </div>


      <div class="group" role="tabpanel" id="panel-browser" aria-labelledby="tab-browser" hidden={tab !== "browser"}>
        <div class="field">
          <div class="line">
            <label for="token-wait">Wait time for the check (seconds)</label>
            <span class="note">{APPLIES_NOTES.token_wait_secs}</span>
          </div>
          <input
            id="token-wait"
            class="num"
            type="number"
            min="1"
            max="120"
            bind:value={settings.token_wait_secs}
          />
          <p class="hint">1 to 120.</p>
        </div>

        <div class="field">
          <div class="line">
            <label for="browser-path">Browser path</label>
            <span class="note">{APPLIES_NOTES.browser_path}</span>
          </div>
          <input
            id="browser-path"
            type="text"
            value={settings.browser_path ?? ""}
            oninput={(event) => {
              if (settings) settings.browser_path = blankToNull(event.currentTarget.value);
            }}
          />
          <p class="hint">Empty means not set.</p>
        </div>

        <div class="field">
          <div class="line">
            <label class="check">
              <input type="checkbox" bind:checked={settings.show_browser} />
              Show browser
            </label>
            <span class="note">{APPLIES_NOTES.show_browser}</span>
          </div>
        </div>
      </div>

      <div class="group" role="tabpanel" id="panel-schedule" aria-labelledby="tab-schedule" hidden={tab !== "schedule"}>
        <div class="field" role="group" aria-labelledby="window-title">
          <div class="line">
            <span id="window-title" class="legend">Download window</span>
            <span class="note">{APPLIES_NOTES.schedule}</span>
          </div>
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
        </div>
      </div>

      <div class="group" role="tabpanel" id="panel-extraction" aria-labelledby="tab-extraction" hidden={tab !== "extraction"}>

        <div class="field">
          <div class="line">
            <label class="check">
              <input type="checkbox" bind:checked={settings.auto_extract} />
              Extract automatically when downloads finish
            </label>
            <span class="note">{APPLIES_NOTES.auto_extract}</span>
          </div>
          <p class="hint">Needs 7-Zip installed.</p>
        </div>

        <div class="field" role="group" aria-labelledby="extract-title">
          <div class="line">
            <span id="extract-title" class="legend">Extract into</span>
            <span class="note">{APPLIES_NOTES.extract_target}</span>
          </div>
          <label class="check">
            <input type="radio" name="extract-target" value="subfolder" bind:group={settings.extract_target} />
            A subfolder (extracted)
          </label>
          <label class="check">
            <input type="radio" name="extract-target" value="in_place" bind:group={settings.extract_target} />
            The game folder itself
          </label>
          <p class="hint">The game folder mode leaves partial files after a crash.</p>
        </div>
        <div class="field">
          <div class="line">
            <label class="check">
              <input type="checkbox" bind:checked={settings.verify_after_extract} />
              Check files after extracting
            </label>
            <span class="note">{APPLIES_NOTES.verify_after_extract}</span>
          </div>
          <p class="hint">Compares the repack's files with its checksum list.</p>
        </div>
      </div>

      {#if onLinux}
        <div class="group" role="tabpanel" id="panel-wine" aria-labelledby="tab-wine" hidden={tab !== "wine"}>
          <div class="field">
            <div class="line">
              <label for="wine-prefix">Wine folder</label>
              <span class="note">{APPLIES_NOTES.wine_prefix}</span>
            </div>
            <div class="row">
              <input
                id="wine-prefix"
                type="text"
                value={settings.wine_prefix ?? ""}
                oninput={(event) => {
                  if (settings) settings.wine_prefix = blankToNull(event.currentTarget.value);
                }}
              />
              <button type="button" class="tall" onclick={() => void pickPath("wine_prefix")}>Pick…</button>
              <button
                type="button"
                class="tall"
                disabled={settings.wine_prefix === null}
                onclick={() => clearPath("wine_prefix")}
              >
                Clear
              </button>
            </div>
            <p class="hint">Empty: an app-owned prefix is used.</p>
          </div>

          <div class="field">
            <div class="line">
              <label for="proton-path">Proton folder</label>
              <span class="note">{APPLIES_NOTES.proton_path}</span>
            </div>
            <div class="row">
              <select
                id="proton-detected"
                class="tall"
                aria-label="Detected Proton"
                value={settings.proton_path ?? ""}
                onchange={(event) => {
                  chooseProton(event.currentTarget.value);
                  // Browse leaves the shown choice on the current value until a folder is picked.
                  event.currentTarget.value = settings?.proton_path ?? "";
                }}
              >
                <option value="">None</option>
                {#each report?.protons ?? [] as install (install.folder)}
                  <option value={install.folder}>
                    {install.name} ({install.source === "steam" ? "Steam" : "custom"})
                  </option>
                {/each}
                {#if settings.proton_path !== null && !(report?.protons ?? []).some((p) => p.folder === settings?.proton_path)}
                  <option value={settings.proton_path}>{settings.proton_path}</option>
                {/if}
                <option value={BROWSE}>Browse...</option>
              </select>
            </div>
            <div class="row">
              <input
                id="proton-path"
                type="text"
                value={settings.proton_path ?? ""}
                oninput={(event) => {
                  if (settings) settings.proton_path = blankToNull(event.currentTarget.value);
                }}
              />
              <button type="button" class="tall" onclick={() => void pickPath("proton_path")}>Pick…</button>
              <button
                type="button"
                class="tall"
                disabled={settings.proton_path === null}
                onclick={() => clearPath("proton_path")}
              >
                Clear
              </button>
            </div>
            <p class="hint">Empty: Wine from the system is used.</p>
          </div>
        </div>
      {/if}
      </div>

      <div class="actions">
        <button type="submit" class="save" disabled={!saveLine.canSave}>Save</button>
        <span class="state {saveLine.key}" role="status">
          {#if saveLine.key === "dirty"}<span class="dot" aria-hidden="true"></span>{/if}
          {saveLine.text}
        </span>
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
    display: flex;
    flex-direction: column;
    padding: var(--sp-5);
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
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: var(--sp-4);
    width: 100%;
    max-width: 560px;
  }

  /* Tabs: the shared .tabs/.tab rules; the button rule below must not restyle them. */
  .tablist {
    flex: none;
    flex-wrap: wrap;
    border-bottom: 1px solid var(--game-faint);
  }

  button.tab {
    padding: var(--sp-1) 0;
    border: 0;
    border-radius: 0;
    background: none;
  }

  button.tab:hover:not(:disabled) {
    color: var(--text);
  }

  .tab .dot {
    background: var(--text);
  }

  .sr {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }

  .panels {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: var(--sp-1);
  }

  /* Section card: faint game-colour frame, 2px game-colour top line. */
  .group {
    display: flex;
    flex-direction: column;
    gap: var(--sp-4);
    padding: var(--sp-4);
    border: 1px solid var(--game-faint);
    border-top: 2px solid var(--game);
    border-radius: var(--radius);
  }

  .group[hidden] {
    display: none;
  }

  .line {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: var(--sp-3);
  }

  .legend {
    font-size: var(--fs-body);
  }

  .note {
    flex: none;
    margin-left: auto;
    color: var(--text-muted);
    font-size: var(--fs-small);
    text-align: right;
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

  select {
    flex: 1;
    min-width: 0;
    padding: var(--sp-2) var(--sp-3);
    border: 1px solid var(--text-faint);
    border-radius: var(--radius);
    background: var(--bg);
    color: var(--text);
    font-size: var(--fs-body);
  }

  select:focus-visible {
    outline: 2px solid var(--game);
    outline-offset: 2px;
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

  /* Save bar: pinned under the panels, which scroll on their own if one overflows. */
  .actions {
    flex: none;
    display: flex;
    align-items: center;
    gap: var(--sp-3);
    padding: var(--sp-3) 0 0;
    border-top: 1px solid var(--game-faint);
    background: var(--bg);
  }

  .state {
    display: inline-flex;
    align-items: center;
    gap: var(--sp-2);
    color: var(--text-muted);
    font-size: var(--fs-small);
  }

  .state.dirty {
    color: var(--text);
  }

  .state.saved {
    color: var(--st-done-text);
  }

  .state.failed {
    color: var(--st-failed-text);
  }

  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--text-muted);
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

  /* The Wine and Proton rows: 32px tall targets. */
  .tall {
    min-height: 32px;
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
