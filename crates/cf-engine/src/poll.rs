//! Polling loop state, multi-window browser/editor sequences, and window placement.

use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

use cf_core::{ApplicationState, MonitorInfo, RestoreStatus, WindowState};
use cf_windows::DiscoveredWindow;

use crate::plan::{cancelled_step, settle_for, window_app_id, Budget, LaunchPlan};
use crate::{
    browser, copies, editors, window_open, Desktop, Observation, PlaceError, RestoreOptions,
    StepReport, WaitingFor,
};

pub(crate) struct Pending<'a> {
    pub(crate) app: &'a ApplicationState,
    pub(crate) saved: Vec<&'a WindowState>,
    /// Windows of this app that existed before we launched it.
    pub(crate) baseline: HashSet<isize>,
    pub(crate) launched: bool,
    pub(crate) started: Instant,
    pub(crate) last_count: usize,
    pub(crate) last_change: Instant,
    /// Tabs or folders added to an already-running browser / VS Code, if any.
    pub(crate) tabs: Option<browser::TabRestore>,
    /// How `tabs` is described in the report.
    pub(crate) wording: &'static browser::Wording,
    /// Its windows were put in place as soon as the first one showed.
    pub(crate) placed_early: bool,
    /// When its first new window was seen (a started app only).
    pub(crate) first_seen: Option<Instant>,
    /// Notes carried over when an adapter skipped unsafe or missing items and
    /// fell back to a plain launch.
    pub(crate) notes: Vec<String>,
    /// The further starts of a program that was open more than once.
    pub(crate) copies: Option<copies::Copies>,
    /// Windows whose saved place is known: (saved index, window). Those that
    /// are still open since the save, and those that were open before a
    /// further start: they keep their places, whatever the new ones are called.
    pub(crate) kept: Vec<(usize, isize)>,
    /// When it was last started; `started` until it is started again.
    pub(crate) last_start: Instant,
    /// The saved windows (by index) the latest placing put in place, and what
    /// it reported. `None` until its windows were first placed.
    arranged: Option<(Vec<usize>, RestoreStatus)>,
}

impl<'a> Pending<'a> {
    pub(crate) fn new(
        app: &'a ApplicationState,
        saved: Vec<&'a WindowState>,
        baseline: HashSet<isize>,
        launched: bool,
    ) -> Self {
        let now = Instant::now();
        Self {
            app,
            saved,
            baseline,
            launched,
            started: now,
            last_count: 0,
            last_change: now,
            tabs: None,
            wording: &browser::TABS,
            placed_early: false,
            first_seen: None,
            notes: Vec::new(),
            copies: None,
            kept: Vec::new(),
            last_start: now,
            arranged: None,
        }
    }

    /// Started again at least once.
    fn again(&self) -> bool {
        self.copies.as_ref().is_some_and(|c| c.started > 0)
    }

    /// Windows of its latest start are out: this many are more than there were.
    fn shown(&self, count: usize) -> bool {
        count > self.copies.as_ref().map_or(0, |c| c.before)
    }

    /// Start it once more. `false` if that isn't needed, allowed or possible.
    fn start_again(
        &mut self,
        desktop: &dyn Desktop,
        current: &[&DiscoveredWindow],
        opts: &RestoreOptions,
        log: &mut dyn FnMut(&str),
    ) -> bool {
        let Some(c) = &mut self.copies else {
            return false;
        };
        if c.left == 0 || self.last_count >= self.saved.len() {
            return false;
        }
        if let Err(e) = copies::start(desktop, self.app, &c.plan, true, opts, log) {
            c.left = 0;
            self.notes.push(format!("could not start it again: {e}"));
            return false;
        }
        c.left -= 1;
        c.started += 1;
        c.before = self.last_count;
        if !self.launched && (c.started == 1 || self.kept.is_empty()) {
            self.kept = copies::pair(&self.saved, current, &self.kept)
                .into_iter()
                .map(|(s, o)| (s, current[o].hwnd))
                .collect();
        }
        self.placed_early = false;
        self.last_start = Instant::now();
        self.last_change = self.last_start;
        true
    }

