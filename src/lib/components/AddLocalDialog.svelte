<!-- Adds games that are already on disk to My games: pick a program, scan a
     folder, or open with what was dropped on the window. Each row can ask Steam
     for the exact launch program, but only when its Look up button is pressed. -->
<script lang="ts">
  import { untrack } from "svelte";
  import { open as pickPath } from "@tauri-apps/plugin-dialog";
  import * as api from "../api";
  import { addable, exeLabel, isAddable, rowFromExe, rowsFromScan, sameName, withExe } from "../localAdd";
  import type { Row } from "../localAdd";
  import Modal from "./Modal.svelte";

  interface Props {
    open: boolean;
    /** What the dialog starts with: a dropped program or folder; `null` shows the start buttons. */
    start: { kind: "exe" | "folder"; path: string } | null;
    onClose: () => void;
  }

  let { open, start, onClose }: Props = $props();

  /** The option that opens the file picker inside the row's folder. */
  const OTHER = "\u0000other";

  let rows: Row[] = $state([]);
  /** Why a row could not be added, by row key. */
  let errors: Record<string, string> = $state({});
  /** A problem with picking, scanning or adding as a whole. */
  let problem = $state("");
  /** A note after a scan that found nothing. */
  let empty = $state(false);
  /** True while a pick is being read or the games are being added. */
  let busy = $state(false);

  const count = $derived(rows.filter(isAddable).length);

  // Every time the dialog opens it starts clean, then loads what it was opened with.
  $effect(() => {
    if (!open) return;
    untrack(() => {
      rows = [];
      errors = {};
      problem = "";
      empty = false;
      busy = false;
      if (start?.kind === "exe") void loadExe(start.path);
      else if (start?.kind === "folder") void loadFolder(start.path);
    });
  });

  async function loadExe(path: string): Promise<void> {
    busy = true;
    try {
      rows = [rowFromExe(await api.gameFolderForExe(path))];
      errors = {};
      problem = "";
      empty = false;
    } catch (error) {
      problem = api.errorMessage(error);
    } finally {
      busy = false;
    }
  }

  async function loadFolder(path: string): Promise<void> {
    busy = true;
    try {
      rows = rowsFromScan(await api.scanFolder(path));
      errors = {};
      problem = "";
      empty = rows.length === 0;
    } catch (error) {
      problem = api.errorMessage(error);
    } finally {
      busy = false;
    }
  }

  async function chooseExe(): Promise<void> {
    const path = await api.pickFile([{ name: "Programs", extensions: ["exe"] }]);
    if (path !== null) await loadExe(path);
  }

  async function scanFolder(): Promise<void> {
    const path = await api.pickFolder();
    if (path !== null) await loadFolder(path);
  }

  /** The row's program picker: a listed program, or Other… for a file picked inside the folder. */
  async function chooseProgram(index: number, select: HTMLSelectElement): Promise<void> {
    const row = rows[index];
    if (select.value !== OTHER) {
      rows[index] = withExe(row, select.value);
      return;
    }
    select.value = row.exe;
    const chosen = await pickPath({
      directory: false,
      multiple: false,
      defaultPath: row.folder,
      filters: [{ name: "Programs", extensions: ["exe"] }],
    });
    if (typeof chosen === "string") rows[index] = withExe(rows[index], chosen);
  }

  /** Asks Steam for the row's game; the only place the dialog reaches the network, and only on this click. */
  async function lookUp(key: string): Promise<void> {
    const before = rows.find((row) => row.key === key);
    if (!before || before.steam.state === "busy") return;
    before.steam = { state: "busy" };
    try {
      const found = await api.steamLookup(before.name.trim(), before.folder);
      const row = rows.find((candidate) => candidate.key === key);
      if (!row) return;
      if (found === null) {
        row.steam = { state: "none" };
        return;
      }
      if (found.exe !== null) {
        row.exe = found.exe;
        if (!row.exes.includes(found.exe)) row.exes = [...row.exes, found.exe];
      }
      row.steam = { state: "found", title: found.title, exeFound: found.exe !== null };
    } catch {
      const row = rows.find((candidate) => candidate.key === key);
      if (row) row.steam = { state: "failed" };
    }
  }

  /** Adds the ticked rows; rows that were added leave, the rest stay with their reason. */
  async function add(): Promise<void> {
    if (busy || count === 0) return;
    const sent = rows.filter(isAddable);
    busy = true;
    problem = "";
    try {
      const results = await api.addLocalGames(addable(rows));
      const failed: Record<string, string> = {};
      const done = new Set<string>();
      sent.forEach((row, index) => {
        const error = results[index]?.error ?? null;
        if (error === null && results[index]?.game_id) done.add(row.key);
        else failed[row.key] = error ?? "This game could not be added.";
      });
      rows = rows.filter((row) => !done.has(row.key));
      errors = failed;
      if (rows.length === 0) onClose();
    } catch (error) {
      problem = api.errorMessage(error);
    } finally {
      busy = false;
    }
  }

  /** The status line beside a row's program picker. */
  function steamLine(row: Row): string {
    const steam = row.steam;
    if (steam.state === "found") {
      return steam.exeFound ? `Steam: ${steam.title}` : `Steam: ${steam.title} (its program is not in this folder)`;
    }
    if (steam.state === "none") return "Steam has no match for this name.";
    if (steam.state === "failed") return "Steam could not be reached.";
    return "";
  }
</script>

