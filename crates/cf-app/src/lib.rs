//! Application services: capture, restore sessions, desktop shortcuts, icons,
//! maintenance and logging. The `contextflow` CLI, the windowless launcher and
//! the desktop app are thin front ends over this crate.

pub mod auto_backup;
pub mod autosave;
pub mod capture;
pub mod commands;
pub mod display;
pub mod display_watch;
pub mod edit;
pub mod health;
pub mod icons;
pub mod logging;
pub mod maintenance;
mod missing;
pub mod park;
pub mod pictures;
pub mod put_away;
pub mod return_note;
pub mod same_windows;
pub mod seal;
pub mod search;
pub mod service;
pub mod session;
pub mod shortcut;
pub mod terminal_hook;
pub mod trust;
pub mod workspace;
