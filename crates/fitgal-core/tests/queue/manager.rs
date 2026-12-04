//! Tests for the queue manager. Each test uses its own temp folder.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use fitgal_core::download::RetryPolicy;
use fitgal_core::links::{ParsedLink, parse_link};
use fitgal_core::queue::state::GameStatus;
use fitgal_core::queue::{
    AddError, AddLinksError, AddedLinks, BulkAction, FailReason, File, FileId, FileStatus, Game,
    GameId, LinkEditError, Origin, QueueError, QueueEvent, Selection, Target,
};
use fitgal_core::store::{DEFAULT_CONCURRENT, SETTINGS_FILE, STATE_FILE, encode_state};
use fitgal_core::window::Schedule;
use tempfile::TempDir;
use tokio::time::timeout;

use crate::support::{
    Behavior, FakeClock, FakeFetcher, active_count, add_game, add_scheduled_game, daily_window,
    file_named, game_dir, id_of, link, ms, pump, quick_retry, settle, start_queue,
    start_queue_configured, start_queue_counting, start_queue_full, start_queue_windowed,
    start_queue_with_limit, status_of, wait_for_count, wait_for_event, wait_for_part, wait_until,
    wait_until_gone,
};

/// `<temp>/state`: where a test's queue keeps `state.json`.
fn state_dir(dir: &TempDir) -> std::path::PathBuf {
    dir.path().join("state")
}

/// A body that takes about `total / chunk * interval` to arrive.
fn slow(total: u64, chunk: u64, interval_ms: u64) -> Behavior {
    Behavior::Trickle {
        total,
        chunk,
        interval: ms(interval_ms),
    }
}

fn serve(total: u64) -> Behavior {
    Behavior::Serve { total }
}

/// 40 bytes arrive, then the host goes silent.
fn stall(total: u64) -> Behavior {
    Behavior::Stall { total, first: 40 }
}

// ---------- views ----------

#[tokio::test]
async fn a_file_view_carries_the_links_file_id() {
    let dir = TempDir::new().unwrap();
    let rig = start_queue(&state_dir(&dir), FakeFetcher::new()).await;
    add_game(&rig.queue, &game_dir(dir.path(), "g"), &["a.rar"]).await;

    let snapshot = rig.queue.snapshot().await.unwrap();
    assert_eq!(file_named(&snapshot, "a.rar").link_id, "idarar");
}

#[tokio::test]
async fn a_game_view_shows_its_origin_and_release() {
    let dir = TempDir::new().unwrap();
    let rig = start_queue(&state_dir(&dir), FakeFetcher::new()).await;
    let links = vec![
        link("setup-FIXED.exe"),
        link("The_Last_of_Us_-_Part_I_--_fitgirl-repacks.site_--_.part01.rar"),
    ];
    let origin = Origin::TextFile {
        name: "tlou.txt".to_string(),
    };

    rig.queue
        .add_game(
            "The Last of Us".to_string(),
            game_dir(dir.path(), "tlou"),
            links,
            origin.clone(),
            Vec::new(),
        )
        .await
        .unwrap();

    let snapshot = rig.queue.snapshot().await.unwrap();
    assert_eq!(snapshot.games[0].origin, Some(origin));
    assert_eq!(
        snapshot.games[0].release.as_deref(),
        Some("The Last of Us - Part I")
    );
}

#[tokio::test]
async fn add_game_stores_the_left_out_links_in_the_view() {
    let dir = TempDir::new().unwrap();
    let rig = start_queue(&state_dir(&dir), FakeFetcher::new()).await;

    rig.queue
        .add_game(
            "Game".to_string(),
            game_dir(dir.path(), "g"),
            vec![link("a.rar"), link("b.rar")],
            Origin::Pasted,
            vec![link("c.rar")],
        )
        .await
        .unwrap();

    let snapshot = rig.queue.snapshot().await.unwrap();
    let game = &snapshot.games[0];
    assert_eq!(game.files.len(), 2);
    assert_eq!(game.left_out.len(), 1);
    assert_eq!(game.left_out[0].link_id, "idcrar");
    assert_eq!(game.left_out[0].filename, "c.rar");
    assert_eq!(game.left_out_groups.len(), 1);
    assert_eq!(
        game.left_out_groups[0].links,
        vec![game.left_out[0].link.clone()]
    );
}

#[tokio::test]
async fn a_left_out_link_is_not_a_duplicate_for_another_game() {
    let dir = TempDir::new().unwrap();
    let rig = start_queue(&state_dir(&dir), FakeFetcher::new()).await;
    rig.queue
        .add_game(
            "One".to_string(),
            game_dir(dir.path(), "one"),
            vec![link("a.rar")],
            Origin::Pasted,
            vec![link("x.rar")],
        )
        .await
        .unwrap();

    let second = rig
        .queue
        .add_game(
            "Two".to_string(),
            game_dir(dir.path(), "two"),
            vec![link("x.rar")],
            Origin::Pasted,
            Vec::new(),
        )
        .await;

    assert!(second.is_ok());
}

#[tokio::test]
async fn a_removed_file_is_not_added_to_left_out() {
    let dir = TempDir::new().unwrap();
    let rig = start_queue(&state_dir(&dir), FakeFetcher::new()).await;
    add_game(&rig.queue, &game_dir(dir.path(), "g"), &["a.rar", "b.rar"]).await;
    let snapshot = rig.queue.snapshot().await.unwrap();

    rig.queue
        .remove(Target::File(id_of(&snapshot, "b.rar")), false)
        .await
        .unwrap();

    let snapshot = rig.queue.snapshot().await.unwrap();
    assert_eq!(snapshot.games[0].files.len(), 1);
    assert!(snapshot.games[0].left_out.is_empty());
}

const TAGGED: &str = "The_Last_of_Us_-_Part_I_--_fitgirl-repacks.site_--_.part01.rar";

#[tokio::test]
async fn removing_the_only_tagged_file_updates_the_release() {
    let dir = TempDir::new().unwrap();
    let rig = start_queue(&state_dir(&dir), FakeFetcher::new()).await;
    let mut events = rig.queue.subscribe();
    rig.queue
        .add_game(
            "The Last of Us".to_string(),
            game_dir(dir.path(), "tlou"),
            vec![link("setup-FIXED.exe"), link(TAGGED)],
            Origin::Pasted,
            Vec::new(),
        )
        .await
        .unwrap();
    let snapshot = rig.queue.snapshot().await.unwrap();
    assert!(snapshot.games[0].release.is_some());

    rig.queue
        .remove(Target::File(id_of(&snapshot, TAGGED)), false)
        .await
        .unwrap();

    let changed = wait_for_event(&mut events, "the game changed", |event| {
        matches!(event, QueueEvent::GameChanged(_))
    })
    .await;
    let QueueEvent::GameChanged(view) = changed else {
        unreachable!("the filter keeps only GameChanged");
    };
    assert_eq!(view.release, None);
    assert_eq!(view.files.len(), 1);
}

#[tokio::test]
async fn removing_the_last_file_of_a_removed_game_sends_no_game_changed() {
    let dir = TempDir::new().unwrap();
    let rig = start_queue(&state_dir(&dir), FakeFetcher::new()).await;
    let mut events = rig.queue.subscribe();
    add_game(&rig.queue, &game_dir(dir.path(), "g"), &[TAGGED]).await;
    let snapshot = rig.queue.snapshot().await.unwrap();

    rig.queue
        .remove(Target::Game(snapshot.games[0].id), false)
        .await
        .unwrap();

    // `GameRemoved` is the last event of the removal; anything before it is seen.
    let mut seen: Vec<QueueEvent> = Vec::new();
    loop {
        let event = wait_for_event(&mut events, "the game removed", |_| true).await;
        let done = matches!(event, QueueEvent::GameRemoved(_));
        seen.push(event);
        if done {
            break;
        }
    }
    assert!(
        !seen
            .iter()
            .any(|event| matches!(event, QueueEvent::GameChanged(_))),
        "{seen:?}"
    );
}

// ---------- slots ----------

#[tokio::test]
async fn five_files_with_two_slots_never_run_more_than_two_and_all_finish() {
    let dir = TempDir::new().unwrap();
    let names = ["f1.rar", "f2.rar", "f3.rar", "f4.rar", "f5.rar"];
    let mut fetcher = FakeFetcher::new();
    for name in names {
        fetcher = fetcher.script(name, vec![slow(40, 10, 20)]);
    }
    let rig = start_queue_with_limit(&state_dir(&dir), fetcher, 2).await;
    add_game(&rig.queue, &game_dir(dir.path(), "g"), &names).await;
    rig.queue.start(Target::All).await.unwrap();

    let mut most_active: usize = 0;
    let done = wait_until(&rig.queue, "all five done", |snapshot| {
        most_active = most_active.max(active_count(snapshot));
        names
            .iter()
            .all(|name| status_of(snapshot, name) == FileStatus::Done)
    })
    .await;

    assert!(
        (1..=2).contains(&most_active),
        "{most_active} active at once"
    );
    assert_eq!(done.max_concurrent, 2);
}

#[tokio::test]
async fn lowering_max_concurrent_requeues_the_extra_files_and_they_resume_later() {
    let dir = TempDir::new().unwrap();
    let folder = game_dir(dir.path(), "g");
    let fetcher = FakeFetcher::new()
        .script("a.rar", vec![slow(1200, 10, 10)])
        .script("b.rar", vec![slow(1200, 10, 10), slow(1200, 10, 10)])
        .script("c.rar", vec![slow(1200, 10, 10), slow(1200, 10, 10)]);
    let probe = fetcher.clone();
    let rig = start_queue(&state_dir(&dir), fetcher).await;
    add_game(&rig.queue, &folder, &["a.rar", "b.rar", "c.rar"]).await;
    rig.queue.start(Target::All).await.unwrap();
    for name in ["a.rar", "b.rar", "c.rar"] {
        wait_for_part(&folder.join(format!("{name}.part")), 1).await;
    }

    rig.queue.set_max_concurrent(1).await.unwrap();

    let stopped = timeout(
        Duration::from_secs(1),
        wait_until(&rig.queue, "b and c requeued", |snapshot| {
            status_of(snapshot, "b.rar") == FileStatus::Queued
                && status_of(snapshot, "c.rar") == FileStatus::Queued
        }),
    )
    .await
    .expect("the extra files stop within a second");
    assert!(
        status_of(&stopped, "a.rar").is_active(),
        "the earliest file keeps running"
    );
    assert!(folder.join("b.rar.part").exists() && folder.join("c.rar.part").exists());

    // The earliest file finishes first; the others then resume from their .part files.
    wait_until(&rig.queue, "a done", |snapshot| {
        let a = status_of(snapshot, "a.rar");
        assert!(
            a.is_active() || a == FileStatus::Done,
            "a was disturbed: {a:?}"
        );
        a == FileStatus::Done
    })
    .await;
    wait_until(&rig.queue, "all done", |snapshot| {
        ["b.rar", "c.rar"]
            .iter()
            .all(|name| status_of(snapshot, name) == FileStatus::Done)
    })
    .await;
    for name in ["b.rar", "c.rar"] {
        assert_eq!(probe.requests_for(name), 2, "{name} resumed once");
        assert!(
            probe.last_start(name) > 0,
            "{name} resumed from its .part length"
        );
        assert_eq!(std::fs::metadata(folder.join(name)).unwrap().len(), 1200);
    }
}

#[tokio::test]
async fn a_slot_is_taken_before_resolving() {
    let dir = TempDir::new().unwrap();
    let fetcher = FakeFetcher::new().script("a.rar", vec![slow(1000, 10, 10)]);
    let mut rig = start_queue_with_limit(&state_dir(&dir), fetcher, 1).await;
    add_game(&rig.queue, &game_dir(dir.path(), "g"), &["a.rar", "b.rar"]).await;
    rig.queue.start(Target::All).await.unwrap();

    wait_for_part(&game_dir(dir.path(), "g").join("a.rar.part"), 1).await;
    settle().await;
    assert_eq!(
        rig.resolved_so_far(),
        vec!["a.rar"],
        "b is not even resolved yet"
    );

    wait_until(&rig.queue, "both done", |snapshot| {
        status_of(snapshot, "b.rar") == FileStatus::Done
    })
    .await;
    assert_eq!(rig.resolved_so_far(), vec!["b.rar"]);
}

// ---------- the resolver waiting for a click (C2) ----------

