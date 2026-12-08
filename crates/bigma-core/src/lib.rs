#![recursion_limit = "512"]
//! Bigma's archive engine. Everything here is UI-agnostic so the desktop app
//! and the `bigma-cli` binary share exactly the same behavior.

pub mod archive;
pub mod figma;
pub mod imaging;
pub mod layout;
pub mod model;
pub mod naming;
pub mod native;
pub mod pdf;
pub mod plan;
pub mod progress;
pub mod report;
pub mod scan;
pub mod store;
pub mod urls;
pub mod util;
pub mod verify;
pub mod viewer;

pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
