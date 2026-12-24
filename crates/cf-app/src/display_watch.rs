//! Automatic layout recovery when the connected screens change.
//!
//! All decision logic lives in [`DisplayWatcher`], a pure state machine driven
//! by an injected monotonic clock (`Instant`) and an [`Environment`] snapshot,
//! so tests need no real monitors, no real windows, and no sleeping.

use std::time::{Duration, Instant};

use cf_core::{DisplayState, MonitorInfo, Rect};
use cf_storage::Database;

use crate::display::{matching_version, same_setup, LOOKBACK};

/// Wait after the last display-change event before recording the post-change
/// window positions (gives Windows and DPI-aware apps a moment to settle).
pub const BASELINE_DELAY: Duration = Duration::from_millis(500);

/// How long screens must stay unchanged after the last display-change event
/// before open windows are put back.
pub const SETTLE_DELAY: Duration = Duration::from_secs(3);

/// How long after a run finishes a trailing display event for the same monitor
/// setup is ignored, so a run can never trigger itself or loop.
pub const COOLDOWN: Duration = Duration::from_secs(2);

/// Upper bound for the database autosave-pause lease during settling/recovery;
/// cleared immediately once settling or recovery ends.
pub const AUTOSAVE_PAUSE_LEASE: Duration = Duration::from_secs(30);

/// One open window's identity, position and state, used to detect whether the
/// user moved windows while waiting for the screens to settle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowSnapshot {
    pub hwnd: isize,
    pub process_id: u32,
    pub rect: Rect,
    pub display_state: DisplayState,
}

/// Whether any window present in both `before` and `after` changed its position,
/// size, or minimized/maximized state. Windows that appeared or closed in
/// between (such as system toasts) are ignored.
pub fn windows_moved(before: &[WindowSnapshot], after: &[WindowSnapshot]) -> bool {
    for a in after {
        if let Some(b) = before
            .iter()
            .find(|b| b.hwnd == a.hwnd && b.process_id == a.process_id)
        {
            if b.rect != a.rect || b.display_state != a.display_state {
                return true;
            }
        }
    }
    false
}

/// Everything [`DisplayWatcher::poll`] needs about the desktop and workspace.
#[derive(Debug, Clone)]
pub struct Environment {
    /// Whether "Put windows back when screens change" is turned on.
    pub enabled: bool,
    /// Active non-archived workspace id, if any.
    pub active_workspace: Option<String>,
    /// Whether the active workspace is approved (trusted).
    pub workspace_trusted: bool,
    /// Snapshot version whose saved monitors fit `monitors`, if any.
    pub matching_version: Option<u32>,
    /// Whether another restore is currently running.
    pub restore_running: bool,
    /// Whether a capture/save is currently running.
    pub save_running: bool,
    /// Whether the screen is locked or on a secure desktop.
    pub screen_locked: bool,
    /// Whether this is a Remote Desktop (RDP) or shadowed session.
    pub remote_session: bool,
    /// Whether the user is currently dragging/resizing a window or holding a mouse button.
    pub user_dragging: bool,
    /// Monitors connected right now.
    pub monitors: Vec<MonitorInfo>,
    /// Top-level windows open right now (excluding ContextFlow itself).
    pub windows: Vec<WindowSnapshot>,
}

/// What the host should do next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Nothing to do right now.
    None,
    /// Sleep until this instant (or the next event), then call [`DisplayWatcher::poll`].
    WaitUntil(Instant),
    /// Run a layout-only, no-focus restore for this workspace and version, then
    /// call [`DisplayWatcher::finish_restore`].
    Restore { workspace: String, version: u32 },
}

/// Why a settled display change did not run a restore.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    Disabled,
    ScreenLocked,
    RemoteSession,
    RestoreInProgress,
    SaveInProgress,
    UserDragging,
    UserMovedWindows,
    EmptyMonitors,
    NoActiveWorkspace,
    WorkspaceChanged,
    UntrustedWorkspace,
    NoMatchingLayout,
}

#[derive(Debug, Clone)]
struct Baseline {
    captured_at: Instant,
    monitors: Vec<MonitorInfo>,
    windows: Vec<WindowSnapshot>,
    workspace: Option<String>,
}