#[tokio::test]
async fn while_the_resolver_waits_no_new_file_starts_but_a_running_download_goes_on() {
    let dir = TempDir::new().unwrap();
    let folder = game_dir(dir.path(), "g");
    let fetcher = FakeFetcher::new().script("a.rar", vec![slow(100, 10, 50)]);
    let mut rig = start_queue(&state_dir(&dir), fetcher).await;
    let mut events = rig.queue.subscribe();
    add_game(&rig.queue, &folder, &["a.rar", "wait.rar", "c.rar"]).await;
    let ids = rig.queue.snapshot().await.unwrap();
    let (a, wait, c) = (
        id_of(&ids, "a.rar"),
        id_of(&ids, "wait.rar"),
        id_of(&ids, "c.rar"),
    );

    // `a` is downloading when the click is asked for, and a slot is still free.
    rig.queue.start(Target::File(a)).await.unwrap();
    wait_for_part(&folder.join("a.rar.part"), 1).await;
    rig.queue.start(Target::File(wait)).await.unwrap();
    let waiting = wait_for_event(&mut events, "a click request", |event| {
        matches!(event, QueueEvent::ResolverWaiting(Some(_)))
    })
    .await;
    assert!(matches!(waiting, QueueEvent::ResolverWaiting(Some(id)) if id == wait));
    let snapshot = rig.queue.snapshot().await.unwrap();
    assert_eq!(status_of(&snapshot, "wait.rar"), FileStatus::WaitingForUser);
    assert_eq!(snapshot.resolver_waiting, Some(wait));

    // `c` is started now, but no new file may begin while the click is awaited.
    rig.queue.start(Target::File(c)).await.unwrap();
    let before: u64 = file_named(&snapshot, "a.rar").bytes_done;
    wait_until(&rig.queue, "a done", |snapshot| {
        status_of(snapshot, "a.rar") == FileStatus::Done
    })
    .await;
    settle().await;
    let later = rig.queue.snapshot().await.unwrap();
    assert!(
        file_named(&later, "a.rar").bytes_done > before,
        "a kept going"
    );
    assert_eq!(status_of(&later, "c.rar"), FileStatus::Queued);
    assert!(!rig.resolved_so_far().contains(&"c.rar".to_string()));

    // The click never comes; pausing the file lets the queue go on.
    rig.queue.pause(Target::File(wait)).await.unwrap();
    wait_until(&rig.queue, "c done", |snapshot| {
        status_of(snapshot, "c.rar") == FileStatus::Done
    })
    .await;
}

#[tokio::test]
async fn pausing_the_waiting_file_releases_the_resolver_and_the_next_files_resolve() {
    let dir = TempDir::new().unwrap();
    let rig = start_queue(&state_dir(&dir), FakeFetcher::new()).await;
    let mut events = rig.queue.subscribe();
    let folder = game_dir(dir.path(), "g");
    add_game(&rig.queue, &folder, &["wait.rar", "next1.rar", "next2.rar"]).await;
    rig.queue.start(Target::All).await.unwrap();
    wait_for_event(&mut events, "a click request", |event| {
        matches!(event, QueueEvent::ResolverWaiting(Some(_)))
    })
    .await;
    let snapshot = rig.queue.snapshot().await.unwrap();

    rig.queue
        .pause(Target::File(id_of(&snapshot, "wait.rar")))
        .await
        .unwrap();

    // Files queued behind the click in the worker resolve once it is released.
    let done = wait_until(&rig.queue, "the others done", |snapshot| {
        status_of(snapshot, "next1.rar") == FileStatus::Done
            && status_of(snapshot, "next2.rar") == FileStatus::Done
    })
    .await;
    assert_eq!(status_of(&done, "wait.rar"), FileStatus::Paused);
    wait_for_event(&mut events, "the click request to clear", |event| {
        matches!(event, QueueEvent::ResolverWaiting(None))
    })
    .await;
}

#[tokio::test]
async fn removing_the_waiting_file_releases_the_resolver_and_the_next_files_resolve() {
    let dir = TempDir::new().unwrap();
    let rig = start_queue(&state_dir(&dir), FakeFetcher::new()).await;
    let mut events = rig.queue.subscribe();
    let folder = game_dir(dir.path(), "g");
    add_game(&rig.queue, &folder, &["wait.rar", "next1.rar", "next2.rar"]).await;
    rig.queue.start(Target::All).await.unwrap();
    wait_for_event(&mut events, "a click request", |event| {
        matches!(event, QueueEvent::ResolverWaiting(Some(_)))
    })
    .await;
    let snapshot = rig.queue.snapshot().await.unwrap();

    rig.queue
        .remove(Target::File(id_of(&snapshot, "wait.rar")), false)
        .await
        .unwrap();

    let done = wait_until(&rig.queue, "wait gone and the others done", |snapshot| {
        snapshot.games[0].files.len() == 2
            && status_of(snapshot, "next1.rar") == FileStatus::Done
            && status_of(snapshot, "next2.rar") == FileStatus::Done
    })
    .await;
    assert_eq!(done.resolver_waiting, None);
}

// ---------- pause, resume ----------

#[tokio::test]
async fn pause_during_a_download_keeps_the_part_and_start_resumes_from_its_length() {
    let dir = TempDir::new().unwrap();
    let folder = game_dir(dir.path(), "g");
    let fetcher = FakeFetcher::new().script("p.rar", vec![slow(600, 10, 10), serve(600)]);
    let probe = fetcher.clone();
    let rig = start_queue(&state_dir(&dir), fetcher).await;
    add_game(&rig.queue, &folder, &["p.rar"]).await;
    rig.queue.start(Target::All).await.unwrap();
    wait_for_part(&folder.join("p.rar.part"), 50).await;
    let running = rig.queue.snapshot().await.unwrap();
    let id = id_of(&running, "p.rar");

    let asked = Instant::now();
    rig.queue.pause(Target::File(id)).await.unwrap();
    let paused = wait_until(&rig.queue, "paused", |snapshot| {
        status_of(snapshot, "p.rar") == FileStatus::Paused
    })
    .await;

    assert!(
        asked.elapsed() < Duration::from_secs(1),
        "pause took {:?}",
        asked.elapsed()
    );
    let part_length: u64 = std::fs::metadata(folder.join("p.rar.part")).unwrap().len();
    assert!((50..300).contains(&part_length));
    assert_eq!(file_named(&paused, "p.rar").bytes_done, part_length);

    rig.queue.start(Target::File(id)).await.unwrap();
    wait_until(&rig.queue, "done", |snapshot| {
        status_of(snapshot, "p.rar") == FileStatus::Done
    })
    .await;
    assert_eq!(probe.last_start("p.rar"), part_length);
    assert_eq!(std::fs::metadata(folder.join("p.rar")).unwrap().len(), 600);
}

// ---------- failures, retry, redownload, remove ----------

#[tokio::test]
async fn a_removed_file_fails_and_the_rest_of_the_game_still_finishes() {
    let dir = TempDir::new().unwrap();
    let fetcher = FakeFetcher::new().script("gone.rar", vec![Behavior::Status(404)]);
    let rig = start_queue(&state_dir(&dir), fetcher).await;
    add_game(
        &rig.queue,
        &game_dir(dir.path(), "g"),
        &["gone.rar", "b.rar", "c.rar"],
    )
    .await;
    rig.queue.start(Target::All).await.unwrap();

    let done = wait_until(&rig.queue, "the rest done", |snapshot| {
        status_of(snapshot, "b.rar") == FileStatus::Done
            && status_of(snapshot, "c.rar") == FileStatus::Done
    })
    .await;

    assert_eq!(
        status_of(&done, "gone.rar"),
        FileStatus::Failed(FailReason::FileRemoved)
    );
    assert!(file_named(&done, "gone.rar").last_error.is_some());
}

#[tokio::test]
async fn retry_resets_attempts_and_last_error() {
    let dir = TempDir::new().unwrap();
    let fetcher = FakeFetcher::new().script("x.rar", vec![Behavior::Status(403), serve(10)]);
    let rig = start_queue(&state_dir(&dir), fetcher).await;
    add_game(&rig.queue, &game_dir(dir.path(), "g"), &["x.rar"]).await;
    rig.queue.start(Target::All).await.unwrap();
    let failed = wait_until(&rig.queue, "failed", |snapshot| {
        matches!(status_of(snapshot, "x.rar"), FileStatus::Failed(_))
    })
    .await;
    let view = file_named(&failed, "x.rar");
    assert_eq!(view.status, FileStatus::Failed(FailReason::HttpStatus(403)));
    assert_eq!(view.attempts, 1);
    assert!(view.last_error.is_some());

    rig.queue.retry(Target::File(view.id)).await.unwrap();

    let done = wait_until(&rig.queue, "done", |snapshot| {
        status_of(snapshot, "x.rar") == FileStatus::Done
    })
    .await;
    assert_eq!(file_named(&done, "x.rar").attempts, 0);
    assert_eq!(file_named(&done, "x.rar").last_error, None);
}

#[tokio::test]
async fn redownload_deletes_the_part_and_starts_from_zero() {
    let dir = TempDir::new().unwrap();
    let folder = game_dir(dir.path(), "g");
    let fetcher = FakeFetcher::new().script("x.rar", vec![stall(100), serve(100)]);
    let probe = fetcher.clone();
    let rig = start_queue(&state_dir(&dir), fetcher).await;
    add_game(&rig.queue, &folder, &["x.rar"]).await;
    rig.queue.start(Target::All).await.unwrap();
    wait_for_part(&folder.join("x.rar.part"), 40).await;
    let running = rig.queue.snapshot().await.unwrap();

    rig.queue
        .redownload(Target::File(id_of(&running, "x.rar")))
        .await
        .unwrap();

    wait_until(&rig.queue, "done", |snapshot| {
        status_of(snapshot, "x.rar") == FileStatus::Done
    })
    .await;
    assert_eq!(probe.last_start("x.rar"), 0, "the old bytes were deleted");
    assert_eq!(std::fs::metadata(folder.join("x.rar")).unwrap().len(), 100);
}

#[tokio::test]
async fn double_redownload_restarts_once() {
    let dir = TempDir::new().unwrap();
    let fetcher = FakeFetcher::new().script("x.rar", vec![stall(100), serve(100)]);
    let probe = fetcher.clone();
    let rig = start_queue(&state_dir(&dir), fetcher).await;
    add_game(&rig.queue, &game_dir(dir.path(), "g"), &["x.rar"]).await;
    rig.queue.start(Target::All).await.unwrap();
    wait_for_part(&game_dir(dir.path(), "g").join("x.rar.part"), 40).await;
    let running = rig.queue.snapshot().await.unwrap();
    let id = id_of(&running, "x.rar");

    rig.queue.redownload(Target::File(id)).await.unwrap();
    rig.queue.redownload(Target::File(id)).await.unwrap();

    wait_until(&rig.queue, "done", |snapshot| {
        status_of(snapshot, "x.rar") == FileStatus::Done
    })
    .await;
    settle().await;
    assert_eq!(
        probe.requests_for("x.rar"),
        2,
        "one first run plus one restart"
    );
    assert_eq!(
        probe.last_start("x.rar"),
        0,
        "the restart began from byte 0"
    );
}

/// A game with a finished file and a stalled one, ready to be removed.
async fn game_with_a_done_and_a_stalled_file(
    dir: &TempDir,
) -> (crate::support::Rig, GameId, std::path::PathBuf) {
    let folder = game_dir(dir.path(), "g");
    let fetcher = FakeFetcher::new().script("b.rar", vec![stall(100)]);
    let rig = start_queue(&state_dir(dir), fetcher).await;
    let game = add_game(&rig.queue, &folder, &["a.rar", "b.rar"]).await;
    rig.queue.start(Target::All).await.unwrap();
    wait_until(&rig.queue, "a done", |snapshot| {
        status_of(snapshot, "a.rar") == FileStatus::Done
    })
    .await;
    wait_for_part(&folder.join("b.rar.part"), 40).await;
    (rig, game, folder)
}

#[tokio::test]
async fn remove_with_delete_files_deletes_both_files_but_not_the_folder() {
    let dir = TempDir::new().unwrap();
    let (rig, game, folder) = game_with_a_done_and_a_stalled_file(&dir).await;

    rig.queue.remove(Target::Game(game), true).await.unwrap();

    wait_until(&rig.queue, "game removed", |snapshot| {
        snapshot.games.is_empty()
    })
    .await;
    wait_until_gone(&folder.join("a.rar")).await;
    wait_until_gone(&folder.join("b.rar.part")).await;
    assert!(folder.exists(), "the game's folder is never deleted");
}

#[tokio::test]
async fn remove_without_delete_files_keeps_both_files() {
    let dir = TempDir::new().unwrap();
    let (rig, game, folder) = game_with_a_done_and_a_stalled_file(&dir).await;

    rig.queue.remove(Target::Game(game), false).await.unwrap();

    wait_until(&rig.queue, "game removed", |snapshot| {
        snapshot.games.is_empty()
    })
    .await;
    assert!(folder.join("a.rar").exists());
    assert!(folder.join("b.rar.part").exists());
}

// ---------- bulk ----------

/// A game `[p.rar, f.rar]`: `p.rar` paused, `f.rar` failed after two bad
/// answers (its third request, a retry, would succeed).
async fn game_with_a_paused_and_a_failed_file(
    dir: &TempDir,
) -> (crate::support::Rig, GameId, FakeFetcher) {
    let folder = game_dir(dir.path(), "g");
    let fetcher = FakeFetcher::new().script(
        "f.rar",
        vec![Behavior::Status(500), Behavior::Status(500), serve(10)],
    );
    let probe = fetcher.clone();
    let rig = start_queue(&state_dir(dir), fetcher).await;
    let game = add_game(&rig.queue, &folder, &["p.rar", "f.rar"]).await;
    let snapshot = rig.queue.snapshot().await.unwrap();
    rig.queue
        .start(Target::File(id_of(&snapshot, "f.rar")))
        .await
        .unwrap();
    wait_until(&rig.queue, "f failed", |snapshot| {
        matches!(status_of(snapshot, "f.rar"), FileStatus::Failed(_))
    })
    .await;
    assert_eq!(status_of(&snapshot, "p.rar"), FileStatus::Paused);
    (rig, game, probe)
}

