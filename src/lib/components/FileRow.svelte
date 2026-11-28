<!-- One file in the list: check box, status dot, name with its link, thin bar,
     status text and the actions that fit its state. Actions are always in the
     DOM (so Tab reaches them) but only drawn on hover or keyboard focus, on top
     of the bar. REPLACE LINK opens a small form under the row. -->
<script lang="ts">
  import * as api from "../api";
  import type { FileStatus, FileView } from "../api";
  import { linkCopyText, linkUrl } from "../checks";
  import { becameDone, prefersReducedMotion, staggerDelayMs } from "../motion";
  import { fileActions, fileStatusKey, fileStatusText } from "../status";
  import type { FileAction } from "../status";
  import type { RemoveRequest, Run } from "../ui";
  import FileName from "./FileName.svelte";
  import ProgressBar from "./ProgressBar.svelte";

  interface Props {
    file: FileView;
    /** Position in the list; sets the entry delay. */
    index: number;
    /** Current speed in bytes per second, or null when unknown. */
    speed: number | null;
    /** Opening time of the download window (`HH:MM`), or null when it is off. */
    opensAt: string | null;
    run: Run;
    onRemove: (request: RemoveRequest) => void;
    /** Whether select mode is on: the box shows and a row click ticks. */
    selecting: boolean;
    /** Whether the row's check box is on. */
    checked: boolean;
    /** The check box was clicked; `shift` extends the range from the anchor. */
    onCheck: (id: string, shift: boolean) => void;
    /** Whether this row's replace-link form is open (one row at a time, kept by the list). */
    replacing: boolean;
    onReplaceOpen: (id: string) => void;
    onReplaceClose: () => void;
    /** True for a piece drawn under its expanded group. */
    indented?: boolean;
  }

  let {
    file,
    index,
    speed,
    opensAt,
    run,
    onRemove,
    selecting,
    checked,
    onCheck,
    replacing,
    onReplaceOpen,
    onReplaceClose,
    indented = false,
  }: Props = $props();

  let row: HTMLLIElement;

  // The status this row last saw; null until the first render, so a row that
  // mounts already done (first render, snapshot load, game switch) never flashes.
  let flashing = $state(false);
  let previous: FileStatus | null = null;
  $effect(() => {
    const next = file.status;
    if (becameDone(previous, next) && !prefersReducedMotion()) flashing = true;
    previous = next;
  });

  /** Clears the flash class once its animation has played. */
  function endFlash(event: AnimationEvent): void {
    if (event.animationName === "flash") flashing = false;
  }

  const key = $derived(fileStatusKey(file.status));
  const percent = $derived(
    file.status === "Done"
      ? 100
      : file.bytes_total !== null && file.bytes_total > 0
        ? Math.min(100, (file.bytes_done / file.bytes_total) * 100)
        : 0,
  );
  /** The thin bar is one segment in the status colour; a done file fills it. */
  const segments = $derived(
    percent > 0 ? [{ key, fraction: percent / 100, minMark: false }] : [],
  );

  const LABELS: Record<FileAction, string> = {
    start: "START",
    pause: "PAUSE",
    retry: "RETRY",
    redownload: "REDOWNLOAD",
    remove: "REMOVE",
    copyLink: "COPY LINK",
    replaceLink: "REPLACE LINK",
    copyError: "COPY ERROR",
  };

  /** Does what the button says for this file. */
  function perform(action: FileAction): void {
    const target = { file: file.id };
    switch (action) {
      case "start":
        void run(() => api.start(target));
        break;
      case "pause":
        void run(() => api.pause(target));
        break;
      case "retry":
        void run(() => api.retry(target));
        break;
      case "redownload":
        void run(() => api.redownload(target));
        break;
      case "remove":
        onRemove({ target: { files: [file.id] }, name: file.filename });
        break;
      case "copyLink":
        void run(() => api.copyText(linkCopyText(file)));
        break;
      case "replaceLink":
        onReplaceOpen(file.id);
        break;
      case "copyError":
        // Only offered when `last_error` is set.
        void run(() => api.copyText(file.last_error ?? ""));
        break;
    }
  }

  /** A click on the row's own area ticks it in select mode; boxes, buttons and the replace form handle themselves. */
  function rowClick(event: MouseEvent): void {
    if (!selecting) return;
    if ((event.target as Element).closest("input, button, form")) return;
    onCheck(file.id, event.shiftKey);
  }

  // Set by Shift+Space so the click the browser then sends on key release is ignored.
  let skipClick = false;

  /** Plain click or Shift-click on the check box. */
  function click(event: MouseEvent & { currentTarget: HTMLInputElement }): void {
    if (skipClick) {
      skipClick = false;
      // The key release toggled the box again; put it back to the list's state.
      event.currentTarget.checked = checked;
      return;
    }
    onCheck(file.id, event.shiftKey);
  }

  /** Shift+Space extends the range like Shift-click; a bare Space is the native toggle. */
  function keydown(event: KeyboardEvent): void {
    if (event.key !== " " || !event.shiftKey) return;
    event.preventDefault();
    skipClick = true;
    onCheck(file.id, true);
  }

  /** The click for a Space press comes right after its key release; drop the flag once it has passed. */
  function keyup(event: KeyboardEvent): void {
    if (event.key === " " && skipClick) setTimeout(() => (skipClick = false), 0);
  }

  // The replace form: one field, the backend's message under it on error.
  let link = $state("");
  let error = $state("");
  let busy = $state(false);

  $effect(() => {
    if (replacing) {
      link = "";
      error = "";
    }
  });

  // A file that is no longer failed or paused cannot have its link replaced.
  $effect(() => {
    if (replacing && !fileActions(file).includes("replaceLink")) onReplaceClose();
  });

  function focusField(node: HTMLInputElement): void {
    node.focus();
  }

  /** Closes the form and hands focus back to the button that opened it. */
  function closeReplace(): void {
    onReplaceClose();
    row.querySelector<HTMLButtonElement>('button[data-action="replaceLink"]')?.focus();
  }

  async function submitReplace(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    const text = link.trim();
    if (text === "" || busy) return;
    busy = true;
    error = "";
    try {
      await api.replaceLink(file.id, text);
      if (replacing) closeReplace();
    } catch (failure) {
      error = api.errorMessage(failure);
    } finally {
      busy = false;
    }
  }

  function replaceKeydown(event: KeyboardEvent): void {
    if (event.key !== "Escape") return;
    event.stopPropagation();
    closeReplace();
  }
