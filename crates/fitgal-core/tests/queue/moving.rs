//! Moving a game's folder while it downloads (B17): a real manager, real
//! files in a temp folder, a fake host. Within one temp folder the move is
//! one `rename`.

use std::collections::HashSet;

use fitgal_core::queue::{FileId, FileStatus, QueueEvent, Target};
use tempfile::TempDir;

use crate::support::{
    Behavior, FakeFetcher, add_game, game_dir, id_of, ms, start_queue_with_limit, status_of,
    wait_for_event, wait_for_part, wait_until,
};

#[tokio::test]
async fn running_files_pause_then_move_then_resume() {
    let dir = TempDir::new().unwrap();
    let from = game_dir(dir.path(), "g");
    let parent = dir.path().join("elsewhere");
    let to = parent.join("g");
    let fetcher = FakeFetcher::new().script(
        "a.rar",
        vec![Behavior::Trickle {
            total: 2000,
            chunk: 10,
            interval: ms(10),
        }],
    );
    let probe = fetcher.clone();
    // One slot: `a.rar` downloads, `b.rar` waits in the queue.
    let rig = start_queue_with_limit(&dir.path().join("state"), fetcher, 1).await;
    let game = add_game(&rig.queue, &from, &["a.rar", "b.rar"]).await;
    rig.queue.start(Target::All).await.unwrap();
    wait_for_part(&from.join("a.rar.part"), 1).await;
    let before = rig.queue.snapshot().await.unwrap();
    assert!(status_of(&before, "a.rar").is_active());
    assert_eq!(status_of(&before, "b.rar"), FileStatus::Queued);
    let (a, b) = (id_of(&before, "a.rar"), id_of(&before, "b.rar"));
    let mut events = rig.queue.subscribe();

    rig.queue.move_game(game, parent.clone()).await.unwrap();

    // Both files pause before the folder moves.
    let mut paused: HashSet<FileId> = HashSet::new();
    let mut paused_bytes: Option<u64> = None;
    loop {
        match wait_for_event(&mut events, "the move to end", |_| true).await {
            QueueEvent::FileChanged(view) if view.status == FileStatus::Paused => {
                if view.id == a {
                    paused_bytes = Some(view.bytes_done);
                }
                paused.insert(view.id);
            }
            QueueEvent::MoveFinished {
                game: moved,
                from: old,
                to: new,
                warning,
            } => {
                assert_eq!((moved, &old, &new, warning), (game, &from, &to, None));
                break;
            }
            QueueEvent::MoveFailed { reason, .. } => panic!("the move failed: {reason}"),
            _ => {}
        }
    }
    assert_eq!(paused, HashSet::from([a, b]));
    let paused_bytes: u64 = paused_bytes.unwrap();
    assert!(paused_bytes > 0);
    assert!(!from.exists());

    // Both start again in the new folder; `a.rar` resumes from its `.part`.
    let done = wait_until(&rig.queue, "both files done", |snapshot| {
        status_of(snapshot, "a.rar") == FileStatus::Done
            && status_of(snapshot, "b.rar") == FileStatus::Done
    })
    .await;
    assert_eq!(done.games[0].folder, to);
    assert_eq!(probe.requests_for("a.rar"), 2);
    assert_eq!(probe.last_start("a.rar"), paused_bytes);
    assert_eq!(std::fs::metadata(to.join("a.rar")).unwrap().len(), 2000);
    assert!(to.join("b.rar").exists());
    assert!(!from.exists());
}
