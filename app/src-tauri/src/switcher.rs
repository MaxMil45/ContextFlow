//! The workspace switcher: a small floating picker that opens from anywhere
//! (default `Ctrl+Alt+W`). Type a few letters, press Enter, and ContextFlow
//! saves where you are, puts it away, and brings the other workspace back. The
//! result appears on the same on-screen card quick capture uses.
//!
//! After first use, the switcher web view is kept hidden for [`IDLE_EVICT`]
//! (5 minutes) so subsequent hotkey presses appear in milliseconds, then
//! closed automatically when idle to free WebView2 memory.

use tauri::{
    AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, State, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, WindowEvent,
};

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, OnceLock};
use std::time::{Duration, Instant};

use crate::commands::{run_restore, summary_from_overview, Feedback};
use crate::dto::{RestoreReport, RestoreRequest, WorkspaceSummary};
use crate::error::CmdResult;
use crate::hotkey::EVENT_CAPTURE_SAVED;
use crate::state::AppState;

const LABEL: &str = "switcher";
const EVENT_OPEN: &str = "switcher://open";
/// Keep the hidden switcher web view warm for this long between uses, then
/// close it so idle sessions hold zero WebView2 memory.
const IDLE_EVICT: Duration = Duration::from_secs(300);
/// A switch started from the picker is running (the shortcut then cancels it).
static SWITCHING: AtomicBool = AtomicBool::new(false);
/// The picker has been on screen with the keyboard. Only then does losing the
/// focus mean you clicked away: Windows can give a just-built window that isn't
/// showing yet the focus and take it straight back, and closing on that closed
/// the picker before it ever appeared.
static ARMED: AtomicBool = AtomicBool::new(false);
/// Monotonic counter bumped on every open/dismiss so stale idle evictions are ignored.
static GENERATION: AtomicU64 = AtomicU64::new(0);
const WIDTH: f64 = 780.0;
const HEIGHT: f64 = 400.0;

struct EvictRequest {
    app: AppHandle,
    generation: u64,
}

/// Single background thread that closes the hidden switcher after [`IDLE_EVICT`]
/// of inactivity without spawning a sleeping thread per dismiss.
fn evict_reaper() -> Option<&'static mpsc::Sender<EvictRequest>> {
    static TX: OnceLock<Option<mpsc::Sender<EvictRequest>>> = OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<EvictRequest>();
        match std::thread::Builder::new()
            .name("switcher-evict".into())
            .spawn(move || {
                let mut pending: Option<(EvictRequest, Instant)> = None;
                loop {
                    let msg = match &pending {
                        Some((_, deadline)) => {
                            let wait = deadline.saturating_duration_since(Instant::now());
                            match rx.recv_timeout(wait) {
                                Ok(req) => Some(req),
                                Err(mpsc::RecvTimeoutError::Timeout) => {
                                    if let Some((req, _)) = pending.take() {
                                        // Checked and closed on the main thread, where
                                        // `toggle` bumps the generation, so a shortcut
                                        // press can't slip in between the check and
                                        // the close.
                                        let app = req.app.clone();
                                        let _ = req.app.run_on_main_thread(move || {
                                            if GENERATION.load(Ordering::SeqCst) != req.generation {
                                                return;
                                            }
                                            if let Some(w) = app.get_webview_window(LABEL) {
                                                if !w.is_visible().unwrap_or(false) {
                                                    let _ = w.close();
                                                }
                                            }
                                        });
                                    }
                                    continue;
                                }
                                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                            }
                        }
                        None => match rx.recv() {
                            Ok(req) => Some(req),
                            Err(_) => break,
                        },
                    };
                    if let Some(req) = msg {
                        pending = Some((req, Instant::now() + IDLE_EVICT));
                    }
                }
            }) {
            Ok(_) => Some(tx),
            Err(e) => {
                tracing::warn!("could not start switcher idle reaper: {e}");
                None
            }
        }
    })
    .as_ref()
}

/// Hide the picker (keeping its WebView2 warm for rapid reuse) and arm idle eviction.
fn dismiss(app: &AppHandle, w: &WebviewWindow) {
    ARMED.store(false, Ordering::SeqCst);
    let _ = w.hide();
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst).wrapping_add(1);
    if let Some(tx) = evict_reaper() {
        let _ = tx.send(EvictRequest {
            app: app.clone(),
            generation,
        });
    }
}