    /// The saved windows not put in place (yet).
    fn missing(&self) -> Vec<usize> {
        let arranged = self.arranged.as_ref().map(|(a, _)| a.as_slice());
        (0..self.saved.len())
            .filter(|i| !arranged.is_some_and(|a| a.contains(i)))
            .collect()
    }

    /// How long its windows must stay unchanged before they count as all
    /// there. The learned, shorter wait holds only once as many are open as
    /// were saved: until then one may just be slower than usual.
    pub(crate) fn settle(&self, opts: &RestoreOptions) -> Duration {
        let learned = settle_for(opts, &self.app.application_id);
        if self.last_count < self.saved.len() {
            learned.max(opts.settle)
        } else {
            learned
        }
    }
}

/// A browser or editor opening its windows one by one without blocking other
/// applications: distinct apps run concurrently in the main poll loop, while
/// windows of the same app still open in order so they can never be mixed up.
pub(crate) struct WindowSequence<'a> {
    pub(crate) app: &'a ApplicationState,
    pub(crate) saved_all: Vec<&'a WindowState>,
    pub(crate) baseline: HashSet<isize>,
    pub(crate) known: HashSet<isize>,
    /// True when the app was already running (Stage 3); false when cold-started (Stage 4).
    pub(crate) running: bool,
    pub(crate) wording: &'static browser::Wording,
    pub(crate) began: Instant,
    pub(crate) jobs: VecDeque<window_open::WindowJob<'a>>,
    pub(crate) active: Option<(window_open::WindowJob<'a>, Instant)>,
    pub(crate) out: browser::TabRestore,
    /// See [`Pending::kept`].
    pub(crate) kept: Vec<(usize, isize)>,
}

impl<'a> WindowSequence<'a> {
    /// What happened to a program this restore started.
    pub(crate) fn report(&self, out_of_time: bool, cancelled: bool) -> StepReport {
        browser::started_report(
            &self.app.application_id,
            self.wording,
            &self.out,
            self.began,
            out_of_time,
            cancelled,
        )
    }

    /// Launch the next queued window for this app (skipping any whose launch
    /// itself errors). Returns `true` if a window is now in flight.
    pub(crate) fn start_next(
        &mut self,
        desktop: &dyn Desktop,
        budget: &Budget,
        log: &mut dyn FnMut(&str),
    ) -> bool {
        while self.active.is_none() {
            let Some(job) = self.jobs.pop_front() else {
                return false;
            };
            if budget.cancelled() {
                self.jobs.clear();
                return false;
            }
            if budget.expired() {
                self.out
                    .failures
                    .push("not opened: the restore ran out of time".into());
                self.jobs.clear();
                return false;
            }
            let launched = match &job.action {
                window_open::LaunchAction::Browser {
                    exe,
                    profile,
                    urls,
                    pinned,
                    groups,
                } => {
                    // Pinned tabs are asked for before the window opens, so the
                    // request is waiting when a starting browser connects its extension.
                    if !pinned.is_empty() || !groups.is_empty() {
                        log(&format!(
                            "asking the extension to pin {} tab(s) and make {} group(s)",
                            pinned.len(),
                            groups.len()
                        ));
                        desktop.request_pins(
                            &self.app.application_id,
                            profile.as_deref(),
                            pinned,
                            groups,
                        );
                    }
                    log(&job.launch_log);
                    desktop.open_browser_window(exe, profile.as_deref(), urls)
                }
                window_open::LaunchAction::Editor { exe, args, env } => {
                    log(&job.launch_log);
                    if env.is_empty() {
                        desktop.open_app_window(exe, args)
                    } else {
                        desktop.open_app_window_with_env(exe, args, env)
                    }
                }
            };
            match launched {
                Ok(()) => {
                    self.out.tabs_opened += job.item_count;
                    // Never wait past the overall budget; the timeout message
                    // then reports the wait actually used.
                    let mut job = job;
                    job.wait = job.wait.min(budget.remaining());
                    let deadline = Instant::now() + job.wait;
                    self.active = Some((job, deadline));
                    return true;
                }
                Err(e) => {
                    self.out
                        .failures
                        .push(format!("{}: {e}", job.launch_err_prefix));
                }
            }
        }
        true
    }
}

