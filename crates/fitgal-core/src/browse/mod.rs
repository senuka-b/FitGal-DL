//! Browsing the FitGirl site from inside the app.
//!
//! This module reads the FitGirl post list and post bodies. [`parse`] is pure
//! (HTML text in, typed values out) and apart from any network code;
//! [`model`] holds the HTML-free types it produces.

pub mod model;
pub mod parse;

pub use model::{Block, PostCard, PostDetail, Run, SearchPage, Section};
pub use parse::{parse_post, upgrade_image_url};
