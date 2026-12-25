//! Automatic layout recovery when the connected screens change.
//!
//! All decision logic lives in [`DisplayWatcher`], a pure state machine driven
//! by an injected monotonic clock (`Instant`) and an [`Environment`] snapshot,
//! so tests need no real monitors, no real windows, and no sleeping.

use std::time::{Duration, Instant};

use cf_core::{DisplayState, MonitorInfo, Rect};
use cf_storage::Database;

use crate::display::same_setup;

/// Wait after the last display-change event before recording the post-change
/// window positions (gives Windows and DPI-aware apps a moment to settle).
pub const BASELINE_DELAY: Duration = Duration::from_millis(500);

/// How long screens must stay unchanged after the last display-change event
/// before open windows are put back.
pub const SETTLE_DELAY: Duration = Duration::from_secs(3);

/// Extra quiet period to wait after windows move on their own without user input.
pub const WINDOW_QUIET_DELAY: Duration = Duration::from_secs(1);

/// Maximum wait after the last display-change event when windows keep moving
/// without user input, after which recovery proceeds anyway.
pub const MAX_SETTLE_WAIT: Duration = Duration::from_secs(10);

/// How long after a run finishes a trailing display event for the same monitor
/// setup is ignored, so a run can never trigger itself or loop.
pub const COOLDOWN: Duration = Duration::from_secs(2);

/// How often to refresh the in-memory steady picture of window positions while
/// idle and enabled (nothing written to disk).
pub const STEADY_REFRESH: Duration = Duration::from_secs(60);

/// Upper bound for the database background-checkpoint pause lease during
/// settling/recovery; kept well above [`MAX_SETTLE_WAIT`] and cleared
/// immediately once settling or recovery ends.
pub const AUTOSAVE_PAUSE_LEASE: Duration = Duration::from_secs(30);

/// One open window's identity, position and state, used to detect whether the
/// user moved windows while waiting for the screens to settle or whether a
/// brief display blink left everything unscrambled.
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

