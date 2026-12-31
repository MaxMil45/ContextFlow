//! The tray app serves this user's pipe, so the desktop icon and `contextflow`
//! hand their restores to it instead of each starting from scratch. With the
//! app closed they do the work themselves, exactly the same way.
//!
//! A switch handed over this way shows the same on-screen card as one started
//! from the switcher: what is coming back as it happens, then the result.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use cf_app::service::{what_needs_you_briefly, Controls, Service};
use cf_app::session::Paths;
use cf_ipc::{RequestBody, ResponseBody, RestoreRequest, RestoreSummary};
use tauri::{AppHandle, Emitter, Manager};

use crate::state::AppState;

/// Stop serving the named pipe if it is running. Non-blocking / bounded so app
/// exit can never hang.
pub fn stop(app: &AppHandle) {
    let handle = app
        .state::<AppState>()
        .pipe_stop
        .lock()
        .ok()
        .and_then(|mut slot| slot.take());
    if let Some(h) = handle {
        std::thread::spawn(move || h.stop());
    }
}

/// A restore from the pipe is running (the switcher's shortcut then ends it).
static RESTORING: AtomicBool = AtomicBool::new(false);

pub fn restoring() -> bool {
    RESTORING.load(Ordering::SeqCst)
}

struct RestoringGuard;
impl Drop for RestoringGuard {
    fn drop(&mut self) {
        RESTORING.store(false, Ordering::SeqCst);
    }
}

/// Run a restore someone asked for over the pipe, showing it on the card and
/// in the main window, where it can be cancelled or finished early.
fn restore(app: &AppHandle, service: &Service, request: RestoreRequest) -> ResponseBody {
    let state = app.state::<AppState>();
    let controls = Controls {
        cancel: Arc::new(AtomicBool::new(false)),
        finish_early: crate::commands::finish_from_card(app, &state),
    };
    // Taken by a restore of the app itself: the one running keeps its card.
    let Ok(Some(_slot)) = crate::commands::claim_restore(&state, controls.cancel.clone()) else {
        return ResponseBody::Busy;
    };
    crate::commands::offer_finish(&state, &controls.finish_early);
    RESTORING.store(true, Ordering::SeqCst);
    let _restoring = RestoringGuard;
    let _outside = crate::outside::begin(app, &request.workspace);
    service.handle_with(RequestBody::Restore(request), Some(&controls), &|m| {
        crate::outside::line(app, m);
    })
}

/// Start serving in the background. Not when the app runs on a custom
/// database or config (`CONTEXTFLOW_DB` / `CONTEXTFLOW_CONFIG`): clients only
/// ask the pipe when they use the per-user ones, and must get those.
pub fn serve(app: &AppHandle, paths: &Paths) {
    if crate::state::separate_data() {
        tracing::info!("pipe not served: this app uses a custom database or config");
        return;
    }
    let (config, db_path, app) = (paths.config.clone(), paths.db.clone(), app.clone());
    std::thread::spawn(move || {
        let served = (|| -> anyhow::Result<()> {
            let name = cf_ipc::default_pipe_name()?;
            // Fails if the pipe already exists: an old `contextflow-agent` is
            // still running. The icon and CLI then keep using that one.
            let server = cf_ipc::Server::bind(&name)?;
            if let Ok(mut slot) = app.state::<AppState>().pipe_stop.lock() {
                *slot = Some(server.stop_handle());
            }
            let db = crate::state::open_db(&db_path)?;
            tracing::info!("serving the desktop icon and the CLI over the pipe");
            let service = Service::new(config, db);
            server.run(move |request: RequestBody| {
                if matches!(request, RequestBody::Restore(_) | RequestBody::Leave(_)) {
                    crate::display_watch::cancel_pending();
                }
                let began = Instant::now();
                // Only a switch shows the card; a `leave` or `hello` never
                // clears an active restore's card.
                let reply = match request {
                    RequestBody::Restore(r) => {
                        let reply = restore(&app, &service, r);
                        show_result(&app, &reply, began.elapsed());
                        reply
                    }
                    other => service.handle(other),
                };
                match &reply {
                    ResponseBody::Restored(s) => {
                        let _ = app.emit(crate::hotkey::EVENT_CAPTURE_SAVED, s.workspace.clone());
                        crate::shell::refresh_tray(&app);
                    }
                    ResponseBody::Left(s) => {
                        let _ = app.emit(
                            crate::hotkey::EVENT_CAPTURE_SAVED,
                            s.workspace.clone().unwrap_or_default(),
                        );
                        crate::shell::refresh_tray(&app);
                    }
                    _ => {}
                }
                reply
            })?;
            Ok(())
        })();
        match served {
            Ok(()) => tracing::info!("stopped serving the pipe"),
            Err(e) => tracing::warn!("not serving the pipe: {e:#}"),
        }
    });
}