<Modal {open} label="Add existing game" {onClose}>
  <div class="form">
    <h2>Add existing game</h2>
    <p class="note">Pick a game's program, or a folder to find the games in it. Dropping either on the window works too.</p>

    <div class="start">
      <button type="button" class="secondary" disabled={busy} onclick={() => void chooseExe()}>Choose .exe…</button>
      <button type="button" class="secondary" disabled={busy} onclick={() => void scanFolder()}>Scan a folder…</button>
    </div>

    {#if problem}
      <p class="error" role="alert">{problem}</p>
    {/if}
    {#if empty}
      <p class="note" role="status">No games found in that folder.</p>
    {/if}

    {#if rows.length > 0}
      <ul class="rows">
        {#each rows as row, index (row.key)}
          <li class="row">
            <div class="line">
              <label class="tickbox">
                <input type="checkbox" aria-label="Add {row.name.trim() || 'this game'}" bind:checked={row.ticked} />
              </label>
              <input type="text" class="name" aria-label="Game name" spellcheck="false" bind:value={row.name} />
            </div>
            <p class="folder" title={row.folder}>{row.folder}</p>
            {#if row.known}
              <p class="muted">Already in My games.</p>
            {/if}
            <div class="line">
              <select
                aria-label="Program to start"
                value={row.exe}
                onchange={(event) => void chooseProgram(index, event.currentTarget)}
              >
                {#if row.exe === ""}
                  <option value="" disabled>No program found</option>
                {/if}
                {#each row.exes as exe (exe)}
                  <option value={exe}>{exeLabel(row.folder, exe)}</option>
                {/each}
                <option value={OTHER}>Other…</option>
              </select>
              <button
                type="button"
                class="secondary lookup"
                disabled={row.steam.state === "busy" || row.name.trim() === ""}
                aria-busy={row.steam.state === "busy"}
                onclick={() => void lookUp(row.key)}
              >
                {row.steam.state === "busy" ? "Looking up…" : "Look up"}
              </button>
            </div>
            <div class="result" aria-live="polite">
              {#if steamLine(row)}
                <span class="muted">{steamLine(row)}</span>
                {#if row.steam.state === "found" && !sameName(row.steam.title, row.name)}
                  {@const title = row.steam.title}
                  <button type="button" class="link" onclick={() => (row.name = title)}>Use name</button>
                {/if}
              {/if}
              {#if errors[row.key]}
                <span class="error" role="alert">{errors[row.key]}</span>
              {/if}
            </div>
          </li>
        {/each}
      </ul>
    {/if}

    <div class="buttons">
      <button type="button" class="secondary" onclick={onClose}>Cancel</button>
      <button type="button" class="primary" disabled={busy || count === 0} onclick={() => void add()}>
        {count === 1 ? "Add 1 game" : `Add ${count} games`}
      </button>
    </div>
  </div>
</Modal>

<style>
  .form {
    display: flex;
    flex-direction: column;
    gap: var(--sp-4);
  }

  h2 {
    margin: 0;
    font-family: var(--font-display);
    font-size: 22px;
    font-weight: 600;
    letter-spacing: 0.04em;
  }

  .note,
  .muted {
    margin: 0;
    color: var(--text-muted);
  }

  .muted {
    font-size: var(--fs-small);
  }

  .error {
    margin: 0;
    color: var(--st-failed-text);
    font-size: var(--fs-small);
    overflow-wrap: anywhere;
  }

  .start,
  .buttons {
    display: flex;
    gap: var(--sp-2);
  }

  .buttons {
    justify-content: flex-end;
    padding-top: var(--sp-3);
    border-top: 1px solid var(--rule-strong);
  }

  .start button,
  .buttons button {
    min-height: 32px;
  }

  .rows {
    display: flex;
    flex-direction: column;
    max-height: 50vh;
    margin: 0;
    padding: 0;
    overflow-y: auto;
    list-style: none;
  }

  .row {
    display: flex;
    flex-direction: column;
    gap: var(--sp-2);
    padding: var(--sp-3) 0;
    border-top: 1px solid var(--rule-strong);
  }

  .line {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
  }

  .tickbox {
    display: flex;
    flex: none;
    align-items: center;
    justify-content: center;
    width: 32px;
    min-height: 32px;
  }

  .name,
  select {
    flex: 1;
    min-width: 0;
    min-height: 32px;
    padding: var(--sp-1) var(--sp-3);
    border: 1px solid var(--text-faint);
    border-radius: var(--radius);
    background: var(--bg);
    color: var(--text);
    font-size: var(--fs-body);
  }

  .folder {
    margin: 0 0 0 40px;
    overflow: hidden;
    color: var(--text-muted);
    font-size: var(--fs-small);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .lookup {
    min-height: 32px;
  }

  .result {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--sp-3);
  }

  .link {
    min-height: 32px;
    padding: 0 var(--sp-1);
    color: var(--text);
    font-size: var(--fs-small);
    text-decoration: underline;
  }

  .primary {
    flex: none;
    padding: var(--sp-2) var(--sp-4);
    border: 1px solid var(--text);
    border-radius: var(--radius);
    background: var(--text);
    color: var(--bg);
    transition:
      color var(--dur-fast) linear,
      border-color var(--dur-fast) linear,
      background-color var(--dur-fast) linear;
  }

  .primary:hover:not(:disabled) {
    background: color-mix(in oklab, var(--text) 85%, var(--bg));
  }

  .primary:disabled {
    border-color: var(--rule-strong);
    background: none;
    color: var(--text-faint);
  }
</style>
