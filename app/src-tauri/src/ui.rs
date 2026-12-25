//! The main window, created only when it is needed.
//!
//! Each window is a WebView2 browser, which costs tens of megabytes even when
//! hidden. So the main window is closed for real when you close it (ContextFlow
//! carries on in the tray), it isn't created at all when Windows starts
//! ContextFlow at sign-in, and it is built again the moment something needs it.
//!
//! Because the window may not exist yet, the tray and the switcher don't send it
//! events directly: they leave a [`UiAction`] here and open the window, and the
//! page picks the action up as soon as it has loaded (or straight away when it is
//! already open).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use ts_rs::TS;

use crate::dto::RestoreReport;
use crate::error::CmdResult;
use crate::state::AppState;

pub const MAIN: &str = "main";
/// Tells an open window that an action is waiting.
const PENDING_EVENT: &str = "ui://pending";
/// Asks the page to show the question about closing (see [`close_step`]).
const CLOSE_EVENT: &str = "ui://close-asked";
/// Set in the database once the question about closing has been answered.
const CLOSE_ANSWERED_KEY: &str = "close_question_answered";

/// Whether the question was answered before (read when the window is built, so
/// closing never waits for the database).
static ANSWERED: AtomicBool = AtomicBool::new(true);
/// The page has loaded and can show the question.
static PAGE_READY: AtomicBool = AtomicBool::new(false);
/// The question is on screen.
static ASKING: AtomicBool = AtomicBool::new(false);

/// What closing the window does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CloseStep {
    /// The window goes; ContextFlow stays in the tray.
    ToTray,
    Quit,
    /// Keep the window open and ask, once.
    Ask,
}

/// Closing must never get stuck behind the question: it is only asked of a page
/// that has loaded, and closing again while it is on screen quits. (Windows
/// shutting down doesn't come through here at all: it ends the event loop, see
/// [`crate::recovery`].)
fn close_step(close_to_tray: bool, answered: bool, page_ready: bool, asking: bool) -> CloseStep {
    if close_to_tray {
        CloseStep::ToTray
    } else if answered || !page_ready || asking {
        CloseStep::Quit
    } else {
        CloseStep::Ask
    }
}

/// Which action the tray, switcher, or restart recovery asked the window to perform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../src/bindings/")]
pub enum UiActionKind {
    Capture,
    Restore,
    Report,
    Recover,
}

/// Something the tray or the switcher asked the window to do.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct UiAction {
    pub kind: UiActionKind,
    pub workspace_id: String,
    pub report: Option<RestoreReport>,
}

static PENDING: Mutex<Option<UiAction>> = Mutex::new(None);

fn build_main(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    // If it can't be read, don't ask: closing then does what the setting says.
    let answered = crate::state::open_db(&app.state::<AppState>().paths.db)
        .and_then(|db| db.state_value(CLOSE_ANSWERED_KEY))
        .map_or(true, |v| v.is_some());
    ANSWERED.store(answered, Ordering::SeqCst);
    PAGE_READY.store(false, Ordering::SeqCst);
    ASKING.store(false, Ordering::SeqCst);
    let window = WebviewWindowBuilder::new(app, MAIN, WebviewUrl::App("index.html".into()))
        .title("ContextFlow")
        .inner_size(1100.0, 720.0)
        .min_inner_size(760.0, 520.0)
        .center()
        .visible(false)
        .build()?;
    let handle = app.clone();
    window.on_window_event(move |event| {
        if let tauri::WindowEvent::CloseRequested { api, .. } = event {
            let step = close_step(
                handle.state::<AppState>().config().app.close_to_tray,
                ANSWERED.load(Ordering::SeqCst),
                PAGE_READY.load(Ordering::SeqCst),
                ASKING.load(Ordering::SeqCst),
            );
            match step {
                CloseStep::ToTray => {}
                CloseStep::Quit => handle.exit(0),
                CloseStep::Ask => {
                    api.prevent_close();
                    ASKING.store(true, Ordering::SeqCst);
                    // It may have been closed from the taskbar, minimized.
                    show_main(&handle);
                    let _ = handle.emit_to(MAIN, CLOSE_EVENT, ());
                }
            }
        }
    });
    Ok(window)
}