/// The card a finished switch leaves on screen. `busy` shows nothing: the
/// switch already running shows its own.
fn show_result(app: &AppHandle, reply: &ResponseBody, took: Duration) {
    match reply {
        ResponseBody::Restored(s) => {
            let (kind, title, body) = result_card(s, took);
            let note = card_note(s.note.as_deref(), s.cancelled);
            crate::overlay::show_with_note(app, kind, &title, note, &body);
        }
        ResponseBody::Error(e) => {
            crate::overlay::show(app, "error", "The switch didn't happen", &e.message);
        }
        _ => {}
    }
}

/// "7 apps · 2.1 s", after `needs_you`: what needs the user comes first, as the
/// card has room for two lines.
pub(crate) fn card_body(needs_you: Option<String>, apps: usize, secs: f64) -> String {
    let plural = if apps == 1 { "" } else { "s" };
    let done = format!("{apps} app{plural} · {secs:.1} s");
    match needs_you {
        Some(what) => format!("{what} · {done}"),
        None => done,
    }
}

/// The note to show on the card: what you left for when you came back. Not
/// after a cancelled switch, which didn't bring you back.
pub(crate) fn card_note(note: Option<&str>, cancelled: bool) -> Option<&str> {
    note.map(str::trim).filter(|n| !n.is_empty() && !cancelled)
}

/// "“Focus” is ready", "7 apps · 2.1 s · saved “Mail” v12".
///
/// The time is how long it took to be ready, as the app's own switches show
/// it: waiting for a slow cleanup after that doesn't count.
fn result_card(s: &RestoreSummary, took: Duration) -> (&'static str, String, String) {
    let took = took.saturating_sub(Duration::from_millis(s.cleanup_wait_ms));
    let mut body = card_body(what_needs_you_briefly(s), s.steps.len(), took.as_secs_f64());
    if let Some(left) = &s.left {
        if let Some(v) = left.version {
            body.push_str(&format!(" · saved “{}” v{v}", left.workspace));
        }
    }
    if s.cancelled {
        (
            "error",
            format!("Switch to “{}” cancelled", s.workspace),
            body,
        )
    } else if s.problems.is_empty() {
        ("saved", format!("“{}” is ready", s.workspace), body)
    } else {
        ("error", format!("“{}” needs attention", s.workspace), body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cf_ipc::{Problem, Saved, Step};

    #[test]
    fn the_card_shows_the_note_you_left() {
        let note = Some(" reply to the pricing objection ");
        assert_eq!(
            card_note(note, false),
            Some("reply to the pricing objection")
        );
        assert_eq!(card_note(note, true), None, "a cancelled switch");
        assert_eq!(card_note(Some("  "), false), None);
        assert_eq!(card_note(None, false), None);
    }

    #[test]
    fn the_card_says_what_came_back() {
        let step = |a: &str| Step {
            application: a.into(),
            status: "success".into(),
            message: String::new(),
        };
        let mut s = RestoreSummary {
            workspace: "Focus".into(),
            steps: vec![step("code"), step("chrome")],
            left: Some(Saved {
                workspace: "Mail".into(),
                version: Some(12),
                not_saved: None,
            }),
            ..Default::default()
        };
        let (kind, title, body) = result_card(&s, Duration::from_millis(2100));
        assert_eq!(kind, "saved");
        assert_eq!(title, "“Focus” is ready");
        assert_eq!(body, "2 apps · 2.1 s · saved “Mail” v12");

        // Ready after 2.1 s; the cleanup then took another 6 s.
        s.cleanup_wait_ms = 6000;
        let (_, _, body) = result_card(&s, Duration::from_millis(8100));
        assert_eq!(body, "2 apps · 2.1 s · saved “Mail” v12");
        s.cleanup_wait_ms = 0;

        s.problems.push(Problem {
            subject: "code".into(),
            message: "not found".into(),
        });
        s.left = None;
        let (kind, title, body) = result_card(&s, Duration::from_millis(900));
        assert_eq!(
            (kind, title.as_str(), body.as_str()),
            (
                "error",
                "“Focus” needs attention",
                "code needs your attention · 2 apps · 0.9 s"
            )
        );

        s.cancelled = true;
        let (kind, title, _) = result_card(&s, Duration::from_millis(900));
        assert_eq!(
            (kind, title.as_str()),
            ("error", "Switch to “Focus” cancelled")
        );
    }
}