/// What the engine is still waiting on: applications that are starting,
/// multi-window browser/editor sequences, and windows to put in place once more
/// (see [`window_open::Recheck`]).
pub(crate) struct Waiting<'a> {
    pub(crate) apps: Vec<Pending<'a>>,
    pub(crate) sequences: Vec<WindowSequence<'a>>,
    pub(crate) rechecks: Vec<window_open::Recheck>,
    pub(crate) observations: Vec<Observation>,
}

impl Waiting<'_> {
    pub(crate) fn is_empty(&self) -> bool {
        self.apps.is_empty() && self.sequences.is_empty() && self.rechecks.is_empty()
    }

    /// How long to sleep before looking again: `poll`, or less when a
    /// recheck, app settle, or sequence deadline is due sooner.
    pub(crate) fn sleep_for(&self, poll: Duration, opts: &RestoreOptions) -> Duration {
        let now = Instant::now();
        let recheck_min = self
            .rechecks
            .iter()
            .map(|r| r.ready_at().saturating_duration_since(now))
            .fold(poll, Duration::min);
        let app_min = self
            .apps
            .iter()
            .filter(|p| (p.launched || p.again()) && p.shown(p.last_count))
            .map(|p| (p.last_change + p.settle(opts)).saturating_duration_since(now))
            .fold(recheck_min, Duration::min);
        self.sequences
            .iter()
            .filter_map(|s| {
                s.active
                    .as_ref()
                    .map(|(_, d)| d.saturating_duration_since(now))
            })
            .fold(app_min, Duration::min)
    }
}

/// What a deferred application needs opened.
pub(crate) enum DeferredWork {
    Tabs(cf_browser::BrowserAppState),
    Folders(editors::EditorWork),
}

/// A browser or VS Code that is not running and has saved tabs or folders. It
/// is started only after every other application, because opening its windows
/// is the slowest part.
pub(crate) struct Deferred<'a> {
    pub(crate) app: &'a ApplicationState,
    pub(crate) exe: String,
    pub(crate) work: DeferredWork,
    pub(crate) saved: Vec<&'a WindowState>,
    pub(crate) began: Instant,
}

/// A running browser or editor with tabs or folders that may need adding.
pub(crate) struct RunningWork<'a> {
    pub(crate) app: &'a ApplicationState,
    pub(crate) saved: Vec<&'a WindowState>,
    pub(crate) baseline: HashSet<isize>,
    pub(crate) tabs: Option<cf_browser::BrowserAppState>,
    pub(crate) folders: Option<editors::EditorWork>,
    /// See [`Pending::kept`].
    pub(crate) kept: Vec<(usize, isize)>,
}

/// An application that only needs starting.
pub(crate) struct Launch<'a> {
    pub(crate) app: &'a ApplicationState,
    pub(crate) plan: LaunchPlan,
    pub(crate) saved: Vec<&'a WindowState>,
    pub(crate) baseline: HashSet<isize>,
    pub(crate) began: Instant,
    pub(crate) notes: Vec<String>,
    pub(crate) copies: Option<copies::Copies>,
}

/// The code of a step that left out a saved folder that can't be opened.
pub(crate) const FOLDER_MISSING: &str = "FOLDER_MISSING";

/// The finished applications, and a progress line as each one finishes
/// ("code is back (3 of 7)"), so a front end can show the desk filling up.
pub(crate) struct Results {
    pub(crate) steps: Vec<StepReport>,
    pub(crate) total: usize,
    /// A dry run says what it would do, not what came back.
    pub(crate) quiet: bool,
    /// What to say about the saved folders that can't be opened, by application.
    pub(crate) missing_folders: Vec<(String, String)>,
}

impl Results {
    pub(crate) fn push(&mut self, mut step: StepReport, log: &mut dyn FnMut(&str)) {
        let missing = (self.missing_folders.iter()).find(|(app, _)| *app == step.application_id);
        if let Some((_, why)) = missing {
            step.message = match step.message.as_str() {
                "" => why.clone(),
                message => format!("{message}; {why}"),
            };
            if step.status == RestoreStatus::Success {
                step.status = RestoreStatus::PartialSuccess;
            }
            if step.status == RestoreStatus::PartialSuccess {
                step.code = Some(FOLDER_MISSING);
            }
        }
        if !self.quiet {
            let what = match step.status {
                RestoreStatus::Failed => "didn't come back",
                RestoreStatus::Skipped => "was skipped",
                _ => "is back",
            };
            log(&format!(
                "{} {what} ({} of {})",
                step.application_id,
                self.steps.len() + 1,
                self.total
            ));
        }
        self.steps.push(step);
    }
}

