//! Picking up after a restart.
//!
//! While the desktop app runs it keeps a "session open" mark in the database
//! and clears it when you choose Quit. If Windows restarts, signs you out or
//! ContextFlow crashes, the mark is still there next time it starts, so it
//! offers to bring back the workspace you were in.
//!
//! Windows ending the session looks almost like Quit: the event loop is shut
//! down and `RunEvent::Exit` arrives, but without the `ExitRequested` that
//! `app.exit` sends first. Only that one clears the mark (see [`exit_step`]).
//!
//! An installer ends the running app too, and the mark stays. So the mark holds
//! the version that set it: one left by another version means ContextFlow was
//! upgraded meanwhile, and nothing is offered. Installing the same version again
//! is told by the uninstaller beside the app, which every install writes anew
//! (see [`ended_abruptly`]).
//!
//! To make that restore point worth having, the workspace you're in is saved
//! quietly every `checkpoint_minutes` while you work. A checkpoint is an
//! ordinary auto-save: skipped when nothing changed, never for a workspace set
//! to "keep it as I captured it", and never while a restore is running.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Mutex};
use std::time::Duration;

use chrono::{DateTime, Utc};
use tauri::{AppHandle, Manager};

use crate::state::AppState;

const SESSION_KEY: &str = "session_open";
static QUIT_DONE: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy)]
enum CheckpointSignal {
    Reload,
    Quit,
}

static CHECKPOINT_TX: Mutex<Option<mpsc::Sender<CheckpointSignal>>> = Mutex::new(None);

fn open(app: &AppHandle) -> Option<cf_storage::Database> {
    crate::state::open_db(&app.state::<AppState>().paths.db).ok()
}

/// The mark of a session of `version` that began at `started`.
fn session_mark(version: &str, started: &str) -> String {
    format!("{version} {started}")
}

/// Whether the mark found at start-up is of a session of this same `version`
/// that Windows or a crash ended. Up to 0.5.0 the mark was only a time: it was
/// left by an older version, so this start is the first after an upgrade. Nor
/// does it count when ContextFlow was `installed` after the session began: the
/// installer ended it.
fn ended_abruptly(mark: Option<&str>, version: &str, installed: Option<DateTime<Utc>>) -> bool {
    let Some((of, started)) = mark.and_then(|m| m.split_once(' ')) else {
        return false;
    };
    let installed_since = DateTime::parse_from_rfc3339(started)
        .is_ok_and(|started| installed.is_some_and(|at| at > started));
    of == version && !installed_since
}

/// When the installer last ran: it writes `uninstall.exe` each time, while the
/// app's own file keeps the time it was built. `None` for a copy that wasn't
/// installed.
fn installed_at() -> Option<DateTime<Utc>> {
    let uninstaller = std::env::current_exe()
        .ok()?
        .with_file_name("uninstall.exe");
    let written = uninstaller.metadata().ok()?.modified().ok()?;
    Some(written.into())
}

/// Call once at start-up: offer to resume if the last session didn't end with
/// Quit or an upgrade, then mark this one as open.
pub fn on_start(app: &AppHandle) {
    let Some(db) = open(app) else { return };
    let version = env!("CARGO_PKG_VERSION");
    let mark = db.state_value(SESSION_KEY).ok().flatten();
    let unclean = ended_abruptly(mark.as_deref(), version, installed_at());
    let cfg = app.state::<AppState>().config();
    if unclean && cfg.app.offer_resume {
        if let Some(id) = resumable(&db) {
            tracing::info!("the last session didn't end with Quit: offering to resume");
            crate::ui::send(
                app,
                crate::ui::UiAction {
                    kind: crate::ui::UiActionKind::Recover,
                    workspace_id: id,
                    report: None,
                },
            );
        }
    }
    let mark = session_mark(version, &Utc::now().to_rfc3339());
    if let Err(e) = db.set_state_value(SESSION_KEY, Some(&mark)) {
        tracing::warn!("could not record the session start: {e}");
    }
}

/// The workspace to offer: the one you were in, if it can still be restored.
fn resumable(db: &cf_storage::Database) -> Option<String> {
    let active = db.active_context().ok().flatten()?;
    let ctx = db.find_context(&active.to_string()).ok()?;
    let ok = !ctx.is_archived
        && db.is_trusted(ctx.id).unwrap_or(false)
        && db.list_snapshots(ctx.id).is_ok_and(|s| !s.is_empty());
    ok.then(|| ctx.id.to_string())
}

/// What the app does about an event of its event loop that may end it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitStep {
    /// Not about ending, or nothing to do.
    None,
    /// A window closed; the app lives on in the tray.
    StayInTray,
    /// The person quit (tray, or closing the window with "close to tray" off).
    Quit,
    /// The process is ending. After a quit everything is already done; without
    /// one, Windows is restarting or signing out, so the session stays open.
    Ending,
}

/// See [`ExitStep`].
pub fn exit_step(event: &tauri::RunEvent) -> ExitStep {
    match event {
        // `app.exit(code)` carries its code; the last window closing has none.
        tauri::RunEvent::ExitRequested { code: None, .. } => ExitStep::StayInTray,
        tauri::RunEvent::ExitRequested { code: Some(_), .. } => ExitStep::Quit,
        tauri::RunEvent::Exit => ExitStep::Ending,
        _ => ExitStep::None,
    }
}