fn load_workspaces(app: &AppHandle) -> Vec<WorkspaceSummary> {
    let path = app.state::<AppState>().paths.db.clone();
    crate::state::open_db(&path)
        .and_then(|db| db.list_overview(false))
        .map(|list| list.iter().map(summary_from_overview).collect())
        .unwrap_or_default()
}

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
    // Clicking away hides it (keeping WebView2 warm until idle eviction).
    ARMED.store(false, Ordering::SeqCst);
    let handle = w.clone();
    let app_handle = app.clone();
    w.on_window_event(move |e| match e {
        WindowEvent::Focused(true) if handle.is_visible().unwrap_or(false) => {
            ARMED.store(true, Ordering::SeqCst);
        }
        WindowEvent::Focused(false) if ARMED.load(Ordering::SeqCst) => {
            dismiss(&app_handle, &handle);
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

/// Show the picker, or hide it if it is already visible (the shortcut toggles).
/// While a switch that reports on the card is running (from the picker, a
/// desktop icon or the command line), the shortcut cancels it instead, or, once
/// it is only waiting for missing windows, finishes without them.
pub fn toggle(app: &AppHandle) {
    if SWITCHING.load(Ordering::SeqCst) || crate::pipe::restoring() {
        let state = app.state::<AppState>();
        // Waiting only for windows that haven't come: finish, don't cancel.
        if crate::commands::finish_waiting(&state).unwrap_or(false) {
            return;
        }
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
        if w.is_visible().unwrap_or(false) {
            dismiss(app, &w);
            return;
        }
    }
    let began = Instant::now();
    // Cancel any pending idle eviction before reusing or building the window.
    // Done here, on the main thread, where the eviction's check runs too.
    GENERATION.fetch_add(1, Ordering::SeqCst);
    // Building waits for the event loop, which is running this shortcut handler.
    let app = app.clone();
    std::thread::spawn(move || {
        let was_warm = app.get_webview_window(LABEL).is_some();
        let workspaces = load_workspaces(&app);
        match window(&app) {
            Ok(w) => {
                ARMED.store(false, Ordering::SeqCst);
                place(&app, &w);
                // Pre-push fresh workspace data so a warm switcher renders with
                // zero JS->Rust round-trip before paint.
                let _ = app.emit_to(LABEL, EVENT_OPEN, &workspaces);
                let _ = w.show();
                // Use Win32 `focus_window` directly (handles foreground lock via
                // AttachThreadInput), with a brief fallback check until focused.
                #[cfg(windows)]
                if let Ok(hwnd) = w.hwnd() {
                    let _ = cf_windows::focus_window(hwnd.0 as isize);
                }
                // Up to 500 ms: a cold WebView2 can take that long to be on
                // screen, and a focus request made before then is taken back.
                for _ in 0..50 {
                    if w.is_visible().unwrap_or(false) && w.is_focused().unwrap_or(false) {
                        ARMED.store(true, Ordering::SeqCst);
                        break;
                    }
                    let _ = w.set_focus();
                    std::thread::sleep(Duration::from_millis(10));
                }
                tracing::debug!(
                    warm = was_warm,
                    elapsed_ms = began.elapsed().as_millis() as u64,
                    "switcher opened"
                );
            }
            Err(e) => {
                tracing::warn!("could not open the switcher: {e}");
                crate::shell::toast(
                    &app,
                    "Switcher not available",
                    "The switcher window could not be opened.",
                );
            }
        }
    });
}

#[tauri::command]
pub async fn hide_switcher(app: AppHandle) -> CmdResult<()> {
    if let Some(w) = app.get_webview_window(LABEL) {
        dismiss(&app, &w);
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
    start_switch(&app, target, note);
    Ok(())
}

/// The card a finished switch leaves on screen, with the note left for it.
pub(crate) fn show_result(app: &AppHandle, report: &RestoreReport) {
    let secs = report.duration_ms as f64 / 1000.0;
    let problems = report.needs_attention();
    let mut body =
        crate::pipe::card_body(report.what_needs_you_briefly(), report.steps.len(), secs);
    if let Some(v) = report.auto_saved_version {
        body.push_str(&format!(
            " · saved “{}” v{v}",
            report.switched_from.as_deref().unwrap_or("previous")
        ));
    }
    let title = if report.cancelled {
        format!("Switch to “{}” cancelled", report.workspace)
    } else if problems > 0 {
        format!("“{}” needs attention", report.workspace)
    } else {
        format!("“{}” is ready", report.workspace)
    };
    let kind = if problems > 0 || report.cancelled {
        "error"
    } else {
        "saved"
    };
    let note = crate::pipe::card_note(report.note.as_deref(), report.cancelled);
    crate::overlay::show_with_note(app, kind, &title, note, &body);
}

/// Switch to the workspace with id `target` in the background and report on the
/// on-screen card. Does nothing while such a switch is already running.
pub fn start_switch(app: &AppHandle, target: String, note: Option<String>) {
    if let Some(w) = app.get_webview_window(LABEL) {
        dismiss(app, &w);
    }
    // Atomically claim the switch slot before showing the toast or spawning,
    // so a double Enter/click never clobbers an in-flight switch or its guard.
    if SWITCHING.swap(true, Ordering::SeqCst) {
        return;
    }
    struct SwitchingGuard;
    impl Drop for SwitchingGuard {
        fn drop(&mut self) {
            SWITCHING.store(false, Ordering::SeqCst);
        }
    }
    let switching_guard = SwitchingGuard;
    let app = app.clone();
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
            park: None,
        };
        let state = app.state::<AppState>();
        let result = run_restore(app.clone(), &state, request, Feedback::Card).await;
        drop(_switching_guard);
        match result {
            Ok(report) => {
                show_result(&app, &report);
                let problems = report.needs_attention();
                if problems > 0 {
                    // Open the window on the full report, with Retry.
                    crate::ui::send(
                        &app,
                        crate::ui::UiAction {
                            kind: crate::ui::UiActionKind::Report,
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
}
