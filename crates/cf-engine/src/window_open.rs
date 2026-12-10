//! Steps shared by every "open a new window for this app" restore: find the
//! window that just appeared, and move it to its saved position.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use cf_core::geometry::placement_for;
use cf_core::{DisplayState, MonitorInfo, Rect, WindowState};
use cf_windows::DiscoveredWindow;

use crate::{window_app_id, Budget, Desktop, PlaceError};

/// Target rectangle for `saved` on the current `monitors`.
pub(crate) fn resolved_target(saved: &WindowState, monitors: &[MonitorInfo]) -> Rect {
    if monitors.is_empty() {
        saved.rect
    } else {
        placement_for(&saved.rect, saved.monitor_id.as_deref(), monitors).unwrap_or(saved.rect)
    }
}

/// Move `hwnd` to where `saved` was, falling back to an available monitor if
/// the original one is gone.
pub(crate) fn place_saved(
    desktop: &dyn Desktop,
    hwnd: isize,
    saved: &WindowState,
    monitors: &[MonitorInfo],
) -> Result<(), PlaceError> {
    let target = resolved_target(saved, monitors);
    let placed = desktop.place(hwnd, target, saved.display_state);
    if placed.is_ok() {
        desktop.placed(saved, hwnd);
    }
    placed
}

/// Longest wait before a new window is put in place a second time.
const RECHECK_MAX: Duration = Duration::from_millis(750);

/// A window put in place the moment it appeared, to be put there once more.
///
/// Browsers and VS Code size and position a new window themselves just after
/// creating it, which can undo a placement made the instant it appeared. The
/// window is placed at once, so it is where it belongs as early as possible,
/// and placed again when `due`; if the app didn't move it, nothing visible
/// happens. Rechecks don't hold anything up: other windows open meanwhile.
#[derive(Debug, Clone)]
pub(crate) struct Recheck {
    pub hwnd: isize,
    pub saved: WindowState,
    /// Target rectangle resolved against the current monitor layout.
    pub target: Rect,
    pub due: Instant,
    /// When it was first put in place.
    pub placed_at: Instant,
    /// Where it was the last time the desktop was looked at.
    pub last_seen: Option<Rect>,
    /// Display state the last time the desktop was looked at.
    pub last_state: Option<DisplayState>,
    /// When it was last seen moving, in ms after it was first put in place.
    pub moved_ms: Option<u64>,
}

impl Recheck {
    /// Note where the window is now, and whether it moved since the last look.
    pub(crate) fn look(&mut self, windows: &[DiscoveredWindow], now: Instant) {
        let Some(w) = windows.iter().find(|w| w.hwnd == self.hwnd) else {
            return;
        };
        if self.last_seen.is_some_and(|seen| seen != w.rect) {
            self.moved_ms = Some(now.duration_since(self.placed_at).as_millis() as u64);
        }
        self.last_seen = Some(w.rect);
        self.last_state = Some(w.display_state);
    }

    /// Whether the window is already observed at its target rect and state,
    /// so placing it again would be a redundant synchronous OS call.
    pub(crate) fn is_already_in_place(&self) -> bool {
        self.last_seen == Some(self.target) && self.last_state == Some(self.saved.display_state)
    }
}

/// Put a window that has just appeared in its saved place now, and schedule
/// it to be placed once more after `settle` (at most [`RECHECK_MAX`]).
pub(crate) fn place_new(
    desktop: &dyn Desktop,
    hwnd: isize,
    saved: &WindowState,
    monitors: &[MonitorInfo],
    settle: Duration,
    rechecks: &mut Vec<Recheck>,
) -> Result<(), PlaceError> {
    let target = resolved_target(saved, monitors);
    let placed = desktop.place(hwnd, target, saved.display_state);
    if placed.is_ok() {
        desktop.placed(saved, hwnd);
        let now = Instant::now();
        rechecks.push(Recheck {
            hwnd,
            saved: saved.clone(),
            target,
            due: now + settle.min(RECHECK_MAX),
            placed_at: now,
            last_seen: None,
            last_state: None,
            moved_ms: None,
        });
    }
    placed
}

/// Wait up to `wait` for a window of `app_id` that is not in `known` (the
/// windows that existed before we asked for a new one). Returns its handle
/// as soon as it appears.
///
/// `meanwhile` runs between looks, so other applications that have finished
/// opening are put in place while this one is still on its way.
pub(crate) fn wait_for_new_window(
    desktop: &dyn Desktop,
    app_id: &str,
    known: &HashSet<isize>,
    wait: Duration,
    budget: &Budget,
    meanwhile: &mut dyn FnMut(),
) -> Option<isize> {
    let deadline = Instant::now() + wait;
    let mut poll = Duration::from_millis(25);
    loop {
        if budget.cancelled() {
            return None;
        }
        let found = desktop.windows().ok().and_then(|ws| {
            ws.iter()
                .find(|w| window_app_id(w).as_deref() == Some(app_id) && !known.contains(&w.hwnd))
                .map(|w| w.hwnd)
        });
        if found.is_some() {
            return found;
        }
        let now = Instant::now();
        if now >= deadline || budget.cancelled() {
            return None;
        }
        meanwhile();
        if budget.cancelled() {
            return None;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return None;
        }
        std::thread::sleep(poll.min(remaining));
        poll = (poll * 2).min(crate::POLL_MAX);
    }
}
