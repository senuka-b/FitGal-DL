//! `fitgal-core` is the engine of FitGal-DL, kept free of any GUI code.
//!
//! It turns pasted `fuckingfast.co` links into validated [`links::ParsedLink`]s
//! and, later, into downloads. The Tauri app is a thin shell over this crate,
//! so everything here can be tested and run from the command line.
//!
//! The [`extract`] module unpacks finished downloads with the system 7-Zip or unrar.
//! The [`library`] module checks, installs and plays extracted games.
//! The [`browse`] module reads FitGirl posts into a typed model for the Browse view.
//! The [`host_env`] module keeps the AppImage's variables away from the programs the app starts.
//! The [`relocate`] module moves a game's whole folder to another place, even on another drive.

pub mod browse;
pub mod download;
pub mod error;
pub mod extract;
pub mod host_env;
pub mod import;
pub mod library;
pub mod links;
pub mod queue;
pub mod relocate;
pub mod repack;
pub mod resolve;
pub mod steam;
pub mod store;
pub mod trust;
pub mod window;

pub use error::{DownloadError, LinkError, ResolveError, StoreError};