#[tokio::test]
async fn bulk_pause_of_files_pauses_idle_files_in_the_same_reply_and_tells_running_files_to_stop() {
    let dir = TempDir::new().unwrap();
    let folder = game_dir(dir.path(), "g");
    let fetcher = FakeFetcher::new().script("a.rar", vec![stall(100)]);
    let rig = start_queue_with_limit(&state_dir(&dir), fetcher, 1).await;
    add_game(&rig.queue, &folder, &["a.rar", "b.rar", "c.rar"]).await;
    rig.queue.start(Target::All).await.unwrap();
    wait_for_part(&folder.join("a.rar.part"), 40).await;
    let before = rig.queue.snapshot().await.unwrap();
    assert_eq!(status_of(&before, "b.rar"), FileStatus::Queued);
    let ids: Vec<FileId> = ["a.rar", "b.rar", "c.rar"]
        .iter()
        .map(|name| id_of(&before, name))
        .collect();

    rig.queue
        .bulk(BulkAction::Pause, Selection::Files(ids))
        .await
        .unwrap();

    // The very next reply already shows the idle files paused.
    let after = rig.queue.snapshot().await.unwrap();
    assert_eq!(status_of(&after, "b.rar"), FileStatus::Paused);
    assert_eq!(status_of(&after, "c.rar"), FileStatus::Paused);
    // The running file settles when its task reports; its bytes stay.
    let settled = wait_until(&rig.queue, "a paused", |snapshot| {
        status_of(snapshot, "a.rar") == FileStatus::Paused
    })
    .await;
    assert!(file_named(&settled, "a.rar").bytes_done >= 40);
    assert!(folder.join("a.rar.part").exists());
    settle().await;
    let end = rig.queue.snapshot().await.unwrap();
    assert_eq!(active_count(&end), 0, "nothing was started in its place");
}

#[tokio::test]
async fn bulk_start_on_files_resumes_only_paused_files() {
    let dir = TempDir::new().unwrap();
    let (rig, _game, probe) = game_with_a_paused_and_a_failed_file(&dir).await;
    let snapshot = rig.queue.snapshot().await.unwrap();
    let ids = vec![id_of(&snapshot, "p.rar"), id_of(&snapshot, "f.rar")];
    assert_eq!(probe.requests_for("f.rar"), 2);

    rig.queue
        .bulk(BulkAction::Start, Selection::Files(ids))
        .await
        .unwrap();

    wait_until(&rig.queue, "p done", |snapshot| {
        status_of(snapshot, "p.rar") == FileStatus::Done
    })
    .await;
    settle().await;
    let end = rig.queue.snapshot().await.unwrap();
    assert!(matches!(status_of(&end, "f.rar"), FileStatus::Failed(_)));
    assert_eq!(
        probe.requests_for("f.rar"),
        2,
        "the failed file was left alone"
    );
}

#[tokio::test]
async fn bulk_start_on_games_also_retries_failed_files() {
    let dir = TempDir::new().unwrap();
    let (rig, game, _probe) = game_with_a_paused_and_a_failed_file(&dir).await;

    rig.queue
        .bulk(BulkAction::Start, Selection::Games(vec![game]))
        .await
        .unwrap();

    wait_until(&rig.queue, "both done", |snapshot| {
        status_of(snapshot, "p.rar") == FileStatus::Done
            && status_of(snapshot, "f.rar") == FileStatus::Done
    })
    .await;
}

#[tokio::test]
async fn bulk_retry_touches_only_failed_files() {
    let dir = TempDir::new().unwrap();
    let (rig, _game, _probe) = game_with_a_paused_and_a_failed_file(&dir).await;
    let snapshot = rig.queue.snapshot().await.unwrap();
    let ids = vec![id_of(&snapshot, "p.rar"), id_of(&snapshot, "f.rar")];

    rig.queue
        .bulk(BulkAction::Retry, Selection::Files(ids))
        .await
        .unwrap();

    wait_until(&rig.queue, "f done", |snapshot| {
        status_of(snapshot, "f.rar") == FileStatus::Done
    })
    .await;
    settle().await;
    let end = rig.queue.snapshot().await.unwrap();
    assert_eq!(status_of(&end, "p.rar"), FileStatus::Paused);
}

#[tokio::test]
async fn bulk_ignores_unknown_ids_without_error() {
    let dir = TempDir::new().unwrap();
    let rig = start_queue(&state_dir(&dir), FakeFetcher::new()).await;
    add_game(&rig.queue, &game_dir(dir.path(), "g"), &["a.rar"]).await;
    let before = rig.queue.snapshot().await.unwrap();
    let actions = [
        BulkAction::Start,
        BulkAction::Pause,
        BulkAction::Retry,
        BulkAction::Remove { delete_files: true },
    ];

    for action in actions {
        let files = Selection::Files(vec![FileId::new()]);
        rig.queue.bulk(action.clone(), files).await.unwrap();
        let games = Selection::Games(vec![GameId::new()]);
        rig.queue.bulk(action, games).await.unwrap();
    }

    let after = rig.queue.snapshot().await.unwrap();
    assert_eq!(after, before);
}

#[tokio::test]
async fn bulk_remove_of_files_keeps_other_files_and_deletes_bytes_only_with_the_switch() {
    let dir = TempDir::new().unwrap();
    let folder = game_dir(dir.path(), "g");
    let rig = start_queue(&state_dir(&dir), FakeFetcher::new()).await;
    add_game(&rig.queue, &folder, &["a.rar", "b.rar", "c.rar"]).await;
    rig.queue.start(Target::All).await.unwrap();
    let done = wait_until(&rig.queue, "all done", |snapshot| {
        snapshot.games[0]
            .files
            .iter()
            .all(|file| file.status == FileStatus::Done)
    })
    .await;

    rig.queue
        .bulk(
            BulkAction::Remove {
                delete_files: false,
            },
            Selection::Files(vec![id_of(&done, "a.rar")]),
        )
        .await
        .unwrap();
    let first = rig.queue.snapshot().await.unwrap();
    assert_eq!(first.games[0].files.len(), 2);
    settle().await;
    assert!(folder.join("a.rar").exists(), "kept without the switch");

    rig.queue
        .bulk(
            BulkAction::Remove { delete_files: true },
            Selection::Files(vec![id_of(&done, "b.rar")]),
        )
        .await
        .unwrap();

    wait_until_gone(&folder.join("b.rar")).await;
    let end = rig.queue.snapshot().await.unwrap();
    assert_eq!(end.games[0].files.len(), 1);
    assert_eq!(end.games[0].files[0].filename, "c.rar");
    assert!(folder.join("c.rar").exists());
    assert!(folder.join("a.rar").exists());
}

#[tokio::test]
async fn removing_every_file_of_a_game_removes_the_game() {
    let dir = TempDir::new().unwrap();
    let rig = start_queue(&state_dir(&dir), FakeFetcher::new()).await;
    let mut events = rig.queue.subscribe();
    add_game(&rig.queue, &game_dir(dir.path(), "g"), &["a.rar", "b.rar"]).await;
    let snapshot = rig.queue.snapshot().await.unwrap();
    let ids = vec![id_of(&snapshot, "a.rar"), id_of(&snapshot, "b.rar")];

    rig.queue
        .bulk(
            BulkAction::Remove {
                delete_files: false,
            },
            Selection::Files(ids),
        )
        .await
        .unwrap();

    let after = rig.queue.snapshot().await.unwrap();
    assert!(after.games.is_empty(), "idle files: the game goes at once");
    let mut removed: usize = 0;
    while let Ok(event) = events.try_recv() {
        if matches!(event, QueueEvent::GameRemoved(_)) {
            removed += 1;
        }
    }
    assert_eq!(removed, 1);
}

#[tokio::test]
async fn removing_the_last_file_with_the_single_remove_removes_the_game_too() {
    let dir = TempDir::new().unwrap();
    let rig = start_queue(&state_dir(&dir), FakeFetcher::new()).await;
    add_game(&rig.queue, &game_dir(dir.path(), "g"), &["a.rar"]).await;
    let snapshot = rig.queue.snapshot().await.unwrap();

    rig.queue
        .remove(Target::File(id_of(&snapshot, "a.rar")), false)
        .await
        .unwrap();

    let after = rig.queue.snapshot().await.unwrap();
    assert!(after.games.is_empty());
}

#[tokio::test]
async fn bulk_remove_of_files_drops_only_the_games_it_emptied_and_ignores_repeated_ids() {
    let dir = TempDir::new().unwrap();
    let rig = start_queue(&state_dir(&dir), FakeFetcher::new()).await;
    add_game(
        &rig.queue,
        &game_dir(dir.path(), "one"),
        &["a.rar", "b.rar"],
    )
    .await;
    add_game(
        &rig.queue,
        &game_dir(dir.path(), "two"),
        &["c.rar", "d.rar"],
    )
    .await;
    let snapshot = rig.queue.snapshot().await.unwrap();
    let a = id_of(&snapshot, "a.rar");
    let b = id_of(&snapshot, "b.rar");
    let c = id_of(&snapshot, "c.rar");

    rig.queue
        .bulk(
            BulkAction::Remove {
                delete_files: false,
            },
            Selection::Files(vec![a, c, a, b, c]),
        )
        .await
        .unwrap();

    let after = rig.queue.snapshot().await.unwrap();
    assert_eq!(after.games.len(), 1);
    assert_eq!(after.games[0].files.len(), 1);
    assert_eq!(after.games[0].files[0].filename, "d.rar");
}

#[tokio::test]
async fn bulk_remove_of_every_file_with_a_stalled_download_drops_the_game_and_keeps_the_part() {
    let dir = TempDir::new().unwrap();
    let folder = game_dir(dir.path(), "g");
    let fetcher = FakeFetcher::new().script("a.rar", vec![stall(100)]);
    let rig = start_queue(&state_dir(&dir), fetcher).await;
    let mut events = rig.queue.subscribe();
    add_game(&rig.queue, &folder, &["a.rar", "b.rar"]).await;
    let snapshot = rig.queue.snapshot().await.unwrap();
    let a = id_of(&snapshot, "a.rar");
    let b = id_of(&snapshot, "b.rar");
    rig.queue.start(Target::File(a)).await.unwrap();
    wait_for_part(&folder.join("a.rar.part"), 40).await;

    rig.queue
        .bulk(
            BulkAction::Remove {
                delete_files: false,
            },
            Selection::Files(vec![a, b]),
        )
        .await
        .unwrap();

    wait_until(&rig.queue, "game removed", |snapshot| {
        snapshot.games.is_empty()
    })
    .await;
    assert!(folder.join("a.rar.part").exists());
    let mut removed: usize = 0;
    while let Ok(event) = events.try_recv() {
        if matches!(event, QueueEvent::GameRemoved(_)) {
            removed += 1;
        }
    }
    assert_eq!(removed, 1);
}

// ---------- adding games ----------

#[tokio::test]
async fn add_game_rejects_a_folder_in_use_a_duplicate_link_and_no_links() {
    let dir = TempDir::new().unwrap();
    let rig = start_queue(&state_dir(&dir), FakeFetcher::new()).await;
    let folder = game_dir(dir.path(), "one");
    add_game(&rig.queue, &folder, &["a.rar"]).await;

    let same_folder = rig
        .queue
        .add_game(
            "Two".to_string(),
            folder,
            vec![link("b.rar")],
            Origin::Pasted,
            Vec::new(),
        )
        .await;
    let same_link = rig
        .queue
        .add_game(
            "Three".to_string(),
            game_dir(dir.path(), "three"),
            vec![link("a.rar")],
            Origin::Pasted,
            Vec::new(),
        )
        .await;
    let twice = rig
        .queue
        .add_game(
            "Four".to_string(),
            game_dir(dir.path(), "four"),
            vec![link("c.rar"), link("c.rar")],
            Origin::Pasted,
            Vec::new(),
        )
        .await;
    let none = rig
        .queue
        .add_game(
            "Five".to_string(),
            game_dir(dir.path(), "five"),
            Vec::new(),
            Origin::Pasted,
            Vec::new(),
        )
        .await;

    assert_eq!(same_folder, Err(QueueError::Add(AddError::FolderInUse)));
    assert_eq!(same_link, Err(QueueError::Add(AddError::DuplicateLink)));
    assert_eq!(twice, Err(QueueError::Add(AddError::DuplicateLink)));
    assert_eq!(none, Err(QueueError::Add(AddError::NoLinks)));
    assert_eq!(rig.queue.snapshot().await.unwrap().games.len(), 1);
}