/// Convert a completed running-app window sequence into a `Pending` entry so
/// its already-open windows are arranged into the unused saved slots.
pub(crate) fn finish_running_sequence<'a>(mut seq: WindowSequence<'a>, waiting: &mut Waiting<'a>) {
    let free: Vec<usize> = (0..seq.saved_all.len())
        .filter(|i| !seq.out.used_saved.contains(i))
        .collect();
    let saved: Vec<&WindowState> = free.iter().map(|&i| seq.saved_all[i]).collect();
    // The same windows, counted among the places that are left.
    let kept = (seq.kept.iter())
        .filter_map(|&(s, hwnd)| Some((free.iter().position(|&i| i == s)?, hwnd)))
        .collect();
    waiting.rechecks.append(&mut seq.out.rechecks);
    let mut p = Pending::new(seq.app, saved, seq.baseline, false);
    p.kept = kept;
    p.tabs = Some(seq.out);
    p.wording = seq.wording;
    waiting.apps.push(p);
}

/// Put in place every waiting application that is ready (a running one at
/// once, a started one once its windows have stopped changing for `settle`)
/// or out of time, advance every multi-window browser/editor sequence, and
/// place again the new windows whose recheck is due.
/// Returns `true` if any sequence launched another window on this tick.
pub(crate) fn place_ready<'a>(
    desktop: &dyn Desktop,
    waiting: &mut Waiting<'a>,
    results: &mut Results,
    monitors: &[MonitorInfo],
    opts: &RestoreOptions,
    budget: &Budget,
    log: &mut dyn FnMut(&str),
) -> bool {
    let cancelled = budget.cancelled();
    if cancelled {
        waiting.rechecks.clear();
    }
    if waiting.is_empty() {
        return false;
    }
    // One look at the desktop serves sequences, rechecks, and apps together.
    // Pre-compute each window's normalized app id once for this tick so inner
    // loops don't re-parse executable paths per waiting sequence/app.
    let windows_res = desktop.windows();
    let indexed_windows: Option<Vec<(&DiscoveredWindow, Option<String>)>> = windows_res
        .as_ref()
        .ok()
        .map(|ws| ws.iter().map(|w| (w, window_app_id(w))).collect());
    let now = Instant::now();
    let mut progressed = false;

    if !waiting.sequences.is_empty() {
        let mut still_running = Vec::new();
        for mut seq in std::mem::take(&mut waiting.sequences) {
            if cancelled {
                seq.active = None;
                seq.jobs.clear();
            } else if let Some((_, deadline)) = &seq.active {
                let found = indexed_windows.as_ref().and_then(|ws| {
                    ws.iter()
                        .find(|(w, app_id)| {
                            app_id.as_deref() == Some(seq.app.application_id.as_str())
                                && !seq.known.contains(&w.hwnd)
                                && w.class_name != "MsoSplash"
                        })
                        .map(|(w, _)| w.hwnd)
                });
                if let Some(hwnd) = found {
                    let (job, _) = seq.active.take().unwrap();
                    seq.known.insert(hwnd);
                    seq.out.claim_and_place(
                        desktop,
                        hwnd,
                        &job,
                        monitors,
                        opts.settle,
                        &mut waiting.rechecks,
                    );
                    if seq.start_next(desktop, budget, log) {
                        progressed = true;
                    }
                } else if now >= *deadline || budget.expired() {
                    let (job, _) = seq.active.take().unwrap();
                    if !budget.cancelled() {
                        seq.out.failures.push(format!(
                            "{} did not appear within {} seconds",
                            job.what,
                            job.wait.as_secs()
                        ));
                    }
                    if seq.start_next(desktop, budget, log) {
                        progressed = true;
                    }
                }
            }
            if seq.active.is_some() {
                still_running.push(seq);
            } else if seq.running {
                finish_running_sequence(seq, waiting);
            } else {
                results.push(seq.report(budget.expired(), budget.cancelled()), log);
            }
        }
        waiting.sequences = still_running;
    }

    let mut fired = Vec::new();
    let mut steady = Vec::new();
    waiting.rechecks.retain_mut(|r| {
        if let Ok(windows) = &windows_res {
            r.look(windows, now);
        }
        if !r.is_ready(now) {
            return true;
        }
        // If the window is already at its target rect and state, skip the
        // second synchronous placement call (zero UI-thread IPC stall).
        if r.is_already_in_place() {
            steady.push(Observation {
                kind: "recheck",
                application_id: r.saved.application_id.clone(),
                status: "steady",
                ms: r.moved_ms.unwrap_or(0),
            });
            return false;
        }
        let _ = window_open::place_saved(desktop, r.hwnd, &r.saved, monitors);
        fired.push((
            r.hwnd,
            r.saved.application_id.clone(),
            r.last_seen,
            r.moved_ms,
        ));
        false
    });
    waiting.observations.extend(steady);
    if !fired.is_empty() {
        // Did placing it again change anything? Only then was it needed.
        let after = desktop.windows().unwrap_or_default();
        for (hwnd, application_id, before, moved_ms) in fired {
            let now_at = after.iter().find(|w| w.hwnd == hwnd).map(|w| w.rect);
            let corrected = matches!((before, now_at), (Some(b), Some(a)) if a != b);
            waiting.observations.push(Observation {
                kind: "recheck",
                application_id,
                status: if corrected { "corrected" } else { "steady" },
                ms: moved_ms.unwrap_or(0),
            });
        }
    }
    if waiting.apps.is_empty() {
        return progressed;
    }
    let mut still_waiting = Vec::new();
    for mut p in waiting.apps.drain(..) {
        let timed_out = now.duration_since(p.last_start) >= opts.timeout || budget.expired();
        let windows = match &indexed_windows {
            Some(w) => w,
            None => {
                let e = windows_res
                    .as_ref()
                    .expect_err("indexed_windows is None iff windows_res is Err");
                if cancelled {
                    results.push(cancelled_pending(&p), log);
                } else if timed_out {
                    results.push(
                        StepReport {
                            application_id: p.app.application_id.clone(),
                            status: RestoreStatus::Failed,
                            code: Some("WINDOW_ENUM_FAILED"),
                            message: format!("could not list windows: {e}"),
                            duration_ms: p.started.elapsed().as_millis() as u64,
                        },
                        log,
                    );
                } else {
                    // Transient enumeration failure: retry on the next tick
                    // instead of mistaking it for "no windows exist".
                    still_waiting.push(p);
                }
                continue;
            }
        };
        // Windows opened for tabs were already placed; leave them alone.
        let claimed = p.tabs.as_ref().map(|t| &t.claimed);
        let current: Vec<&DiscoveredWindow> = windows
            .iter()
            .filter(|(_, app_id)| app_id.as_deref() == Some(p.app.application_id.as_str()))
            .filter(|(w, _)| !claimed.is_some_and(|c| c.contains(&w.hwnd)))
            .map(|(w, _)| *w)
            .collect();
        let new_count = if p.launched {
            current
                .iter()
                .filter(|w| !p.baseline.contains(&w.hwnd))
                .count()
        } else {
            current.len()
        };
        if new_count != p.last_count {
            p.last_count = new_count;
            p.last_change = now;
        }
        if p.launched && new_count > 0 && p.first_seen.is_none() {
            p.first_seen = Some(now);
        }
        let app_settle = p.settle(opts);
        let starting = p.launched || p.again();
        let ready =
            !starting || (p.shown(new_count) && now.duration_since(p.last_change) >= app_settle);
        // What came back before a further start was cancelled is still reported.
        if cancelled && !ready && !p.again() {
            results.push(cancelled_pending(&p), log);
            continue;
        }

        if ready && !budget.expired() && p.copies.as_ref().is_some_and(|c| c.left > 0) {
            // What is there goes into place before the next one is started.
            finish(desktop, &mut p, &current, monitors, opts);
            if p.start_again(desktop, &current, opts, log) {
                still_waiting.push(p);
                continue;
            }
        }
        if ready || timed_out {
            // Several starts say nothing about how long one takes to settle.
            if let (true, false, Some(first)) = (p.launched, p.again(), p.first_seen) {
                // A shortened (learned) settle cannot see a window that comes
                // later than it, so such a run must not teach a shorter one.
                let status = match (ready, app_settle < opts.settle) {
                    (false, _) => "timed_out",
                    (true, true) => "settled_early",
                    (true, false) => "settled",
                };
                waiting.observations.push(Observation {
                    kind: "settle",
                    application_id: p.app.application_id.clone(),
                    status,
                    ms: p.last_change.saturating_duration_since(first).as_millis() as u64,
                });
            }
            let mut report = finish(desktop, &mut p, &current, monitors, opts);
            if !p.notes.is_empty() {
                report.message = format!("{}; {}", report.message, p.notes.join("; "));
            }
            let report = match &p.tabs {
                Some(t) => browser::merge_into(report, p.wording, t),
                None => report,
            };
            results.push(report, log);
        } else {
            // A started app's windows go into place as soon as the first one
            // shows, not only once they have settled. They are placed again,
            // and reported, when they have (a splash screen may come first).
            if starting && p.shown(new_count) && !p.placed_early {
                finish(desktop, &mut p, &current, monitors, opts);
                p.placed_early = true;
            }
            still_waiting.push(p);
        }
    }
    waiting.apps = still_waiting;
    progressed
}

