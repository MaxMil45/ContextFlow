//! The workspace switcher: a small floating picker that opens from anywhere
//! (default `Ctrl+Alt+W`). Type a few letters, press Enter, and ContextFlow
//! saves where you are, puts it away, and brings the other workspace back. The
//! result appears on the same on-screen card quick capture uses.
//!
//! The window is made each time the shortcut is pressed and closed again when
//! it loses the focus, so ContextFlow doesn't keep another web view open.

use tauri::{
    AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, State, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, WindowEvent,
};

use std::sync::atomic::{AtomicBool, Ordering};

use crate::commands::{run_restore, Feedback};
use crate::dto::{RestoreRequest, RestoreStatus};
use crate::error::CmdResult;
use crate::hotkey::EVENT_CAPTURE_SAVED;
use crate::state::AppState;

const LABEL: &str = "switcher";
/// A switch started from the picker is running (the shortcut then cancels it).
static SWITCHING: AtomicBool = AtomicBool::new(false);
/// The picker has been on screen with the keyboard. Only then does losing the
/// focus mean you clicked away: Windows can give a just-built window that isn't
/// showing yet the focus and take it straight back, and closing on that closed
/// the picker before it ever appeared.
static ARMED: AtomicBool = AtomicBool::new(false);
const WIDTH: f64 = 520.0;
const HEIGHT: f64 = 400.0;

fn window(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    crate::ui::find_or_build(app, LABEL, build)
}

fn build(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    let w = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("switcher.html".into()))
        .title("ContextFlow switcher")
        .inner_size(WIDTH, HEIGHT)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .visible(false)
        .build()?;
    // Clicking away closes it, like any picker.
    ARMED.store(false, Ordering::SeqCst);
    let handle = w.clone();
    w.on_window_event(move |e| match e {
        WindowEvent::Focused(true) if handle.is_visible().unwrap_or(false) => {
            ARMED.store(true, Ordering::SeqCst);
        }
        WindowEvent::Focused(false) if ARMED.load(Ordering::SeqCst) => {
            // Closed, not hidden: a hidden web view still holds its memory.
            let _ = handle.close();
        }
        _ => {}
    });
    Ok(w)
}

/// Centre the picker, a little above the middle, on the screen the mouse is on.
fn place(app: &AppHandle, w: &WebviewWindow) {
    let monitor = app
        .cursor_position()
        .ok()
        .and_then(|p| app.monitor_from_point(p.x, p.y).ok().flatten())
        .or_else(|| app.primary_monitor().ok().flatten());
    let Some(m) = monitor else { return };
    let scale = m.scale_factor();
    let area = m.work_area();
    let _ = w.set_size(LogicalSize::new(WIDTH, HEIGHT));
    let width = (WIDTH * scale).round() as i32;
    let height = (HEIGHT * scale).round() as i32;
    let x = area.position.x + (area.size.width as i32 - width) / 2;
    let y = area.position.y + ((area.size.height as i32 - height) as f64 * 0.3) as i32;
    let _ = w.set_position(PhysicalPosition::new(x, y));
}

/// Show the picker, or close it if it is already open (the shortcut toggles).
/// While a switch from the picker is running, the shortcut cancels it instead.
/// The picker is built fresh each time and closed afterwards, so it holds no
/// memory while you aren't using it.
pub fn toggle(app: &AppHandle) {
    if SWITCHING.load(Ordering::SeqCst) {
        let state = app.state::<AppState>();
        if let Ok(slot) = state.restore_cancel.lock() {
            if let Some(flag) = slot.as_ref() {
                flag.store(true, Ordering::Relaxed);
                crate::overlay::show(
                    app,
                    "saving",
                    "Cancelling…",
                    "Programs already started stay open",
                );
            }
        }
        return;
    }
    if let Some(w) = app.get_webview_window(LABEL) {
        let _ = w.close();
        return;
    }
    // Building waits for the event loop, which is running this shortcut handler.
    let app = app.clone();
    std::thread::spawn(move || match window(&app) {
        Ok(w) => {
            place(&app, &w);
            let _ = w.show();
            // Ask for the keyboard until it is really there: a request made
            // before the window is on screen can be taken straight back.
            for _ in 0..20 {
                let _ = w.set_focus();
                std::thread::sleep(std::time::Duration::from_millis(25));
                if w.is_visible().unwrap_or(false) && w.is_focused().unwrap_or(false) {
                    ARMED.store(true, Ordering::SeqCst);
                    break;
                }
            }
        }
        Err(e) => {
            tracing::warn!("could not open the switcher: {e}");
            crate::shell::toast(
                &app,
                "Switcher not available",
                "The switcher window could not be opened.",
            );
        }
    });
}

