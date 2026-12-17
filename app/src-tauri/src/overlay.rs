//! The on-screen confirmation for quick capture: a small card in the corner of
//! the screen that appears the instant the shortcut is pressed ("Saving…"),
//! becomes "Saved …", and fades away. It never takes focus and lets clicks
//! through, so it doesn't get in the way of what you were doing.
//!
//! The window is created when a card is shown and closed when it fades, so no
//! web view stays in memory between captures. It loads `toast.html`, a tiny page
//! with no framework, which asks for the current card as soon as it loads.

use std::sync::{mpsc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{
    AppHandle, Emitter, LogicalSize, PhysicalPosition, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};

pub const LABEL: &str = "toast";
const EVENT: &str = "toast://show";

/// Card size in logical pixels.
const WIDTH: f64 = 380.0;
const HEIGHT: f64 = 92.0;
/// Gap to the screen corner, in logical pixels.
const MARGIN: f64 = 16.0;
/// How long a result stays on screen; problems stay longer so they can be read.
const LINGER: Duration = Duration::from_millis(3200);
const LINGER_PROBLEM: Duration = Duration::from_millis(9000);
/// Keep the hidden toast web view warm for this long between cards so repeat
/// captures and switches appear instantaneously, then close it to free memory.
const IDLE_EVICT: Duration = Duration::from_secs(300);

#[derive(Clone, Serialize)]
pub struct Message {
    /// Monotonic generation so the toast page never overwrites a newer card
    /// with a stale `current_toast` response.
    generation: u64,
    /// `saving`, `saved` or `error`.
    kind: &'static str,
    title: String,
    body: String,
}

/// Generation counter and current card under one lock so concurrent `show()`
/// calls can never interleave and leave `CURRENT` stale.
static STATE: Mutex<(u64, Option<Message>)> = Mutex::new((0, None));

struct Work {
    app: AppHandle,
    message: Message,
    generation: u64,
}

fn worker() -> Option<&'static mpsc::Sender<Work>> {
    static TX: OnceLock<Option<mpsc::Sender<Work>>> = OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Work>();
        match std::thread::Builder::new()
            .name("toast-overlay".into())
            .spawn(move || run_worker(rx))
        {
            Ok(_) => Some(tx),
            Err(e) => {
                tracing::warn!("could not start toast worker: {e}");
                None
            }
        }
    })
    .as_ref()
}

fn run_worker(rx: mpsc::Receiver<Work>) {
    let mut active_window: Option<WebviewWindow> = None;
    let mut hide_at: Option<(Instant, u64)> = None;
    let mut evict_at: Option<Instant> = None;

    loop {
        let next = if let Some((deadline, gen)) = hide_at {
            let wait = deadline.saturating_duration_since(Instant::now());
            match rx.recv_timeout(wait) {
                Ok(w) => Some(w),
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    let should_hide = {
                        let mut s = STATE.lock().unwrap_or_else(|p| p.into_inner());
                        if s.0 == gen {
                            s.1.take();
                            true
                        } else {
                            false
                        }
                    };
                    if should_hide {
                        if let Some(w) = active_window.as_ref() {
                            let _ = w.hide();
                            evict_at = Some(Instant::now() + IDLE_EVICT);
                        }
                    }
                    hide_at = None;
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        } else if let Some(deadline) = evict_at {
            let wait = deadline.saturating_duration_since(Instant::now());
            match rx.recv_timeout(wait) {
                Ok(w) => Some(w),
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if let Some(w) = active_window.take() {
                        let _ = w.close();
                    }
                    evict_at = None;
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        } else {
            match rx.recv() {
                Ok(w) => Some(w),
                Err(_) => break,
            }
        };
        let Some(work) = next else { continue };
        // Skip messages already superseded while queued.
        let current_gen = STATE.lock().unwrap_or_else(|p| p.into_inner()).0;
        if current_gen != work.generation {
            continue;
        }
        evict_at = None;
        let window = match crate::ui::find_or_build(&work.app, LABEL, build) {
            Ok(w) => w,
            Err(e) => {
                tracing::warn!("could not show the on-screen card: {e}");
                if work.message.kind != "saving" {
                    crate::shell::toast(&work.app, &work.message.title, &work.message.body);
                }
                continue;
            }
        };
        place(&work.app, &window);
        // Update the DOM before showing so a warm hidden card never flashes old text.
        let _ = work.app.emit_to(LABEL, EVENT, work.message.clone());
        let _ = window.show();
        active_window = Some(window);
        hide_at = if work.message.kind != "saving" {
            let linger = if work.message.kind == "error" {
                LINGER_PROBLEM
            } else {
                LINGER
            };
            Some((Instant::now() + linger, work.generation))
        } else {
            None
        };
    }
}

fn build(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    let window = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("toast.html".into()))
        .title("ContextFlow")
        .inner_size(WIDTH, HEIGHT)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .focusable(false)
        .focused(false)
        .visible(false)
        .build()?;
    // Clicks go to whatever is underneath.
    window.set_ignore_cursor_events(true)?;
    Ok(window)
}

/// The card to show, asked for by `toast.html` when it loads.
#[tauri::command]
pub async fn current_toast() -> crate::error::CmdResult<Option<Message>> {
    Ok(STATE.lock().unwrap_or_else(|p| p.into_inner()).1.clone())
}

/// Put the card in the bottom-right corner of the screen the mouse is on.
fn place(app: &AppHandle, window: &WebviewWindow) {
    let monitor = app
        .cursor_position()
        .ok()
        .and_then(|p| app.monitor_from_point(p.x, p.y).ok().flatten())
        .or_else(|| app.primary_monitor().ok().flatten());
    let Some(monitor) = monitor else { return };
    let scale = monitor.scale_factor();
    let area = monitor.work_area();
    let _ = window.set_size(LogicalSize::new(WIDTH, HEIGHT));
    let w = (WIDTH * scale).round() as i32;
    let h = (HEIGHT * scale).round() as i32;
    let margin = (MARGIN * scale).round() as i32;
    let x = area.position.x + area.size.width as i32 - w - margin;
    let y = area.position.y + area.size.height as i32 - h - margin;
    let _ = window.set_position(PhysicalPosition::new(x, y));
}

/// Show `kind` ("saving", "saved" or "error") on screen. Messages are
/// processed in strict order by a single background worker so an older
/// `"saving"` progress line can never overwrite a newer `"saved"` card.
pub fn show(app: &AppHandle, kind: &'static str, title: &str, body: &str) -> bool {
    let (generation, message) = {
        let mut s = STATE.lock().unwrap_or_else(|p| p.into_inner());
        s.0 = s.0.saturating_add(1);
        let generation = s.0;
        let message = Message {
            generation,
            kind,
            title: title.to_string(),
            body: body.to_string(),
        };
        s.1 = Some(message.clone());
        (generation, message)
    };
    worker().is_some_and(|tx| {
        tx.send(Work {
            app: app.clone(),
            message,
            generation,
        })
        .is_ok()
    })
}
