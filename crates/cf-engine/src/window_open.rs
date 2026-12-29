//! Steps shared by every "open a new window for this app" restore: find the
//! window that just appeared, and move it to its saved position.

use std::time::{Duration, Instant};

use cf_core::geometry::placement_for;
use cf_core::{DisplayState, MonitorInfo, Rect, WindowState};
use cf_windows::DiscoveredWindow;

use crate::{Desktop, PlaceError};

/// How one window in a multi-window sequence (browser or editor) is launched.
pub(crate) enum LaunchAction {
    Browser {
        exe: String,
        profile: Option<String>,
        urls: Vec<String>,
        pinned: Vec<String>,
        groups: Vec<cf_browser::request::GroupRequest>,
    },
    Editor {
        exe: String,
        args: Vec<String>,
        env: Vec<(String, String)>,
    },
}

/// One planned window-open step for a browser or editor.
pub(crate) struct WindowJob<'a> {
    pub action: LaunchAction,
    pub saved: Option<(usize, &'a WindowState)>,
    pub wait: Duration,
    /// Human description for timeout messages ("a window with 3 tab(s)").
    pub what: String,
    /// Program kind for error messages ("browser", "VS Code").
    pub label: &'static str,
    /// Number of tabs or items counted toward `TabRestore::tabs_opened` on launch.
    pub item_count: usize,
    /// Progress line emitted right before launching this window.
    pub launch_log: String,
    /// Prefix for launch errors ("could not open a window with 3 tab(s)").
    pub launch_err_prefix: String,
}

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

/// Longest wait before a new window is put in place a second time (used if the
/// window moved after initial placement or could not be observed in place).
pub(crate) const RECHECK_MAX: Duration = Duration::from_millis(750);

/// Quiet period after which a window that stayed at its exact target rect and
/// display state is considered settled without waiting out [`RECHECK_MAX`].
pub(crate) const RECHECK_QUIET: Duration = Duration::from_millis(250);

/// A window put in place the moment it appeared, watched briefly in case its
/// app moves it right afterwards.
///
/// Browsers and VS Code sometimes size and position a new window themselves
/// just after creating it, which can undo a placement made the instant it
/// appeared. If the window stays at its exact target rect and display state
/// for [`RECHECK_QUIET`], it is considered settled early (saving ~500 ms per
/// restore); if the app moves it, it waits up to [`RECHECK_MAX`] and is put
/// back into place.
#[derive(Debug, Clone)]
pub(crate) struct Recheck {
    pub hwnd: isize,
    pub saved: WindowState,
    /// Target rectangle resolved against the current monitor layout.
    pub target: Rect,
    /// Upper-bound deadline (`placed_at + settle.min(RECHECK_MAX)`).
    pub due: Instant,
    /// Quiet period required when the window remains untouched at `target`.
    pub quiet: Duration,
    /// When it was first put in place.
    pub placed_at: Instant,
    /// Last time the window's rect/state changed (or `placed_at` initially).
    pub last_change: Instant,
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
        let rect_moved = self.last_seen.is_some_and(|seen| seen != w.rect);
        let state_changed = self.last_state.is_some_and(|s| s != w.display_state);
        if rect_moved {
            self.moved_ms = Some(now.duration_since(self.placed_at).as_millis() as u64);
        }
        if rect_moved || state_changed {
            self.last_change = now;
        }
        self.last_seen = Some(w.rect);
        self.last_state = Some(w.display_state);
    }

    /// Whether the window is already observed at its target rect and state,
    /// so placing it again would be a redundant synchronous OS call.
    pub(crate) fn is_already_in_place(&self) -> bool {
        self.last_seen == Some(self.target) && self.last_state == Some(self.saved.display_state)
    }

    /// Earliest instant this recheck can finish (quiet early-exit if untouched
    /// at `target`, otherwise the upper-bound `due`).
    pub(crate) fn ready_at(&self) -> Instant {
        if self.is_already_in_place() {
            (self.last_change + self.quiet).min(self.due)
        } else {
            self.due
        }
    }

    /// Whether this recheck is ready to resolve now.
    pub(crate) fn is_ready(&self, now: Instant) -> bool {
        now >= self.ready_at()
    }
}

/// Put a window that has just appeared in its saved place now, and schedule
/// it to be watched for up to `settle.min(RECHECK_MAX)`.
pub(crate) fn place_new(
    desktop: &dyn Desktop,
    hwnd: isize,
    saved: &WindowState,
    monitors: &[MonitorInfo],
    settle: Duration,
    rechecks: &mut Vec<Recheck>,
) -> Result<(), PlaceError> {
    let target = resolved_target(saved, monitors);
    desktop.came_back(saved, hwnd);
    let placed = desktop.place(hwnd, target, saved.display_state);
    if placed.is_ok() {
        desktop.placed(saved, hwnd);
        let now = Instant::now();
        rechecks.push(Recheck {
            hwnd,
            saved: saved.clone(),
            target,
            due: now + settle.min(RECHECK_MAX),
            quiet: settle.min(RECHECK_QUIET),
            placed_at: now,
            last_change: now,
            last_seen: None,
            last_state: None,
            moved_ms: None,
        });
    }
    placed
}
