//! A game's cover from its own FitGirl page, fetched lazily.
//!
//! A game added from a FitGirl page remembers that page (`Origin::Page`). When
//! such a game has no cover, the app asks the page once for its main picture
//! (see [`PageFetcher::fetch_cover`] for the rules) and stores it like a picked
//! cover. The user's own choice always wins: a game that has a cover, or whose
//! cover the user removed, is left alone, and a late download never replaces a
//! cover set in the meantime. A game is tried at most once per app run (the
//! library actor keeps the record), so a failure (offline, no picture, an odd
//! host) is logged and not retried. At most [`MAX_PARALLEL`] fetches run at a
//! time, so a start with many games does not burst requests.

use std::sync::Arc;

use tokio::sync::Semaphore;
use url::Url;

use super::LibraryHandle;
use crate::import::fetcher::{PageFetcher, PageKind, page_kind};
use crate::queue::GameId;
use crate::trust::check_page_trusted;

/// How many page covers are fetched at the same time.
const MAX_PARALLEL: usize = 3;

/// Limits the page-cover fetches running at once.
#[derive(Debug, Clone)]
pub struct PageCovers {
    permits: Arc<Semaphore>,
}

impl Default for PageCovers {
    fn default() -> Self {
        PageCovers::new()
    }
}

impl PageCovers {
    /// A fetcher slot pool with [`MAX_PARALLEL`] permits.
    pub fn new() -> PageCovers {
        PageCovers {
            permits: Arc::new(Semaphore::new(MAX_PARALLEL)),
        }
    }

    /// Starts fetching `game`'s cover from `page` in the background, unless
    /// `page` is not a trusted FitGirl post or the game was tried already in
    /// this run. Returns at once. Needs a running Tokio runtime.
    pub fn request(&self, pages: &PageFetcher, library: &LibraryHandle, game: GameId, page: Url) {
        if check_page_trusted(&page).is_err() || page_kind(&page) != Some(PageKind::Post) {
            return;
        }
        let pages: PageFetcher = pages.clone();
        let library: LibraryHandle = library.clone();
        let permits: Arc<Semaphore> = self.permits.clone();
        tokio::spawn(async move {
            if !matches!(library.claim_cover_try(game).await, Ok(true)) {
                return;
            }
            let Ok(_permit) = permits.acquire().await else {
                return;
            };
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