#[tokio::test]
async fn add_game_rejects_two_links_with_the_same_file_name() {
    let dir = TempDir::new().unwrap();
    let rig = start_queue(&state_dir(&dir), FakeFetcher::new()).await;
    let first = parse_link("https://fuckingfast.co/id1#a.rar").unwrap();
    let second = parse_link("https://fuckingfast.co/id2#a.rar").unwrap();
    let shouting = parse_link("https://fuckingfast.co/id3#B.rar").unwrap();
    let quiet = parse_link("https://fuckingfast.co/id4#b.RAR").unwrap();

    let same = rig
        .queue
        .add_game(
            "One".to_string(),
            game_dir(dir.path(), "one"),
            vec![first, second],
            Origin::Pasted,
            Vec::new(),
        )
        .await;
    let cased = rig
        .queue
        .add_game(
            "Two".to_string(),
            game_dir(dir.path(), "two"),
            vec![shouting, quiet],
            Origin::Pasted,
            Vec::new(),
        )
        .await;

    assert_eq!(same, Err(QueueError::Add(AddError::DuplicateFilename)));
    assert_eq!(cased, Err(QueueError::Add(AddError::DuplicateFilename)));
    assert!(rig.queue.snapshot().await.unwrap().games.is_empty());
}

#[tokio::test]
async fn new_games_start_paused_and_nothing_downloads() {
    let dir = TempDir::new().unwrap();
    let fetcher = FakeFetcher::new();
    let probe = fetcher.clone();
    let mut rig = start_queue(&state_dir(&dir), fetcher).await;

    add_game(&rig.queue, &game_dir(dir.path(), "g"), &["a.rar", "b.rar"]).await;
    settle().await;

    let snapshot = rig.queue.snapshot().await.unwrap();
    assert_eq!(status_of(&snapshot, "a.rar"), FileStatus::Paused);
    assert_eq!(status_of(&snapshot, "b.rar"), FileStatus::Paused);
    assert_eq!(probe.requests(), 0);
    assert!(rig.resolved_so_far().is_empty());
}

// ---------- restart and crash recovery ----------

/// A one-file game for a hand-written state file.
fn game_holding(folder: &std::path::Path, status: FileStatus, total: Option<u64>) -> Game {
    Game {
        id: GameId::new(),
        name: "Some Game".to_string(),
        folder: folder.to_path_buf(),
        created_at: 1,
        origin: None,
        scheduled: false,
        extraction: fitgal_core::extract::Extraction::NotStarted,
        delete_archives: false,
        delete_mode: fitgal_core::extract::DeleteMode::default(),
        files: vec![File {
            id: FileId::new(),
            link: link("a.rar"),
            status,
            bytes_done: 0,
            bytes_total: total,
            attempts: 0,
            last_error: None,
            link_replaced: false,
        }],
        left_out: Vec::new(),
    }
}

fn write_state(dir: &TempDir, games: &[Game]) {
    std::fs::create_dir_all(state_dir(dir)).unwrap();
    std::fs::write(
        state_dir(dir).join(STATE_FILE),
        encode_state(games).unwrap(),
    )
    .unwrap();
}

#[tokio::test]
async fn a_downloading_file_loads_as_paused_with_the_part_length() {
    let dir = TempDir::new().unwrap();
    let folder = game_dir(dir.path(), "g");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("a.rar.part"), [0u8; 70]).unwrap();
    write_state(
        &dir,
        &[game_holding(&folder, FileStatus::Downloading, Some(100))],
    );
    let fetcher = FakeFetcher::new();
    let probe = fetcher.clone();

    let rig = start_queue(&state_dir(&dir), fetcher).await;
    settle().await;

    let snapshot = rig.queue.snapshot().await.unwrap();
    assert_eq!(status_of(&snapshot, "a.rar"), FileStatus::Paused);
    assert_eq!(file_named(&snapshot, "a.rar").bytes_done, 70);
    assert_eq!(probe.requests(), 0, "nothing starts after a restart");
}

#[tokio::test]
async fn a_final_file_with_the_right_size_and_no_part_loads_as_done() {
    let dir = TempDir::new().unwrap();
    let folder = game_dir(dir.path(), "g");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("a.rar"), [0u8; 100]).unwrap();
    write_state(
        &dir,
        &[game_holding(&folder, FileStatus::Downloading, Some(100))],
    );

    let rig = start_queue(&state_dir(&dir), FakeFetcher::new()).await;

    let snapshot = rig.queue.snapshot().await.unwrap();
    assert_eq!(status_of(&snapshot, "a.rar"), FileStatus::Done);
}

#[tokio::test]
async fn an_existing_final_file_at_add_time_is_adopted_and_verified_by_a_416() {
    let dir = TempDir::new().unwrap();
    let folder = game_dir(dir.path(), "g");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("a.rar"), [0u8; 10]).unwrap();
    let fetcher = FakeFetcher::new().script("a.rar", vec![serve(10)]);
    let probe = fetcher.clone();
    let rig = start_queue(&state_dir(&dir), fetcher).await;
    add_game(&rig.queue, &folder, &["a.rar"]).await;

    rig.queue.start(Target::All).await.unwrap();

    wait_until(&rig.queue, "done", |snapshot| {
        status_of(snapshot, "a.rar") == FileStatus::Done
    })
    .await;
    assert_eq!(probe.requests_for("a.rar"), 1);
    assert_eq!(
        probe.last_start("a.rar"),
        10,
        "it asked for the bytes after the file"
    );
    assert_eq!(std::fs::metadata(folder.join("a.rar")).unwrap().len(), 10);
    assert!(!folder.join("a.rar.part").exists());
}

#[tokio::test]
async fn a_failed_attempt_gives_an_adopted_file_its_name_back() {
    let dir = TempDir::new().unwrap();
    let folder = game_dir(dir.path(), "g");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("gone.rar"), [7u8; 10]).unwrap();
    let fetcher = FakeFetcher::new().script("gone.rar", vec![Behavior::Status(404)]);
    let rig = start_queue(&state_dir(&dir), fetcher).await;
    add_game(&rig.queue, &folder, &["gone.rar"]).await;

    rig.queue.start(Target::All).await.unwrap();

    wait_until(&rig.queue, "failed", |snapshot| {
        status_of(snapshot, "gone.rar") == FileStatus::Failed(FailReason::FileRemoved)
    })
    .await;
    assert_eq!(std::fs::read(folder.join("gone.rar")).unwrap(), [7u8; 10]);
    assert!(!folder.join("gone.rar.part").exists());
}

#[tokio::test]
async fn a_file_whose_saved_link_cannot_be_read_is_never_started_retried_or_redownloaded() {
    let dir = TempDir::new().unwrap();
    let folder = game_dir(dir.path(), "g");
    write_state(&dir, &[game_holding(&folder, FileStatus::Paused, None)]);
    let path = state_dir(&dir).join(STATE_FILE);
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        text.replace("https://fuckingfast.co/idarar#a.rar", "not a link"),
    )
    .unwrap();
    let fetcher = FakeFetcher::new();
    let probe = fetcher.clone();
    let mut rig = start_queue(&state_dir(&dir), fetcher).await;
    let before = rig.queue.snapshot().await.unwrap();
    let id = before.games[0].files[0].id;
    assert_eq!(
        before.games[0].files[0].status,
        FileStatus::Failed(FailReason::Io)
    );

    rig.queue.start(Target::All).await.unwrap();
    rig.queue.start(Target::File(id)).await.unwrap();
    rig.queue.retry(Target::All).await.unwrap();
    rig.queue.redownload(Target::All).await.unwrap();
    settle().await;

    let after = rig.queue.snapshot().await.unwrap();
    assert_eq!(
        after.games[0].files[0].status,
        FileStatus::Failed(FailReason::Io)
    );
    assert_eq!(probe.requests(), 0);
    assert!(rig.resolved_so_far().is_empty());
}

// ---------- saving ----------

