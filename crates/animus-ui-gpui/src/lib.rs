//! Native GPUI desktop command workbench for Animus.
//!
//! Directly reuses [`animus_protocol`] strongly-typed contracts to eliminate
//! Rust<->Go drift and surface every hidden daemon state as a 120fps visual
//! workbench adhering to the `know-suxi` v2 engineering and UI/UX constitution.

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

pub mod app;
pub mod client;
pub mod command_palette;
pub mod components;
#[cfg(test)]
pub mod demo_snapshot;
pub mod state;
pub mod text_util;
pub mod theme;
pub mod views;
