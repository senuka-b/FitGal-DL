<!-- Install panel of the focus panel: check the repack's files, launch setup,
     then the installed game's folder, executable, play button and cover. The
     buttons come from `installActions`; this file only draws them and runs
     their commands. Amber marks only "ready to install" (waiting for you),
     muted red only failures. -->
<script lang="ts">
  import { tick } from "svelte";
  import * as api from "../api";
  import type { GameView } from "../api";
  import { gameAccent } from "../color";
  import { formatLastPlayed, formatPlayTime, installActions } from "../library";
  import type { ActionId } from "../library";
  import { libraryStore, loadCover } from "../library.svelte";
  import type { Run } from "../ui";
  import LaunchSettings from "./LaunchSettings.svelte";
  import ProgressBar from "./ProgressBar.svelte";

  interface Props {
    game: GameView;
    run: Run;
  }

  let { game, run }: Props = $props();

  const view = $derived(libraryStore.views[game.id]);
  const extractionDone = $derived(game.extraction.state === "done");
  const actions = $derived(installActions(view, extractionDone));
  const install = $derived(view?.install ?? { state: "not_checked" as const });
  const accent = $derived(gameAccent(game));

  const IMAGE_FILTER = [{ name: "Images", extensions: ["png", "jpg", "jpeg", "webp", "gif", "bmp"] }];
  const EXE_FILTER = [{ name: "Programs", extensions: ["exe"] }];

  const LABEL: Record<ActionId, string> = {
    check: "CHECK FILES",
    cancel_check: "CANCEL",
    check_again: "CHECK AGAIN",
    install_anyway: "INSTALL ANYWAY",
    launch_setup: "LAUNCH SETUP",
    i_installed: "I installed it myself",
    i_finished: "I finished installing",
    play: "PLAY",
    choose_folder: "CHOOSE INSTALL FOLDER",
    change_exe: "CHOOSE EXECUTABLE",
    set_cover: "COVER",
    clear_cover: "REMOVE COVER",
  };

  /** Actions drawn as quiet links instead of buttons. */
  const LINKS: ReadonlySet<ActionId> = new Set(["i_installed", "i_finished"]);

  let picking = $state(false);
  let menuOpen = $state(false);
  let menuToggle: HTMLButtonElement | undefined = $state();
  let menuList: HTMLUListElement | undefined = $state();

  /** The last part of a path, for either separator. */
  function baseName(path: string): string {
    return path.split(/[\\/]/).filter(Boolean).pop() ?? path;
  }

  /** A path relative to the install folder when it sits inside it, else as given. */
  function shownPath(path: string, folder: string | null): string {
    if (!folder) return path;
    const root = folder.replace(/[\\/]+$/, "");
    return path.startsWith(root) && /[\\/]/.test(path.charAt(root.length))
      ? path.slice(root.length + 1)
      : path;
  }

  /** Opens a system picker, then runs the command with the pick; a cancel does nothing. */
  async function pickThen(
    pick: () => Promise<string | null>,
    command: (path: string) => Promise<unknown>,
  ): Promise<void> {
    if (picking) return;
    picking = true;
    try {
      const picked: { path: string | null } = { path: null };
      const ok = await run(async () => {
        picked.path = await pick();
      });
      const path = picked.path;
      if (ok && path !== null) await run(() => command(path));
    } finally {
      picking = false;
    }
  }

  async function chooseCover(): Promise<void> {
    await pickThen(
      () => api.pickFile(IMAGE_FILTER),
      async (path) => {
        await api.librarySetCover(game.id, path);
        // The cover can be replaced while `has_cover` stays true, so fetch again.
        await loadCover(game.id);
      },
    );
  }

  function browseExecutable(): Promise<void> {
    menuOpen = false;
    return pickThen(
      () => api.pickFile(EXE_FILTER),
      (path) => api.librarySetExecutable(game.id, path),
    );
  }

  function chooseCandidate(path: string): void {
    menuOpen = false;
    void menuToggle?.focus();
    void run(() => api.librarySetExecutable(game.id, path));
  }

  async function toggleMenu(): Promise<void> {
    menuOpen = !menuOpen;
    if (menuOpen) {
      await tick();
      menuList?.querySelector<HTMLElement>("button")?.focus();
    }
  }

  function closeMenu(): void {
    menuOpen = false;
    menuToggle?.focus();
  }

  /** Arrow keys move through the menu; Escape closes it (and nothing else sees the key). */
  function menuKeydown(event: KeyboardEvent): void {
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      closeMenu();
      return;
    }
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    const items = [...(menuList?.querySelectorAll<HTMLElement>("button") ?? [])];
    const at = items.indexOf(document.activeElement as HTMLElement);
    const next = event.key === "ArrowDown" ? at + 1 : at - 1;
    items[(next + items.length) % items.length]?.focus();
    event.preventDefault();
  }

  /** Closes the menu when focus leaves it. */
  function menuFocusOut(event: FocusEvent): void {
    const to = event.relatedTarget as Node | null;
    if (!to || !(event.currentTarget as HTMLElement).contains(to)) menuOpen = false;
  }

  /** Runs one action's command. */
  function perform(action: ActionId): void {
    const id = game.id;
    switch (action) {
      case "check":
      case "check_again":
        void run(() => api.libraryVerify(id));
        break;
      case "cancel_check":
        void run(() => api.libraryCancelVerify(id));
        break;
      case "install_anyway":
        void run(() => api.libraryInstallAnyway(id));
        break;
      case "launch_setup":
        void run(() => api.libraryLaunchSetup(id));
        break;
      case "i_installed":
      case "i_finished":
        void run(() => api.libraryMarkInstalled(id));
        break;
      case "play":
        void run(() => api.libraryPlay(id));
        break;
      case "choose_folder":
        void pickThen(api.pickFolder, (path) => api.librarySetInstallFolder(id, path));
        break;
      case "change_exe":
        void toggleMenu();
        break;
      case "set_cover":
        void chooseCover();
        break;
      case "clear_cover":
        void run(() => api.libraryClearCover(id));
        break;
    }
  }

  /** The note under the buttons of the ready state. */
  const readyNote = $derived.by(() => {
    if (install.state !== "ready") return "";
    if (!install.checked) return "No checksum list found, files not checked";
    return "Checksums passed";
  });

  const playedLine = $derived.by(() => {
    if (!view || view.play_seconds <= 0) return "Not played yet";
    const played = `Played ${formatPlayTime(view.play_seconds)}`;
    return view.last_played === null
      ? played
      : `${played} · last played ${formatLastPlayed(view.last_played, Math.floor(Date.now() / 1000))}`;
  });

  const playReason = $derived.by(() => {
    if (view?.playing) return "Already running";
    if (!view?.executable) return "Choose an executable first";
    return "";
  });

  /** Colour of the left rule: amber only when ready, red on failure, quiet otherwise. */
  const ruleColour = $derived(
    install.state === "ready"
      ? "var(--st-waiting)"
      : install.state === "verify_failed" || install.state === "setup_failed"
        ? "var(--st-failed)"
        : "var(--rule-strong)",
  );
  const failure = $derived(
    install.state === "verify_failed" || install.state === "setup_failed" ? install.message : null,
  );
