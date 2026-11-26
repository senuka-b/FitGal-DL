//! The library: what happens to a game after its files are unpacked. Checking
//! the repack's MD5 list, running its setup, remembering where it was
//! installed and what to start, counting play time, and the cover image.

pub mod cover;
pub mod exe;
pub mod installdirs;
pub mod layout;
pub mod manager;
pub mod md5;
pub mod runner;
pub mod store;
