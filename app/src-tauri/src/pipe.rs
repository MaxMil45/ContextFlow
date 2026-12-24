//! The tray app serves this user's pipe, so the desktop icon and `contextflow`
//! hand their restores to it instead of each starting from scratch. With the
//! app closed they do the work themselves, exactly the same way.
//!
//! A switch handed over this way shows the same on-screen card as one started
//! from the switcher: what is coming back as it happens, then the result.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use cf_app::session::Paths;
use cf_ipc::{RequestBody, ResponseBody, RestoreSummary};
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

struct RestoreCounterGuard(Arc<AtomicUsize>);
impl Drop for RestoreCounterGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Start serving in the background. Not when the app runs on a custom
/// database or config (`CONTEXTFLOW_DB` / `CONTEXTFLOW_CONFIG`): clients only
/// ask the pipe when they use the per-user ones, and must get those.
pub fn serve(app: &AppHandle, paths: &Paths) {
    if std::env::var_os("CONTEXTFLOW_DB").is_some()
        || std::env::var_os("CONTEXTFLOW_CONFIG").is_some()
    {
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
            // Only a switch shows the card; a `leave` or `hello` never clears
            // an active restore's card.
            let active_restores = Arc::new(AtomicUsize::new(0));
            let (card_app, card_on) = (app.clone(), active_restores.clone());
            let service = cf_app::service::Service::new(config, db).with_progress(move |m| {
                if card_on.load(Ordering::SeqCst) > 0 {
                    crate::overlay::show(&card_app, "saving", "Switching…", m);
                }
            });
            server.run(move |request: RequestBody| {
                let restore = matches!(request, RequestBody::Restore(_));
                if matches!(request, RequestBody::Restore(_) | RequestBody::Leave(_)) {
                    crate::display_watch::cancel_pending();
                }
                let _guard = restore.then(|| {
                    active_restores.fetch_add(1, Ordering::SeqCst);
                    RestoreCounterGuard(active_restores.clone())
                });
                let began = Instant::now();
                let reply = service.handle(request);
                if restore {
                    show_result(&app, &reply, began.elapsed());
                }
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
            crate::overlay::show(app, kind, &title, &body);
        }
        ResponseBody::Error(e) => {
            crate::overlay::show(app, "error", "The switch didn't happen", &e.message);
        }
        _ => {}
    }
}

/// "“Focus” is ready", "7 apps · 2.1 s · saved “Mail” v12".
///
/// The time is how long it took to be ready, as the app's own switches show
/// it: waiting for a slow cleanup after that doesn't count.
fn result_card(s: &RestoreSummary, took: Duration) -> (&'static str, String, String) {
    let took = took.saturating_sub(Duration::from_millis(s.cleanup_wait_ms));
    let mut body = format!("{} apps · {:.1} s", s.steps.len(), took.as_secs_f64());
    if !s.problems.is_empty() {
        body.push_str(&format!(" · {} need attention", s.problems.len()));
    }
    if let Some(left) = &s.left {
        if let Some(v) = left.version {
            body.push_str(&format!(" · saved “{}” v{v}", left.workspace));
        }
    }
    if s.problems.is_empty() {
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
                "2 apps · 0.9 s · 1 need attention"
            )
        );
    }
}