#[tauri::command]
pub async fn hide_switcher(app: AppHandle) -> CmdResult<()> {
    if let Some(w) = app.get_webview_window(LABEL) {
        let _ = w.close();
    }
    Ok(())
}

/// Switch from the picker: returns at once and reports on the on-screen card.
#[tauri::command]
pub async fn quick_switch(
    app: AppHandle,
    state: State<'_, AppState>,
    target: String,
    note: Option<String>,
) -> CmdResult<()> {
    let _ = state; // the task below fetches its own handle; this only ensures the state exists
    if let Some(w) = app.get_webview_window(LABEL) {
        let _ = w.close();
    }
    // Atomically claim the switch slot before showing the toast or spawning,
    // so a double Enter/click never clobbers an in-flight switch or its guard.
    if SWITCHING.swap(true, Ordering::SeqCst) {
        return Ok(());
    }
    struct SwitchingGuard;
    impl Drop for SwitchingGuard {
        fn drop(&mut self) {
            SWITCHING.store(false, Ordering::SeqCst);
        }
    }
    let switching_guard = SwitchingGuard;
    tauri::async_runtime::spawn(async move {
        let _switching_guard = switching_guard;
        crate::overlay::show(
            &app,
            "saving",
            "Switching…",
            "Saving where you are, then bringing it back",
        );
        let request = RestoreRequest {
            workspace: target,
            version: None,
            only: None,
            dry_run: Some(false),
            leave_note: note,
        };
        let state = app.state::<AppState>();
        let result = run_restore(app.clone(), &state, request, Feedback::Card).await;
        drop(_switching_guard);
        match result {
            Ok(report) => {
                let secs = report.duration_ms as f64 / 1000.0;
                let problems = report
                    .steps
                    .iter()
                    .filter(|s| {
                        !matches!(s.status, RestoreStatus::Success | RestoreStatus::Skipped)
                    })
                    .count();
                let mut body = format!("{} apps · {secs:.1} s", report.steps.len());
                if problems > 0 {
                    body.push_str(&format!(" · {problems} need attention"));
                }
                if let Some(v) = report.auto_saved_version {
                    body.push_str(&format!(
                        " · saved “{}” v{v}",
                        report.switched_from.as_deref().unwrap_or("previous")
                    ));
                }
                let title = if report.cancelled {
                    format!("Switch to “{}” cancelled", report.workspace)
                } else {
                    format!("“{}” is ready", report.workspace)
                };
                let kind = if problems > 0 || report.cancelled {
                    "error"
                } else {
                    "saved"
                };
                crate::overlay::show(&app, kind, &title, &body);
                if problems > 0 {
                    // Open the window on the full report, with Retry.
                    crate::ui::send(
                        &app,
                        crate::ui::UiAction {
                            kind: "report".into(),
                            workspace_id: report.workspace_id.clone(),
                            report: Some(report.clone()),
                        },
                    );
                }
                let _ = app.emit(EVENT_CAPTURE_SAVED, report.workspace);
            }
            Err(e) => {
                crate::overlay::show(&app, "error", "Couldn't switch", &e.message);
            }
        }
    });
    Ok(())
}
