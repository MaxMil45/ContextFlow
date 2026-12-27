//! A restore the main window didn't start: one from the switcher, a desktop
//! icon or the command line. The window shows it on that workspace's page all
//! the same, with Cancel and Finish, even when it is only opened halfway.

use cf_engine::WaitingFor;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::dto::OutsideRestore;
use crate::error::CmdResult;
use crate::state::AppState;

/// Sent with each change: the whole [`OutsideRestore`], or `null` once it ended.
const EVENT: &str = "restore://outside";

/// The restore is over when this is dropped, however it ended.
pub(crate) struct Running(AppHandle);

impl Drop for Running {
    fn drop(&mut self) {
        set(&self.0, |slot| *slot = None);
    }
}

/// A restore of `workspace` (its id, or a name typed on the command line)
/// starts. `None`, and nothing shown, if there is no such workspace.
pub(crate) fn begin(app: &AppHandle, workspace: &str) -> Option<Running> {
    let db = crate::state::open_db(&app.state::<AppState>().paths.db).ok()?;
    let ctx = db.find_context(workspace).ok()?;
    set(app, |slot| {
        *slot = Some(OutsideRestore {
            workspace: ctx.id.to_string(),
            label: ctx.name.clone(),
            lines: Vec::new(),
            waiting: Vec::new(),
        });
    });
    Some(Running(app.clone()))
}

/// A progress line of it, for the card and the window. The card leaves out the
/// timings that end a restore: its result is about to say how long it took.
pub(crate) fn line(app: &AppHandle, message: &str) {
    if !cf_app::session::is_timing(message) {
        crate::overlay::show(app, "saving", "Switching…", message);
    }
    set(app, |slot| {
        if let Some(r) = slot {
            r.lines.push(message.to_owned());
        }
    });
}

/// What it is waiting for, once nothing else is left.
pub(crate) fn waiting(app: &AppHandle, windows: &[WaitingFor]) {
    set(app, |slot| {
        if let Some(r) = slot {
            r.waiting = windows.iter().map(Into::into).collect();
        }
    });
}

fn set(app: &AppHandle, change: impl FnOnce(&mut Option<OutsideRestore>)) {
    let state = app.state::<AppState>();
    let mut slot = state.outside.lock().unwrap_or_else(|p| p.into_inner());
    change(&mut slot);
    // Sent under the lock, so that changes arrive in the order they were made.
    let _ = app.emit(EVENT, &*slot);
}

/// The one running now, for a window that has just opened.
#[tauri::command]
pub async fn outside_restore(state: State<'_, AppState>) -> CmdResult<Option<OutsideRestore>> {
    Ok(state
        .outside
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone())
}
