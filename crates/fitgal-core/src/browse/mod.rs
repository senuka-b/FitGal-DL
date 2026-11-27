//! Browsing the FitGirl site from inside the app.
//!
//! This module reads the FitGirl post list and post bodies. The parsing in
//! [`parse`] is pure and separate from the network code; [`model`] holds the
//! HTML-free types it produces.

pub mod cache;
pub mod model;
pub mod parse;

pub use model::{Block, BrowseImage, PostCard, PostDetail, Run, SearchPage, Section};
pub use parse::{parse_post, upgrade_image_url};
