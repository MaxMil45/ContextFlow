//! The restore pipeline: bring a saved workspace back on the desktop.
//!
//! For every saved application the engine
//!   1. reuses it if it is already running (so restore is safe to run twice),
//!   2. otherwise checks the executable and launches it,
//!   3. waits (bounded) for its windows to appear and settle,
//!   4. moves each window to its saved position, falling back to an available
//!      monitor when the original one is gone.
//!
//! Applications are independent: a failure in one never stops the others, and
//! nothing is ever force-closed. Every application gets an explicit result.

mod browser;
mod copies;
mod desktop;
mod editors;
mod finish;
mod folders;
mod pairing;
mod plan;
mod poll;
mod resolve;
mod window_open;

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, Instant};

use cf_core::{
    ApplicationState, MonitorInfo, RestoreStatus, SnapshotPayload, WindowState, WorkspaceEnv,
};
use cf_windows::DiscoveredWindow;
use serde::Serialize;

pub use desktop::{Desktop, PlaceError, WindowsDesktop};
pub use finish::{FinishEarly, WaitingFor};
pub use folders::FolderState;
pub use resolve::launcher_from_ancestry;

use plan::{
    cancelled_step, fit_to_layout, importance_order, overall_status, plan_launch, window_app_id,
    LaunchPlan,
};
pub(crate) use plan::{is_env_target, Budget};
use poll::{
    finish_now, finish_running_sequence, place_ready, waiting_for, Deferred, DeferredWork, Launch,
    Pending, Results, RunningWork, Waiting, WindowSequence,
};

/// The program a restore starts instead of `exe_path` when that is a helper
/// process (`steamwebhelper.exe` is started through `Steam.exe`), if this
/// computer has it. Shown by the approval review, so what a person approves is
/// what a restore runs.
pub fn helper_launch_target(exe_path: &str) -> Option<String> {
    resolve::helper_launcher(exe_path, &|p| Path::new(p).is_file())
}

#[derive(Debug, Clone)]
pub struct RestoreOptions {
    /// Longest wait for an application's windows after launching it.
    pub timeout: Duration,
    /// After the first window appears, wait this long without further changes
    /// before placing (apps often open several windows in quick succession).
    pub settle: Duration,
    /// Optional per-application settle overrides learned from past restores
    /// (`application_id -> settle duration`). Apps not listed fall back to `settle`.
    pub app_settle: HashMap<String, Duration>,
    /// Restore only these application ids (empty = all).
    pub only: Vec<String>,
    /// Report what would happen without launching or moving anything.
    pub dry_run: bool,
    /// With `dry_run`: describe the snapshot without looking at any saved path
    /// on disk (programs, folders). For a workspace imported from a file and
    /// not yet approved: its paths may point at network shares, and merely
    /// checking them would reach out to those machines.
    pub describe_only: bool,
    /// Most saved tabs reopened per browser window.
    pub max_tabs_per_window: usize,
    /// Longest the whole restore may take, however many applications there are.
    pub overall_timeout: Duration,
    /// Set this flag (from another thread) to stop the restore early. Nothing
    /// already started is closed; applications not yet started are skipped.
    pub cancel: Option<Arc<AtomicBool>>,
    /// Lets the user end the wait for windows that haven't appeared, keeping
    /// everything already in place.
    pub finish_early: Option<Arc<FinishEarly>>,
    /// How long the restore waits for nothing but missing windows before it
    /// says which, and offers to finish without them. The wait itself is not
    /// shortened.
    pub offer_finish_after: Duration,
    /// Per-workspace environment variables passed only to freshly started
    /// terminals and editors (never to browsers, Explorer, or already-running apps).
    pub env: WorkspaceEnv,
    /// Reposition windows of already-running applications only: never launch
    /// missing apps, never open additional browser tabs or editor/Explorer/terminal
    /// windows, and skip non-running apps (`NOT_RUNNING`).
    pub layout_only: bool,
    /// Never steal focus or restack windows above what the user is working in.
    pub no_focus: bool,
    /// Opt-in: reopen saved Microsoft Office (Word, Excel, PowerPoint)
    /// documents instead of launching the bare app. Off by default.
    pub office_documents: bool,
    /// Saved windows that are known to be still open: (index in
    /// `SnapshotPayload::windows`, window handle). They go back to their own
    /// places before the rest is matched by title and position. The caller
    /// must have checked that each handle is still the window that was saved.
    pub same_windows: Vec<(usize, isize)>,
}