</script>

{#if actions.stage !== "hidden"}
  <section class="install" style="--rule-colour: {ruleColour}" aria-label="Install">
    {#if actions.stage === "installed"}
      <div class="row">
        <span class="label">Folder</span>
        <span class="value" title={view?.install_folder ?? ""}>
          {view?.install_folder ?? "Not set"}
        </span>
        {#if view?.install_folder}
          <button type="button" class="ghost" disabled={picking} onclick={() => perform("choose_folder")}>
            CHANGE
          </button>
        {:else}
          <button type="button" class="solid" disabled={picking} onclick={() => perform("choose_folder")}>
            {LABEL.choose_folder}
          </button>
        {/if}
      </div>

      {#if view?.install_folder}
        <div class="row">
          <span class="label">Executable</span>
          <span class="value" title={view.executable ?? ""}>
            {view.executable ? baseName(view.executable) : "Not found"}
          </span>
          <!-- svelte-ignore a11y_no_static_element_interactions -->
          <div class="menu-wrap" onkeydown={menuKeydown} onfocusout={menuFocusOut}>
            <button
              type="button"
              class={actions.primary === "change_exe" ? "solid" : "ghost"}
              aria-haspopup="true"
              aria-expanded={menuOpen}
              bind:this={menuToggle}
              onclick={() => perform("change_exe")}
            >
              {view.executable ? "CHANGE" : LABEL.change_exe}
            </button>
            {#if menuOpen}
              <ul class="menu" aria-label="Executables" bind:this={menuList}>
                {#each view.candidates as path (path)}
                  <li>
                    <button type="button" title={path} onclick={() => chooseCandidate(path)}>
                      {shownPath(path, view.install_folder)}
                    </button>
                  </li>
                {/each}
                <li>
                  <button type="button" class="browse" onclick={() => void browseExecutable()}>
                    Browse...
                  </button>
                </li>
              </ul>
            {/if}
          </div>
        </div>
      {/if}

      <div class="buttons">
        <button
          type="button"
          class={actions.primary === "play" ? "solid" : "ghost"}
          disabled={playReason !== ""}
          aria-describedby={playReason ? `play-reason-${game.id}` : undefined}
          onclick={() => perform("play")}
        >
          {LABEL.play}
        </button>
        {#if playReason}
          <span class="hint" id="play-reason-{game.id}">{playReason}</span>
        {/if}
      </div>
      <p class="line num">{playedLine}</p>
      {#if view?.last_error}
        <p class="line failure" title={view.last_error}>{view.last_error}</p>
      {/if}

      <div class="buttons">
        <button type="button" class="ghost" disabled={picking} onclick={() => perform("set_cover")}>
          {LABEL.set_cover}
        </button>
        {#if view?.has_cover}
          <button type="button" class="ghost" onclick={() => perform("clear_cover")}>
            {LABEL.clear_cover}
          </button>
        {/if}
      </div>
    {:else}
      {#if actions.stage === "not_checked"}
        <p class="line">{view?.repack ? "Files not checked yet" : "No setup.exe found"}</p>
      {:else if actions.stage === "verifying" && install.state === "verifying"}
        <p class="line num">Checking files · {install.percent}%</p>
        <ProgressBar
          segments={[{ key: "done", fraction: install.percent / 100, minMark: false }]}
          {accent}
          size="thin"
          percent={install.percent}
          label="{game.name} file check"
        />
      {:else if failure !== null}
        <p class="line failure" title={failure}>{failure}</p>
      {:else if actions.stage === "ready"}
        <p class="line ready">Ready to install</p>
        <p class="hint">{readyNote}</p>
      {:else if actions.stage === "setting_up"}
        <p class="line">Setup is running. Finish the installer in its own window.</p>
      {/if}

      <div class="buttons">
        {#if actions.primary}
          <button
            type="button"
            class={LINKS.has(actions.primary) ? "link" : "solid"}
            onclick={() => perform(actions.primary as ActionId)}
          >
            {LABEL[actions.primary]}
          </button>
        {/if}
        {#each actions.secondary as action (action)}
          <button type="button" class={LINKS.has(action) ? "link" : "ghost"} onclick={() => perform(action)}>
            {LABEL[action]}
          </button>
        {/each}
      </div>
    {/if}

    {#if view}
      <LaunchSettings {view} {run} />
    {/if}
  </section>
{/if}

<style>
  /* Same left rule as the extraction line above it. */
  .install {
    display: flex;
    flex-direction: column;
    gap: var(--sp-2);
    padding-left: var(--sp-3);
    border-left: 2px solid var(--rule-colour);
  }

  .line,
  .hint {
    margin: 0;
  }

  .hint {
    color: var(--text-muted);
    font-size: var(--fs-small);
  }

  /* Amber: the one state that waits for the user. */
  .ready {
    color: var(--st-waiting-text);
  }

  .failure {
    display: -webkit-box;
    overflow: hidden;
    color: var(--st-failed-text);
    -webkit-line-clamp: 3;
    line-clamp: 3;
    -webkit-box-orient: vertical;
    overflow-wrap: anywhere;
  }

  .row {
    display: flex;
    align-items: center;
    gap: var(--sp-3);
    min-height: 32px;
  }

  .label {
    flex: none;
    width: 80px;
    color: var(--text-muted);
    font-size: var(--fs-small);
  }

  .value {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .buttons {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--sp-2);
  }

  button {
    min-height: 32px;
    padding: var(--sp-2) var(--sp-4);
    border: 1px solid var(--game-edge);
    border-radius: var(--radius);
    color: var(--text-muted);
    font-family: var(--font-display);
    font-weight: 600;
    letter-spacing: 0.06em;
    transition:
      color var(--dur-fast) linear,
      border-color var(--dur-fast) linear,
      background-color var(--dur-fast) linear;
  }

  button:hover:not(:disabled) {
    color: var(--text);
    border-color: var(--game);
  }

  button:disabled {
    border-color: var(--rule-strong);
    color: var(--text-faint);
    cursor: not-allowed;
  }

  /* The prominent action, filled in the game colour with dark text. */
  button.solid,
  button.solid:hover:not(:disabled) {
    border-color: var(--game);
    background: var(--game);
    color: var(--bg);
  }

  button.solid:hover:not(:disabled) {
    background: color-mix(in oklab, var(--game) 82%, var(--text));
  }

  button.solid:disabled {
    border-color: var(--rule-strong);
    background: none;
    color: var(--text-faint);
  }

  /* Link-style: no frame, underlined, still a 32px target. */
  button.link,
  button.link:hover:not(:disabled) {
    border-color: transparent;
    font-family: var(--font-body);
    font-weight: 400;
    letter-spacing: 0;
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .menu-wrap {
    position: relative;
    flex: none;
  }

  .menu {
    position: absolute;
    right: 0;
    z-index: 2;
    min-width: 220px;
    max-width: 420px;
    max-height: 240px;
    margin: var(--sp-1) 0 0;
    padding: var(--sp-1);
    overflow-y: auto;
    border: 1px solid var(--game-edge);
    border-radius: var(--radius);
    background: var(--bg-selected);
    list-style: none;
  }

  .menu button {
    display: block;
    width: 100%;
    overflow: hidden;
    border-color: transparent;
    font-family: var(--font-body);
    font-weight: 400;
    letter-spacing: 0;
    text-align: left;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .menu .browse {
    border-top-color: var(--rule-strong);
  }
</style>
