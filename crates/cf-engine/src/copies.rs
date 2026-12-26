//! Programs that were open more than once: one process per window, or a few.
//!
//! Starting such a program once brings back only the windows of one process.
//! It has to be started again for each of the others, but never too often: some
//! programs open several windows by themselves, and some turn a second start
//! into a window of the first process, or into nothing. So the copies are
//! started one after another, the next only when the windows of the last have
//! settled and there are still fewer than were saved. A start that shows no new
//! window is the last one.

use std::collections::HashSet;

use cf_core::{ApplicationState, Rect, SnapshotPayload, WindowState};
use cf_windows::DiscoveredWindow;

use crate::plan::{is_env_target, window_app_id, LaunchPlan};
use crate::{application_id, pairing, Desktop, RestoreOptions};

/// Most further starts of one program. A snapshot can come from someone else's
/// file, and must not be able to fill the screen.
const MOST_STARTS: usize = 19;

/// The further starts of a program.
pub(crate) struct Copies {
    pub(crate) plan: LaunchPlan,
    /// How many more starts are allowed.
    pub(crate) left: usize,
    /// Starts made so far, not counting the first of a program that wasn't
    /// running.
    pub(crate) started: usize,
    /// How many windows there were at the latest of those starts.
    pub(crate) before: usize,
}

impl Copies {
    /// `None` when there is nothing to start again.
    pub(crate) fn new(app: &ApplicationState, plan: &LaunchPlan, left: usize) -> Option<Self> {
        // A program behind another one (Steam) is started through that, and
        // runs once however often it is started.
        let own = match plan {
            LaunchPlan::Exe(exe) => application_id(exe) == app.application_id,
            LaunchPlan::Packaged(_) => true,
        };
        (own && left > 0).then(|| Self {
            plan: plan.clone(),
            left: left.min(MOST_STARTS),
            started: 0,
            before: 0,
        })
    }
}

/// How many processes had the windows `saved`; 1 if that wasn't recorded.
pub(crate) fn count(saved: &[&WindowState]) -> usize {
    let groups: HashSet<Option<u32>> = saved.iter().map(|w| w.process_group).collect();
    groups.len().max(1)
}

/// How many further starts to plan for a cold launch of `app`.
///
/// For ordinary programs we count distinct saved processes (`process_group`).
/// Known browsers without saved tab state keep all ordinary windows in one
/// process, so `process_group` is always `None` and we count saved windows.
pub(crate) fn cold_extra_starts(app: &ApplicationState, saved: &[&WindowState]) -> usize {
    if cf_browser::is_browser(&app.application_id) {
        saved.len().saturating_sub(1)
    } else {
        count(saved) - 1
    }
}

/// How many of those processes have none of their windows among `open`.
pub(crate) fn missing(
    saved: &[&WindowState],
    open: &[&DiscoveredWindow],
    kept: &[(usize, isize)],
) -> usize {
    if count(saved) < 2 {
        return 0;
    }
    let there: HashSet<Option<u32>> = pair(saved, open, kept)
        .into_iter()
        .map(|(s, _)| saved[s].process_group)
        .collect();
    count(saved) - there.len()
}

/// How many additional windows of `app` still need to be started.
///
/// Known browsers without saved tab state reuse already-open windows and only
/// open as many extra windows as are missing. Other programs keep the
/// `process_group`-based count unchanged.
pub(crate) fn missing_windows(
    app: &ApplicationState,
    saved: &[&WindowState],
    open: &[&DiscoveredWindow],
    kept: &[(usize, isize)],
) -> usize {
    if cf_browser::is_browser(&app.application_id) {
        saved.len().saturating_sub(open.len())
    } else {
        missing(saved, open, kept)
    }
}

/// The windows of `app` among `same` (index in `payload.windows`, window) that
/// are open now, as (index among the saved windows of `app`, window). A place
/// or a window that is named twice counts once. With `same_title`, only those
/// that still have their saved title.
pub(crate) fn still_open(
    payload: &SnapshotPayload,
    app: &ApplicationState,
    same: &[(usize, isize)],
    open: &[DiscoveredWindow],
    same_title: bool,
) -> Vec<(usize, isize)> {
    let of_app =
        |w: &DiscoveredWindow| window_app_id(w).as_deref() == Some(app.application_id.as_str());
    let mut kept: Vec<(usize, isize)> = Vec::new();
    let saved = (payload.windows.iter().enumerate())
        .filter(|(_, w)| w.application_id == app.application_id)
        .enumerate();
    for (place, (index, window)) in saved {
        let Some(&(_, hwnd)) = same.iter().find(|(i, _)| *i == index) else {
            continue;
        };
        let there = (open.iter())
            .any(|o| o.hwnd == hwnd && of_app(o) && (!same_title || o.title == window.title));
        if there && !kept.iter().any(|(_, h)| *h == hwnd) {
            kept.push((place, hwnd));
        }
    }
    kept
}