#[tokio::test(start_paused = true)]
async fn many_changes_within_a_second_produce_one_save() {
    let dir = TempDir::new().unwrap();
    let saves = Arc::new(AtomicUsize::new(0));
    let rig = start_queue_counting(&state_dir(&dir), FakeFetcher::new(), Some(saves.clone())).await;

    for number in 0..20 {
        let folder = game_dir(dir.path(), &format!("game{number}"));
        let name = format!("file{number}.rar");
        add_game(&rig.queue, &folder, &[name.as_str()]).await;
    }
    tokio::time::advance(ms(900)).await;
    pump().await;
    assert_eq!(
        saves.load(Ordering::SeqCst),
        0,
        "nothing is saved before the tick"
    );

    tokio::time::advance(ms(200)).await;
    wait_for_count(&saves, 1).await;
    let text = std::fs::read_to_string(state_dir(&dir).join(STATE_FILE)).unwrap();
    assert!(text.contains("file19.rar"));

    // Nothing changed since, so later ticks save nothing.
    tokio::time::advance(Duration::from_secs(5)).await;
    pump().await;
    assert_eq!(saves.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn shutdown_pauses_everything_and_writes_the_state_before_replying() {
    let dir = TempDir::new().unwrap();
    let fetcher = FakeFetcher::new().script("x.rar", vec![stall(100)]);
    let rig = start_queue(&state_dir(&dir), fetcher).await;
    add_game(&rig.queue, &game_dir(dir.path(), "g"), &["x.rar"]).await;
    rig.queue.start(Target::All).await.unwrap();
    wait_for_part(&game_dir(dir.path(), "g").join("x.rar.part"), 40).await;

    rig.queue.shutdown().await.unwrap();

    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(state_dir(&dir).join(STATE_FILE)).unwrap())
            .unwrap();
    let file = &saved["games"][0]["files"][0];
    assert_eq!(file["status"], "paused");
    assert_eq!(file["bytes_done"], 40);
    assert_eq!(rig.queue.snapshot().await, Err(QueueError::Stopped));
}

// ---------- stop intents: the stronger one wins ----------

/// A game whose files `names` all stall after 40 bytes; waits until each has them.
async fn game_with_stalled_files(
    dir: &TempDir,
    names: &[&str],
) -> (crate::support::Rig, std::path::PathBuf) {
    let folder = game_dir(dir.path(), "g");
    let mut fetcher = FakeFetcher::new();
    for name in names {
        fetcher = fetcher.script(name, vec![stall(100)]);
    }
    let rig = start_queue(&state_dir(dir), fetcher).await;
    add_game(&rig.queue, &folder, names).await;
    rig.queue.start(Target::All).await.unwrap();
    for name in names {
        wait_for_part(&folder.join(format!("{name}.part")), 40).await;
    }
    (rig, folder)
}

#[tokio::test]
async fn pause_then_remove_removes_the_file_and_with_it_the_game() {
    let dir = TempDir::new().unwrap();
    let (rig, folder) = game_with_stalled_files(&dir, &["x.rar"]).await;
    let snapshot = rig.queue.snapshot().await.unwrap();
    let id = id_of(&snapshot, "x.rar");

    rig.queue.pause(Target::File(id)).await.unwrap();
    rig.queue.remove(Target::File(id), false).await.unwrap();

    // The last file of a game takes the game with it (owner-approved rule).
    wait_until(&rig.queue, "the game removed", |snapshot| {
        snapshot.games.is_empty()
    })
    .await;
    assert!(
        folder.join("x.rar.part").exists(),
        "no delete was asked for"
    );
}

#[tokio::test]
async fn remove_game_with_a_pausing_file_removes_it() {
    let dir = TempDir::new().unwrap();
    let (rig, _folder) = game_with_stalled_files(&dir, &["x.rar"]).await;
    let snapshot = rig.queue.snapshot().await.unwrap();
    let id = id_of(&snapshot, "x.rar");

    rig.queue.pause(Target::File(id)).await.unwrap();
    rig.queue
        .remove(Target::Game(snapshot.games[0].id), false)
        .await
        .unwrap();

    wait_until(&rig.queue, "the game removed", |snapshot| {
        snapshot.games.is_empty()
    })
    .await;
}

#[tokio::test]
async fn remove_with_delete_wins_over_remove_without() {
    let dir = TempDir::new().unwrap();
    let (rig, folder) = game_with_stalled_files(&dir, &["x.rar", "y.rar"]).await;
    let snapshot = rig.queue.snapshot().await.unwrap();
    let (x, y) = (id_of(&snapshot, "x.rar"), id_of(&snapshot, "y.rar"));

    // Either order of the two removes deletes the files.
    rig.queue.remove(Target::File(x), false).await.unwrap();
    rig.queue.remove(Target::File(x), true).await.unwrap();
    rig.queue.remove(Target::File(y), true).await.unwrap();
    rig.queue.remove(Target::File(y), false).await.unwrap();

    // Removing both files removes the game too (the last-file rule).
    wait_until(&rig.queue, "both removed and the game gone", |snapshot| {
        snapshot.games.is_empty()
    })
    .await;
    wait_until_gone(&folder.join("x.rar.part")).await;
    wait_until_gone(&folder.join("y.rar.part")).await;
}

// ---------- saving and settings, on a paused clock ----------

#[tokio::test(start_paused = true)]
async fn a_failed_save_leaves_the_state_dirty_and_is_retried() {
    let dir = TempDir::new().unwrap();
    let saves = Arc::new(AtomicUsize::new(0));
    let rig = start_queue_counting(&state_dir(&dir), FakeFetcher::new(), Some(saves.clone())).await;
    // A plain file where the state folder should go makes every save fail.
    std::fs::write(state_dir(&dir), b"not a folder").unwrap();
    add_game(&rig.queue, &game_dir(dir.path(), "g"), &["a.rar"]).await;

    tokio::time::advance(ms(1100)).await;
    pump().await;
    assert_eq!(saves.load(Ordering::SeqCst), 0, "the save failed");

    std::fs::remove_file(state_dir(&dir)).unwrap();
    tokio::time::advance(ms(1000)).await;
    wait_for_count(&saves, 1).await;
    let text = std::fs::read_to_string(state_dir(&dir).join(STATE_FILE)).unwrap();
    assert!(
        text.contains("a.rar"),
        "the state stayed dirty and was saved"
    );
}

#[tokio::test]
async fn shutdown_reports_a_failed_final_save() {
    let dir = TempDir::new().unwrap();
    let rig = start_queue(&state_dir(&dir), FakeFetcher::new()).await;
    std::fs::write(state_dir(&dir), b"not a folder").unwrap();
    add_game(&rig.queue, &game_dir(dir.path(), "g"), &["a.rar"]).await;

    let result = rig.queue.shutdown().await;

    assert_eq!(result, Err(QueueError::SaveFailed));
}

#[tokio::test]
async fn set_max_concurrent_is_clamped_and_writes_no_settings_file() {
    let dir = TempDir::new().unwrap();
    let rig = start_queue(&state_dir(&dir), FakeFetcher::new()).await;

    for (asked, expected) in [(99, 8), (0, 1), (5, 5)] {
        rig.queue.set_max_concurrent(asked).await.unwrap();
        let snapshot = rig.queue.snapshot().await.unwrap();
        assert_eq!(snapshot.max_concurrent, expected, "asked for {asked}");
    }

    assert!(!state_dir(&dir).join(SETTINGS_FILE).exists());
}

#[tokio::test]
async fn spawn_queue_starts_with_the_configured_limit_clamped() {
    for (configured, expected) in [(2, 2), (99, 8)] {
        let dir = TempDir::new().unwrap();
        let rig = start_queue_with_limit(&state_dir(&dir), FakeFetcher::new(), configured).await;

        let snapshot = rig.queue.snapshot().await.unwrap();

        assert_eq!(snapshot.max_concurrent, expected, "configured {configured}");
    }
}

// ---------- a click request after a retry ----------

#[tokio::test]
async fn a_click_request_after_a_retry_shows_as_waiting_for_user() {
    let dir = TempDir::new().unwrap();
    let fetcher = FakeFetcher::new().script("flaky.rar", vec![Behavior::Status(503), serve(10)]);
    // A backoff of 600 ms outlasts two progress ticks, so the status is
    // `Retrying` when the second resolution asks for a click.
    let retry = RetryPolicy {
        max_attempts: 3,
        base: ms(600),
        cap: ms(600),
    };
    let rig = start_queue_full(&state_dir(&dir), fetcher, retry, None, DEFAULT_CONCURRENT).await;
    let mut events = rig.queue.subscribe();
    add_game(&rig.queue, &game_dir(dir.path(), "g"), &["flaky.rar"]).await;
    rig.queue.start(Target::All).await.unwrap();

    wait_for_event(&mut events, "a click request", |event| {
        matches!(event, QueueEvent::ResolverWaiting(Some(_)))
    })
    .await;

    let snapshot = rig.queue.snapshot().await.unwrap();
    assert_eq!(
        status_of(&snapshot, "flaky.rar"),
        FileStatus::WaitingForUser
    );
}

// ---------- the download window ----------

const MONDAY: u8 = 0;

/// Outside the 00:00 to 05:00 window.
fn at_noon() -> FakeClock {
    FakeClock::new(MONDAY, 12, 0)
}

/// Inside the 00:00 to 05:00 window.
fn at_one_am() -> FakeClock {
    FakeClock::new(MONDAY, 1, 0)
}

#[tokio::test]
async fn opening_the_window_starts_a_waiting_file() {
    let dir = TempDir::new().unwrap();
    let fetcher = FakeFetcher::new();
    let probe = fetcher.clone();
    let clock = at_noon();
    let rig = start_queue_windowed(&state_dir(&dir), fetcher, daily_window(0, 5), &clock).await;
    add_scheduled_game(&rig.queue, &game_dir(dir.path(), "g"), &["a.rar"]).await;
    rig.queue.start(Target::All).await.unwrap();

    wait_until(&rig.queue, "waiting for the schedule", |snapshot| {
        status_of(snapshot, "a.rar") == FileStatus::WaitingForSchedule
    })
    .await;
    settle().await;
    assert_eq!(probe.requests(), 0, "nothing downloads outside the window");

    clock.set(MONDAY, 1, 0);
    wait_until(&rig.queue, "done", |snapshot| {
        status_of(snapshot, "a.rar") == FileStatus::Done
    })
    .await;
}

#[tokio::test]
async fn closing_the_window_stops_a_running_file_keeps_its_part_and_it_resumes_on_open() {
    let dir = TempDir::new().unwrap();
    let folder = game_dir(dir.path(), "g");
    let fetcher = FakeFetcher::new().script("p.rar", vec![slow(600, 10, 10), serve(600)]);
    let probe = fetcher.clone();
    let clock = at_one_am();
    let rig = start_queue_windowed(&state_dir(&dir), fetcher, daily_window(0, 5), &clock).await;
    add_scheduled_game(&rig.queue, &folder, &["p.rar"]).await;
    rig.queue.start(Target::All).await.unwrap();
    wait_for_part(&folder.join("p.rar.part"), 50).await;

    clock.set(MONDAY, 5, 0);
    let closed = wait_until(&rig.queue, "waiting for the schedule", |snapshot| {
        status_of(snapshot, "p.rar") == FileStatus::WaitingForSchedule
    })
    .await;

    let part_length: u64 = std::fs::metadata(folder.join("p.rar.part")).unwrap().len();
    assert!((50..600).contains(&part_length), "part has {part_length}");
    assert_eq!(file_named(&closed, "p.rar").bytes_done, part_length);
    assert_eq!(closed.games[0].status, GameStatus::WaitingForSchedule);
    assert_eq!(active_count(&closed), 0, "the slot is free");

    clock.set(MONDAY, 2, 0);
    wait_until(&rig.queue, "done", |snapshot| {
        status_of(snapshot, "p.rar") == FileStatus::Done
    })
    .await;
    assert_eq!(probe.last_start("p.rar"), part_length);
    assert_eq!(std::fs::metadata(folder.join("p.rar")).unwrap().len(), 600);
}

#[tokio::test]
async fn a_scheduled_game_started_inside_the_window_downloads_at_once() {
    let dir = TempDir::new().unwrap();
    let clock = at_one_am();
    let rig = start_queue_windowed(
        &state_dir(&dir),
        FakeFetcher::new(),
        daily_window(0, 5),
        &clock,
    )
    .await;
    add_scheduled_game(&rig.queue, &game_dir(dir.path(), "g"), &["a.rar"]).await;
    rig.queue.start(Target::All).await.unwrap();

    wait_until(&rig.queue, "done", |snapshot| {
        status_of(snapshot, "a.rar") == FileStatus::Done
    })
    .await;
}

#[tokio::test]
async fn an_unscheduled_game_ignores_a_closed_window() {
    let dir = TempDir::new().unwrap();
    let clock = at_noon();
    let rig = start_queue_windowed(
        &state_dir(&dir),
        FakeFetcher::new(),
        daily_window(0, 5),
        &clock,
    )
    .await;
    add_game(&rig.queue, &game_dir(dir.path(), "g"), &["a.rar"]).await;
    rig.queue.start(Target::All).await.unwrap();

    wait_until(&rig.queue, "done", |snapshot| {
        status_of(snapshot, "a.rar") == FileStatus::Done
    })
    .await;
}

#[tokio::test]
async fn a_user_pause_of_a_waiting_file_sticks_when_the_window_opens() {
    let dir = TempDir::new().unwrap();
    let fetcher = FakeFetcher::new();
    let probe = fetcher.clone();
    let clock = at_noon();
    let rig = start_queue_windowed(&state_dir(&dir), fetcher, daily_window(0, 5), &clock).await;
    add_scheduled_game(&rig.queue, &game_dir(dir.path(), "g"), &["a.rar"]).await;
    rig.queue.start(Target::All).await.unwrap();
    wait_until(&rig.queue, "waiting for the schedule", |snapshot| {
        status_of(snapshot, "a.rar") == FileStatus::WaitingForSchedule
    })
    .await;

    rig.queue.pause(Target::All).await.unwrap();
    clock.set(MONDAY, 1, 0);
    settle().await;

    let snapshot = rig.queue.snapshot().await.unwrap();
    assert_eq!(status_of(&snapshot, "a.rar"), FileStatus::Paused);
    assert_eq!(probe.requests(), 0);

    rig.queue.start(Target::All).await.unwrap();
    wait_until(&rig.queue, "done", |snapshot| {
        status_of(snapshot, "a.rar") == FileStatus::Done
    })
    .await;
}

#[tokio::test]
async fn a_user_pause_beats_the_window_closing_on_a_running_file() {
    let dir = TempDir::new().unwrap();
    let folder = game_dir(dir.path(), "g");
    let fetcher = FakeFetcher::new().script("x.rar", vec![stall(100)]);
    let clock = at_one_am();
    let rig = start_queue_windowed(&state_dir(&dir), fetcher, daily_window(0, 5), &clock).await;
    add_scheduled_game(&rig.queue, &folder, &["x.rar"]).await;
    rig.queue.start(Target::All).await.unwrap();
    wait_for_part(&folder.join("x.rar.part"), 40).await;

    rig.queue.pause(Target::All).await.unwrap();
    clock.set(MONDAY, 12, 0);
    wait_until(&rig.queue, "paused", |snapshot| {
        status_of(snapshot, "x.rar") == FileStatus::Paused
    })
    .await;
    settle().await;

    let snapshot = rig.queue.snapshot().await.unwrap();
    assert_eq!(status_of(&snapshot, "x.rar"), FileStatus::Paused);
}

#[tokio::test]
async fn turning_a_games_switch_off_queues_its_waiting_files_and_on_parks_them_again() {
    let dir = TempDir::new().unwrap();
    let folder = game_dir(dir.path(), "g");
    let fetcher = FakeFetcher::new().script("x.rar", vec![stall(100)]);
    let clock = at_noon();
    let rig = start_queue_windowed(&state_dir(&dir), fetcher, daily_window(0, 5), &clock).await;
    let game = add_scheduled_game(&rig.queue, &folder, &["x.rar"]).await;
    rig.queue.start(Target::All).await.unwrap();
    wait_until(&rig.queue, "waiting for the schedule", |snapshot| {
        status_of(snapshot, "x.rar") == FileStatus::WaitingForSchedule
    })
    .await;

    rig.queue.set_game_scheduled(game, false).await.unwrap();
    wait_for_part(&folder.join("x.rar.part"), 40).await;
    let running = rig.queue.snapshot().await.unwrap();
    assert!(!running.games[0].scheduled);
    assert!(status_of(&running, "x.rar").is_active());

    rig.queue.set_game_scheduled(game, true).await.unwrap();
    let parked = wait_until(&rig.queue, "waiting for the schedule again", |snapshot| {
        status_of(snapshot, "x.rar") == FileStatus::WaitingForSchedule
    })
    .await;
    assert!(parked.games[0].scheduled);
}

#[tokio::test]
async fn switching_the_schedule_off_pauses_waiting_files_instead_of_starting_them() {
    let dir = TempDir::new().unwrap();
    let fetcher = FakeFetcher::new();
    let probe = fetcher.clone();
    let clock = at_noon();
    let rig = start_queue_windowed(&state_dir(&dir), fetcher, daily_window(0, 5), &clock).await;
    add_scheduled_game(&rig.queue, &game_dir(dir.path(), "g"), &["a.rar"]).await;
    rig.queue.start(Target::All).await.unwrap();
    wait_until(&rig.queue, "waiting for the schedule", |snapshot| {
        status_of(snapshot, "a.rar") == FileStatus::WaitingForSchedule
    })
    .await;

    rig.queue.set_schedule(Schedule::default()).await.unwrap();
    wait_until(&rig.queue, "paused", |snapshot| {
        status_of(snapshot, "a.rar") == FileStatus::Paused
    })
    .await;
    settle().await;

    assert_eq!(probe.requests(), 0);
    let snapshot = rig.queue.snapshot().await.unwrap();
    assert_eq!(status_of(&snapshot, "a.rar"), FileStatus::Paused);

    // With the schedule off the game is not gated: a user start just runs.
    rig.queue.start(Target::All).await.unwrap();
    wait_until(&rig.queue, "done", |snapshot| {
        status_of(snapshot, "a.rar") == FileStatus::Done
    })
    .await;
}

#[tokio::test]
async fn a_new_window_from_set_schedule_applies_to_files_at_once() {
    let dir = TempDir::new().unwrap();
    let fetcher = FakeFetcher::new();
    let clock = at_noon();
    let rig = start_queue_windowed(&state_dir(&dir), fetcher, daily_window(0, 5), &clock).await;
    add_scheduled_game(&rig.queue, &game_dir(dir.path(), "g"), &["a.rar"]).await;
    rig.queue.start(Target::All).await.unwrap();
    wait_until(&rig.queue, "waiting for the schedule", |snapshot| {
        status_of(snapshot, "a.rar") == FileStatus::WaitingForSchedule
    })
    .await;

    rig.queue.set_schedule(daily_window(11, 13)).await.unwrap();

    wait_until(&rig.queue, "done", |snapshot| {
        status_of(snapshot, "a.rar") == FileStatus::Done
    })
    .await;
}

#[tokio::test]
async fn an_empty_window_never_starts_anything() {
    let dir = TempDir::new().unwrap();
    let fetcher = FakeFetcher::new();
    let probe = fetcher.clone();
    let clock = at_one_am();
    let rig = start_queue_windowed(&state_dir(&dir), fetcher, daily_window(3, 3), &clock).await;
    add_scheduled_game(&rig.queue, &game_dir(dir.path(), "g"), &["a.rar"]).await;
    rig.queue.start(Target::All).await.unwrap();

    wait_until(&rig.queue, "waiting for the schedule", |snapshot| {
        status_of(snapshot, "a.rar") == FileStatus::WaitingForSchedule
    })
    .await;
    settle().await;

    assert_eq!(probe.requests(), 0);
}

/// A scheduled one-file game for a hand-written state file.
fn scheduled_game_holding(folder: &std::path::Path, status: FileStatus) -> Game {
    let mut game = game_holding(folder, status, None);
    game.scheduled = true;
    game
}

#[tokio::test]
async fn a_scheduled_file_that_was_running_at_shutdown_starts_by_itself_inside_the_window() {
    let dir = TempDir::new().unwrap();
    let folder = game_dir(dir.path(), "g");
    write_state(
        &dir,
        &[scheduled_game_holding(&folder, FileStatus::Downloading)],
    );
    let clock = at_one_am();

    let rig = start_queue_windowed(
        &state_dir(&dir),
        FakeFetcher::new(),
        daily_window(0, 5),
        &clock,
    )
    .await;

    wait_until(&rig.queue, "done", |snapshot| {
        status_of(snapshot, "a.rar") == FileStatus::Done
    })
    .await;
}

#[tokio::test]
async fn a_scheduled_file_that_was_running_at_shutdown_waits_outside_the_window() {
    let dir = TempDir::new().unwrap();
    let folder = game_dir(dir.path(), "g");
    write_state(
        &dir,
        &[scheduled_game_holding(&folder, FileStatus::Downloading)],
    );
    let fetcher = FakeFetcher::new();
    let probe = fetcher.clone();
    let clock = at_noon();

    let rig = start_queue_windowed(&state_dir(&dir), fetcher, daily_window(0, 5), &clock).await;
    settle().await;

    let snapshot = rig.queue.snapshot().await.unwrap();
    assert_eq!(
        status_of(&snapshot, "a.rar"),
        FileStatus::WaitingForSchedule
    );
    assert_eq!(probe.requests(), 0);
}

#[tokio::test]
async fn an_unscheduled_file_that_was_running_at_shutdown_stays_paused_inside_the_window() {
    let dir = TempDir::new().unwrap();
    let folder = game_dir(dir.path(), "g");
    write_state(
        &dir,
        &[game_holding(&folder, FileStatus::Downloading, None)],
    );
    let fetcher = FakeFetcher::new();
    let probe = fetcher.clone();
    let clock = at_one_am();

    let rig = start_queue_windowed(&state_dir(&dir), fetcher, daily_window(0, 5), &clock).await;
    settle().await;

    let snapshot = rig.queue.snapshot().await.unwrap();
    assert_eq!(status_of(&snapshot, "a.rar"), FileStatus::Paused);
    assert_eq!(probe.requests(), 0);
}

#[tokio::test]
async fn shutdown_saves_a_running_scheduled_file_as_waiting_for_the_schedule() {
    let dir = TempDir::new().unwrap();
    let folder = game_dir(dir.path(), "g");
    let fetcher = FakeFetcher::new().script("x.rar", vec![stall(100)]);
    let clock = at_one_am();
    let rig = start_queue_windowed(&state_dir(&dir), fetcher, daily_window(0, 5), &clock).await;
    add_scheduled_game(&rig.queue, &folder, &["x.rar"]).await;
    rig.queue.start(Target::All).await.unwrap();
    wait_for_part(&folder.join("x.rar.part"), 40).await;

    rig.queue.shutdown().await.unwrap();

    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(state_dir(&dir).join(STATE_FILE)).unwrap())
            .unwrap();
    assert_eq!(saved["games"][0]["scheduled"], true);
    assert_eq!(
        saved["games"][0]["files"][0]["status"],
        "waiting_for_schedule"
    );
    assert_eq!(saved["games"][0]["files"][0]["bytes_done"], 40);
}