/// The window called `label`, built with `build` if there is none.
///
/// Only one window is found or built at a time. Tauri checks that a label is
/// free when a build starts but records the window only once it exists, so two
/// callers at once (at start-up: opening the window, and the offer to resume)
/// would each build one with the same label. Closing either then leaves the
/// other unable to reach the app ("failed to acquire webview reference").
///
/// Building waits for the event loop: never call this on the event loop's
/// own thread (tray, shortcut and setup handlers); use a thread of its own.
pub(crate) fn find_or_build(
    app: &AppHandle,
    label: &str,
    build: impl FnOnce(&AppHandle) -> tauri::Result<WebviewWindow>,
) -> tauri::Result<WebviewWindow> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    match app.get_webview_window(label) {
        Some(w) => Ok(w),
        None => build(app),
    }
}

/// Bring the main window to the front, creating it if it was closed. This
/// returns at once (safe to call from tray and shortcut handlers).
pub fn show_main(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || match find_or_build(&app, MAIN, build_main) {
        Ok(w) => {
            let _ = w.unminimize();
            let _ = w.show();
            let _ = w.set_focus();
        }
        Err(e) => tracing::warn!("could not open the ContextFlow window: {e}"),
    });
}

/// Ask the window to do `action`, opening it if needed.
pub fn send(app: &AppHandle, action: UiAction) {
    if let Ok(mut slot) = PENDING.lock() {
        *slot = Some(action);
    }
    show_main(app);
    let _ = app.emit_to(MAIN, PENDING_EVENT, ());
}

/// The waiting action, if any (each one is handed out once).
#[tauri::command]
pub async fn take_ui_action() -> CmdResult<Option<UiAction>> {
    PAGE_READY.store(true, Ordering::SeqCst);
    Ok(PENDING.lock().ok().and_then(|mut s| s.take()))
}

/// Don't ask about closing again: it was answered, or chosen in Settings.
pub fn close_answered(app: &AppHandle) {
    ANSWERED.store(true, Ordering::SeqCst);
    let saved = crate::state::open_db(&app.state::<AppState>().paths.db)
        .and_then(|db| db.set_state_value(CLOSE_ANSWERED_KEY, Some("1")));
    if let Err(e) = saved {
        tracing::warn!("could not record the answer about closing: {e}");
    }
}

/// The answer to the question about closing: keep running in the tray, quit, or
/// (`None`) neither, the window stays open. The window closes even if the answer
/// can't be saved; the question then comes again next time.
#[tauri::command]
pub async fn answer_close_question(
    app: AppHandle,
    state: State<'_, AppState>,
    keep_running: Option<bool>,
) -> CmdResult<()> {
    ASKING.store(false, Ordering::SeqCst);
    let Some(keep) = keep_running else {
        return Ok(());
    };
    let mut cfg = state.config();
    let saved = if cfg.app.close_to_tray == keep {
        Ok(())
    } else {
        cfg.app.close_to_tray = keep;
        state.save_config(cfg)
    };
    match saved {
        Ok(()) => close_answered(&app),
        Err(e) => tracing::warn!("could not save the answer about closing: {e:#}"),
    }
    if keep {
        // Not `close`, which would come back to the question if saving failed.
        if let Some(w) = app.get_webview_window(MAIN) {
            let _ = w.destroy();
        }
    } else {
        app.exit(0);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_asks_once_and_never_gets_stuck() {
        use CloseStep::*;
        // (close to tray, answered, page ready, question on screen)
        assert_eq!(close_step(false, false, true, false), Ask);
        assert_eq!(close_step(false, false, true, true), Quit, "closed again");
        assert_eq!(close_step(false, false, false, false), Quit, "no page");
        assert_eq!(close_step(false, true, true, false), Quit, "chosen");
        for (answered, ready, asking) in [(false, true, false), (true, true, true)] {
            let step = close_step(true, answered, ready, asking);
            assert_eq!(step, ToTray, "the setting is on: never asked");
        }
    }
}
