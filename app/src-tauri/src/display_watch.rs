//! Background watcher that puts open windows of the active workspace back when
//! the connected screens settle into a display setup with a saved layout.
//!
//! All decision logic lives in `cf_app::display_watch::DisplayWatcher`. This
//! module only bridges Windows display/power/lock events, the database
//! checkpoint pause, `cf_app::service::handle`, and the quiet corner notice.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Mutex};
use std::time::Instant;

use cf_app::display_watch::{
    active_workspace_layout, Action, DisplayWatcher, Environment, WindowSnapshot,
    AUTOSAVE_PAUSE_LEASE,
};
use cf_windows::DisplayEvent;
use tauri::{AppHandle, Manager};

use crate::state::AppState;

enum Control {
    Display(DisplayEvent),
    ConfigChanged,
    CancelPending,
    Quit,
}

static SETTLING: AtomicBool = AtomicBool::new(false);
static CONTROL_TX: Mutex<Option<mpsc::Sender<Control>>> = Mutex::new(None);

/// True while screens are settling after a display change or layout recovery is
/// running. Background checkpoints skip immediately so they never race or
/// capture a scrambled desk.
pub fn is_settling() -> bool {
    SETTLING.load(Ordering::SeqCst)
}

/// Start listening for Windows display-change and wake events.
pub fn start(app: &AppHandle) {
    let (ev_tx, ev_rx) = mpsc::channel::<DisplayEvent>();
    let win_watcher = match cf_windows::watch_display_events(ev_tx) {
        Ok(w) => w,
        Err(e) => {
            tracing::warn!("display-change watcher unavailable: {e}");
            return;
        }
    };

    let (tx, rx) = mpsc::channel::<Control>();
    {
        let mut slot = CONTROL_TX.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(prev) = slot.replace(tx.clone()) {
            let _ = prev.send(Control::Quit);
        }
    }

    // Forward OS display events into the watcher's unified control channel.
    let forward_tx = tx;
    let _ = std::thread::Builder::new()
        .name("display-events-relay".into())
        .spawn(move || {
            while let Ok(ev) = ev_rx.recv() {
                if forward_tx.send(Control::Display(ev)).is_err() {
                    break;
                }
            }
        });

    let app = app.clone();
    let _ = std::thread::Builder::new()
        .name("display-watch".into())
        .spawn(move || {
            run_loop(&app, win_watcher, rx);
        });
}

/// Wake the watcher when Settings are saved (e.g. toggling the feature on/off).
pub fn notify_config_changed() {
    send_control(Control::ConfigChanged);
}

/// Cancel any pending display-change recovery (called on deliberate switch or leave).
pub fn cancel_pending() {
    send_control(Control::CancelPending);
}

fn send_control(msg: Control) {
    if let Some(tx) = CONTROL_TX
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
    {
        let _ = tx.send(msg);
    }
}

/// Stop the watcher cleanly on exit and clear any active checkpoint pause.
pub fn stop(app: &AppHandle) {
    if let Some(tx) = CONTROL_TX.lock().unwrap_or_else(|p| p.into_inner()).take() {
        let _ = tx.send(Control::Quit);
    }
    if SETTLING.swap(false, Ordering::SeqCst) {
        clear_db_pause(app);
    }
}

fn sync_autosave_pause(app: &AppHandle, was_paused: &mut bool, now_paused: bool, refresh: bool) {
    if now_paused && (!*was_paused || refresh) {
        SETTLING.store(true, Ordering::SeqCst);
        if let Ok(db) = crate::state::open_db(&app.state::<AppState>().paths.db) {
            let until = chrono::Utc::now()
                + chrono::Duration::seconds(AUTOSAVE_PAUSE_LEASE.as_secs() as i64);
            cf_app::autosave::pause_for_display_change(&db, until);
        }
        *was_paused = true;
    } else if !now_paused && *was_paused {
        SETTLING.store(false, Ordering::SeqCst);
        clear_db_pause(app);
        *was_paused = false;
    }
}

fn clear_db_pause(app: &AppHandle) {
    if let Ok(db) = crate::state::open_db(&app.state::<AppState>().paths.db) {
        cf_app::autosave::clear_display_change_pause(&db);
    }
}

fn capture_windows() -> Vec<WindowSnapshot> {
    let own_pid = std::process::id();
    cf_windows::enumerate_windows()
        .unwrap_or_default()
        .into_iter()
        .filter(|w| w.process_id != own_pid)
        .map(|w| WindowSnapshot {
            hwnd: w.hwnd,
            process_id: w.process_id,
            rect: w.rect,
            display_state: w.display_state,
        })
        .collect()
}

fn capture_steady(machine: &mut DisplayWatcher, enabled: bool) {
    if !enabled {
        machine.record_steady(Instant::now(), false, Vec::new(), Vec::new());
        return;
    }
    let monitors = cf_windows::enumerate_monitors().unwrap_or_default();
    let windows = capture_windows();
    machine.record_steady(Instant::now(), true, monitors, windows);
}

fn is_enabled(app: &AppHandle) -> bool {
    app.state::<AppState>()
        .config()
        .app
        .restore_layout_on_display_change
}