#[derive(Debug)]
enum State {
    Idle {
        cooldown: Option<(Instant, Vec<MonitorInfo>)>,
    },
    Settling {
        last_event: Instant,
        baseline: Option<Baseline>,
    },
    Recovering {
        monitors: Vec<MonitorInfo>,
    },
}

/// Pure state machine deciding when to run layout-only recovery after screens change.
#[derive(Debug)]
pub struct DisplayWatcher {
    baseline_delay: Duration,
    settle_delay: Duration,
    cooldown: Duration,
    state: State,
    last_skip: Option<SkipReason>,
}

impl Default for DisplayWatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl DisplayWatcher {
    pub fn new() -> Self {
        Self::with_delays(BASELINE_DELAY, SETTLE_DELAY, COOLDOWN)
    }

    pub fn with_delays(
        baseline_delay: Duration,
        settle_delay: Duration,
        cooldown: Duration,
    ) -> Self {
        Self {
            baseline_delay,
            settle_delay: settle_delay.max(baseline_delay),
            cooldown,
            state: State::Idle { cooldown: None },
            last_skip: None,
        }
    }

    /// True while a display change is settling or a layout recovery is running:
    /// automatic saves must not record the scrambled desktop during this window.
    pub fn is_autosave_paused(&self) -> bool {
        matches!(
            self.state,
            State::Settling { .. } | State::Recovering { .. }
        )
    }

    /// The next instant [`poll`](Self::poll) should be called, if settling.
    pub fn next_deadline(&self) -> Option<Instant> {
        match &self.state {
            State::Settling {
                last_event,
                baseline: None,
            } => Some(*last_event + self.baseline_delay),
            State::Settling {
                last_event,
                baseline: Some(base),
            } => {
                let quiet = self.settle_delay.saturating_sub(self.baseline_delay);
                Some((*last_event + self.settle_delay).max(base.captured_at + quiet))
            }
            _ => None,
        }
    }

    /// Reason the most recent settled display change was skipped, if any.
    pub fn last_skip(&self) -> Option<SkipReason> {
        self.last_skip
    }

    /// Record a display-change or wake-from-sleep event at `now`.
    /// Bursts of events collapse into a single settle window.
    pub fn on_display_change(
        &mut self,
        now: Instant,
        enabled: bool,
        current_monitors: &[MonitorInfo],
    ) -> Action {
        if !enabled {
            self.last_skip = Some(SkipReason::Disabled);
            return Action::None;
        }
        match &self.state {
            State::Recovering { .. } => return Action::None,
            State::Idle {
                cooldown: Some((until, prev)),
            } if now < *until && same_setup(prev, current_monitors) => {
                return Action::None;
            }
            _ => {}
        }
        self.last_skip = None;
        self.state = State::Settling {
            last_event: now,
            baseline: None,
        };
        Action::WaitUntil(now + self.baseline_delay)
    }

    /// Call when the user turns the setting off so any pending settle ends at once.
    pub fn on_disabled(&mut self) {
        if matches!(self.state, State::Settling { .. }) {
            self.state = State::Idle { cooldown: None };
            self.last_skip = Some(SkipReason::Disabled);
        }
    }