/// What a cancelled restore says of an app it had started and was still
/// watching: windows it had already put in place stay there, so say so.
fn cancelled_pending(p: &Pending<'_>) -> StepReport {
    let (status, message) = match &p.arranged {
        // No saved window to arrange: it was started, and its window came.
        None if p.placed_early && p.saved.is_empty() => {
            (RestoreStatus::Success, "started".to_string())
        }
        None => return cancelled_step(p.app),
        Some((placed, status)) => {
            let missing = p.missing();
            if missing.is_empty() {
                (*status, format!("{} window(s) arranged", placed.len()))
            } else {
                let status = match status {
                    RestoreStatus::Success => RestoreStatus::PartialSuccess,
                    other => *other,
                };
                (
                    status,
                    format!(
                        "arranged {} of {} saved window(s); cancelled without {}",
                        placed.len(),
                        p.saved.len(),
                        copies::names(&p.saved, &missing)
                    ),
                )
            }
        }
    };
    let mut message = message;
    if !p.notes.is_empty() {
        message = format!("{message}; {}", p.notes.join("; "));
    }
    StepReport {
        application_id: p.app.application_id.clone(),
        status,
        // The restore as a whole did not run to its end.
        code: Some("CANCELLED"),
        message,
        duration_ms: p.started.elapsed().as_millis() as u64,
    }
}

