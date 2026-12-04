//! Integration tests for the queue manager: a real manager and resolver
//! worker, real files in a temp folder, and fakes for the host and the browser.
//!
//! These tests use the real clock (a paused clock would jump forward while a
//! blocking disk task is in flight), so every wait is short.

mod manager;
mod moving;
mod support;