/// The saved `status` of every file, in game and paste order.
fn saved_statuses(dir: &TempDir) -> Vec<String> {
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(state_dir(dir).join(STATE_FILE)).unwrap())
            .unwrap();
    saved["games"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|game| game["files"].as_array().unwrap().iter())
        .map(|file| file["status"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn a_file_the_user_paused_in_a_scheduled_game_is_saved_paused_after_shutdown() {
    let dir = TempDir::new().unwrap();
    let clock = at_noon();
    let rig = start_queue_windowed(
        &state_dir(&dir),
        FakeFetcher::new(),
        daily_window(0, 5),
        &clock,
    )
    .await;
    add_scheduled_game(&rig.queue, &game_dir(dir.path(), "g"), &["a.rar"]).await;
    rig.queue.start(Target::All).await.unwrap();
    wait_until(&rig.queue, "waiting for the schedule", |snapshot| {
        status_of(snapshot, "a.rar") == FileStatus::WaitingForSchedule
    })
    .await;
    rig.queue.pause(Target::All).await.unwrap();

    rig.queue.shutdown().await.unwrap();

    assert_eq!(saved_statuses(&dir), ["paused"]);
}

/// One slot, a stalled first file and a second file that stays `Queued`.
async fn rig_with_a_running_and_a_queued_file(
    dir: &TempDir,
    scheduled: bool,
    clock: &FakeClock,
) -> crate::support::Rig {
    let folder = game_dir(dir.path(), "g");
    let fetcher = FakeFetcher::new().script("x.rar", vec![stall(100)]);
    let rig = start_queue_configured(
        &state_dir(dir),
        fetcher,
        quick_retry(),
        None,
        1,
        daily_window(0, 5),
        Arc::new(clock.clone()),
    )
    .await;
    if scheduled {
        add_scheduled_game(&rig.queue, &folder, &["x.rar", "y.rar"]).await;
    } else {
        add_game(&rig.queue, &folder, &["x.rar", "y.rar"]).await;
    }
    rig.queue.start(Target::All).await.unwrap();
    wait_for_part(&folder.join("x.rar.part"), 40).await;
    wait_until(&rig.queue, "second file queued", |snapshot| {
        status_of(snapshot, "y.rar") == FileStatus::Queued
    })
    .await;
    rig
}

#[tokio::test]
async fn shutdown_saves_running_and_queued_files_of_a_scheduled_game_as_waiting() {
    let dir = TempDir::new().unwrap();
    let clock = at_one_am();
    let rig = rig_with_a_running_and_a_queued_file(&dir, true, &clock).await;

    rig.queue.shutdown().await.unwrap();

    assert_eq!(
        saved_statuses(&dir),
        ["waiting_for_schedule", "waiting_for_schedule"]
    );
}

#[tokio::test]
async fn shutdown_saves_a_waiting_file_of_a_scheduled_game_as_waiting() {
    let dir = TempDir::new().unwrap();
    let clock = at_noon();
    let rig = start_queue_windowed(
        &state_dir(&dir),
        FakeFetcher::new(),
        daily_window(0, 5),
        &clock,
    )
    .await;
    add_scheduled_game(&rig.queue, &game_dir(dir.path(), "g"), &["a.rar"]).await;
    rig.queue.start(Target::All).await.unwrap();
    wait_until(&rig.queue, "waiting for the schedule", |snapshot| {
        status_of(snapshot, "a.rar") == FileStatus::WaitingForSchedule
    })
    .await;

    rig.queue.shutdown().await.unwrap();

    assert_eq!(saved_statuses(&dir), ["waiting_for_schedule"]);
}

#[tokio::test]
async fn shutdown_saves_running_and_queued_files_of_an_unscheduled_game_as_paused() {
    let dir = TempDir::new().unwrap();
    let clock = at_one_am();
    let rig = rig_with_a_running_and_a_queued_file(&dir, false, &clock).await;

    rig.queue.shutdown().await.unwrap();

    assert_eq!(saved_statuses(&dir), ["paused", "paused"]);
}

#[tokio::test]
async fn shutdown_reports_only_unscheduled_running_or_queued() {
    let dir = TempDir::new().unwrap();
    let clock = at_one_am();
    let folder = game_dir(dir.path(), "g");
    let fetcher = FakeFetcher::new()
        .script("done.rar", vec![serve(10)])
        .script("failed.rar", vec![Behavior::Status(403)])
        .script("down.rar", vec![stall(100)]);
    let rig = start_queue_configured(
        &state_dir(&dir),
        fetcher,
        quick_retry(),
        None,
        1,
        daily_window(0, 5),
        Arc::new(clock.clone()),
    )
    .await;
    add_game(
        &rig.queue,
        &folder,
        &[
            "done.rar",
            "failed.rar",
            "down.rar",
            "queued.rar",
            "paused.rar",
        ],
    )
    .await;
    add_scheduled_game(&rig.queue, &game_dir(dir.path(), "s"), &["sched.rar"]).await;
    rig.queue.start(Target::All).await.unwrap();
    wait_for_part(&folder.join("down.rar.part"), 40).await;
    let snapshot = wait_until(&rig.queue, "everything settled", |snapshot| {
        status_of(snapshot, "done.rar") == FileStatus::Done
            && matches!(status_of(snapshot, "failed.rar"), FileStatus::Failed(_))
            && status_of(snapshot, "queued.rar") == FileStatus::Queued
            && status_of(snapshot, "paused.rar") == FileStatus::Queued
            && status_of(snapshot, "sched.rar") == FileStatus::Queued
    })
    .await;
    rig.queue
        .pause(Target::File(id_of(&snapshot, "paused.rar")))
        .await
        .unwrap();

    let interrupted = rig.queue.shutdown().await.unwrap();

    let expected: std::collections::HashSet<FileId> =
        [id_of(&snapshot, "down.rar"), id_of(&snapshot, "queued.rar")].into();
    assert_eq!(interrupted.len(), 2);
    assert_eq!(
        interrupted
            .into_iter()
            .collect::<std::collections::HashSet<_>>(),
        expected
    );
}

#[tokio::test]
async fn redownloading_a_scheduled_file_outside_the_window_ends_waiting_from_byte_zero() {
    let dir = TempDir::new().unwrap();
    let folder = game_dir(dir.path(), "g");
    let fetcher = FakeFetcher::new().script("x.rar", vec![stall(100)]);
    let probe = fetcher.clone();
    let clock = at_one_am();
    let rig = start_queue_windowed(&state_dir(&dir), fetcher, daily_window(0, 5), &clock).await;
    add_scheduled_game(&rig.queue, &folder, &["x.rar"]).await;
    rig.queue.start(Target::All).await.unwrap();
    wait_for_part(&folder.join("x.rar.part"), 40).await;
    clock.set(MONDAY, 12, 0);
    let waiting = wait_until(&rig.queue, "waiting for the schedule", |snapshot| {
        status_of(snapshot, "x.rar") == FileStatus::WaitingForSchedule
    })
    .await;
    let requests_before: usize = probe.requests();

    rig.queue
        .redownload(Target::File(id_of(&waiting, "x.rar")))
        .await
        .unwrap();

    wait_until_gone(&folder.join("x.rar.part")).await;
    let snapshot = wait_until(&rig.queue, "waiting from byte zero", |snapshot| {
        let file = file_named(snapshot, "x.rar");
        file.status == FileStatus::WaitingForSchedule && file.bytes_done == 0
    })
    .await;
    settle().await;
    assert_eq!(
        status_of(&snapshot, "x.rar"),
        FileStatus::WaitingForSchedule
    );
    assert_eq!(probe.requests(), requests_before, "nothing restarted");
}

// ---------- replacing a dead link ----------

/// A link with this host file id and file name.
fn link_to(id: &str, name: &str) -> ParsedLink {
    parse_link(&format!("https://fuckingfast.co/{id}#{name}")).unwrap()
}

/// A queue holding one `Paused` file `a.rar` (link id `idarar`) with a
/// 70-byte `.part`, as a restart would leave it.
async fn queue_with_a_part(
    dir: &TempDir,
    total: Option<u64>,
    fetcher: FakeFetcher,
) -> (crate::support::Rig, FileId, std::path::PathBuf) {
    let folder = game_dir(dir.path(), "g");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("a.rar.part"), [0u8; 70]).unwrap();
    write_state(dir, &[game_holding(&folder, FileStatus::Paused, total)]);
    let rig = start_queue(&state_dir(dir), fetcher).await;
    let snapshot = rig.queue.snapshot().await.unwrap();
    let id: FileId = id_of(&snapshot, "a.rar");
    (rig, id, folder)
}

/// The saved `link_replaced` of the first file (absent means false).
fn saved_link_replaced(dir: &TempDir) -> bool {
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(state_dir(dir).join(STATE_FILE)).unwrap())
            .unwrap();
    saved["games"][0]["files"][0]["link_replaced"]
        .as_bool()
        .unwrap_or(false)
}