fn run_loop(
    app: &AppHandle,
    win_watcher: cf_windows::DisplayEventWatcher,
    rx: mpsc::Receiver<Control>,
) {
    let mut machine = DisplayWatcher::new();
    let mut paused = false;
    capture_steady(&mut machine, is_enabled(app));

    loop {
        let enabled = is_enabled(app);
        let now = Instant::now();
        let wake_at = machine
            .next_deadline()
            .or_else(|| machine.next_steady_refresh(enabled, now));
        let msg = if let Some(deadline) = wake_at {
            let wait = deadline.saturating_duration_since(now);
            match rx.recv_timeout(wait) {
                Ok(c) => Some(c),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        } else {
            match rx.recv() {
                Ok(c) => Some(c),
                Err(_) => break,
            }
        };

        match msg {
            Some(Control::Quit) => break,
            Some(Control::ConfigChanged) => {
                let enabled = is_enabled(app);
                if enabled {
                    capture_steady(&mut machine, true);
                } else {
                    machine.on_disabled();
                    sync_autosave_pause(app, &mut paused, machine.is_autosave_paused(), false);
                }
            }
            Some(Control::CancelPending) => {
                machine.cancel_pending();
                sync_autosave_pause(app, &mut paused, machine.is_autosave_paused(), false);
            }
            Some(Control::Display(DisplayEvent::DisplayChanged)) => {
                let enabled = is_enabled(app);
                let monitors = if enabled {
                    cf_windows::enumerate_monitors().unwrap_or_default()
                } else {
                    Vec::new()
                };
                machine.on_display_change(Instant::now(), enabled, &monitors);
                sync_autosave_pause(app, &mut paused, machine.is_autosave_paused(), true);
            }
            Some(Control::Display(DisplayEvent::PowerResumed)) => {
                let enabled = is_enabled(app);
                let monitors = if enabled {
                    cf_windows::enumerate_monitors().unwrap_or_default()
                } else {
                    Vec::new()
                };
                machine.on_power_resume(Instant::now(), enabled, &monitors);
                sync_autosave_pause(app, &mut paused, machine.is_autosave_paused(), true);
            }
            Some(Control::Display(DisplayEvent::SessionLocked(_))) => {}
            None => {
                if machine.next_deadline().is_none() {
                    // Periodic idle steady-picture refresh (in memory only, no disk writes).
                    capture_steady(&mut machine, is_enabled(app));
                    continue;
                }
                let env = probe_environment(app, &win_watcher);
                let action = machine.poll(Instant::now(), &env);
                match action {
                    Action::Restore { workspace, version } => {
                        sync_autosave_pause(app, &mut paused, true, true);
                        run_layout_recovery(app, &workspace, version);
                        machine.finish_restore(Instant::now());
                        sync_autosave_pause(app, &mut paused, machine.is_autosave_paused(), false);
                        capture_steady(&mut machine, is_enabled(app));
                    }
                    Action::None => {
                        if let Some(reason) = machine.last_skip() {
                            tracing::debug!(?reason, "display-change layout recovery skipped");
                        }
                        sync_autosave_pause(app, &mut paused, machine.is_autosave_paused(), false);
                    }
                    Action::WaitUntil(_) => {
                        sync_autosave_pause(app, &mut paused, machine.is_autosave_paused(), true);
                    }
                }
            }
        }
    }

    sync_autosave_pause(app, &mut paused, false, false);
    win_watcher.stop();
}

fn probe_environment(
    app: &AppHandle,
    win_watcher: &cf_windows::DisplayEventWatcher,
) -> Environment {
    let state = app.state::<AppState>();
    let enabled = state.config().app.restore_layout_on_display_change;
    let monitors = cf_windows::enumerate_monitors().unwrap_or_default();
    let windows = capture_windows();
    let active = crate::state::open_db(&state.paths.db)
        .ok()
        .and_then(|db| active_workspace_layout(&db, &monitors));
    let restore_running = cf_app::session::restore_running()
        || state
            .restore_cancel
            .lock()
            .map(|s| s.is_some())
            .unwrap_or(false);
    let save_running = cf_app::session::capture_running();
    Environment {
        enabled,
        active_workspace: active.as_ref().map(|a| a.workspace_id.clone()),
        workspace_trusted: active.as_ref().is_some_and(|a| a.trusted),
        matching_version: active.and_then(|a| a.matching_version),
        restore_running,
        save_running,
        screen_locked: win_watcher.is_session_locked(),
        remote_session: cf_windows::is_remote_session(),
        user_dragging: cf_windows::is_user_dragging(),
        last_input_ms: cf_windows::last_input_tick_ms(),
        monitors,
        windows,
    }
}

fn run_layout_recovery(app: &AppHandle, workspace: &str, version: u32) {
    let state = app.state::<AppState>();
    let Ok(mut db) = crate::state::open_db(&state.paths.db) else {
        return;
    };
    let request = cf_ipc::RequestBody::Restore(cf_ipc::RestoreRequest {
        version: Some(version),
        layout_only: true,
        no_focus: true,
        ..cf_ipc::RestoreRequest::switch_to(workspace)
    });
    let reply = cf_app::service::handle(&mut db, &state.paths.config, request, &mut |m| {
        tracing::info!(source = "display-watch", "{m}");
    });
    match reply {
        cf_ipc::ResponseBody::Restored(summary) => {
            tracing::info!(
                workspace = %summary.workspace,
                version = summary.version,
                moved = summary.moved_windows,
                problems = summary.problems.len(),
                "display-change layout recovery finished"
            );
            if summary.moved_windows > 0 {
                let noun = if summary.moved_windows == 1 {
                    "window"
                } else {
                    "windows"
                };
                crate::overlay::show(
                    app,
                    "saved",
                    &format!("Put “{}” windows back", summary.workspace),
                    &format!(
                        "{} {noun} moved · v{}",
                        summary.moved_windows, summary.version
                    ),
                );
            }
        }
        cf_ipc::ResponseBody::Busy => {
            tracing::debug!("display-change layout recovery skipped: another restore is running");
        }
        cf_ipc::ResponseBody::Error(e) => {
            tracing::warn!("display-change layout recovery failed: {}", e.message);
        }
        _ => {}
    }
}