/// The windows a restore is waiting for, once that is all it is doing: nothing
/// is settling or due to be placed again, and none of the latest starts has
/// shown a window for `offer_finish_after`.
pub(crate) fn waiting_for(waiting: &Waiting<'_>, opts: &RestoreOptions) -> Vec<WaitingFor> {
    let long = |since: Instant| since.elapsed() >= opts.offer_finish_after;
    let apps_waiting = waiting
        .apps
        .iter()
        .all(|p| (p.launched || p.again()) && !p.shown(p.last_count) && long(p.last_start));
    let sequences_waiting = waiting.sequences.iter().all(|s| {
        s.active
            .as_ref()
            .is_some_and(|(job, deadline)| long(*deadline - job.wait))
    });
    if !waiting.rechecks.is_empty() || !apps_waiting || !sequences_waiting {
        return Vec::new();
    }
    let apps = waiting.apps.iter().map(|p| {
        let missing = p.missing();
        WaitingFor {
            application_id: p.app.application_id.clone(),
            windows: if missing.is_empty() {
                "its window".into()
            } else {
                copies::names(&p.saved, &missing)
            },
        }
    });
    let sequences = waiting.sequences.iter().map(|s| {
        let (job, _) = s.active.as_ref().expect("checked above");
        let mut windows = match job.saved {
            Some((_, saved)) => copies::names(&[saved], &[0]),
            None => job.what.clone(),
        };
        if !s.jobs.is_empty() {
            windows = format!("{windows} and {} more", s.jobs.len());
        }
        WaitingFor {
            application_id: s.app.application_id.clone(),
            windows,
        }
    });
    apps.chain(sequences).collect()
}