#[tokio::test]
async fn replace_link_of_an_unknown_file_is_not_found() {
    let dir = TempDir::new().unwrap();
    let rig = start_queue(&state_dir(&dir), FakeFetcher::new()).await;
    add_game(&rig.queue, &game_dir(dir.path(), "g"), &["a.rar"]).await;

    let result = rig.queue.replace_link(FileId::new(), link("a.rar")).await;

    assert_eq!(result, Err(QueueError::LinkEdit(LinkEditError::NotFound)));
}

#[tokio::test]
async fn replace_link_of_a_running_file_is_busy() {
    let dir = TempDir::new().unwrap();
    let folder = game_dir(dir.path(), "g");
    let fetcher = FakeFetcher::new().script("x.rar", vec![stall(100)]);
    let rig = start_queue(&state_dir(&dir), fetcher).await;
    add_game(&rig.queue, &folder, &["x.rar"]).await;
    rig.queue.start(Target::All).await.unwrap();
    wait_for_part(&folder.join("x.rar.part"), 40).await;
    let running = rig.queue.snapshot().await.unwrap();

    let result = rig
        .queue
        .replace_link(id_of(&running, "x.rar"), link_to("other", "y.rar"))
        .await;

    assert_eq!(result, Err(QueueError::LinkEdit(LinkEditError::Busy)));
    let after = rig.queue.snapshot().await.unwrap();
    assert_eq!(file_named(&after, "x.rar").link_id, "idxrar");
    assert!(folder.join("x.rar.part").exists());
}

#[tokio::test]
async fn replace_link_of_a_done_file_is_not_replaceable() {
    let dir = TempDir::new().unwrap();
    let rig = start_queue(&state_dir(&dir), FakeFetcher::new()).await;
    add_game(&rig.queue, &game_dir(dir.path(), "g"), &["a.rar"]).await;
    rig.queue.start(Target::All).await.unwrap();
    let done = wait_until(&rig.queue, "done", |snapshot| {
        status_of(snapshot, "a.rar") == FileStatus::Done
    })
    .await;

    let result = rig
        .queue
        .replace_link(id_of(&done, "a.rar"), link_to("other", "b.rar"))
        .await;

    assert_eq!(
        result,
        Err(QueueError::LinkEdit(LinkEditError::NotReplaceable))
    );
}

#[tokio::test]
async fn replace_link_to_a_link_used_by_another_file_is_duplicate_link() {
    let dir = TempDir::new().unwrap();
    let rig = start_queue(&state_dir(&dir), FakeFetcher::new()).await;
    add_game(&rig.queue, &game_dir(dir.path(), "g"), &["a.rar", "b.rar"]).await;
    let before = rig.queue.snapshot().await.unwrap();

    // Same host file id as b.rar, under a fresh name.
    let result = rig
        .queue
        .replace_link(id_of(&before, "a.rar"), link_to("idbrar", "fresh.rar"))
        .await;

    assert_eq!(
        result,
        Err(QueueError::LinkEdit(LinkEditError::DuplicateLink))
    );
    assert_eq!(
        rig.queue.snapshot().await.unwrap(),
        before,
        "nothing changed"
    );
}

#[tokio::test]
async fn replace_link_to_a_name_used_in_the_game_ignoring_case_is_duplicate_filename() {
    let dir = TempDir::new().unwrap();
    let rig = start_queue(&state_dir(&dir), FakeFetcher::new()).await;
    add_game(&rig.queue, &game_dir(dir.path(), "g"), &["a.rar", "b.rar"]).await;
    let before = rig.queue.snapshot().await.unwrap();

    let result = rig
        .queue
        .replace_link(id_of(&before, "a.rar"), link_to("fresh", "B.RAR"))
        .await;

    assert_eq!(
        result,
        Err(QueueError::LinkEdit(LinkEditError::DuplicateFilename))
    );
    assert_eq!(
        rig.queue.snapshot().await.unwrap(),
        before,
        "nothing changed"
    );
}

#[tokio::test]
async fn replace_link_to_a_name_used_in_another_game_is_allowed() {
    let dir = TempDir::new().unwrap();
    let rig = start_queue(&state_dir(&dir), FakeFetcher::new()).await;
    add_game(&rig.queue, &game_dir(dir.path(), "g1"), &["a.rar"]).await;
    add_game(&rig.queue, &game_dir(dir.path(), "g2"), &["b.rar"]).await;
    let before = rig.queue.snapshot().await.unwrap();

    let result = rig
        .queue
        .replace_link(id_of(&before, "a.rar"), link_to("fresh", "b.rar"))
        .await;

    assert_eq!(result, Ok(()));
}

#[tokio::test]
async fn replace_link_with_the_files_own_link_only_clears_the_error_and_pauses_a_failed_file() {
    let dir = TempDir::new().unwrap();
    let (rig, _game, probe) = game_with_a_paused_and_a_failed_file(&dir).await;
    let before = rig.queue.snapshot().await.unwrap();
    let failed = file_named(&before, "f.rar").clone();
    assert!(failed.last_error.is_some());
    assert!(failed.attempts > 0);
    let requests: usize = probe.requests();

    let result = rig.queue.replace_link(failed.id, link("f.rar")).await;

    assert_eq!(result, Ok(()));
    let after = rig.queue.snapshot().await.unwrap();
    let file = file_named(&after, "f.rar");
    assert_eq!(file.status, FileStatus::Paused);
    assert_eq!(file.attempts, 0);
    assert_eq!(file.last_error, None);
    assert_eq!(file.link_id, failed.link_id);
    assert_eq!(file.bytes_done, failed.bytes_done);
    assert_eq!(file.bytes_total, failed.bytes_total);
    let rows: usize = after
        .games
        .iter()
        .flat_map(|game| game.files.iter())
        .filter(|file| file.link_id == failed.link_id)
        .count();
    assert_eq!(rows, 1, "never a second row for one link");
    settle().await;
    assert_eq!(probe.requests(), requests, "nothing restarted");
}

#[tokio::test]
async fn replace_link_with_the_same_name_and_known_total_keeps_the_part_and_sets_the_flag() {
    let dir = TempDir::new().unwrap();
    let (rig, id, folder) = queue_with_a_part(&dir, Some(100), FakeFetcher::new()).await;

    let result = rig.queue.replace_link(id, link_to("newid", "a.rar")).await;

    assert_eq!(result, Ok(()));
    let after = rig.queue.snapshot().await.unwrap();
    let file = file_named(&after, "a.rar");
    assert_eq!(file.link_id, "newid");
    assert_eq!(file.status, FileStatus::Paused);
    assert_eq!(file.bytes_done, 70);
    assert_eq!(file.bytes_total, Some(100));
    settle().await;
    assert_eq!(
        std::fs::metadata(folder.join("a.rar.part")).unwrap().len(),
        70
    );
    rig.queue.shutdown().await.unwrap();
    assert!(saved_link_replaced(&dir));
}

#[tokio::test]
async fn replace_link_with_the_files_own_link_keeps_the_part_and_pauses_a_failed_file() {
    let dir = TempDir::new().unwrap();
    let folder = game_dir(dir.path(), "g");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("a.rar.part"), [0u8; 70]).unwrap();
    write_state(
        &dir,
        &[game_holding(
            &folder,
            FileStatus::Failed(FailReason::HttpStatus(403)),
            Some(100),
        )],
    );
    let rig = start_queue(&state_dir(&dir), FakeFetcher::new()).await;
    let before = rig.queue.snapshot().await.unwrap();
    let id: FileId = id_of(&before, "a.rar");
    assert!(matches!(
        file_named(&before, "a.rar").status,
        FileStatus::Failed(_)
    ));

    let result = rig.queue.replace_link(id, link("a.rar")).await;

    assert_eq!(result, Ok(()));
    let after = rig.queue.snapshot().await.unwrap();
    let file = file_named(&after, "a.rar");
    assert_eq!(file.status, FileStatus::Paused);
    assert_eq!(file.last_error, None);
    assert_eq!(file.bytes_done, 70);
    assert_eq!(file.bytes_total, Some(100));
    settle().await;
    assert_eq!(
        std::fs::metadata(folder.join("a.rar.part")).unwrap().len(),
        70
    );
    rig.queue.shutdown().await.unwrap();
    assert!(
        !saved_link_replaced(&dir),
        "the same link needs no size check"
    );
}

#[tokio::test]
async fn replace_link_with_the_files_own_link_and_an_unknown_total_keeps_the_part() {
    let dir = TempDir::new().unwrap();
    let (rig, id, folder) = queue_with_a_part(&dir, None, FakeFetcher::new()).await;

    let result = rig.queue.replace_link(id, link("a.rar")).await;

    assert_eq!(result, Ok(()));
    let after = rig.queue.snapshot().await.unwrap();
    assert_eq!(file_named(&after, "a.rar").bytes_done, 70);
    settle().await;
    assert_eq!(
        std::fs::metadata(folder.join("a.rar.part")).unwrap().len(),
        70
    );
}

#[tokio::test]
async fn replace_link_with_a_different_name_clears_bytes_and_deletes_the_old_part() {
    let dir = TempDir::new().unwrap();
    let (rig, id, folder) = queue_with_a_part(&dir, Some(100), FakeFetcher::new()).await;

    let result = rig.queue.replace_link(id, link_to("newid", "b.rar")).await;

    assert_eq!(result, Ok(()));
    let after = rig.queue.snapshot().await.unwrap();
    let file = file_named(&after, "b.rar");
    assert_eq!(file.bytes_done, 0);
    assert_eq!(file.bytes_total, None);
    wait_until_gone(&folder.join("a.rar.part")).await;
    rig.queue.shutdown().await.unwrap();
    assert!(!saved_link_replaced(&dir));
}

#[tokio::test]
async fn replace_link_of_a_destination_exists_file_deletes_only_the_old_part() {
    let dir = TempDir::new().unwrap();
    let folder = game_dir(dir.path(), "g");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("a.rar.part"), [0u8; 70]).unwrap();
    std::fs::write(folder.join("a.rar"), [9u8; 30]).unwrap();
    write_state(
        &dir,
        &[game_holding(
            &folder,
            FileStatus::Failed(FailReason::DestinationExists),
            Some(100),
        )],
    );
    let rig = start_queue(&state_dir(&dir), FakeFetcher::new()).await;
    let before = rig.queue.snapshot().await.unwrap();
    let id: FileId = id_of(&before, "a.rar");

    let result = rig.queue.replace_link(id, link_to("newid", "b.rar")).await;

    assert_eq!(result, Ok(()));
    wait_until_gone(&folder.join("a.rar.part")).await;
    settle().await;
    assert_eq!(std::fs::read(folder.join("a.rar")).unwrap(), vec![9u8; 30]);
    rig.queue.shutdown().await.unwrap();
}

#[tokio::test]
async fn replace_link_with_the_same_name_but_unknown_total_restarts_from_zero() {
    let dir = TempDir::new().unwrap();
    let fetcher = FakeFetcher::new().script("a.rar", vec![serve(100)]);
    let probe = fetcher.clone();
    let (rig, id, folder) = queue_with_a_part(&dir, None, fetcher).await;

    let result = rig.queue.replace_link(id, link_to("newid", "a.rar")).await;

    assert_eq!(result, Ok(()));
    let after = rig.queue.snapshot().await.unwrap();
    let file = file_named(&after, "a.rar");
    assert_eq!(file.bytes_done, 0);
    assert_eq!(file.bytes_total, None);
    wait_until_gone(&folder.join("a.rar.part")).await;
    rig.queue.start(Target::File(id)).await.unwrap();
    wait_until(&rig.queue, "done", |snapshot| {
        status_of(snapshot, "a.rar") == FileStatus::Done
    })
    .await;
    assert_eq!(probe.last_start("a.rar"), 0);
    rig.queue.shutdown().await.unwrap();
    assert!(!saved_link_replaced(&dir));
}

