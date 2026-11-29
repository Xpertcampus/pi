//! pi-tui (`packages/tui/src`) in Rust: the one TUI library the front door uses (ADR-017). It folds the copies the
//! unit crates keep (`// shared with <crate>` in each module) and adds what the recordings could not hold: real
//! components behind a [`tui::Component`] trait, the render scheduler, the event loop and the process terminal.

#![forbid(unsafe_code)]

pub mod alt_screen;
pub mod autocomplete;
pub mod capabilities;
pub mod colors;
pub mod components;
pub mod editor;
pub mod js;
pub mod keys;
pub mod layout;
pub mod main_screen;
pub mod markdown;
pub mod program_status;
pub mod runtime;
pub mod stdin_buffer;
pub mod terminal;
pub mod terminal_colors;
pub mod tui;
mod utf16;
pub mod utils;