/// End the wait at the user's request. Nothing more is started, and no window
/// the restore was still waiting for is moved, even one that has just appeared.
pub(crate) fn finish_now<'a>(
    desktop: &dyn Desktop,
    waiting: &mut Waiting<'a>,
    results: &mut Results,
    monitors: &[MonitorInfo],
    opts: &RestoreOptions,
    budget: &Budget,
    log: &mut dyn FnMut(&str),
) {
    waiting.rechecks.clear();
    for mut seq in std::mem::take(&mut waiting.sequences) {
        if let Some((job, _)) = seq.active.take() {
            let more = match seq.jobs.len() {
                0 => String::new(),
                n => format!(" (and {n} more were not opened)"),
            };
            seq.out
                .failures
                .push(format!("you finished before {} appeared{more}", job.what));
        }
        seq.jobs.clear();
        if seq.running {
            finish_running_sequence(seq, waiting);
        } else {
            let mut report = seq.report(budget.expired(), false);
            report.code = Some("FINISHED_EARLY");
            results.push(report, log);
        }
    }
    let windows = desktop.windows().unwrap_or_default();
    for mut p in std::mem::take(&mut waiting.apps) {
        // A running browser or editor whose tabs or folders were still being
        // added has not had the windows that were already open arranged yet.
        if !p.launched && p.arranged.is_none() {
            let open: Vec<&DiscoveredWindow> = windows
                .iter()
                .filter(|w| p.baseline.contains(&w.hwnd))
                .collect();
            finish(desktop, &mut p, &open, monitors, opts);
        }
        let missing = p.missing();
        let placed = p.saved.len() - missing.len();
        let (status, mut message) = match &p.arranged {
            Some((_, status)) if missing.is_empty() && !p.saved.is_empty() => {
                (*status, format!("{placed} window(s) arranged"))
            }
            _ if p.saved.is_empty() => (
                RestoreStatus::PartialSuccess,
                "you finished before a window appeared".into(),
            ),
            arranged => {
                let status = match arranged {
                    Some((_, RestoreStatus::RequiresUserIntervention)) => {
                        RestoreStatus::RequiresUserIntervention
                    }
                    _ if placed == 0 && p.tabs.is_none() => RestoreStatus::Failed,
                    _ => RestoreStatus::PartialSuccess,
                };
                let names = copies::names(&p.saved, &missing);
                (
                    status,
                    format!(
                        "arranged {placed} of {} saved window(s); you finished without {names}",
                        p.saved.len()
                    ),
                )
            }
        };
        if !p.notes.is_empty() {
            message = format!("{message}; {}", p.notes.join("; "));
        }
        let report = StepReport {
            application_id: p.app.application_id.clone(),
            status,
            code: (status != RestoreStatus::Success).then_some("FINISHED_EARLY"),
            message,
            duration_ms: p.started.elapsed().as_millis() as u64,
        };
        let report = match &p.tabs {
            Some(t) => browser::merge_into(report, p.wording, t),
            None => report,
        };
        results.push(report, log);
    }
}