/// Which open window goes to which saved place, as [`pairing::pair`] says, but
/// those of `kept` (saved index, window) stay together.
pub(crate) fn pair(
    saved: &[&WindowState],
    open: &[&DiscoveredWindow],
    kept: &[(usize, isize)],
) -> Vec<(usize, usize)> {
    let mut pairs: Vec<(usize, usize)> = kept
        .iter()
        .filter_map(|&(s, hwnd)| Some((s, open.iter().position(|w| w.hwnd == hwnd)?)))
        .collect();
    let free_saved: Vec<usize> = (0..saved.len())
        .filter(|s| !pairs.iter().any(|(x, _)| x == s))
        .collect();
    let free_open: Vec<usize> = (0..open.len())
        .filter(|o| !pairs.iter().any(|(_, x)| x == o))
        .collect();
    let s: Vec<(&str, Rect)> = (free_saved.iter())
        .map(|&i| (saved[i].title.as_str(), saved[i].rect))
        .collect();
    let o: Vec<(&str, Rect)> = (free_open.iter())
        .map(|&i| (open[i].title.as_str(), open[i].rect))
        .collect();
    pairs.extend(
        pairing::pair(&s, &o)
            .into_iter()
            .map(|(s, o)| (free_saved[s], free_open[o])),
    );
    pairs.sort_unstable();
    pairs
}

/// Arguments to pass when launching `app`.
///
/// Known browsers get `--new-window` when asked to open an additional window
/// (so an already-running browser explicitly opens a separate window instead of
/// reusing one); every other program keeps its saved arguments unchanged.
pub(crate) fn launch_args(app: &ApplicationState, extra_window: bool) -> Vec<String> {
    let mut args = app.launch_arguments.clone();
    if extra_window
        && cf_browser::is_browser(&app.application_id)
        && !args.iter().any(|a| a == "--new-window")
    {
        args.push("--new-window".to_string());
    }
    args
}

/// Start `app` as planned, with the workspace's environment if it may have it.
/// `extra_window` is `true` when starting an additional window after the
/// program is already running.
pub(crate) fn start(
    desktop: &dyn Desktop,
    app: &ApplicationState,
    plan: &LaunchPlan,
    extra_window: bool,
    opts: &RestoreOptions,
    log: &mut dyn FnMut(&str),
) -> Result<(), String> {
    log(&format!("starting {}", app.application_id));
    let env = opts.env.as_pairs();
    let send_env = !env.is_empty() && is_env_target(app);
    let args = launch_args(app, extra_window);
    let dir = app.working_directory.as_deref();
    match plan {
        LaunchPlan::Exe(exe) if send_env => {
            desktop.launch_with_env(exe, &args, dir, &env).map(drop)
        }
        LaunchPlan::Exe(exe) => desktop.launch(exe, &args, dir).map(drop),
        LaunchPlan::Packaged(id) => {
            if send_env {
                log(&format!(
                    "note: {} is a Microsoft Store app and cannot receive workspace environment variables",
                    app.application_id
                ));
            }
            desktop.launch_packaged(id)
        }
    }
}

/// The saved windows `which`, for a message: by title, and by place where the
/// title alone doesn't say which one.
pub(crate) fn names(saved: &[&WindowState], which: &[usize]) -> String {
    /// More than these don't help anyone.
    const MOST: usize = 5;
    let mut names: Vec<String> = which
        .iter()
        .take(MOST)
        .map(|&i| {
            let w = saved[i];
            let hidden = w.title == cf_core::HIDDEN_TITLE;
            let name = if hidden {
                "a window with a hidden title".to_string()
            } else if w.title.trim().is_empty() {
                "a window without a title".to_string()
            } else if w.title.chars().count() > 80 {
                format!("“{}…”", w.title.chars().take(79).collect::<String>())
            } else {
                format!("“{}”", w.title)
            };
            if saved.iter().filter(|o| o.title == w.title).count() > 1 {
                format!("{name} (at {}, {})", w.rect.x, w.rect.y)
            } else {
                name
            }
        })
        .collect();
    if which.len() > MOST {
        names.push(format!("{} more", which.len() - MOST));
    }
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => names.concat(),
    }
}
