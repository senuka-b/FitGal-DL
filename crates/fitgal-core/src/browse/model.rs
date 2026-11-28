//! The typed, HTML-free model of a FitGirl post.
//!
//! Nothing here holds markup: titles and text are plain strings, and the only
//! addresses are the post's own URL and `https` image URLs. The UI draws these
//! values as text, so there is no sanitiser to get around.

use serde::Serialize;

use crate::repack::FileKind;

/// What a result card shows: the facts at the top of a post.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PostCard {
    /// The post's address on the FitGirl site.
    pub url: String,
    /// The title with its entities decoded.
    pub title: String,
    /// The post date as `YYYY-MM-DD`.
    pub date: String,
    /// The cover picture's `https` address, if the post has a usable one.
    pub cover: Option<String>,
    /// The genre and tag names, in post order.
    pub genres: Vec<String>,
    /// The company, or several joined by `, `.
    pub company: Option<String>,
    /// The languages line, such as `RUS/ENG/MULTI9`.
    pub languages: Option<String>,
    /// The original game size, such as `95.8 GB`.
    pub original_size: Option<String>,
    /// The repack size, such as `from 37.3 GB`.
    pub repack_size: Option<String>,
    /// Whether the repack offers a selective download.
    pub selective: bool,
}

/// A whole post, ready to draw natively.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PostDetail {
    /// The card facts.
    pub card: PostCard,
    /// The kept parts of the post body, in order.
    pub sections: Vec<Section>,
    /// Screenshot thumbnail addresses (`https`, no duplicates, at most 24).
    pub screenshots: Vec<String>,
    /// The post's real files (archive pieces folded together), in page order.
    pub files: Vec<PostFile>,
    /// Whether the post links to a FitGirl paste.
    pub has_paste: bool,
}

impl PostDetail {
    /// Whether this is a game post: it has at least one of genres, company,
    /// languages, original size or repack size. Digests and notices do not.
    pub fn is_game(&self) -> bool {
        let card: &PostCard = &self.card;
        !card.genres.is_empty()
            || card.company.is_some()
            || card.languages.is_some()
            || card.original_size.is_some()
            || card.repack_size.is_some()
    }
}

/// One real file of a post: its pieces grouped, with the post's own note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PostFile {
    /// Friendly name of the file.
    pub name: String,
    /// The file's role: main, optional, selective or other.
    pub kind: FileKind,
    /// How many archive pieces the file is made of (1 when not split).
    pub parts: u32,
    /// What the post says the file holds, from its `Selective Download` list.
    pub note: Option<String>,
}

/// One part of a post: an optional heading and its blocks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Section {
    /// The heading text, `None` for content before the first heading.
    pub heading: Option<String>,
    /// The blocks under the heading.
    pub blocks: Vec<Block>,
}

/// One block of a section.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Block {
    /// A paragraph of text runs.
    Paragraph {
        /// The runs, in order.
        runs: Vec<Run>,
    },
    /// A bulleted or numbered list.
    List {
        /// `true` for a numbered list.
        ordered: bool,
        /// Each item as its runs.
        items: Vec<Vec<Run>>,
    },
    /// A collapsible group, such as the game description.
    Spoiler {
        /// The spoiler's title.
        title: String,
        /// The blocks inside it.
        blocks: Vec<Block>,
    },
}

/// A piece of text with one style.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Run {
    /// The text; `\n` marks a line break.
    pub text: String,
    /// Whether the run is bold.
    pub bold: bool,
}

/// One page of search results.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SearchPage {
    /// The game cards on this page (digests are left out).
    pub hits: Vec<PostCard>,
    /// This page's number, starting at 1.
    pub page: u32,
    /// How many pages the search has.
    pub total_pages: u32,
    /// How many posts matched in all.
    pub total: u32,
}

/// One game of a top list, with its place in the ranking.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ListHit {
    /// The place in the whole list, starting at 1.
    pub rank: u32,
    /// The game's card.
    pub card: PostCard,
}

/// One page of a top list.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ListPage {
    /// The games of this page, in rank order. A post that could not be
    /// fetched or is not a game is left out and keeps its rank gap.
    pub hits: Vec<ListHit>,
    /// This page's number, starting at 1.
    pub page: u32,
    /// How many pages the list has.
    pub total_pages: u32,
    /// How many entries the list has.
    pub total: u32,
}

/// A picture fetched for a post, ready for the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowseImage {
    /// `image/png`, `image/jpeg`, `image/webp` or `image/gif`, from the
    /// picture's own bytes.
    pub mime: &'static str,
    /// The picture as a `data:` URL.
    pub data_url: String,
}