    /// Advance the state machine at `now` with the current desktop environment.
    pub fn poll(&mut self, now: Instant, env: &Environment) -> Action {
        let State::Settling {
            last_event,
            baseline,
        } = &mut self.state
        else {
            return Action::None;
        };

        if !env.enabled {
            return self.skip(SkipReason::Disabled);
        }

        let quiet_window = self.settle_delay.saturating_sub(self.baseline_delay);

        // Phase 1: wait for `baseline_delay` after the last event, then snapshot
        // the post-change monitor and window positions.
        if baseline.is_none() {
            let baseline_at = *last_event + self.baseline_delay;
            if now < baseline_at {
                return Action::WaitUntil(baseline_at);
            }
            if env.user_dragging {
                return self.skip(SkipReason::UserDragging);
            }
            let captured = Baseline {
                captured_at: now,
                monitors: env.monitors.clone(),
                windows: env.windows.clone(),
                workspace: env.active_workspace.clone(),
            };
            let settle_at = (*last_event + self.settle_delay).max(now + quiet_window);
            *baseline = Some(captured);
            return Action::WaitUntil(settle_at);
        }

        // Phase 2: wait for screens and windows to remain steady until `settle_at`.
        let base = baseline.as_ref().expect("checked above");
        if env.user_dragging {
            return self.skip(SkipReason::UserDragging);
        }
        if !same_setup(&base.monitors, &env.monitors) {
            // Monitors changed again without a new event yet: keep settling.
            *last_event = now;
            *baseline = None;
            return Action::WaitUntil(now + self.baseline_delay);
        }

        let settle_at = (*last_event + self.settle_delay).max(base.captured_at + quiet_window);
        if now < settle_at {
            return Action::WaitUntil(settle_at);
        }

        // Settled: check every safety condition before touching any window.
        if env.screen_locked {
            return self.skip(SkipReason::ScreenLocked);
        }
        if env.remote_session {
            return self.skip(SkipReason::RemoteSession);
        }
        if env.restore_running {
            return self.skip(SkipReason::RestoreInProgress);
        }
        if env.save_running {
            return self.skip(SkipReason::SaveInProgress);
        }
        if windows_moved(&base.windows, &env.windows) {
            return self.skip(SkipReason::UserMovedWindows);
        }
        if env.monitors.is_empty() {
            return self.skip(SkipReason::EmptyMonitors);
        }
        let Some(workspace) = env.active_workspace.clone() else {
            return self.skip(SkipReason::NoActiveWorkspace);
        };
        if base.workspace.as_deref() != Some(workspace.as_str()) {
            return self.skip(SkipReason::WorkspaceChanged);
        }
        if !env.workspace_trusted {
            return self.skip(SkipReason::UntrustedWorkspace);
        }
        let Some(version) = env.matching_version else {
            return self.skip(SkipReason::NoMatchingLayout);
        };

        self.last_skip = None;
        self.state = State::Recovering {
            monitors: env.monitors.clone(),
        };
        Action::Restore { workspace, version }
    }

    /// Call once the restore triggered by [`Action::Restore`] finishes.
    pub fn finish_restore(&mut self, now: Instant) {
        if let State::Recovering { monitors } = &self.state {
            let monitors = monitors.clone();
            self.state = State::Idle {
                cooldown: Some((now + self.cooldown, monitors)),
            };
        }
    }

    fn skip(&mut self, reason: SkipReason) -> Action {
        self.state = State::Idle { cooldown: None };
        self.last_skip = Some(reason);
        Action::None
    }
}

/// Active workspace details resolved from the database for [`Environment`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveWorkspaceLayout {
    pub workspace_id: String,
    pub trusted: bool,
    pub matching_version: Option<u32>,
}

