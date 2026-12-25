//! Reopening a browser's saved tabs.
//!
//! Restore needs no browser extension: each saved window is opened with
//! `browser.exe --new-window <address>...`. The new desktop window is then
//! identified (the one that was not there a moment ago) and moved to its saved
//! position straight away, so windows can't be mixed up.
//!
//! If the browser is already running, only tabs that are not open yet are
//! added (the extension tells us what is open); without the extension nothing
//! is added, so a second double-click never duplicates tabs.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use cf_browser::{is_restorable_url, page_key, BrowserAppState};
use cf_core::RestoreStatus;
use cf_core::{ApplicationState, MonitorInfo, WindowState};

use crate::window_open::{place_new, LaunchAction, Recheck, WindowJob};
use crate::{Desktop, PlaceError, RestoreOptions, StepReport};

/// Windows limits a command line to 32,767 characters; stay well under.
const MAX_COMMAND_LINE_CHARS: usize = 28_000;

#[derive(Debug, Default)]
pub(crate) struct TabRestore {
    pub tabs_opened: usize,
    pub placed: usize,
    /// Desktop windows opened here; the generic arranging step must leave them alone.
    pub claimed: HashSet<isize>,
    /// Indices into the app's saved windows that a window opened here took;
    /// the generic arranging step must not hand those positions out again.
    pub used_saved: Vec<usize>,
    pub failures: Vec<String>,
    pub notes: Vec<String>,
    /// Windows placed the moment they appeared, to be placed once more.
    pub rechecks: Vec<Recheck>,
}

impl TabRestore {
    /// Claim `hwnd` that just appeared for `job` and put it in place now,
    /// scheduling a recheck into `rechecks`.
    pub(crate) fn claim_and_place(
        &mut self,
        desktop: &dyn Desktop,
        hwnd: isize,
        job: &WindowJob<'_>,
        monitors: &[MonitorInfo],
        settle: Duration,
        rechecks: &mut Vec<Recheck>,
    ) {
        self.claimed.insert(hwnd);
        let Some((i, saved)) = job.saved else {
            return;
        };
        self.used_saved.push(i);
        match place_new(desktop, hwnd, saved, monitors, settle, rechecks) {
            Ok(()) => self.placed += 1,
            Err(PlaceError::AccessDenied) => self.failures.push(format!(
                "a {} window belongs to a program running as administrator and can't be moved",
                job.label
            )),
            Err(PlaceError::Other(e)) => self
                .failures
                .push(format!("a window opened but couldn't be moved: {e}")),
        }
    }
}

/// How step reports describe what was opened (shared with VS Code folders).
#[derive(Debug)]
pub(crate) struct Wording {
    pub noun: &'static str,
    /// One of them, for messages ("folder", "solution or folder").
    pub singular: &'static str,
    pub partial_code: &'static str,
}

pub(crate) const TABS: Wording = Wording {
    noun: "tab(s)",
    singular: "tab",
    partial_code: "TABS_PARTIAL",
};

pub(crate) const FOLDERS: Wording = Wording {
    noun: "folder(s)",
    singular: "folder",
    partial_code: "FOLDERS_PARTIAL",
};

pub(crate) const PROJECTS: Wording = Wording {
    noun: "project(s)",
    singular: "project",
    partial_code: "PROJECTS_PARTIAL",
};

pub(crate) const SOLUTIONS: Wording = Wording {
    noun: "solution(s) or folder(s)",
    singular: "solution or folder",
    partial_code: "SOLUTIONS_PARTIAL",
};

pub(crate) const FILES: Wording = Wording {
    noun: "file(s)",
    singular: "file",
    partial_code: "FILES_PARTIAL",
};

pub(crate) const DOCUMENTS: Wording = Wording {
    noun: "document(s)",
    singular: "document",
    partial_code: "DOCUMENTS_PARTIAL",
};

/// The browser tabs to restore for `app`, if it carries any.
pub(crate) fn tab_state(app: &ApplicationState) -> Option<BrowserAppState> {
    if app.adapter_id.as_deref() != Some(cf_browser::ADAPTER_ID) {
        return None;
    }
    BrowserAppState::from_value(&app.adapter_state).filter(|s| s.tab_count() > 0)
}