/// Call when the user quits: the session ended cleanly. Idempotent, so both the
/// tray Quit item and the exit it asks for can call it.
pub fn on_quit(app: &AppHandle) {
    if QUIT_DONE.swap(true, Ordering::SeqCst) {
        return;
    }
    if let Some(tx) = CHECKPOINT_TX
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .take()
    {
        let _ = tx.send(CheckpointSignal::Quit);
    }
    if let Some(db) = open(app) {
        let _ = db.set_state_value(SESSION_KEY, None);
    }
}

/// Wake the background checkpoint thread after Settings are saved so changes
/// to `checkpoint_minutes` take effect immediately without waiting out the old
/// sleep interval.
pub fn notify_config_changed() {
    if let Some(tx) = CHECKPOINT_TX
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
    {
        let _ = tx.send(CheckpointSignal::Reload);
    }
}

/// Save the workspace you're in every few minutes, in the background.
pub fn start_checkpoints(app: &AppHandle) {
    let (tx, rx) = mpsc::channel::<CheckpointSignal>();
    {
        let mut slot = CHECKPOINT_TX.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(prev) = slot.replace(tx) {
            let _ = prev.send(CheckpointSignal::Quit);
        }
    }
    let app = app.clone();
    std::thread::spawn(move || loop {
        let minutes = app.state::<AppState>().config().app.checkpoint_minutes;
        if minutes == 0 {
            match rx.recv() {
                Ok(CheckpointSignal::Reload) => continue,
                Ok(CheckpointSignal::Quit) | Err(_) => break,
            }
        }
        let wait = Duration::from_secs(60 * u64::from(minutes));
        match rx.recv_timeout(wait) {
            Ok(CheckpointSignal::Reload) => continue,
            Ok(CheckpointSignal::Quit) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if app.state::<AppState>().config().app.checkpoint_minutes == 0 {
                    continue;
                }
                checkpoint(&app);
            }
        }
    });
}

fn checkpoint(app: &AppHandle) {
    if crate::display_watch::is_settling() {
        return;
    }
    let state = app.state::<AppState>();
    // Never capture a desktop that is half way through a restore, whoever
    // started it: the window and switcher here, or the desktop icon or CLI
    // (served by this app over the pipe, or running on their own). The guard
    // is held until the save is done, and a restore that starts meanwhile
    // waits for it, so the two never overlap.
    let Some(_capturing) = cf_app::session::background_capture() else {
        return;
    };
    let mut cfg = state.config();
    // Checkpoints have their own setting (`checkpoint_minutes`); turning off
    // "save before switching" must not silently switch them off too. Archived
    // and fixed workspaces are still left alone by `save_active`.
    cfg.app.auto_save_on_switch = true;
    // A switch waits for this capture only so long (`CAPTURE_WAIT`): keep the
    // slowest part, Git, well inside it.
    cfg.timeouts.git_ms = cfg.timeouts.git_ms.min(10_000);
    let Ok(mut db) = crate::state::open_db(&state.paths.db) else {
        return;
    };
    if db.active_context().ok().flatten().is_none() {
        return;
    }
    let out = cf_app::autosave::save_checkpoint(&mut db, &cfg, &mut |_| {});
    if let Some(v) = out.saved_version {
        tracing::info!(version = v, "checkpoint saved");
        let _ = tauri::Emitter::emit(app, crate::hotkey::EVENT_CAPTURE_SAVED, out.from);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The installer ends the running app without a Quit. The next start, of
    /// the new version, said ContextFlow "didn't close normally".
    #[test]
    fn an_upgrade_is_not_a_crash() {
        let started = "2026-12-29T10:00:00.123456789+00:00";
        // 0.5.0 and before wrote only the time.
        assert!(!ended_abruptly(Some(started), "0.5.1", None));
        let mark = session_mark("0.5.1", started);
        assert!(!ended_abruptly(Some(&mark), "0.6.0", None));
        assert!(!ended_abruptly(Some(&mark), "0.5.10", None));
        // The same version again: Windows restarted, or it crashed.
        assert!(ended_abruptly(Some(&mark), "0.5.1", None));
        // It ended with Quit, or never ran.
        assert!(!ended_abruptly(None, "0.5.1", None));
    }

    /// Installing 0.5.1 over a running 0.5.1 leaves a mark of the same version.
    #[test]
    fn installing_the_same_version_again_is_not_a_crash() {
        let mark = session_mark("0.5.1", "2026-12-31T10:00:00.123456789+00:00");
        let at = |time: &str| Some(time.parse::<DateTime<Utc>>().unwrap());
        assert!(!ended_abruptly(
            Some(&mark),
            "0.5.1",
            at("2026-12-31T10:05:00Z")
        ));
        // Installed before that session: it did end abruptly.
        assert!(ended_abruptly(
            Some(&mark),
            "0.5.1",
            at("2026-12-31T09:00:00Z")
        ));
    }

    /// Windows restarting sends only `Exit`. Treating it as Quit cleared the
    /// mark, so the workspace was never offered again after a restart.
    #[test]
    fn windows_ending_the_session_is_not_a_quit() {
        assert_eq!(exit_step(&tauri::RunEvent::Exit), ExitStep::Ending);
        assert_eq!(exit_step(&tauri::RunEvent::Ready), ExitStep::None);
    }
}