/// True when `picture` has at least one window still open in `current`, and
/// every window present in both is still at its pictured rectangle and state.
pub fn unchanged_from_picture(picture: &[WindowSnapshot], current: &[WindowSnapshot]) -> bool {
    let mut matched_any = false;
    for p in picture {
        if let Some(c) = current
            .iter()
            .find(|c| c.hwnd == p.hwnd && c.process_id == p.process_id)
        {
            matched_any = true;
            if c.rect != p.rect || c.display_state != p.display_state {
                return false;
            }
        }
    }
    matched_any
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
    /// Tick count (ms) of the last keyboard or mouse input (`GetLastInputInfo`),
    /// or `None` if unavailable.
    pub last_input_ms: Option<u32>,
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

/// Why a display event did not run a restore.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    Disabled,
    UnchangedOnWake,
    NothingScrambled,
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
struct SteadyPicture {
    captured_at: Instant,
    monitors: Vec<MonitorInfo>,
    windows: Vec<WindowSnapshot>,
}

#[derive(Debug, Clone)]
struct Baseline {
    captured_at: Instant,
    monitors: Vec<MonitorInfo>,
    windows: Vec<WindowSnapshot>,
    workspace: Option<String>,
    last_input_ms: Option<u32>,
    next_poll_at: Instant,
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
    window_quiet_delay: Duration,
    max_settle_wait: Duration,
    cooldown: Duration,
    steady_refresh: Duration,
    steady: Option<SteadyPicture>,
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
        let settle_delay = settle_delay.max(baseline_delay);
        Self {
            baseline_delay,
            settle_delay,
            window_quiet_delay: WINDOW_QUIET_DELAY,
            max_settle_wait: MAX_SETTLE_WAIT.max(settle_delay),
            cooldown,
            steady_refresh: STEADY_REFRESH,
            steady: None,
            state: State::Idle { cooldown: None },
            last_skip: None,
        }
    }

    /// True while a display change is settling or a layout recovery is running:
    /// background checkpoints must not record the scrambled desktop during this window.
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
                baseline: Some(base),
                ..
            } => Some(base.next_poll_at),
            _ => None,
        }
    }

    /// When to next refresh the in-memory steady picture while idle and enabled.
    pub fn next_steady_refresh(&self, enabled: bool, now: Instant) -> Option<Instant> {
        if !enabled || !matches!(self.state, State::Idle { .. }) {
            return None;
        }
        Some(
            self.steady
                .as_ref()
                .map_or(now, |p| p.captured_at + self.steady_refresh),
        )
    }

    /// Record an in-memory picture of the current steady desktop (monitors and
    /// open window positions) while idle and enabled. Ignored while a change is
    /// pending or recovering so a scrambled desk never replaces the steady picture.
    pub fn record_steady(
        &mut self,
        now: Instant,
        enabled: bool,
        monitors: Vec<MonitorInfo>,
        windows: Vec<WindowSnapshot>,
    ) {
        if !enabled {
            self.steady = None;
            return;
        }
        if matches!(self.state, State::Idle { .. }) && !monitors.is_empty() {
            self.steady = Some(SteadyPicture {
                captured_at: now,
                monitors,
                windows,
            });
        }
    }

    /// Reason the most recent display event was skipped, if any.
    pub fn last_skip(&self) -> Option<SkipReason> {
        self.last_skip
    }

    /// Record a `WM_DISPLAYCHANGE` event at `now`.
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

    /// Record a `WM_POWERBROADCAST` resume-from-sleep event at `now`.
    ///
    /// Wake from sleep alone does not start a recovery when the connected
    /// monitors still match the last steady setup (or no steady setup is known),
    /// avoiding overwriting recent unsaved window arrangements on a clean wake.
    /// If monitors actually differ from the last steady setup (or a separate
    /// `WM_DISPLAYCHANGE` also arrives), settling begins as usual.
    pub fn on_power_resume(
        &mut self,
        now: Instant,
        enabled: bool,
        current_monitors: &[MonitorInfo],
    ) -> Action {
        if !enabled {
            self.last_skip = Some(SkipReason::Disabled);
            return Action::None;
        }
        if matches!(self.state, State::Recovering { .. }) {
            return Action::None;
        }
        let monitors_differ = self.steady.as_ref().is_some_and(|p| {
            !current_monitors.is_empty() && !same_setup(&p.monitors, current_monitors)
        });
        if !monitors_differ {
            // If already settling from a WM_DISPLAYCHANGE, leave that settle intact.
            if matches!(self.state, State::Idle { .. }) {
                self.last_skip = Some(SkipReason::UnchangedOnWake);
            }
            return self.next_deadline().map_or(Action::None, Action::WaitUntil);
        }
        self.on_display_change(now, enabled, current_monitors)
    }

    /// Call when the user turns the setting off so any pending settle ends at once.
    pub fn on_disabled(&mut self) {
        self.steady = None;
        if matches!(self.state, State::Settling { .. }) {
            self.state = State::Idle { cooldown: None };
            self.last_skip = Some(SkipReason::Disabled);
        }
    }

    /// Cancel any pending settle when the user deliberately switches or leaves
    /// the active workspace.
    pub fn cancel_pending(&mut self) {
        if matches!(self.state, State::Settling { .. }) {
            self.state = State::Idle { cooldown: None };
            self.last_skip = Some(SkipReason::WorkspaceChanged);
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
            self.steady = None;
            return self.skip(SkipReason::Disabled);
        }

        let quiet_window = self.settle_delay.saturating_sub(self.baseline_delay);
        let hard_limit = *last_event + self.max_settle_wait;

        // Phase 1: wait for `baseline_delay` after the last event, then snapshot
        // the post-change monitor and window positions and last user input time.
        if baseline.is_none() {
            let baseline_at = *last_event + self.baseline_delay;
            if now < baseline_at {
                return Action::WaitUntil(baseline_at);
            }
            if env.user_dragging {
                return self.skip(SkipReason::UserDragging);
            }
            let settle_at = (*last_event + self.settle_delay)
                .max(now + quiet_window)
                .min(hard_limit);
            *baseline = Some(Baseline {
                captured_at: now,
                monitors: env.monitors.clone(),
                windows: env.windows.clone(),
                workspace: env.active_workspace.clone(),
                last_input_ms: env.last_input_ms,
                next_poll_at: settle_at,
            });
            return Action::WaitUntil(settle_at);
        }

        // Phase 2: wait for screens and windows to settle.
        let base = baseline.as_mut().expect("checked above");
        if env.user_dragging {
            return self.skip(SkipReason::UserDragging);
        }
        if !same_setup(&base.monitors, &env.monitors) {
            // Monitors changed again without a new event yet: keep settling.
            *last_event = now;
            *baseline = None;
            return Action::WaitUntil(now + self.baseline_delay);
        }

        if windows_moved(&base.windows, &env.windows) {
            let had_input = match (base.last_input_ms, env.last_input_ms) {
                (Some(before), Some(after)) => before != after,
                // If last-input time cannot be read, treat movement as user input.
                _ => true,
            };
            if had_input {
                return self.skip(SkipReason::UserMovedWindows);
            }
            // Windows moved on their own without keyboard/mouse input (e.g. Windows
            // or an app still reacting to the dock): wait for them to stop, up to
            // `max_settle_wait` after the last display event, then go ahead.
            base.windows = env.windows.clone();
            if now < hard_limit {
                let next = (now + self.window_quiet_delay)
                    .max(base.next_poll_at)
                    .min(hard_limit);
                base.next_poll_at = next;
                return Action::WaitUntil(next);
            }
        } else if now < base.next_poll_at {
            return Action::WaitUntil(base.next_poll_at);
        }

        // Settled: check every remaining safety condition before touching any window.
        let base_workspace = base.workspace.clone();
        let _ = base.captured_at;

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
        if env.monitors.is_empty() {
            return self.skip(SkipReason::EmptyMonitors);
        }
        let Some(workspace) = env.active_workspace.clone() else {
            return self.skip(SkipReason::NoActiveWorkspace);
        };
        if base_workspace.as_deref() != Some(workspace.as_str()) {
            return self.skip(SkipReason::WorkspaceChanged);
        }
        if !env.workspace_trusted {
            return self.skip(SkipReason::UntrustedWorkspace);
        }
        let Some(version) = env.matching_version else {
            return self.skip(SkipReason::NoMatchingLayout);
        };

        // Brief A -> B -> A blink or resolution toggle: if we ended back on the
        // steady setup and every still-open window is where the steady picture
        // saw it, nothing was scrambled, so leave recent unsaved positions alone.
        if let Some(pic) = &self.steady {
            if same_setup(&pic.monitors, &env.monitors)
                && unchanged_from_picture(&pic.windows, &env.windows)
            {
                return self.skip(SkipReason::NothingScrambled);
            }
        }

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
        db.newest_with_setup(ctx.id, current_monitors)
            .unwrap_or_default()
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
            last_input_ms: Some(1_000),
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

        assert_eq!(
            w.poll(t_last + Duration::from_millis(200), &env),
            Action::WaitUntil(t_last + BASELINE_DELAY)
        );
        assert_eq!(
            w.poll(t_last + BASELINE_DELAY, &env),
            Action::WaitUntil(t_last + SETTLE_DELAY)
        );
        assert!(w.is_autosave_paused());
        assert_eq!(
            w.poll(t_last + SETTLE_DELAY - Duration::from_millis(1), &env),
            Action::WaitUntil(t_last + SETTLE_DELAY)
        );
        assert_eq!(
            w.poll(t_last + SETTLE_DELAY, &env),
            Action::Restore {
                workspace: "ws-1".into(),
                version: 8,
            }
        );
        assert!(w.is_autosave_paused());
        assert_eq!(
            w.poll(t_last + SETTLE_DELAY + Duration::from_secs(1), &env),
            Action::None
        );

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

        assert_eq!(
            w.on_display_change(t_done + Duration::from_millis(500), true, &docked()),
            Action::None
        );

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
    fn power_resume_alone_only_recovers_if_monitors_changed() {
        let mut w = DisplayWatcher::new();
        let t0 = Instant::now();
        // No steady picture yet: wake alone must not start recovery.
        assert_eq!(w.on_power_resume(t0, true, &docked()), Action::None);
        assert_eq!(w.last_skip(), Some(SkipReason::UnchangedOnWake));
        assert!(!w.is_autosave_paused());

        // Steady picture recorded on docked setup.
        w.record_steady(t0, true, docked(), vec![win(1, 2000), win(2, 100)]);
        // Wake with the same docked setup: stay quiet so recent unsaved moves stay put.
        let t1 = t0 + Duration::from_secs(30);
        assert_eq!(w.on_power_resume(t1, true, &docked()), Action::None);
        assert_eq!(w.last_skip(), Some(SkipReason::UnchangedOnWake));
        assert!(!w.is_autosave_paused());

        // Wake after undocking (laptop only, different from steady docked setup): recover.
        let t2 = t1 + Duration::from_secs(30);
        assert_eq!(
            w.on_power_resume(t2, true, &laptop()),
            Action::WaitUntil(t2 + BASELINE_DELAY)
        );
        let mut env = ready_env();
        env.monitors = laptop();
        env.matching_version = Some(9);
        w.poll(t2 + BASELINE_DELAY, &env);
        assert_eq!(
            w.poll(t2 + SETTLE_DELAY, &env),
            Action::Restore {
                workspace: "ws-1".into(),
                version: 9,
            }
        );
    }

    #[test]
    fn brief_a_to_b_to_a_stays_quiet_when_nothing_was_scrambled_and_recovers_when_scrambled() {
        let mut w = DisplayWatcher::new();
        let t0 = Instant::now();
        let steady_windows = vec![win(1, 2000), win(2, 100)];
        w.record_steady(t0, true, docked(), steady_windows.clone());

        // Brief blink docked -> laptop -> docked; windows stayed where the steady picture saw them.
        let t1 = t0 + Duration::from_secs(10);
        w.on_display_change(t1, true, &laptop());
        let t2 = t1 + Duration::from_millis(300);
        w.on_display_change(t2, true, &docked());
        let mut env = ready_env();
        env.windows = steady_windows;
        w.poll(t2 + BASELINE_DELAY, &env);
        assert_eq!(w.poll(t2 + SETTLE_DELAY, &env), Action::None);
        assert_eq!(w.last_skip(), Some(SkipReason::NothingScrambled));
        assert!(!w.is_autosave_paused());

        // Now Windows actually scrambled window 1 from x=2000 onto x=50 during the blink.
        let t3 = t2 + Duration::from_secs(10);
        w.on_display_change(t3, true, &docked());
        let mut scrambled = ready_env();
        scrambled.windows = vec![win(1, 50), win(2, 100)];
        w.poll(t3 + BASELINE_DELAY, &scrambled);
        assert_eq!(
            w.poll(t3 + SETTLE_DELAY, &scrambled),
            Action::Restore {
                workspace: "ws-1".into(),
                version: 8,
            }
        );
    }

    #[test]
    fn windows_moved_with_user_input_skips_but_without_input_waits_then_runs() {
        // Case 1: window moved AND keyboard/mouse input occurred since baseline -> stay quiet.
        let mut w = DisplayWatcher::new();
        let t0 = Instant::now();
        let env_before = ready_env();
        w.on_display_change(t0, true, &env_before.monitors);
        w.poll(t0 + BASELINE_DELAY, &env_before);

        let mut env_user = env_before.clone();
        env_user.windows = vec![win(1, 420), win(2, 100)];
        env_user.last_input_ms = Some(2_500);
        assert_eq!(w.poll(t0 + SETTLE_DELAY, &env_user), Action::None);
        assert_eq!(w.last_skip(), Some(SkipReason::UserMovedWindows));
        assert!(!w.is_autosave_paused());

        // Case 2: window moved WITHOUT user input (OS/app still adjusting) -> wait, then run.
        let mut w2 = DisplayWatcher::new();
        w2.on_display_change(t0, true, &env_before.monitors);
        w2.poll(t0 + BASELINE_DELAY, &env_before);

        let mut env_os_move = env_before.clone();
        env_os_move.windows = vec![win(1, 75), win(2, 100)];
        // Same last_input_ms as baseline: no user input.
        let t_settle = t0 + SETTLE_DELAY;
        assert_eq!(
            w2.poll(t_settle, &env_os_move),
            Action::WaitUntil(t_settle + WINDOW_QUIET_DELAY)
        );
        assert!(w2.is_autosave_paused());

        // Once windows stop moving, recovery runs.
        assert_eq!(
            w2.poll(t_settle + WINDOW_QUIET_DELAY, &env_os_move),
            Action::Restore {
                workspace: "ws-1".into(),
                version: 8,
            }
        );

        // User dragging still aborts immediately.
        let mut w3 = DisplayWatcher::new();
        let mut env_drag = ready_env();
        env_drag.user_dragging = true;
        w3.on_display_change(t0, true, &env_drag.monitors);
        assert_eq!(w3.poll(t0 + BASELINE_DELAY, &env_drag), Action::None);
        assert_eq!(w3.last_skip(), Some(SkipReason::UserDragging));
    }

    #[test]
    fn windows_moving_continuously_without_input_goes_ahead_at_limit() {
        assert!(
            AUTOSAVE_PAUSE_LEASE > MAX_SETTLE_WAIT,
            "autosave pause lease must outlast the maximum settle wait"
        );
        let mut w = DisplayWatcher::new();
        let t0 = Instant::now();
        let mut env = ready_env();
        w.on_display_change(t0, true, &env.monitors);
        w.poll(t0 + BASELINE_DELAY, &env);

        // Window 1 drifts every second without any keyboard or mouse input.
        let mut now = t0 + SETTLE_DELAY;
        let mut x = 60;
        while now < t0 + MAX_SETTLE_WAIT {
            x += 10;
            env.windows = vec![win(1, x), win(2, 100)];
            let act = w.poll(now, &env);
            let Action::WaitUntil(next) = act else {
                panic!(
                    "expected WaitUntil before limit at {:?}, got {act:?}",
                    now - t0
                );
            };
            assert!(next <= t0 + MAX_SETTLE_WAIT);
            now = next;
        }

        // At the 10s limit, even if still drifting without input, go ahead.
        env.windows = vec![win(1, x + 10), win(2, 100)];
        assert_eq!(
            w.poll(t0 + MAX_SETTLE_WAIT, &env),
            Action::Restore {
                workspace: "ws-1".into(),
                version: 8,
            }
        );
    }

    #[test]
    fn silent_monitor_change_mid_settle_restarts_wait() {
        let mut w = DisplayWatcher::new();
        let t0 = Instant::now();
        let mut env = ready_env();
        env.monitors = laptop();
        w.on_display_change(t0, true, &laptop());
        w.poll(t0 + BASELINE_DELAY, &env);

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

    /// A month of saves on the laptop used to hide the layout made at the desk.
    #[test]
    fn a_layout_older_than_many_saves_on_other_screens_is_found() {
        let mut db = Database::open_in_memory().unwrap();
        let ws = db.create_context("Work", None).unwrap();
        db.set_active_context(Some(ws.id)).unwrap();
        let mut save = |monitors: Vec<MonitorInfo>| {
            let payload = SnapshotPayload {
                monitors,
                ..Default::default()
            };
            db.create_snapshot(ws.id, payload, CaptureStatus::Complete)
                .unwrap()
                .version
        };
        save(docked());
        let at_the_desk = save(docked());
        for _ in 0..30 {
            save(laptop());
        }
        let found = active_workspace_layout(&db, &docked()).unwrap();
        assert_eq!(found.matching_version, Some(at_the_desk));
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

        db.set_trusted(ws.id, false).unwrap();
        let untrusted = active_workspace_layout(&db, &docked()).unwrap();
        assert!(!untrusted.trusted);
        assert_eq!(untrusted.matching_version, None);
    }
}