/// The saved tabs that will actually be opened: those whose page is in
/// `opening`, once per page (the first one saved, the same one `plan_tabs`
/// opens). A page saved twice must not ask for a second pin or group slot that
/// nothing will fill.
fn tabs_opening<'a>(
    window: &'a cf_browser::SavedWindow,
    opening: &[String],
) -> Vec<&'a cf_browser::SavedTab> {
    let opening: HashSet<String> = opening.iter().map(|u| page_key(u)).collect();
    let mut seen = HashSet::new();
    window
        .tabs
        .iter()
        .filter(|t| {
            let key = page_key(&t.url);
            opening.contains(&key) && seen.insert(key)
        })
        .collect()
}

/// The addresses about to be opened whose saved tab was pinned, in order.
fn pinned_among(window: &cf_browser::SavedWindow, opening: &[String]) -> Vec<String> {
    tabs_opening(window, opening)
        .into_iter()
        .filter(|t| t.pinned)
        .map(|t| t.url.clone())
        .collect()
}

/// The tab groups of the tabs about to be opened, in the order each group first
/// appears, with the addresses of its tabs in order. Only reopened tabs count
/// (a tab that is already open is never grouped by ContextFlow), and a pinned
/// tab can't be in a group.
fn groups_among(
    window: &cf_browser::SavedWindow,
    opening: &[String],
) -> Vec<cf_browser::request::GroupRequest> {
    let mut groups: Vec<cf_browser::request::GroupRequest> = Vec::new();
    for tab in tabs_opening(window, opening)
        .into_iter()
        .filter(|t| !t.pinned)
    {
        let Some(group) = &tab.group else { continue };
        match groups
            .iter_mut()
            .find(|g| g.title == group.title && g.color == group.color)
        {
            Some(g) => g.urls.push(tab.url.clone()),
            None => groups.push(cf_browser::request::GroupRequest {
                title: group.title.clone(),
                color: group.color.clone(),
                urls: vec![tab.url.clone()],
            }),
        }
    }
    groups
}

/// Drop trailing addresses until the command line fits.
fn fit_command_line(urls: &mut Vec<String>) -> usize {
    let mut dropped = 0;
    while urls.iter().map(|u| u.len() + 1).sum::<usize>() > MAX_COMMAND_LINE_CHARS {
        urls.pop();
        dropped += 1;
    }
    dropped
}

/// Build the ordered list of browser windows to open for `app`, plus any
/// upfront notes (such as an unconnected extension or capped tab counts).
/// Launching and waiting are driven concurrently across applications by the
/// engine's main poll loop.
pub(crate) fn plan_tabs<'a>(
    desktop: &dyn Desktop,
    app: &ApplicationState,
    exe: &str,
    state: &BrowserAppState,
    saved: &[&'a WindowState],
    running: bool,
    opts: &RestoreOptions,
) -> (Vec<WindowJob<'a>>, TabRestore) {
    let mut out = TabRestore::default();
    let mut jobs = Vec::new();

    // Already running: only add what is missing, and only if we can tell.
    let open_now: Option<Vec<(Option<String>, String)>> = if running {
        match desktop.live_browser_urls(&app.application_id) {
            Some(urls) => Some(urls),
            None => {
                out.notes.push(
                    "tabs were not reopened: the ContextFlow extension isn't connected, so it can't tell which are already open"
                        .into(),
                );
                return (jobs, out);
            }
        }
    } else {
        None
    };

    let mut used_saved = vec![false; saved.len()];

    for window in &state.windows {
        // A tab saved twice is opened once; `#a` and `#b` of one web app are
        // different pages, so the fragment counts.
        let mut seen = HashSet::new();
        let mut urls: Vec<String> = window
            .tabs
            .iter()
            .map(|t| t.url.clone())
            .filter(|u| is_restorable_url(u))
            .filter(|u| seen.insert(page_key(u)))
            .collect();
        if let Some(open) = &open_now {
            // Open in this window's profile. When either side's profile isn't
            // known (older snapshots), open anywhere counts, so nothing is
            // opened twice.
            let open_here: HashSet<&str> = open
                .iter()
                .filter(|(p, _)| match (p, &window.profile) {
                    (Some(p), Some(w)) => p.eq_ignore_ascii_case(w),
                    _ => true,
                })
                .map(|(_, u)| u.as_str())
                .collect();
            // The pages of the open tabs without their fragments, for a saved
            // address that has none: a web app often adds its own (`#inbox`)
            // as it loads, and that is still the page that was saved.
            let open_bases: HashSet<&str> = open_here
                .iter()
                .map(|k| k.split('#').next().unwrap_or(k))
                .collect();
            urls.retain(|u| {
                let key = page_key(u);
                if key.contains('#') {
                    !open_here.contains(key.as_str())
                } else {
                    !open_bases.contains(key.as_str())
                }
            });
        }
        if urls.len() > opts.max_tabs_per_window {
            out.notes.push(format!(
                "a window had {} tabs; only the first {} were reopened",
                urls.len(),
                opts.max_tabs_per_window
            ));
            urls.truncate(opts.max_tabs_per_window);
        }
        let dropped = fit_command_line(&mut urls);
        if dropped > 0 {
            out.notes
                .push(format!("{dropped} tab(s) were too long to reopen"));
        }
        if urls.is_empty() {
            continue;
        }

        let geometry = (0..saved.len())
            .find(|&i| !used_saved[i] && saved[i].title == window.window_title)
            .inspect(|&i| used_saved[i] = true);

        let pinned = pinned_among(window, &urls);
        let groups = groups_among(window, &urls);
        let count = urls.len();
        // The first window may need the whole browser to start; later ones are quick.
        // (The first one opened: a saved window with nothing to reopen is skipped.)
        let wait = if jobs.is_empty() {
            opts.timeout
        } else {
            opts.timeout.min(Duration::from_secs(10))
        };
        jobs.push(WindowJob {
            action: LaunchAction::Browser {
                exe: exe.to_string(),
                profile: window.profile.clone(),
                urls,
                pinned,
                groups,
            },
            saved: geometry.map(|i| (i, saved[i])),
            wait,
            what: format!("a window with {count} tab(s)"),
            label: "browser",
            item_count: count,
            launch_log: format!("opening {count} tab(s) in {}", app.application_id),
            launch_err_prefix: format!("could not open a window with {count} tab(s)"),
        });
    }
    (jobs, out)
}