impl Default for RestoreOptions {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(20),
            settle: Duration::from_millis(1500),
            app_settle: HashMap::new(),
            only: Vec::new(),
            dry_run: false,
            describe_only: false,
            max_tabs_per_window: 50,
            overall_timeout: Duration::from_secs(120),
            cancel: None,
            finish_early: None,
            offer_finish_after: Duration::from_secs(4),
            env: WorkspaceEnv::default(),
            layout_only: false,
            no_focus: false,
            office_documents: false,
            same_windows: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StepReport {
    pub application_id: String,
    pub status: RestoreStatus,
    /// Stable machine-readable code for failures and skips.
    pub code: Option<&'static str>,
    pub message: String,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RestoreRun {
    pub steps: Vec<StepReport>,
    pub overall: RestoreStatus,
    /// Where the time went, in milliseconds: `scan` (reading the desktop),
    /// `start` (starting programs), `wait` (for their windows) and `place`.
    pub phases: Vec<(&'static str, u64)>,
    /// Milliseconds from the start until the first window was in place.
    pub first_window_ms: Option<u64>,
    /// The system's handle of every window put where the snapshot wants it,
    /// whether the restore opened it or found it already open. Only good while
    /// those windows are open, so never saved or sent anywhere.
    #[serde(skip)]
    pub placed_windows: Vec<isize>,
    /// Subset of `placed_windows` that were actually moved or changed state
    /// (excludes windows that were already in their saved position and state).
    #[serde(skip)]
    pub moved_windows: Vec<isize>,
    /// The saved windows (index in `SnapshotPayload::windows`) that have no
    /// window after this restore, of the applications it was asked to bring
    /// back. Empty for a dry run and a layout-only restore, which bring
    /// nothing back.
    #[serde(skip)]
    pub missing_windows: Vec<usize>,
    /// How windows behaved while being waited for (see [`Observation`]). Kept
    /// with the run's history so the waits can be tuned from real switches.
    #[serde(skip)]
    pub observations: Vec<Observation>,
}

/// One measurement of how an application's windows behaved during a restore.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observation {
    /// `recheck`: a new browser or editor window placed a second time;
    /// `status` is `corrected` when that second placement moved it (the app
    /// had moved it after the first) and `steady` when it changed nothing,
    /// and `ms` is when it was last seen moving after the first placement (0
    /// if never seen moving).
    ///
    /// `settle`: a started application's windows; `ms` is how long after its
    /// first window they last changed in number, `status` is `settled`,
    /// `settled_early` (it settled within a learned per-app wait shorter than
    /// the default, so later windows could have been missed) or `timed_out`.
    pub kind: &'static str,
    pub application_id: String,
    pub status: &'static str,
    pub ms: u64,
}

impl RestoreRun {
    /// Steps a user should look at.
    pub fn problems(&self) -> impl Iterator<Item = &StepReport> {
        self.steps
            .iter()
            .filter(|s| !matches!(s.status, RestoreStatus::Success | RestoreStatus::Skipped))
    }
}

/// Lower-case executable stem, e.g. `C:\...\Code.exe` -> `code`.
pub fn application_id(executable_path: &str) -> String {
    Path::new(executable_path)
        .file_stem()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_else(|| "unknown".into())
}

/// Longest pause between two looks at the desktop while waiting for windows.
/// A look costs well under a millisecond (`window_scan_cost` in `cf-windows`
/// measured 0.17 ms), so a short pause wastes nothing; a long one is time the
/// user waits after a window is already there (it was 500 ms).
pub(crate) const POLL_MAX: Duration = Duration::from_millis(50);

/// Restore `payload` onto `desktop`. `log` receives short progress lines.
///
/// The desk fills up in stages, most important application first within each:
///   1. applications already running are put in place at once;
///   2. the others are started, without waiting for any of them;
///   3. running browsers and editors get the tabs and folders they are missing;
///   4. browsers and editors that are not running are started with theirs;
///
/// and every started application is put in place as soon as its windows
/// settle, also while stages 3 and 4 are still waiting for windows.
pub fn restore(
    desktop: &dyn Desktop,
    payload: &SnapshotPayload,
    opts: &RestoreOptions,
    log: &mut dyn FnMut(&str),
) -> RestoreRun {
    let began = Instant::now();
    let monitors: Vec<MonitorInfo> = desktop.monitors().unwrap_or_else(|e| {
        log(&format!("warning: could not read monitors ({e})"));
        Vec::new()
    });
    // Saved on another display layout? Then keep each window's share of the
    // screen. Everything below works with these adjusted windows.
    let adjusted = fit_to_layout(payload, &monitors);
    let payload = adjusted.as_ref().unwrap_or(payload);
    let timed = desktop::Timed::new(desktop, &payload.windows);
    let desktop: &dyn Desktop = &timed;
    let baseline_windows = desktop.windows().unwrap_or_else(|e| {
        log(&format!("warning: could not read open windows ({e})"));
        Vec::new()
    });
    // Lazily queried once, only if an app has windows missing from the current
    // desktop.
    let mut uncertain_apps = std::collections::HashSet::new();
    let desktop_scan_failed = std::cell::Cell::new(false);
    let mut other_desktop_windows: Option<Vec<DiscoveredWindow>> = None;
    let mut on_other_desktops = |app: &ApplicationState| {
        let others = other_desktop_windows.get_or_insert_with(|| {
            desktop.other_desktop_windows().unwrap_or_else(|e| {
                desktop_scan_failed.set(true);
                tracing::debug!(
                    error = %e,
                    "could not check windows on other virtual desktops"
                );
                Vec::new()
            })
        });
        others
            .iter()
            .filter(|w| window_app_id(w).as_deref() == Some(app.application_id.as_str()))
            .count()
    };

    let budget = Budget::new(opts);
    let only: Vec<String> = opts.only.iter().map(|s| s.to_lowercase()).collect();
    let apps: Vec<&ApplicationState> = importance_order(payload)
        .into_iter()
        .filter(|a| only.is_empty() || only.contains(&a.application_id))
        .collect();
    let mut results = Results {
        steps: Vec::new(),
        total: apps.len(),
        quiet: opts.dry_run,
        missing_folders: Vec::new(),
    };
    let mut waiting = Waiting {
        apps: Vec::new(),
        sequences: Vec::new(),
        rechecks: Vec::new(),
        observations: Vec::new(),
    };
    let mut running_work: Vec<RunningWork> = Vec::new();
    let mut launches: Vec<Launch> = Vec::new();
    let mut deferred: Vec<Deferred> = Vec::new();

    // Work out what each application needs. Nothing is started here.
    for app in apps {
        // Once cancelled, this and every remaining application is skipped.
        if budget.cancelled() {
            results.push(cancelled_step(app), log);
            continue;
        }
        let began = Instant::now();
        let step = |status, code, message: String| StepReport {
            application_id: app.application_id.clone(),
            status,
            code,
            message,
            duration_ms: began.elapsed().as_millis() as u64,
        };

        let existing: HashSet<isize> = baseline_windows
            .iter()
            .filter(|w| window_app_id(w).as_deref() == Some(app.application_id.as_str()))
            .map(|w| w.hwnd)
            .collect();
        let mut saved: Vec<&WindowState> = payload
            .windows
            .iter()
            .filter(|w| w.application_id == app.application_id)
            .collect();

        if opts.dry_run && opts.describe_only {
            let msg = if existing.is_empty() {
                if opts.layout_only {
                    "not running; would be skipped in layout-only restore".to_string()
                } else {
                    format!(
                        "would be started ({} window(s)) once the workspace is approved",
                        saved.len()
                    )
                }
            } else {
                "already running; its windows would be repositioned once the workspace is approved"
                    .to_string()
            };
            results.push(step(RestoreStatus::Skipped, Some("DRY_RUN"), msg), log);
            continue;
        }

        let tabs = browser::tab_state(app);
        let mut folders = editors::editor_work(app, desktop, opts);
        // The title of an editor or Explorer window says what is open in it, so
        // one that shows something else by now is not the saved one any more.
        let mut kept = copies::still_open(
            payload,
            app,
            &opts.same_windows,
            &baseline_windows,
            folders.is_some(),
        );

        // A saved folder that can't be opened is named, not opened.
        if let (Some(work), false) = (&mut folders, opts.layout_only) {
            let open: Vec<&DiscoveredWindow> = (baseline_windows.iter())
                .filter(|w| existing.contains(&w.hwnd))
                .collect();
            let why = folders::take_out_missing(desktop, work, &mut saved, &mut kept, &open);
            if !why.is_empty() {
                results
                    .missing_folders
                    .push((app.application_id.clone(), why.join("; ")));
                if saved.is_empty() && work.items.is_empty() {
                    let (status, code) = if opts.dry_run {
                        (RestoreStatus::Skipped, "DRY_RUN")
                    } else {
                        (RestoreStatus::Failed, poll::FOLDER_MISSING)
                    };
                    results.push(step(status, Some(code), String::new()), log);
                    continue;
                }
            }
        }

        // A running app is only repositioned. If it has no window on this
        // desktop but is already open on another virtual desktop, leave it
        // there rather than launching a second copy. File Explorer is exempt
        // because each Explorer window is an independent folder.
        let plan = if existing.is_empty() {
            let other_count = if app.application_id == "explorer" {
                0
            } else {
                on_other_desktops(app)
            };
            if other_count > 0 {
                let extra = if opts.layout_only {
                    String::new()
                } else {
                    match (&tabs, &folders) {
                        (Some(_), _) => " (saved tabs weren't added)".to_string(),
                        (None, Some(f)) => format!(" (saved {} weren't added)", f.wording.noun),
                        (None, None) => String::new(),
                    }
                };
                let action = match (opts.dry_run, opts.layout_only) {
                    (true, true) => "would be left there",
                    (false, true) => "left there",
                    (true, false) => "would be left there instead of starting a second copy",
                    (false, false) => "left there instead of starting a second copy",
                };
                results.push(
                    step(
                        RestoreStatus::Skipped,
                        Some("OTHER_DESKTOP"),
                        format!(
                            "already open on another virtual desktop ({other_count} window(s)); {action}{extra}"
                        ),
                    ),
                    log,
                );
                continue;
            }
            if opts.layout_only {
                let msg = if opts.dry_run {
                    "not running; would be skipped in layout-only restore"
                } else {
                    "not running; skipped in layout-only restore"
                };
                results.push(
                    step(RestoreStatus::Skipped, Some("NOT_RUNNING"), msg.into()),
                    log,
                );
                continue;
            }
            match plan_launch(desktop, app) {
                Ok(p) => Some(p),
                Err((status, code, message)) => {
                    results.push(step(status, Some(code), message), log);
                    continue;
                }
            }
        } else {
            None
        };

        // A program that was open more than once is started again for each copy
        // that isn't there. Browsers and editors open their own windows.
        let mut notes = Vec::new();
        let own_windows = tabs.is_some() || folders.as_ref().is_some_and(|f| !f.items.is_empty());
        let again = if opts.layout_only || own_windows {
            None
        } else if let Some(plan) = &plan {
            copies::Copies::new(app, plan, copies::cold_extra_starts(app, &saved))
        } else if folders.is_some() {
            None
        } else {
            let open: Vec<&DiscoveredWindow> = (baseline_windows.iter())
                .filter(|w| existing.contains(&w.hwnd))
                .collect();
            match copies::missing_windows(app, &saved, &open, &kept) {
                0 => None,
                _ if on_other_desktops(app) > 0 => {
                    notes.push(
                        "it also has a window on another virtual desktop, so it wasn't started again"
                            .to_string(),
                    );
                    None
                }
                missing => match plan_launch(desktop, app) {
                    Ok(plan) => copies::Copies::new(app, &plan, missing),
                    Err((_, _, why)) => {
                        notes.push(why);
                        None
                    }
                },
            }
        };

        let uncertain = desktop_scan_failed.get()
            && app.application_id != "explorer"
            && (plan.is_some() || again.is_some());
        if uncertain {
            uncertain_apps.insert(app.application_id.as_str());
        }

        if opts.dry_run {
            let msg = if opts.layout_only {
                "already running; its windows would be repositioned".to_string()
            } else {
                match (&plan, &tabs, &folders) {
                    (Some(_), Some(t), _) => format!(
                        "would be started with {} tab(s) in {} window(s)",
                        t.tab_count(),
                        t.windows.len()
                    ),
                    (None, Some(t), _) => format!(
                        "already running; its windows would be repositioned and any of its {} saved tab(s) that aren't open would be added",
                        t.tab_count()
                    ),
                    (Some(_), None, Some(f)) => {
                        format!("would be started with {} {}", f.count(), f.wording.noun)
                    }
                    (None, None, Some(f)) => format!(
                        "already running; its windows would be repositioned and any of its {} saved {} that aren't open would be added",
                        f.count(),
                        f.wording.noun
                    ),
                    (Some(_), None, None) => match &again {
                        Some(c) => format!("would be started {} times", c.left + 1),
                        None => "would be started".to_string(),
                    },
                    (None, None, None) => match &again {
                        Some(c) => format!(
                            "already running; its windows would be repositioned and it would be started {} more time(s)",
                            c.left
                        ),
                        None => "already running; its windows would be repositioned".to_string(),
                    },
                }
            };
            results.push(step(RestoreStatus::Skipped, Some("DRY_RUN"), msg), log);
            continue;
        }

        if opts.layout_only {
            let mut pending = Pending::new(app, saved, existing, false);
            pending.kept = kept;
            waiting.apps.push(pending);
            continue;
        }

        // A Store app (Windows Terminal) can't be given a folder by its saved
        // path; its own launcher can.
        let plan = match (plan, &folders) {
            (Some(LaunchPlan::Packaged(_)), Some(f)) if f.launcher.is_some() => {
                f.launcher.clone().map(LaunchPlan::Exe)
            }
            (plan, _) => plan,
        };

        match (plan, tabs, folders) {
            // A browser or VS Code that isn't running is started by opening its
            // saved windows. That is slow, so it waits until everything else has
            // started. Only defer when there is at least one launchable URL/item;
            // otherwise launch the program itself normally.
            (Some(LaunchPlan::Exe(exe)), Some(t), _)
                if t.windows.iter().any(|w| {
                    w.tabs
                        .iter()
                        .any(|tab| cf_browser::is_restorable_url(&tab.url))
                }) =>
            {
                deferred.push(Deferred {
                    app,
                    exe,
                    work: DeferredWork::Tabs(t),
                    saved,
                    began,
                })
            }
            (Some(LaunchPlan::Exe(exe)), _, Some(f)) if !f.items.is_empty() => {
                deferred.push(Deferred {
                    app,
                    exe,
                    work: DeferredWork::Folders(f),
                    saved,
                    began,
                })
            }
            (Some(plan), _, folders) => launches.push(Launch {
                app,
                plan,
                saved,
                baseline: existing,
                began,
                notes: folders.map(|f| f.notes).unwrap_or_default(),
                copies: again,
            }),
            (None, None, None) => {
                let mut pending = Pending::new(app, saved, existing, false);
                pending.kept = kept;
                pending.notes = notes;
                pending.copies = again;
                waiting.apps.push(pending);
            }
            (None, tabs, folders) => running_work.push(RunningWork {
                app,
                saved,
                baseline: existing,
                tabs,
                folders,
                kept,
            }),
        }
    }

    // 1. Everything already running goes into place now.
    place_ready(
        desktop,
        &mut waiting,
        &mut results,
        &monitors,
        opts,
        &budget,
        log,
    );

    // 2. Start everything that only needs starting, without waiting for it.
    let env_pairs = opts.env.as_pairs();
    for l in launches {
        if budget.cancelled() {
            results.push(cancelled_step(l.app), log);
            continue;
        }
        let started = copies::start(desktop, l.app, &l.plan, false, opts, log);
        match started {
            Ok(()) => {
                let mut pending = Pending::new(l.app, l.saved, l.baseline, true);
                pending.notes = l.notes;
                pending.copies = l.copies;
                waiting.apps.push(pending);
            }
            Err(e) => results.push(
                StepReport {
                    application_id: l.app.application_id.clone(),
                    status: RestoreStatus::Failed,
                    code: Some("LAUNCH_FAILED"),
                    message: format!("could not start {}: {e}", l.app.application_id),
                    duration_ms: l.began.elapsed().as_millis() as u64,
                },
                log,
            ),
        }
    }

    // 3 & 4. Running browsers/editors needing missing tabs/folders and cold
    // browsers/editors all plan their window lists and launch window #0
    // concurrently, so distinct apps start in parallel while each app's own
    // windows still open one by one (preserving exact window identity).
    let current_windows = if !running_work.is_empty() || !deferred.is_empty() {
        desktop.windows().unwrap_or_default()
    } else {
        Vec::new()
    };
    let known_for = |app_id: &str| -> HashSet<isize> {
        current_windows
            .iter()
            .filter(|w| window_app_id(w).as_deref() == Some(app_id))
            .map(|w| w.hwnd)
            .collect()
    };

    for w in running_work {
        if budget.cancelled() {
            results.push(cancelled_step(w.app), log);
            continue;
        }
        let current_titles: Vec<String> = baseline_windows
            .iter()
            .filter(|x| window_app_id(x).as_deref() == Some(w.app.application_id.as_str()))
            .map(|x| x.title.clone())
            .collect();
        // Validate executable paths even for already-running apps before Stage 3
        // launches additional windows (prevents unsafe-path bypass on imports and
        // resolves versioned Squirrel paths like `app-<ver>`).
        let (jobs, out, wording) = match (&w.tabs, &w.folders) {
            (Some(t), _) => match plan_launch(desktop, w.app) {
                Ok(LaunchPlan::Exe(exe)) => {
                    let (jobs, out) =
                        browser::plan_tabs(desktop, w.app, &exe, t, &w.saved, true, opts);
                    (jobs, out, &browser::TABS)
                }
                Ok(LaunchPlan::Packaged(_)) => {
                    let mut out = browser::TabRestore::default();
                    out.failures
                        .push("cannot pass tab arguments to a packaged Store app".into());
                    (Vec::new(), out, &browser::TABS)
                }
                Err((_, _, msg)) => {
                    let mut out = browser::TabRestore::default();
                    out.failures.push(msg);
                    (Vec::new(), out, &browser::TABS)
                }
            },
            (None, Some(f)) => {
                let exe = if let Some(launcher) = &f.launcher {
                    Ok(launcher.clone())
                } else {
                    match plan_launch(desktop, w.app) {
                        Ok(LaunchPlan::Exe(exe)) => Ok(exe),
                        Ok(LaunchPlan::Packaged(_)) => {
                            Err("cannot pass folder arguments to a packaged Store app".into())
                        }
                        Err((_, _, msg)) => Err(msg),
                    }
                };
                match exe {
                    Ok(exe) => {
                        // Already-running editors keep their existing environment.
                        let (jobs, out) = editors::plan_windows(
                            desktop,
                            w.app,
                            &exe,
                            f,
                            &w.saved,
                            &current_titles,
                            &w.kept,
                            &[],
                            opts,
                        );
                        (jobs, out, f.wording)
                    }
                    Err(msg) => {
                        let mut out = browser::TabRestore::default();
                        out.failures.push(msg);
                        (Vec::new(), out, f.wording)
                    }
                }
            }
            (None, None) => unreachable!("running work always has tabs or folders"),
        };
        let mut seq = WindowSequence {
            app: w.app,
            saved_all: w.saved,
            baseline: w.baseline,
            known: known_for(&w.app.application_id),
            running: true,
            wording,
            began: Instant::now(),
            jobs: jobs.into(),
            active: None,
            out,
            kept: w.kept,
        };
        if seq.start_next(desktop, &budget, log) {
            waiting.sequences.push(seq);
        } else {
            finish_running_sequence(seq, &mut waiting);
        }
    }

    for d in deferred {
        if budget.cancelled() {
            results.push(cancelled_step(d.app), log);
            continue;
        }
        let (jobs, out, wording) = match &d.work {
            DeferredWork::Tabs(t) => {
                log(&format!(
                    "starting {} with saved tabs",
                    d.app.application_id
                ));
                let (jobs, out) =
                    browser::plan_tabs(desktop, d.app, &d.exe, t, &d.saved, false, opts);
                (jobs, out, &browser::TABS)
            }
            DeferredWork::Folders(f) => {
                log(&format!(
                    "starting {} with saved {}",
                    d.app.application_id, f.wording.noun
                ));
                let env: &[(String, String)] = if is_env_target(d.app) {
                    &env_pairs
                } else {
                    &[]
                };
                let (jobs, out) =
                    editors::plan_windows(desktop, d.app, &d.exe, f, &d.saved, &[], &[], env, opts);
                (jobs, out, f.wording)
            }
        };
        let mut seq = WindowSequence {
            app: d.app,
            saved_all: d.saved,
            baseline: HashSet::new(),
            known: known_for(&d.app.application_id),
            running: false,
            wording,
            began: d.began,
            jobs: jobs.into(),
            active: None,
            out,
            kept: Vec::new(),
        };
        if seq.start_next(desktop, &budget, log) {
            waiting.sequences.push(seq);
        } else {
            results.push(seq.report(budget.expired(), budget.cancelled()), log);
        }
    }

    // 5. Wait for every started app, multi-window sequence and recheck together
    // in one loop, so total time is bounded by the slowest app, not the sum.
    let mut poll = Duration::from_millis(25);
    let mut told: Vec<WaitingFor> = Vec::new();
    loop {
        // Asked to finish: decided before the desktop is looked at again, so a
        // window that is only now arriving is left where its program put it.
        if opts.finish_early.as_ref().is_some_and(|f| f.asked()) && !budget.cancelled() {
            finish_now(
                desktop,
                &mut waiting,
                &mut results,
                &monitors,
                opts,
                &budget,
                log,
            );
            break;
        }
        let progressed = place_ready(
            desktop,
            &mut waiting,
            &mut results,
            &monitors,
            opts,
            &budget,
            log,
        );
        if waiting.is_empty() {
            break;
        }
        let now_missing = waiting_for(&waiting, opts);
        if now_missing != told {
            for w in &now_missing {
                log(&format!(
                    "still waiting for {} ({})",
                    w.windows, w.application_id
                ));
            }
            if let Some(f) = &opts.finish_early {
                f.tell(&now_missing);
            }
            told = now_missing;
        }
        if progressed {
            // A sequence just opened its next window: look again soon instead
            // of waiting out a backed-off interval.
            poll = Duration::from_millis(25);
        }
        std::thread::sleep(waiting.sleep_for(poll, opts));
        poll = (poll * 2).min(POLL_MAX);
    }
    if let (false, Some(f)) = (told.is_empty(), &opts.finish_early) {
        f.tell(&[]);
    }

    // Everything is in place. Rebuild the saved stacking order, so the window
    // that was on top is on top, and give it the focus: placing and starting
    // windows leaves them in whatever order they happened to be handled, and
    // the last app to start would otherwise keep the keyboard.
    // Skipped when `no_focus` is set so background layout recovery never steals
    // focus or raises windows over what the user is working in.
    if !opts.dry_run && !budget.cancelled() && !opts.no_focus {
        timed.restore_stack();
    }

    // Report what needs the user first, then in the snapshot's application order.
    let mut steps = results.steps;
    for step in &mut steps {
        // A program that never started has no second copy to warn about.
        if uncertain_apps.contains(step.application_id.as_str())
            && step.code != Some("LAUNCH_FAILED")
        {
            step.code.get_or_insert("DESKTOP_SCAN_FAILED");
            step.message.push_str("; other virtual desktops could not be checked, so another copy may already be open");
        }
    }
    steps.sort_by_key(|s| {
        let fine = matches!(s.status, RestoreStatus::Success | RestoreStatus::Skipped);
        let saved_at = payload
            .applications
            .iter()
            .position(|a| a.application_id == s.application_id);
        (fine, saved_at.unwrap_or(usize::MAX))
    });
    let overall = overall_status(&steps);
    let missing_windows = if opts.dry_run || opts.layout_only {
        Vec::new()
    } else {
        let back = timed.windows_back();
        (payload.windows.iter().enumerate())
            .filter(|(i, w)| {
                !back.contains(i) && (only.is_empty() || only.contains(&w.application_id))
            })
            .map(|(i, _)| i)
            .collect()
    };
    RestoreRun {
        steps,
        overall,
        phases: timed.phases(began.elapsed()),
        first_window_ms: timed.first_placed_ms(),
        placed_windows: timed.placed_windows(),
        moved_windows: timed.moved_windows(),
        missing_windows,
        observations: waiting.observations,
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_copies;
#[cfg(test)]
mod tests_finish;
#[cfg(test)]
mod tests_folders;