#[tokio::test]
async fn replace_link_of_an_unreadable_placeholder_repairs_it_and_deletes_nothing() {
    let dir = TempDir::new().unwrap();
    let folder = game_dir(dir.path(), "g");
    std::fs::create_dir_all(&folder).unwrap();
    // What the placeholder's own name would point at on disk.
    std::fs::write(folder.join("unreadable-link.part"), [1u8; 5]).unwrap();
    std::fs::write(folder.join("unreadable-link"), [2u8; 5]).unwrap();
    write_state(&dir, &[game_holding(&folder, FileStatus::Paused, None)]);
    let path = state_dir(&dir).join(STATE_FILE);
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        text.replace("https://fuckingfast.co/idarar#a.rar", "not a link"),
    )
    .unwrap();
    let rig = start_queue(&state_dir(&dir), FakeFetcher::new()).await;
    let before = rig.queue.snapshot().await.unwrap();
    let id = before.games[0].files[0].id;
    assert_eq!(
        before.games[0].files[0].status,
        FileStatus::Failed(FailReason::Io)
    );

    let result = rig.queue.replace_link(id, link("a.rar")).await;

    assert_eq!(result, Ok(()));
    settle().await;
    let after = rig.queue.snapshot().await.unwrap();
    let file = file_named(&after, "a.rar");
    assert_eq!(file.status, FileStatus::Paused);
    assert_eq!(file.last_error, None);
    assert_eq!(file.link_id, "idarar");
    assert_eq!(
        std::fs::read(folder.join("unreadable-link.part")).unwrap(),
        [1u8; 5]
    );
    assert_eq!(
        std::fs::read(folder.join("unreadable-link")).unwrap(),
        [2u8; 5]
    );
}

#[tokio::test]
async fn replace_link_on_queued_and_scheduled_files_keeps_their_status() {
    let dir = TempDir::new().unwrap();
    let folder = game_dir(dir.path(), "g");
    let fetcher = FakeFetcher::new().script("a.rar", vec![stall(100)]);
    let rig = start_queue_with_limit(&state_dir(&dir), fetcher, 1).await;
    add_game(&rig.queue, &folder, &["a.rar", "b.rar"]).await;
    rig.queue.start(Target::All).await.unwrap();
    wait_for_part(&folder.join("a.rar.part"), 40).await;
    let snapshot = rig.queue.snapshot().await.unwrap();
    assert_eq!(status_of(&snapshot, "b.rar"), FileStatus::Queued);

    let queued = rig
        .queue
        .replace_link(id_of(&snapshot, "b.rar"), link_to("newb", "c.rar"))
        .await;

    assert_eq!(queued, Ok(()));
    let after = rig.queue.snapshot().await.unwrap();
    assert_eq!(status_of(&after, "c.rar"), FileStatus::Queued);

    // A scheduled game's file outside the window.
    let dir = TempDir::new().unwrap();
    let clock = at_noon();
    let rig = start_queue_windowed(
        &state_dir(&dir),
        FakeFetcher::new(),
        daily_window(0, 5),
        &clock,
    )
    .await;
    add_scheduled_game(&rig.queue, &game_dir(dir.path(), "s"), &["w.rar"]).await;
    rig.queue.start(Target::All).await.unwrap();
    let waiting = wait_until(&rig.queue, "waiting for the schedule", |snapshot| {
        status_of(snapshot, "w.rar") == FileStatus::WaitingForSchedule
    })
    .await;

    let scheduled = rig
        .queue
        .replace_link(id_of(&waiting, "w.rar"), link_to("neww", "v.rar"))
        .await;

    assert_eq!(scheduled, Ok(()));
    let after = rig.queue.snapshot().await.unwrap();
    assert_eq!(status_of(&after, "v.rar"), FileStatus::WaitingForSchedule);
}

#[tokio::test]
async fn a_failed_file_becomes_paused_after_replace() {
    let dir = TempDir::new().unwrap();
    let (rig, _game, probe) = game_with_a_paused_and_a_failed_file(&dir).await;
    let before = rig.queue.snapshot().await.unwrap();
    let requests: usize = probe.requests();

    let result = rig
        .queue
        .replace_link(id_of(&before, "f.rar"), link_to("newf", "g.rar"))
        .await;

    assert_eq!(result, Ok(()));
    let after = rig.queue.snapshot().await.unwrap();
    let file = file_named(&after, "g.rar");
    assert_eq!(file.status, FileStatus::Paused);
    assert_eq!(file.attempts, 0);
    assert_eq!(file.last_error, None);
    settle().await;
    assert_eq!(
        probe.requests(),
        requests,
        "a click on resume is a conscious step"
    );
}

#[tokio::test]
async fn replace_link_tells_the_listeners_about_the_file_and_the_game() {
    let dir = TempDir::new().unwrap();
    let rig = start_queue(&state_dir(&dir), FakeFetcher::new()).await;
    add_game(&rig.queue, &game_dir(dir.path(), "g"), &["a.rar"]).await;
    let snapshot = rig.queue.snapshot().await.unwrap();
    let mut events = rig.queue.subscribe();

    rig.queue
        .replace_link(id_of(&snapshot, "a.rar"), link_to("newid", "b.rar"))
        .await
        .unwrap();

    wait_for_event(
        &mut events,
        "the file change",
        |event| matches!(event, QueueEvent::FileChanged(view) if view.filename == "b.rar"),
    )
    .await;
    wait_for_event(&mut events, "the game change", |event| {
        matches!(event, QueueEvent::GameChanged(_))
    })
    .await;
}

/// The file names of the first game, in order.
fn names_in_order(snapshot: &fitgal_core::queue::QueueSnapshot) -> Vec<String> {
    snapshot.games[0]
        .files
        .iter()
        .map(|file| file.filename.clone())
        .collect()
}

#[tokio::test]
async fn add_links_skips_links_already_in_the_game() {
    let dir = TempDir::new().unwrap();
    let rig = start_queue(&state_dir(&dir), FakeFetcher::new()).await;
    let game = add_game(&rig.queue, &game_dir(dir.path(), "g"), &["a.rar"]).await;

    let result = rig
        .queue
        .add_links(game, vec![link("a.rar"), link("b.rar")])
        .await
        .unwrap();

    assert_eq!(result.skipped, 1);
    assert_eq!(result.added.len(), 1);
    let snapshot = rig.queue.snapshot().await.unwrap();
    assert_eq!(names_in_order(&snapshot), ["a.rar", "b.rar"]);
    assert_eq!(result.added[0], id_of(&snapshot, "b.rar"));
}

#[tokio::test]
async fn add_links_refuses_a_link_that_belongs_to_another_game() {
    let dir = TempDir::new().unwrap();
    let rig = start_queue(&state_dir(&dir), FakeFetcher::new()).await;
    let game = add_game(&rig.queue, &game_dir(dir.path(), "g1"), &["a.rar"]).await;
    add_game(&rig.queue, &game_dir(dir.path(), "g2"), &["b.rar"]).await;
    let before = rig.queue.snapshot().await.unwrap();

    // `c.rar` is fine, `b.rar` is in the other game: the whole call is refused.
    let result = rig
        .queue
        .add_links(game, vec![link("c.rar"), link("b.rar")])
        .await;

    assert_eq!(
        result,
        Err(QueueError::AddLinks(AddLinksError::DuplicateLink))
    );
    assert_eq!(rig.queue.snapshot().await.unwrap(), before);
}

#[tokio::test]
async fn add_links_refuses_a_link_listed_twice_in_the_batch() {
    let dir = TempDir::new().unwrap();
    let rig = start_queue(&state_dir(&dir), FakeFetcher::new()).await;
    let game = add_game(&rig.queue, &game_dir(dir.path(), "g"), &["a.rar"]).await;
    let before = rig.queue.snapshot().await.unwrap();

    let result = rig
        .queue
        .add_links(game, vec![link("b.rar"), link("b.rar")])
        .await;

    assert_eq!(
        result,
        Err(QueueError::AddLinks(AddLinksError::DuplicateLink))
    );
    assert_eq!(rig.queue.snapshot().await.unwrap(), before);
}

#[tokio::test]
async fn add_links_refuses_a_name_clash_ignoring_case() {
    let dir = TempDir::new().unwrap();
    let rig = start_queue(&state_dir(&dir), FakeFetcher::new()).await;
    let game = add_game(&rig.queue, &game_dir(dir.path(), "g"), &["a.rar"]).await;
    let before = rig.queue.snapshot().await.unwrap();

    // Against an existing file, then between two new links.
    let existing = rig
        .queue
        .add_links(game, vec![link_to("fresh1", "A.RAR")])
        .await;
    let in_batch = rig
        .queue
        .add_links(
            game,
            vec![link_to("fresh2", "n.rar"), link_to("fresh3", "N.rar")],
        )
        .await;

    let refused = Err(QueueError::AddLinks(AddLinksError::DuplicateFilename));
    assert_eq!(existing, refused);
    assert_eq!(in_batch, refused);
    assert_eq!(rig.queue.snapshot().await.unwrap(), before);
}

#[tokio::test]
async fn add_links_with_only_known_links_adds_nothing_and_is_not_an_error() {
    let dir = TempDir::new().unwrap();
    let rig = start_queue(&state_dir(&dir), FakeFetcher::new()).await;
    let game = add_game(&rig.queue, &game_dir(dir.path(), "g"), &["a.rar", "b.rar"]).await;
    let before = rig.queue.snapshot().await.unwrap();
    let mut events = rig.queue.subscribe();

    let result = rig
        .queue
        .add_links(game, vec![link("a.rar"), link("b.rar")])
        .await;

    assert_eq!(
        result,
        Ok(AddedLinks {
            added: Vec::new(),
            skipped: 2
        })
    );
    assert_eq!(rig.queue.snapshot().await.unwrap(), before);
    assert!(events.try_recv().is_err(), "nothing happened");
}

#[tokio::test]
async fn add_links_with_an_empty_list_is_no_links() {
    let dir = TempDir::new().unwrap();
    let rig = start_queue(&state_dir(&dir), FakeFetcher::new()).await;
    let game = add_game(&rig.queue, &game_dir(dir.path(), "g"), &["a.rar"]).await;

    let result = rig.queue.add_links(game, Vec::new()).await;

    assert_eq!(result, Err(QueueError::AddLinks(AddLinksError::NoLinks)));
}

#[tokio::test]
async fn add_links_to_a_missing_game_is_game_not_found() {
    let dir = TempDir::new().unwrap();
    let rig = start_queue(&state_dir(&dir), FakeFetcher::new()).await;
    add_game(&rig.queue, &game_dir(dir.path(), "g"), &["a.rar"]).await;

    let result = rig
        .queue
        .add_links(GameId::new(), vec![link("b.rar")])
        .await;

    assert_eq!(
        result,
        Err(QueueError::AddLinks(AddLinksError::GameNotFound))
    );
}

#[tokio::test]
async fn add_links_to_a_game_marked_for_removal_is_game_not_found() {
    let dir = TempDir::new().unwrap();
    let folder = game_dir(dir.path(), "g");
    let fetcher = FakeFetcher::new().script("x.rar", vec![stall(100)]);
    let rig = start_queue(&state_dir(&dir), fetcher).await;
    let game = add_game(&rig.queue, &folder, &["x.rar"]).await;
    rig.queue.start(Target::All).await.unwrap();
    wait_for_part(&folder.join("x.rar.part"), 40).await;
    let running = rig.queue.snapshot().await.unwrap();

    // The only file is removed: the game is marked at once and waits for the
    // task to stop. Both commands queue behind each other in one channel, so
    // the add arrives after the mark whether or not the task has stopped yet.
    rig.queue
        .remove(Target::File(id_of(&running, "x.rar")), false)
        .await
        .unwrap();
    let result = rig.queue.add_links(game, vec![link("y.rar")]).await;

    assert_eq!(
        result,
        Err(QueueError::AddLinks(AddLinksError::GameNotFound))
    );
}

#[tokio::test]
async fn add_links_appends_paused_files_in_paste_order_and_emits_game_changed() {
    let dir = TempDir::new().unwrap();
    let rig = start_queue(&state_dir(&dir), FakeFetcher::new()).await;
    let game = add_game(&rig.queue, &game_dir(dir.path(), "g"), &["a.rar"]).await;
    let mut events = rig.queue.subscribe();

    let result = rig
        .queue
        .add_links(game, vec![link("z.rar"), link("c.rar"), link("m.rar")])
        .await
        .unwrap();

    let snapshot = rig.queue.snapshot().await.unwrap();
    assert_eq!(
        names_in_order(&snapshot),
        ["a.rar", "z.rar", "c.rar", "m.rar"]
    );
    let expected: Vec<FileId> = ["z.rar", "c.rar", "m.rar"]
        .iter()
        .map(|name| id_of(&snapshot, name))
        .collect();
    assert_eq!(result.added, expected);
    assert_eq!(result.skipped, 0);
    for name in ["z.rar", "c.rar", "m.rar"] {
        assert_eq!(status_of(&snapshot, name), FileStatus::Paused);
    }
    let mut changed: Vec<usize> = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let QueueEvent::GameChanged(view) = event {
            changed.push(view.files.len());
        }
    }
    assert_eq!(changed, [4], "one GameChanged, carrying every file");
}
