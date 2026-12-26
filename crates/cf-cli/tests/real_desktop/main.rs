//! ContextFlow on a real Windows desktop: save three programs' windows, close
//! them, start ContextFlow again, restore, and measure where the windows are.
//!
//! Safety: this opens, moves and closes real windows, so `main` does nothing
//! unless it is asked for by name *and* runs on a GitHub runner. A plain
//! `cargo test` on someone's PC only prints that it was skipped.
//!
//! * Every command is a new `contextflow` process with its own temporary
//!   database and config, so nothing is remembered in memory between saving
//!   and restoring.
//! * The windows are measured here with plain Win32 calls, not with
//!   ContextFlow's own window code, so a mistake there can't hide itself.
//! * Copies of this program, under made-up names, are the windows.

// No console: a copy started as a test window must show only that window.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod browsers;
#[cfg(windows)]
mod check;
#[cfg(windows)]
mod desk;
#[cfg(windows)]
mod programs;
#[cfg(windows)]
mod run;

#[cfg(windows)]
fn main() {
    if app::run_as_test_window() {
        return;
    }
    let asked = std::env::var("CONTEXTFLOW_REAL_DESKTOP").is_ok_and(|v| v == "1");
    let runner = std::env::var("GITHUB_ACTIONS").is_ok_and(|v| v == "true");
    if !(asked && runner) {
        println!("real_desktop: skipped (it moves real windows; only for a GitHub runner)");
        return;
    }
    std::process::exit(run::all());
}

#[cfg(not(windows))]
fn main() {
    println!("real_desktop: skipped (Windows only)");
}