/// Report for a browser that was not running and was started with its tabs.
pub(crate) fn started_report(
    app_id: &str,
    wording: &Wording,
    out: &TabRestore,
    began: Instant,
    out_of_time: bool,
    cancelled: bool,
) -> StepReport {
    if cancelled && out.claimed.is_empty() {
        return StepReport {
            application_id: app_id.to_string(),
            status: RestoreStatus::Skipped,
            code: Some("CANCELLED"),
            message: "restore was cancelled".into(),
            duration_ms: began.elapsed().as_millis() as u64,
        };
    }
    let nothing_launched = out.claimed.is_empty() && out.tabs_opened == 0;
    let mut message = if out.claimed.is_empty() && !out.failures.is_empty() {
        out.failures.join("; ")
    } else if nothing_launched {
        format!("not started; no {} could be opened", wording.noun)
    } else {
        format!(
            "started; {} {} opened in {} window(s), {} arranged",
            out.tabs_opened,
            wording.noun,
            out.claimed.len(),
            out.placed
        )
    };
    if !out.claimed.is_empty() && !out.failures.is_empty() {
        message = format!("{message}; {}", out.failures.join("; "));
    }
    if !out.notes.is_empty() {
        message = format!("{message}; {}", out.notes.join("; "));
    }
    let (status, code) = if out.claimed.is_empty() && !out.failures.is_empty() {
        // No window at all: the overall budget ran out, or the browser was too slow.
        let code = if out_of_time {
            "OUT_OF_TIME"
        } else {
            "WINDOW_TIMEOUT"
        };
        (RestoreStatus::Failed, Some(code))
    } else if nothing_launched || !out.failures.is_empty() {
        (RestoreStatus::PartialSuccess, Some(wording.partial_code))
    } else {
        (RestoreStatus::Success, None)
    };
    StepReport {
        application_id: app_id.to_string(),
        status,
        code,
        message,
        duration_ms: began.elapsed().as_millis() as u64,
    }
}

/// Add the outcome of adding missing tabs to an already-running browser to the
/// normal "windows arranged" report.
pub(crate) fn merge_into(
    mut report: StepReport,
    wording: &Wording,
    out: &TabRestore,
) -> StepReport {
    if !out.claimed.is_empty() {
        report.message = format!(
            "{}; added {} missing {} in {} new window(s)",
            report.message,
            out.tabs_opened,
            wording.noun,
            out.claimed.len()
        );
    }
    if !out.failures.is_empty() {
        report.message = format!("{}; {}", report.message, out.failures.join("; "));
        if report.status == RestoreStatus::Success {
            report.status = RestoreStatus::PartialSuccess;
            report.code = Some(wording.partial_code);
        }
    }
    if !out.notes.is_empty() {
        report.message = format!("{}; {}", report.message, out.notes.join("; "));
    }
    report
}
