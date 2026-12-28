//! Automatic backups while the app runs: soon after it starts, then a look every
//! hour. [`cf_app::auto_backup`] decides whether one is due.
//!
//! It runs on its own thread, so a slow or failing backup never holds up anything
//! else. A failure is kept and shown in Settings → Your data until one works, with
//! one notification per run of the app.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Mutex};
use std::time::Duration;

use chrono::{Local, SecondsFormat, TimeZone};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::commands::blocking;
use crate::dto::AutoBackupStatus;
use crate::error::CmdResult;
use crate::state::AppState;

/// Leaves starting up, and a restore straight after it, alone.
const FIRST: Duration = Duration::from_secs(60);
const EVERY: Duration = Duration::from_secs(60 * 60);
/// Something in [`AutoBackupStatus`] changed.
const EVENT: &str = "backup://automatic";

static WAKE: Mutex<Option<mpsc::Sender<()>>> = Mutex::new(None);
/// Why the last try failed; `None` once one worked or none was needed.
static PROBLEM: Mutex<Option<String>> = Mutex::new(None);
static NOTIFIED: AtomicBool = AtomicBool::new(false);

/// Call once at start-up.
pub fn start(app: &AppHandle) {
    let (tx, rx) = mpsc::channel();
    *WAKE.lock().unwrap_or_else(|p| p.into_inner()) = Some(tx);
    let app = app.clone();
    if let Err(e) = cf_app::auto_backup::take_over_from_0_4_0(&app.state::<AppState>().paths.db) {
        // They are still offered from where they are.
        tracing::warn!("the automatic backups of 0.4.0 stay in their folder: {e}");
    }
    std::thread::spawn(move || {
        let mut wait = FIRST;
        while !matches!(
            rx.recv_timeout(wait),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ) {
            wait = EVERY;
            back_up(&app);
        }
    });
}

/// Look again now: the setting may have been switched on or off.
pub fn notify_config_changed() {
    if let Some(tx) = WAKE.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
        let _ = tx.send(());
    }
}

fn back_up(app: &AppHandle) {
    let state = app.state::<AppState>();
    let result = if state.config().app.automatic_backups {
        cf_app::auto_backup::run(&state.paths.db, Local::now().naive_local())
    } else {
        Ok(None)
    };
    let made = matches!(result, Ok(Some(_)));
    let problem = result.err().map(|e| format!("{e:#}"));
    if made {
        tracing::info!("automatic backup made");
    }
    if let Some(p) = &problem {
        tracing::warn!("automatic backup failed: {}", cf_core::redact::home(p));
        if !NOTIFIED.swap(true, Ordering::SeqCst) {
            crate::shell::toast(
                app,
                "The automatic backup failed",
                "Your workspaces are not affected. Settings → Your data says why.",
            );
        }
    }
    let failed = problem.is_some();
    let before = std::mem::replace(
        &mut *PROBLEM.lock().unwrap_or_else(|p| p.into_inner()),
        problem,
    );
    if made || failed || before.is_some() {
        let _ = app.emit_to(crate::ui::MAIN, EVENT, ());
    }
}

/// When the last automatic backup was made, and whether the newest try failed.
#[tauri::command]
pub async fn get_auto_backup_status(state: State<'_, AppState>) -> CmdResult<AutoBackupStatus> {
    let folder = cf_app::auto_backup::folder_to_offer(&state.paths.db);
    blocking(move || {
        Ok(AutoBackupStatus {
            last_made: cf_app::auto_backup::last_made(&folder)
                .and_then(|at| Local.from_local_datetime(&at).earliest())
                .map(|at| at.to_rfc3339_opts(SecondsFormat::Secs, false)),
            problem: PROBLEM.lock().unwrap_or_else(|p| p.into_inner()).clone(),
        })
    })
    .await
}