/// Place the windows of one app, note which saved ones are now in place, and
/// produce its report.
fn finish(
    desktop: &dyn Desktop,
    p: &mut Pending<'_>,
    current: &[&DiscoveredWindow],
    monitors: &[MonitorInfo],
    opts: &RestoreOptions,
) -> StepReport {
    // The latest look counts: what was taken for a saved window earlier may
    // have been a splash screen that is gone.
    for saved in &p.saved {
        desktop.not_back(saved);
    }
    let timeout = opts.timeout;
    let app_id = p.app.application_id.clone();
    let started = p.started;
    let report = |status, code, message: String| StepReport {
        application_id: app_id.clone(),
        status,
        code,
        message,
        duration_ms: started.elapsed().as_millis() as u64,
    };

    if current.is_empty() {
        if !p.launched {
            return report(
                RestoreStatus::Failed,
                Some("WINDOW_CLOSED"),
                "was running, but its window closed before it could be arranged".into(),
            );
        }
        return report(
            RestoreStatus::Failed,
            Some("WINDOW_TIMEOUT"),
            format!(
                "started, but no window appeared within {} seconds",
                timeout.as_secs()
            ),
        );
    }
    // Said of every result below: did this restore start the app, or was it
    // already running (for example a browser that only needed tabs added)?
    let how = if p.launched {
        "started"
    } else {
        "already running"
    };
    if p.saved.is_empty() {
        return report(RestoreStatus::Success, None, how.into());
    }

    // Pair saved windows with open ones: the same title first, and where
    // several fit (twins, or titles that changed) the nearest one.
    let pairs = copies::pair(&p.saved, current, &p.kept);
    let mut done = Vec::new();

    let (mut placed, mut denied, mut stuck) = (0usize, 0usize, Vec::new());
    for &(index, open) in &pairs {
        let (saved, win) = (p.saved[index], current[open]);
        desktop.came_back(saved, win.hwnd);
        let target = window_open::resolved_target(saved, monitors);
        let already_in_place = win.rect == target
            && win.display_state == saved.display_state
            && (saved.monitor_id.is_none() || win.monitor_id == saved.monitor_id);
        // After an early placement, or in a layout-only pass, a window already
        // at its target rect, state and monitor needs no placement call.
        if (p.placed_early || p.again() || opts.layout_only) && already_in_place {
            placed += 1;
            done.push(index);
            desktop.placed(saved, win.hwnd);
            continue;
        }
        let res = if opts.no_focus {
            desktop.place_quiet(win.hwnd, target, saved.display_state)
        } else {
            desktop
                .place(win.hwnd, target, saved.display_state)
                .map(|()| !already_in_place)
        };
        match res {
            Ok(moved) => {
                placed += 1;
                done.push(index);
                desktop.placed(saved, win.hwnd);
                if moved {
                    desktop.moved(win.hwnd);
                }
            }
            Err(PlaceError::AccessDenied) => denied += 1,
            Err(PlaceError::Other(e)) => {
                tracing::warn!(app = %app_id, error = %e, "could not place window");
                stuck.push(index);
            }
        }
    }

    let status = if denied > 0 {
        RestoreStatus::RequiresUserIntervention
    } else {
        RestoreStatus::Success
    };
    p.arranged = Some((done, status));

    let total = p.saved.len();
    let missing: Vec<usize> = (0..total)
        .filter(|i| !pairs.iter().any(|(s, _)| s == i))
        .collect();
    let not_back = (!missing.is_empty())
        .then(|| format!("did not come back: {}", copies::names(&p.saved, &missing)));
    if denied > 0 {
        let mut message = format!(
            "{denied} window(s) belong to an app running as administrator and can't be moved; run ContextFlow as administrator or move them yourself"
        );
        if let Some(not_back) = not_back {
            message = format!("{message}; {not_back}");
        }
        return report(
            RestoreStatus::RequiresUserIntervention,
            Some("ACCESS_DENIED"),
            message,
        );
    }
    if !stuck.is_empty() && placed == 0 && missing.is_empty() {
        return report(
            RestoreStatus::Failed,
            Some("PLACE_FAILED"),
            "the windows opened but could not be moved".into(),
        );
    }
    let plain_browser_note = (cf_browser::is_browser(&app_id) && p.tabs.is_none() && placed > 0)
        .then_some("its tabs were not saved because the ContextFlow extension wasn't connected");
    let with_note = |mut message: String| {
        if let Some(note) = plain_browser_note {
            message = format!("{message}; {note}");
        }
        message
    };
    if !stuck.is_empty() || placed < total {
        let mut message = format!("arranged {placed} of {total} saved window(s)");
        if !stuck.is_empty() {
            let names = copies::names(&p.saved, &stuck);
            message = format!("{message}; opened but could not be moved: {names}");
        }
        if let Some(not_back) = not_back {
            message = format!("{message}; {not_back}");
            if p.again() && !p.shown(current.len()) {
                message = format!("{message}; it was started again, but no new window appeared");
            } else {
                message = format!(
                    "{message}; the app only opened {} (ContextFlow can't yet reopen individual documents or tabs)",
                    current.len()
                );
            }
        }
        return report(
            RestoreStatus::PartialSuccess,
            Some("FEWER_WINDOWS"),
            with_note(message),
        );
    }
    report(
        RestoreStatus::Success,
        None,
        with_note(format!("{how}; {placed} window(s) arranged")),
    )
}