</script>

<!-- In select mode a click anywhere on the row ticks it (the box is the keyboard
     way in); clicks on the row's buttons and form keep their own meaning. -->
<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
<li
  data-menu="file"
  data-menu-id={file.id}
  class="row fade-up"
  class:failed={key === "failed"}
  class:waiting={key === "waiting"}
  class:flash={flashing}
  class:checked={selecting && checked}
  class:selecting
  class:indented
  style="--status: var(--st-{key}); --status-text: var(--st-{key}-text); --delay: {staggerDelayMs(index)}ms; --flash: var(--st-done)"
  onanimationend={endFlash}
  onclick={rowClick}
  bind:this={row}
>
  {#if selecting}
    <input
      type="checkbox"
      class="check"
      {checked}
      aria-label="Select {file.filename}"
      onclick={click}
      onkeydown={keydown}
      onkeyup={keyup}
    />
  {/if}
  <span class="dot" aria-hidden="true"></span>
  <div class="name">
    <span id="file-{file.id}"><FileName name={file.filename} /></span>
    <span class="link" title={linkUrl(file)}>{linkUrl(file)}</span>
  </div>
  <div class="bar">
    <ProgressBar {segments} accent="var(--status)" size="thin" {percent} label={file.filename} />
  </div>
  <span class="status num">{fileStatusText(file, speed, opensAt)}</span>
  <span class="actions">
    {#each fileActions(file) as action (action)}
      <button
        type="button"
        data-action={action}
        aria-describedby="file-{file.id}"
        aria-expanded={action === "replaceLink" ? replacing : undefined}
        onclick={() => perform(action)}
      >
        {LABELS[action]}
      </button>
    {/each}
  </span>
  {#if replacing}
    <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
    <form class="replace" onsubmit={submitReplace} onkeydown={replaceKeydown}>
      <label class="sr-only" for="replace-{file.id}">New link for {file.filename}</label>
      <input
        id="replace-{file.id}"
        type="text"
        use:focusField
        bind:value={link}
        disabled={busy}
        autocomplete="off"
        spellcheck="false"
        placeholder="https://fuckingfast.co/…"
        aria-invalid={error !== ""}
        aria-describedby={error !== "" ? "replace-error-{file.id}" : undefined}
      />
      <button type="submit" class="secondary" disabled={busy || link.trim() === ""}>REPLACE</button>
      <button type="button" class="secondary" onclick={closeReplace}>CANCEL</button>
      {#if error !== ""}
        <p class="error" id="replace-error-{file.id}" role="alert">{error}</p>
      {/if}
    </form>
  {/if}
</li>

<style>
  /* No column is kept for the actions: when shown they cover the bar's cell. */
  .row {
    position: relative;
    display: grid;
    grid-template-columns: 16px 8px minmax(0, 1fr) 264px minmax(0, 232px);
    align-items: center;
    column-gap: var(--sp-3);
    padding: var(--sp-2) var(--sp-5) var(--sp-2) calc(var(--sp-5) - 2px);
    border-top: 1px solid var(--rule);
    border-left: 2px solid var(--status);
    font-size: var(--fs-body);
  }

  /* A piece under an expanded group sits one step in from the group row's chevron. */
  .row.indented {
    padding-left: calc(var(--sp-5) * 2 - 2px);
  }

  /* Completion flash: an overlay in the done green that fades out once. */
  .row.flash::after {
    content: "";
    position: absolute;
    inset: 0;
    pointer-events: none;
    animation: flash var(--dur-slow) var(--ease-out);
  }

  /* Hover and keyboard focus add a faint game-colour outline; failed (red) and waiting (amber) rows never get a game-colour edge. */
  .row:not(.failed, .waiting):hover,
  .row:not(.failed, .waiting):focus-within {
    outline: 1px solid var(--game-faint);
    outline-offset: -1px;
  }

  .row:hover,
  .row:focus-within,
  .row.checked {
    background: var(--bg-selected);
  }

  .check {
    grid-row: 1;
    grid-column: 1;
    cursor: pointer;
    accent-color: var(--text);
  }

  .dot {
    grid-row: 1;
    grid-column: 2;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--status);
  }

  .name {
    grid-row: 1;
    grid-column: 3;
    min-width: 0;
  }

  /* The link under the name: muted, small, clipped, whole text in the title. */
  .link {
    display: block;
    overflow: hidden;
    color: var(--text-faint);
    font-size: var(--fs-small);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .bar {
    grid-row: 1;
    grid-column: 4;
  }

  /* The shown actions cover the bar and the status; a failed file can offer six. */
  .actions {
    grid-row: 1;
    grid-column: 4 / 6;
  }

  .status {
    grid-row: 1;
    grid-column: 5;
    overflow: hidden;
    color: var(--status-text);
    font-size: var(--fs-small);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .actions {
    position: relative;
    z-index: 1;
    display: flex;
    align-self: stretch;
    align-items: center;
    justify-content: flex-end;
    gap: var(--sp-3);
    background: var(--bg-selected);
    opacity: 0;
    transition: opacity var(--dur-fast) linear;
  }

  .row:hover .actions,
  .row:focus-within .actions {
    opacity: 1;
  }

  .actions button {
    color: var(--text-muted);
    font-family: var(--font-display);
    font-size: var(--fs-small);
    font-weight: 600;
    letter-spacing: 0.06em;
    white-space: nowrap;
  }

  .actions button:hover {
    color: var(--text);
  }

  /* Replace-link form: a field with REPLACE and CANCEL, the backend's message under it. */
  .replace {
    grid-row: 2;
    grid-column: 1 / -1;
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto auto;
    align-items: center;
    gap: var(--sp-2);
    padding: var(--sp-2) 0 var(--sp-1);
  }

  /* The field border reaches 3:1 on the background (WCAG 1.4.11), as in the paste dialog. */
  .replace input {
    width: 100%;
    padding: var(--sp-2);
    border: 1px solid var(--text-faint);
    border-radius: var(--radius);
    background: var(--bg);
    color: var(--text);
    font: inherit;
    font-size: var(--fs-body);
  }

  .replace input:focus {
    border-color: var(--game-edge);
  }

  .replace button {
    font-family: var(--font-display);
    font-size: var(--fs-small);
    font-weight: 600;
    letter-spacing: 0.06em;
  }

  .error {
    grid-column: 1 / -1;
    margin: 0;
    color: var(--st-failed-text);
    font-size: var(--fs-small);
  }

  /* Narrow panel: a short bar, and the shown actions cover the bar and the status. */
  @container files (max-width: 760px) {
    .row {
      grid-template-columns: 16px 8px minmax(0, 1fr) 96px minmax(0, 232px);
    }

    /* Six actions need more than the bar and status cells: wrap inside them
       (the row grows, since the hidden actions keep their space) rather than
       spill left over the name. */
    .actions {
      flex-wrap: wrap;
      row-gap: var(--sp-1);
    }
  }
</style>