/// Look up the active non-archived workspace, whether it is approved, and which
/// saved snapshot version matches `current_monitors` (if any).
///
/// A pinned version always wins: if the workspace is pinned, only the pinned
/// version is checked against `current_monitors`.
pub fn active_workspace_layout(
    db: &Database,
    current_monitors: &[MonitorInfo],
) -> Option<ActiveWorkspaceLayout> {
    let active_id = db.active_context().ok().flatten()?;
    let ctx = db.find_context(&active_id.to_string()).ok()?;
    if ctx.is_archived {
        return None;
    }
    let trusted = db.is_trusted(ctx.id).unwrap_or(false);
    let matching = if !trusted || current_monitors.is_empty() {
        None
    } else if let Ok(Some(pinned)) = db.pinned_version(ctx.id) {
        db.get_snapshot(ctx.id, Some(pinned))
            .ok()
            .filter(|s| same_setup(&s.payload.monitors, current_monitors))
            .map(|s| s.version)
    } else {
        let candidates: Vec<(u32, Vec<MonitorInfo>)> = db
            .list_snapshots(ctx.id)
            .unwrap_or_default()
            .iter()
            .take(LOOKBACK)
            .filter_map(|s| {
                db.get_snapshot(ctx.id, Some(s.version))
                    .ok()
                    .map(|full| (s.version, full.payload.monitors))
            })
            .collect();
        matching_version(&candidates, current_monitors)
    };
    Some(ActiveWorkspaceLayout {
        workspace_id: ctx.id.to_string(),
        trusted,
        matching_version: matching,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cf_core::{CaptureStatus, SnapshotPayload};

    fn screen(id: &str, x: i32, w: i32, primary: bool) -> MonitorInfo {
        let rect = Rect {
            x,
            y: 0,
            width: w,
            height: 1080,
        };
        MonitorInfo {
            id: id.into(),
            primary,
            rect,
            work_area: rect,
            dpi: None,
        }
    }

    fn laptop() -> Vec<MonitorInfo> {
        vec![screen("LAPTOP", 0, 1920, true)]
    }

    fn docked() -> Vec<MonitorInfo> {
        vec![
            screen("LAPTOP", 0, 1920, false),
            screen("DELL", 1920, 2560, true),
        ]
    }

    fn win(hwnd: isize, x: i32) -> WindowSnapshot {
        WindowSnapshot {
            hwnd,
            process_id: hwnd as u32 + 100,
            rect: Rect {
                x,
                y: 0,
                width: 800,
                height: 600,
            },
            display_state: DisplayState::Normal,
        }
    }

    fn ready_env() -> Environment {
        Environment {
            enabled: true,
            active_workspace: Some("ws-1".into()),
            workspace_trusted: true,
            matching_version: Some(8),
            restore_running: false,
            save_running: false,
            screen_locked: false,
            remote_session: false,
            user_dragging: false,
            monitors: docked(),
            windows: vec![win(1, 50), win(2, 100)],
        }
    }

    #[test]
    fn off_by_default_does_nothing_and_does_not_pause_autosave() {
        let mut w = DisplayWatcher::new();
        let t0 = Instant::now();
        assert_eq!(w.on_display_change(t0, false, &docked()), Action::None);
        assert!(!w.is_autosave_paused());
        assert_eq!(w.next_deadline(), None);
        assert_eq!(w.last_skip(), Some(SkipReason::Disabled));
    }

    #[test]
    fn burst_of_events_collapses_into_one_restore_after_settling() {
        let mut w = DisplayWatcher::new();
        let t0 = Instant::now();
        let env = ready_env();

        // Dock reports several rapid changes over 1.2 s.
        assert_eq!(
            w.on_display_change(t0, true, &laptop()),
            Action::WaitUntil(t0 + BASELINE_DELAY)
        );
        assert!(w.is_autosave_paused());
        assert_eq!(
            w.on_display_change(t0 + Duration::from_millis(400), true, &docked()),
            Action::WaitUntil(t0 + Duration::from_millis(400) + BASELINE_DELAY)
        );
        let t_last = t0 + Duration::from_millis(1200);
        assert_eq!(
            w.on_display_change(t_last, true, &docked()),
            Action::WaitUntil(t_last + BASELINE_DELAY)
        );

        // Before baseline delay: still waiting.
        assert_eq!(
            w.poll(t_last + Duration::from_millis(200), &env),
            Action::WaitUntil(t_last + BASELINE_DELAY)
        );

        // At baseline delay: captures baseline, waits until full settle.
        assert_eq!(
            w.poll(t_last + BASELINE_DELAY, &env),
            Action::WaitUntil(t_last + SETTLE_DELAY)
        );
        assert!(w.is_autosave_paused());

        // Still before settle: does not fire early.
        assert_eq!(
            w.poll(t_last + SETTLE_DELAY - Duration::from_millis(1), &env),
            Action::WaitUntil(t_last + SETTLE_DELAY)
        );

        // At settle deadline: fires once.
        assert_eq!(
            w.poll(t_last + SETTLE_DELAY, &env),
            Action::Restore {
                workspace: "ws-1".into(),
                version: 8,
            }
        );
        assert!(
            w.is_autosave_paused(),
            "autosave stays paused while recovery runs"
        );

        // Another poll while recovering does not loop or re-fire.
        assert_eq!(
            w.poll(t_last + SETTLE_DELAY + Duration::from_secs(1), &env),
            Action::None
        );

        // Finish restore: autosave pause ends, and no further run fires on its own.
        let t_done = t_last + SETTLE_DELAY + Duration::from_millis(200);
        w.finish_restore(t_done);
        assert!(!w.is_autosave_paused());
        assert_eq!(w.poll(t_done + Duration::from_secs(10), &env), Action::None);
    }

    #[test]
    fn self_triggered_event_during_run_or_cooldown_never_loops() {
        let mut w = DisplayWatcher::new();
        let t0 = Instant::now();
        let env = ready_env();

        w.on_display_change(t0, true, &docked());
        w.poll(t0 + BASELINE_DELAY, &env);
        assert!(matches!(
            w.poll(t0 + SETTLE_DELAY, &env),
            Action::Restore { .. }
        ));

        // Event arriving while recovery is running is ignored.
        assert_eq!(
            w.on_display_change(
                t0 + SETTLE_DELAY + Duration::from_millis(50),
                true,
                &docked()
            ),
            Action::None
        );

        let t_done = t0 + SETTLE_DELAY + Duration::from_millis(100);
        w.finish_restore(t_done);

        // Trailing event for the same monitor setup within cooldown is ignored.
        assert_eq!(
            w.on_display_change(t_done + Duration::from_millis(500), true, &docked()),
            Action::None
        );

        // A genuinely different monitor setup (immediate undock) is accepted right away.
        assert!(matches!(
            w.on_display_change(t_done + Duration::from_millis(600), true, &laptop()),
            Action::WaitUntil(_)
        ));
    }

    #[test]
    fn skips_when_no_active_workspace_untrusted_or_no_matching_layout() {
        let run_case = |mutate: fn(&mut Environment)| -> (Action, Option<SkipReason>, bool) {
            let mut w = DisplayWatcher::new();
            let t0 = Instant::now();
            let mut env = ready_env();
            mutate(&mut env);
            w.on_display_change(t0, true, &env.monitors);
            w.poll(t0 + BASELINE_DELAY, &env);
            let act = w.poll(t0 + SETTLE_DELAY, &env);
            (act, w.last_skip(), w.is_autosave_paused())
        };

        assert_eq!(
            run_case(|e| e.active_workspace = None),
            (Action::None, Some(SkipReason::NoActiveWorkspace), false)
        );
        assert_eq!(
            run_case(|e| e.workspace_trusted = false),
            (Action::None, Some(SkipReason::UntrustedWorkspace), false)
        );
        assert_eq!(
            run_case(|e| e.matching_version = None),
            (Action::None, Some(SkipReason::NoMatchingLayout), false)
        );
    }

    #[test]
    fn skips_when_busy_locked_or_remote() {
        let run_case = |mutate: fn(&mut Environment)| -> (Action, Option<SkipReason>, bool) {
            let mut w = DisplayWatcher::new();
            let t0 = Instant::now();
            let mut env = ready_env();
            mutate(&mut env);
            w.on_display_change(t0, true, &env.monitors);
            w.poll(t0 + BASELINE_DELAY, &env);
            let act = w.poll(t0 + SETTLE_DELAY, &env);
            (act, w.last_skip(), w.is_autosave_paused())
        };

        assert_eq!(
            run_case(|e| e.restore_running = true),
            (Action::None, Some(SkipReason::RestoreInProgress), false)
        );
        assert_eq!(
            run_case(|e| e.save_running = true),
            (Action::None, Some(SkipReason::SaveInProgress), false)
        );
        assert_eq!(
            run_case(|e| e.screen_locked = true),
            (Action::None, Some(SkipReason::ScreenLocked), false)
        );
        assert_eq!(
            run_case(|e| e.remote_session = true),
            (Action::None, Some(SkipReason::RemoteSession), false)
        );
    }

    #[test]
    fn skips_when_user_is_dragging_or_moved_windows_since_change() {
        // User moves window 1 between baseline and settle.
        let mut w = DisplayWatcher::new();
        let t0 = Instant::now();
        let env_before = ready_env();
        w.on_display_change(t0, true, &env_before.monitors);
        w.poll(t0 + BASELINE_DELAY, &env_before);

        let mut env_after = env_before.clone();
        env_after.windows = vec![win(1, 420), win(2, 100)];
        assert_eq!(w.poll(t0 + SETTLE_DELAY, &env_after), Action::None);
        assert_eq!(w.last_skip(), Some(SkipReason::UserMovedWindows));
        assert!(!w.is_autosave_paused());

        // A transient toast appearing or disappearing does not count as moving windows.
        let mut w2 = DisplayWatcher::new();
        w2.on_display_change(t0, true, &env_before.monitors);
        w2.poll(t0 + BASELINE_DELAY, &env_before);
        let mut env_toast = env_before.clone();
        env_toast.windows.push(win(99, 1500));
        assert!(matches!(
            w2.poll(t0 + SETTLE_DELAY, &env_toast),
            Action::Restore { .. }
        ));

        // User actively dragging at baseline or settle aborts immediately.
        let mut w3 = DisplayWatcher::new();
        let mut env_drag = ready_env();
        env_drag.user_dragging = true;
        w3.on_display_change(t0, true, &env_drag.monitors);
        assert_eq!(w3.poll(t0 + BASELINE_DELAY, &env_drag), Action::None);
        assert_eq!(w3.last_skip(), Some(SkipReason::UserDragging));
    }

    #[test]
    fn silent_monitor_change_mid_settle_restarts_wait() {
        let mut w = DisplayWatcher::new();
        let t0 = Instant::now();
        let mut env = ready_env();
        env.monitors = laptop();
        w.on_display_change(t0, true, &laptop());
        w.poll(t0 + BASELINE_DELAY, &env);

        // Monitors finish switching to docked right before settle ends.
        let t1 = t0 + SETTLE_DELAY - Duration::from_millis(200);
        env.monitors = docked();
        assert_eq!(w.poll(t1, &env), Action::WaitUntil(t1 + BASELINE_DELAY));
        assert_eq!(
            w.poll(t1 + BASELINE_DELAY, &env),
            Action::WaitUntil(t1 + SETTLE_DELAY)
        );
        assert_eq!(
            w.poll(t1 + SETTLE_DELAY, &env),
            Action::Restore {
                workspace: "ws-1".into(),
                version: 8,
            }
        );
    }

    #[test]
    fn active_workspace_layout_checks_trust_pin_and_matching_monitors() {
        let mut db = Database::open_in_memory().unwrap();
        let ws = db.create_context("Work", None).unwrap();
        let snap_on = |monitors: Vec<MonitorInfo>| SnapshotPayload {
            monitors,
            ..Default::default()
        };
        let v1 = db
            .create_snapshot(ws.id, snap_on(docked()), CaptureStatus::Complete)
            .unwrap()
            .version;
        let v2 = db
            .create_snapshot(ws.id, snap_on(laptop()), CaptureStatus::Complete)
            .unwrap()
            .version;

        // No active workspace.
        assert_eq!(active_workspace_layout(&db, &docked()), None);

        db.set_active_context(Some(ws.id)).unwrap();
        let found = active_workspace_layout(&db, &docked()).unwrap();
        assert!(found.trusted);
        assert_eq!(found.matching_version, Some(v1));

        let on_laptop = active_workspace_layout(&db, &laptop()).unwrap();
        assert_eq!(on_laptop.matching_version, Some(v2));

        let other = vec![screen("TV", 0, 3840, true)];
        let on_tv = active_workspace_layout(&db, &other).unwrap();
        assert_eq!(on_tv.matching_version, None);

        // Pinned version wins: v1 (docked) pinned -> laptop no longer matches.
        db.set_pinned_version(ws.id, Some(v1)).unwrap();
        assert_eq!(
            active_workspace_layout(&db, &laptop())
                .unwrap()
                .matching_version,
            None
        );
        assert_eq!(
            active_workspace_layout(&db, &docked())
                .unwrap()
                .matching_version,
            Some(v1)
        );

        // Untrusted workspace reports trusted = false and no matching version.
        db.set_trusted(ws.id, false).unwrap();
        let untrusted = active_workspace_layout(&db, &docked()).unwrap();
        assert!(!untrusted.trusted);
        assert_eq!(untrusted.matching_version, None);
    }
}
