//! A game's cover from its own FitGirl page, fetched lazily.
//!
//! A game added from a FitGirl page remembers that page (`Origin::Page`). When
//! such a game has no cover, the app asks the page once for its main picture
//! (see [`PageFetcher::fetch_cover`] for the rules) and stores it like a picked
//! cover. The user's own choice always wins: a game that has a cover, or whose
//! cover the user removed, is left alone, and a late download never replaces a
//! cover set in the meantime. A game is tried at most once per app run, so a
//! failure (offline, no picture, an odd host) is logged and not retried.

use std::collections::HashSet;
use std::sync::{Mutex, PoisonError};

use url::Url;

use super::LibraryHandle;
use crate::import::fetcher::{PageFetcher, PageKind, page_kind};
use crate::queue::GameId;
use crate::trust::check_page_trusted;

/// The games already tried in this run.
#[derive(Debug, Default)]
pub struct PageCovers {
    tried: Mutex<HashSet<GameId>>,
}

impl PageCovers {
    /// A tracker that has tried no game yet.
    pub fn new() -> PageCovers {
        PageCovers::default()
    }

    /// True the first time it is asked about `game`, false afterwards.
    fn claim(&self, game: GameId) -> bool {
        self.tried
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(game)
    }

    /// Starts fetching `game`'s cover from `page` in the background, unless
    /// the game was tried already in this run or `page` is not a trusted
    /// FitGirl post. Returns at once; the library actor is never involved
    /// until a picture is ready. Needs a running Tokio runtime.
    pub fn request(&self, pages: &PageFetcher, library: &LibraryHandle, game: GameId, page: Url) {
        if check_page_trusted(&page).is_err() || page_kind(&page) != Some(PageKind::Post) {
            return;
        }
        if !self.claim(game) {
            return;
        }
        let pages: PageFetcher = pages.clone();
        let library: LibraryHandle = library.clone();
        tokio::spawn(async move {
            fetch_and_store(&pages, &library, game, &page).await;
        });
    }
}

/// Fetches the page's picture and stores it as `game`'s cover. Returns whether
/// a cover was stored. Nothing is fetched when the game does not want a cover.
/// A failure is logged (the fetcher logs its own) and ends here.
pub async fn fetch_and_store(
    pages: &PageFetcher,
    library: &LibraryHandle,
    game: GameId,
    page: &Url,
) -> bool {
    if !matches!(library.cover_wanted(game).await, Ok(true)) {
        return false;
    }
    let Ok(image) = pages.fetch_cover(page).await else {
        return false;
    };
    match library.set_page_cover(game, image.ext, image.bytes).await {
        Ok(stored) => stored,
        Err(error) => {
            tracing::warn!("could not store a page cover: {error}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_game_is_claimed_once() {
        let covers = PageCovers::new();
        let (a, b) = (GameId::new(), GameId::new());
        assert!(covers.claim(a));
        assert!(!covers.claim(a));
        assert!(covers.claim(b));
    }
}
