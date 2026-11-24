//! Koharu's Tauri-managed application state, commands, and lifecycle.

mod app;
mod commands;
mod shortcuts;

pub use app::run;
pub use commands::bindings;
pub use shortcuts::ShortcutsConfig;
