<!-- The checklist of a game's files: tick what the game should hold, then Apply.
     Opening it shows what the game knows at once; a game from a FitGirl page
     also re-reads the post (only now, because the user asked) to show files
     that were never recorded. Removing files asks for confirmation first. -->
<script lang="ts">
  import { untrack } from "svelte";
  import * as api from "../api";
  import type { BatchGroup, BatchRow, GameView, PostCard } from "../api";
  import type { ReviewGame } from "../choose";
  import {
    applyLabel,
    editApplyLabel,
    buildEditList,
    canApply,
    changedFiles,
    confirmText,
    editPlan,
    mergeReread,
    removedBytes,
    startingUnchecked,
  } from "../editFiles";
  import type { EditList } from "../editFiles";
  import type { Run } from "../ui";
  import ChooseFiles from "./ChooseFiles.svelte";
  import EditFilesConfirm from "./EditFilesConfirm.svelte";

  interface Props {
    /** The game to edit; `null` keeps the checklist closed. */
    game: GameView | null;
    onClose: () => void;
    run: Run;
  }

  let { game, onClose, run }: Props = $props();

  const READING = "Reading the post…";
  const READ_FAILED = "Could not read the post; showing the files this game knows.";
  const NOT_RECORDED = "Files left out before this version were not recorded.";
  /** The checklist has no post cards; an empty map keeps the review plain. */
  const NO_CARDS: ReadonlyMap<string, PostCard> = new Map();

  /** Link ids the user unticked; every other link is ticked. */
  let unchecked = $state<Set<string>>(new Set());
  /** What the re-read of the post found; merged over the game's own files. */
  let reread = $state.raw<{ groups: BatchGroup[]; rows: BatchRow[] } | null>(null);
  let notes = $state<string[]>([]);
  let error = $state("");
  let confirming = $state(false);
  let busy = $state(false);

  /** Bumped when the checklist opens, closes or opens another game; an older answer is dropped. */
  let session = 0;

  const gameId = $derived(game?.id ?? null);
  const base = $derived<EditList | null>(game === null ? null : buildEditList(game));
  const list = $derived<EditList | null>(
    base === null ? null : reread === null ? base : mergeReread(base, reread.groups, reread.rows),
  );
  const plan = $derived(list === null ? null : editPlan(list, unchecked));
  const verdict = $derived(list === null ? null : canApply(list, unchecked));
  const reviewGames = $derived<ReviewGame[]>(
    list === null || game === null
      ? []
      : [
          {
            name: game.name,
            folder: "",
            files: list.files,
            group: { release: null, origin_url: null, links: [], files: [], suggested_name: null },
          },
        ],
  );
  const shownNotes = $derived(verdict !== null && !verdict.ok && verdict.reason ? [...notes, verdict.reason] : notes);
  const confirmation = $derived.by(() => {
    if (!confirming || list === null) return null;
    const { removed } = changedFiles(list, unchecked);
    return confirmText(removed, removedBytes(list, unchecked));
  });

  // Opening, closing or switching game starts a fresh session. A live update of
  // the same game changes `game` but not `gameId`, so it leaves the ticks alone.
  $effect(() => {
    const id = gameId;
    untrack(() => begin(id));
  });

  function begin(id: string | null): void {
    const token = ++session;
    reread = null;
    error = "";
    confirming = false;
    busy = false;
    if (id === null || game === null) {
      unchecked = new Set();
      notes = [];
      return;
    }
    unchecked = startingUnchecked(buildEditList(game));
    const origin = game.origin;
    if (origin?.kind === "page") {
      notes = [READING];
      void readPost(origin.url, token);
    } else {
      notes = game.left_out.length === 0 ? [NOT_RECORDED] : [];
    }
  }

  /** Re-reads the post the game came from; new files arrive unticked. */
  async function readPost(url: string, token: number): Promise<void> {
    try {
      await api.parseLinks(url, []);
      const reply = await api.fetchPage(url);
      if (token !== session) return;
      if (reply.page.error !== undefined) throw new Error(reply.page.error);
      const parsed = await api.parseLinks(url, [{ ...reply.page, url }]);
      if (token !== session || base === null) return;
      const merged = mergeReread(base, parsed.groups, parsed.rows);
      const next = new Set(unchecked);
      for (const id of merged.links.keys()) {
        if (!base.links.has(id)) next.add(id);
      }
      unchecked = next;
      reread = { groups: parsed.groups, rows: parsed.rows };
      notes = [];
    } catch (failure) {
      if (token !== session) return;
      console.error(failure);
      notes = [READ_FAILED];
    }
  }

  function close(): void {
    if (busy) return;
    onClose();
  }

  /** Apply: removals ask first; an add-only change goes through at once. */
  function apply(): void {
    if (verdict === null || plan === null || !verdict.ok || busy) return;
    if (plan.remove.length > 0) confirming = true;
    else void submit();
  }

  /** Sends the edit. Success closes; a refusal shows in the checklist, which stays open. */
  async function submit(): Promise<void> {
    if (game === null || plan === null || busy) return;
    const token = session;
    const { add, remove, leftOut } = plan;
    let failure: unknown = null;
    busy = true;
    error = "";
    try {
      await run(async () => {
        try {
          await api.editFiles(game.id, add, remove, leftOut);
        } catch (caught) {
          failure = caught;
        }
      });
    } finally {
      if (token === session) busy = false;
    }
    if (token !== session) return;
    confirming = false;
    if (failure === null) onClose();
    else error = api.errorMessage(failure);
  }
</script>

<ChooseFiles
  open={game !== null}
  games={reviewGames}
  cards={NO_CARDS}
  several={false}
  {unchecked}
  {busy}
  singleName={game?.name ?? ""}
  singleFolder=""
  applyLabel={busy ? "Applying…" : list === null || plan === null ? "Apply" : editApplyLabel(list, unchecked)}
  applyDisabled={verdict === null || !verdict.ok || busy}
  notes={shownNotes}
  {error}
  onChange={(next) => (unchecked = next)}
  onBack={close}
  onAdd={apply}
/>

<EditFilesConfirm
  text={confirmation}
  {busy}
  onCancel={() => (confirming = false)}
  onConfirm={() => void submit()}
/>
