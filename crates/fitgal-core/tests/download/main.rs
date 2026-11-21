//! Integration tests for the download engine: real files in a temp folder,
//! a local `wiremock` server, and a fake fetcher for the cases a server can't
//! produce (a body that stops in the middle).

mod once;
mod retry;
mod support;
