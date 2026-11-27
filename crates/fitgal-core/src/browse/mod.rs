//! Browsing the FitGirl site from inside the app.
//!
//! This module reads the FitGirl post list and post bodies. The parsing in
//! [`parse`] is pure and separate from the network code; [`model`] holds the
//! HTML-free types it produces.

pub mod cache;
pub mod lists;
pub mod model;
pub mod parse;

pub use lists::{ListEntry, ListSource, MAX_LIST_ENTRIES, TopList, parse_lists};
pub use model::{
    Block, BrowseImage, ListHit, ListPage, PostCard, PostDetail, Run, SearchPage, Section,
};
pub use parse::{page_detail, parse_post, upgrade_image_url};
