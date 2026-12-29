//! Builds a [`SnapshotPayload`] from the live environment.
//!
//! Capture is strictly non-destructive: it only reads window, monitor and Git
//! state. Failures in one component downgrade the snapshot to `Partial` rather
//! than aborting the whole capture.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use cf_config::{BrowserConfig, CaptureConfig};
use cf_core::{ApplicationState, CaptureStatus, DisplayState, SnapshotPayload, WindowState};

/// What a private window title is stored as.
pub use cf_core::HIDDEN_TITLE;

/// Shell / system processes whose windows are never part of a workspace.
pub(crate) const BUILTIN_EXCLUDED_PROCESSES: &[&str] = &[
    "textinputhost",
    "searchhost",
    "shellexperiencehost",
    "startmenuexperiencehost",
    "lockapp",
    "applicationframehost",
    "systemsettings",
    "contextflow",
    "contextflow-app",
];

pub struct CaptureOptions<'a> {
    /// Capture only these application ids (empty = every application).
    pub only: &'a [String],
    /// Optional extra: Git repositories to record alongside the applications.
    pub repos: &'a [PathBuf],
    pub notes: Vec<String>,
    pub include_windows: bool,
    /// Save minimized windows as normal windows.
    pub unminimize: bool,
    pub rules: &'a CaptureConfig,
    pub git_timeout: Duration,
    /// Browser tab saving settings.
    pub browser: &'a BrowserConfig,
    /// Where the browser host keeps live tab state (`None` = don't save tabs).
    pub browser_state_dir: Option<PathBuf>,
    /// Where editors and File Explorer keep the lists their windows' folders,
    /// solutions and projects are looked up in (the default saves none).
    pub detect: cf_detect::Sources,
}

/// What becomes of an open window in a capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Save,
    /// Never saved, or not one of the programs asked for: not worth a word.
    Ignored,
    /// Left out by a rule of the user's own.
    Excluded,
}

/// `excluded` are the programs of `rules` that are never saved
/// ([`CaptureConfig::normalized_excluded_processes`]).
fn verdict(
    app_id: &str,
    title: &str,
    only: &[String],
    rules: &CaptureConfig,
    excluded: &[String],
) -> Verdict {
    if BUILTIN_EXCLUDED_PROCESSES.contains(&app_id)
        || (!only.is_empty() && !only.iter().any(|o| o == app_id))
    {
        Verdict::Ignored
    } else if excluded.iter().any(|e| e == app_id) || rules.title_is_excluded(title) {
        Verdict::Excluded
    } else {
        Verdict::Save
    }
}

pub struct CaptureResult {
    pub payload: SnapshotPayload,
    pub status: CaptureStatus,
    pub warnings: Vec<String>,
    /// (browser name, windows, tabs) saved for each browser.
    pub browser_tabs: Vec<(String, usize, usize)>,
    /// Windows left out by the user's own rules: excluded and always-on
    /// programs, and excluded titles. Not those that are never saved.
    pub excluded_windows: usize,
    /// The programs those windows belong to (application ids).
    pub excluded_apps: Vec<String>,
    /// Windows saved as minimized (they will reopen minimized).
    pub minimized_windows: usize,
    /// The system's handle and process id of each window of
    /// `payload.windows`, in the same order. Only good while those windows are
    /// open, so never saved.
    pub window_ids: Vec<(isize, u32)>,
    /// Listing the open windows failed, so `payload` says nothing about what
    /// is open (it is not an empty desktop).
    pub windows_failed: bool,
    /// Repositories asked for that could not be inspected, as given.
    pub failed_repos: Vec<PathBuf>,
    /// Open browsers (application ids) whose tabs are unknown because the
    /// extension isn't connected. They are not browsers without tabs.
    pub unread_browsers: Vec<String>,
    /// The same for single profiles of a browser that is connected in others.
    pub unread_profiles: Vec<UnreadProfile>,
    /// Handles (as in `window_ids`) of the browser windows no picture may be
    /// taken of: a private window, or a tab in front that isn't saved.
    pub no_picture: Vec<isize>,
}

/// A browser profile that has windows open, but whose extension isn't
/// connected, so its tabs are unknown. A closed profile has no windows, so it
/// is never one of these.
pub struct UnreadProfile {
    /// The browser's application id.
    pub browser: String,
    /// Its profile folder (`Profile 2`).
    pub folder: String,
    /// The titles of its open windows.
    pub titles: Vec<String>,
}

impl<'a> CaptureOptions<'a> {
    /// A full capture as the settings say: every application, windows if
    /// enabled, browser tabs and the folders editors have open. Callers change
    /// only what differs (`..CaptureOptions::from_config(..)`).
    pub fn from_config(
        cfg: &'a cf_config::Config,
        repos: &'a [PathBuf],
        notes: Vec<String>,
    ) -> Self {
        let mut detect = cf_detect::Sources::installed();
        if cfg.capture.office_documents {
            detect.office = cf_detect::OfficeSource::Registry;
        }
        Self {
            only: &[],
            repos,
            notes,
            include_windows: cfg.capture.include_windows,
            unminimize: false,
            rules: &cfg.capture,
            git_timeout: cfg.timeouts.git(),
            browser: &cfg.browser,
            browser_state_dir: cf_browser::default_state_dir(),
            detect,
        }
    }
}

pub use cf_engine::application_id;

/// Say which windows belonged to which copy of a program that is open more than
/// once. `processes` has the process of each window, in the same order; the
/// process ids themselves mean nothing later, so they are not saved.
fn number_copies(windows: &mut [WindowState], processes: &[u32]) {
    let mut copies: BTreeMap<String, Vec<u32>> = BTreeMap::new();
    for (w, &process) in windows.iter().zip(processes) {
        let of_app = copies.entry(w.application_id.clone()).or_default();
        if !of_app.contains(&process) {
            of_app.push(process);
        }
    }
    for (w, process) in windows.iter_mut().zip(processes) {
        let of_app = &copies[&w.application_id];
        w.process_group = (of_app.len() > 1)
            .then(|| of_app.iter().position(|p| p == process))
            .flatten()
            .map(|n| n as u32);
    }
}

pub fn capture(opts: CaptureOptions<'_>) -> CaptureResult {
    let started = Instant::now();
    let mut payload = SnapshotPayload {
        notes: opts.notes,
        ..Default::default()
    };
    let mut warnings = Vec::new();
    let mut component_failed = false;
    let mut windows_failed = false;
    let mut failed_repos = Vec::new();
    let mut unread_browsers = Vec::new();
    let mut unread_profiles = Vec::new();
    let mut no_picture = Vec::new();
    // The system's handle of each window of `payload.windows`, same order.
    // Handles are only good while the windows live, so they are not saved.
    let mut handles: Vec<isize> = Vec::new();
    let mut processes: Vec<u32> = Vec::new();
    let mut excluded_windows = 0;
    let mut excluded_apps = Vec::new();
    let mut minimized_windows = 0;

    let user_excluded = opts.rules.normalized_excluded_processes();

    let mut browser_tabs = Vec::new();

    // Overlap Git subprocesses (and multiple repos) with desktop window,
    // browser tab, and editor path discovery.
    let git_results: Vec<(&PathBuf, Result<cf_core::GitState, cf_git::GitError>)> =
        std::thread::scope(|scope| {
            let git_handles: Vec<_> = opts
                .repos
                .iter()
                .map(|repo| {
                    let timeout = opts.git_timeout;
                    scope.spawn(move || (repo, cf_git::inspect_with_timeout(repo, timeout)))
                })
                .collect();

            if opts.include_windows {
                match cf_windows::enumerate_monitors() {
                    Ok(m) => payload.monitors = m,
                    Err(e) => {
                        component_failed = true;
                        warnings.push(format!("monitors: {e}"));
                    }
                }
                match cf_windows::enumerate_windows() {
                    Ok(windows) => {
                        let own_pid = std::process::id();
                        let mut apps: BTreeMap<String, ApplicationState> = BTreeMap::new();
                        // Take at most one OS process snapshot for all ancestry lookups.
                        let mut process_tree: Option<cf_windows::ProcessTree> = None;
                        for w in windows {
                            if w.process_id == own_pid || w.rect.width <= 0 || w.rect.height <= 0 {
                                continue;
                            }
                            let Some(exe) = w.executable_path.clone() else {
                                warnings.push(format!(
                                    "a window of process {} was skipped: the process is not accessible (probably running as administrator)",
                                    w.process_id
                                ));
                                continue;
                            };
                            let app_id = application_id(&exe);
                            match verdict(&app_id, &w.title, opts.only, opts.rules, &user_excluded)
                            {
                                Verdict::Save => {}
                                Verdict::Ignored => continue,
                                Verdict::Excluded => {
                                    excluded_windows += 1;
                                    if !excluded_apps.contains(&app_id) {
                                        excluded_apps.push(app_id);
                                    }
                                    continue;
                                }
                            }
                            apps.entry(app_id.clone()).or_insert_with(|| {
                                // Microsoft Store apps are started by package id; save it
                                // now so restore still works after the app updates.
                                let aumid = cf_windows::packaged_app_id(&exe);
                                // A window may belong to a helper process (Steam's
                                // steamwebhelper.exe) that does nothing when started on
                                // its own: save the program from the same install that
                                // started it. The application id stays the window's own,
                                // so restore still recognises the window.
                                let executable_path = if aumid.is_some() {
                                    exe
                                } else {
                                    let tree = process_tree
                                        .get_or_insert_with(cf_windows::ProcessTree::snapshot);
                                    let ancestors = tree.ancestors(w.process_id);
                                    cf_engine::launcher_from_ancestry(&exe, &ancestors)
                                        .unwrap_or(exe)
                                };
                                ApplicationState {
                                    application_id: app_id.clone(),
                                    executable_path,
                                    launch_arguments: Vec::new(),
                                    working_directory: None,
                                    adapter_id: aumid.as_ref().map(|_| "packaged-app".to_string()),
                                    adapter_state: aumid
                                        .map(|id| serde_json::json!({ "aumid": id }))
                                        .unwrap_or(serde_json::Value::Null),
                                }
                            });
                            // A minimized window reopens minimized; --unminimize saves it as normal.
                            let display_state =
                                if opts.unminimize && w.display_state == DisplayState::Minimized {
                                    DisplayState::Normal
                                } else {
                                    w.display_state
                                };
                            if display_state == DisplayState::Minimized {
                                minimized_windows += 1;
                            }
                            handles.push(w.hwnd);
                            processes.push(w.process_id);
                            payload.windows.push(WindowState {
                                application_id: app_id,
                                title: w.title,
                                window_class: Some(w.class_name),
                                monitor_id: w.monitor_id,
                                rect: w.rect,
                                display_state,
                                process_group: None,
                            });
                        }
                        number_copies(&mut payload.windows, &processes);
                        payload.applications = apps.into_values().collect();
                    }
                    Err(e) => {
                        component_failed = true;
                        windows_failed = true;
                        warnings.push(format!("windows: {e}"));
                    }
                }
            }

            if opts.include_windows && opts.browser.capture_tabs {
                if let Some(dir) = &opts.browser_state_dir {
                    let browser_windows = (payload.windows.iter().zip(&handles))
                        .filter(|(w, _)| cf_browser::is_browser(&w.application_id))
                        .map(|(_, &h)| h)
                        .collect();
                    let app_ids = cf_windows::window_app_ids(browser_windows);
                    let private;
                    (unread_browsers, unread_profiles, private) = attach_browser_tabs(
                        &mut payload,
                        opts.browser,
                        opts.rules,
                        dir,
                        &ProfileLookup {
                            of_extension: &|browser, profile_id| {
                                cf_browser::profiles::profile_folder(
                                    &cf_browser::profiles::user_data_dir(browser)?,
                                    cf_browser::install::EXTENSION_ID,
                                    profile_id,
                                )
                            },
                            of_window: &|browser, i| {
                                let id = app_ids.get(handles.get(i)?)?;
                                cf_browser::profiles::folder_of_app_id(browser, id)
                            },
                        },
                        &mut warnings,
                        &mut browser_tabs,
                    );
                    no_picture = private.into_iter().map(|i| handles[i]).collect();
                }
            }

            if opts.include_windows {
                attach_open_paths(
                    &mut payload,
                    &handles,
                    &opts.detect,
                    opts.rules,
                    &mut warnings,
                );
            }

            git_handles
                .into_iter()
                .filter_map(|h| h.join().ok())
                .collect()
        });

    for (repo, res) in git_results {
        match res {
            Ok(state) => payload.git.push(state),
            Err(e) => {
                component_failed = true;
                failed_repos.push(repo.clone());
                warnings.push(format!("git {}: {e}", repo.display()));
            }
        }
    }

    // Private titles: the window is kept (so it comes back), its title isn't.
    // Done last, because the adapters above match windows by their titles.
    // Also redact background browser tab titles in `adapter_state`, even when
    // the browser window's active title itself did not match.
    for w in &mut payload.windows {
        if opts.rules.title_is_hidden(&w.title) {
            w.title = HIDDEN_TITLE.into();
        }
    }
    if !opts.rules.hidden_title_patterns.is_empty() {
        for a in &mut payload.applications {
            if let Some(windows) = a
                .adapter_state
                .get_mut("windows")
                .and_then(|v| v.as_array_mut())
            {
                for w in windows {
                    let private = w
                        .get("window_title")
                        .and_then(|t| t.as_str())
                        .is_some_and(|t| opts.rules.title_is_hidden(t));
                    if private {
                        w["window_title"] = HIDDEN_TITLE.into();
                    }
                    if let Some(tabs) = w.get_mut("tabs").and_then(|t| t.as_array_mut()) {
                        for tab in tabs {
                            let tab_private = tab
                                .get("title")
                                .and_then(|t| t.as_str())
                                .is_some_and(|t| opts.rules.title_is_hidden(t));
                            if tab_private {
                                tab["title"] = HIDDEN_TITLE.into();
                            }
                        }
                    }
                }
            }
        }
    }

    // Only facts about the content go in the payload: it is hashed, and the
    // same desk must give the same hash. How long the capture took differs
    // every time, so it goes to the log below, not into the snapshot.
    payload.metadata.insert(
        "contextflow_version".into(),
        env!("CARGO_PKG_VERSION").into(),
    );

    let status = if component_failed {
        CaptureStatus::Partial
    } else {
        CaptureStatus::Complete
    };
    tracing::info!(
        applications = payload.applications.len(),
        windows = payload.windows.len(),
        monitors = payload.monitors.len(),
        repositories = payload.git.len(),
        excluded_windows,
        status = status.as_str(),
        duration_ms = started.elapsed().as_millis() as u64,
        "capture finished"
    );
    CaptureResult {
        payload,
        status,
        warnings,
        browser_tabs,
        excluded_windows,
        excluded_apps,
        minimized_windows,
        window_ids: handles.into_iter().zip(processes).collect(),
        windows_failed,
        failed_repos,
        unread_browsers,
        unread_profiles,
        no_picture,
    }
}

/// Browsers and profiles whose tabs could not be read this time
/// (`result.unread_browsers`, `result.unread_profiles`) keep the tabs
/// `previous` has for them. Otherwise an automatic save made
/// while the extension is disconnected becomes the newest version, has no tabs,
/// and restore opens an empty browser. Tabs the settings have since made
/// private are not carried over, and neither are those of a profile that has no
/// window open any more: it was closed.
pub fn keep_unread_tabs(
    result: &mut CaptureResult,
    previous: Option<&SnapshotPayload>,
    cfg: &BrowserConfig,
    rules: &CaptureConfig,
) {
    let Some(previous) = previous else { return };
    let CaptureResult {
        payload,
        unread_browsers,
        unread_profiles,
        ..
    } = result;
    let excluded: Vec<String> = cfg
        .excluded_url_patterns
        .iter()
        .map(|s| s.to_lowercase())
        .collect();
    let private = |title: &str| rules.title_is_hidden(title) || rules.title_is_excluded(title);
    for app in &mut payload.applications {
        let id = &app.application_id;
        let whole_browser = unread_browsers.contains(id);
        if !whole_browser && !unread_profiles.iter().any(|p| p.browser == *id) {
            continue;
        }
        let Some(mut state) = previous
            .applications
            .iter()
            .find(|a| a.application_id == app.application_id)
            .filter(|a| a.adapter_id.as_deref() == Some(cf_browser::ADAPTER_ID))
            .and_then(|a| cf_browser::BrowserAppState::from_value(&a.adapter_state))
        else {
            continue;
        };
        for w in &mut state.windows {
            if rules.title_is_excluded(&w.window_title) {
                w.tabs.clear();
            }
            if rules.title_is_hidden(&w.window_title) {
                w.window_title = HIDDEN_TITLE.into();
            }
            let front = w.active_tab.take();
            let tabs = std::mem::take(&mut w.tabs);
            for (i, tab) in tabs.into_iter().enumerate() {
                let url = tab.url.to_lowercase();
                if private(&tab.title) || excluded.iter().any(|s| url.contains(s)) {
                    continue;
                }
                if front == Some(i) {
                    w.active_tab = Some(w.tabs.len());
                }
                w.tabs.push(tab);
            }
        }
        state.windows.retain(|w| !w.tabs.is_empty());
        let open: Vec<&str> = (payload.windows.iter())
            .filter(|w| w.application_id == *id)
            .map(|w| w.title.as_str())
            .collect();
        if whole_browser {
            take_current_titles(&mut state.windows, open);
        } else {
            // What the connected profiles have now, then the unread ones.
            let saved = std::mem::take(&mut state.windows);
            if let Some(now) = cf_browser::BrowserAppState::from_value(&app.adapter_state) {
                state = now;
            }
            state.windows.extend(windows_of_unread_profiles(
                saved,
                unread_profiles.iter().filter(|p| p.browser == *id),
                &open,
                rules,
            ));
        }
        if state.tab_count() > 0 {
            app.adapter_id = Some(cf_browser::ADAPTER_ID.to_string());
            app.adapter_state = state.to_value();
        }
    }
}

/// The windows of `saved` that were in one of `profiles`. `open` are the titles
/// of the browser's windows in this capture.
fn windows_of_unread_profiles<'a>(
    mut saved: Vec<cf_browser::SavedWindow>,
    profiles: impl Iterator<Item = &'a UnreadProfile>,
    open: &[&str],
    rules: &CaptureConfig,
) -> Vec<cf_browser::SavedWindow> {
    let mut kept = Vec::new();
    for profile in profiles {
        let titles: Vec<&str> = (profile.titles.iter())
            .map(|t| match rules.title_is_hidden(t) {
                true => HIDDEN_TITLE,
                false => t.as_str(),
            })
            // Not in the capture: another workspace's window.
            .filter(|t| open.contains(t))
            .collect();
        if titles.is_empty() {
            continue;
        }
        let (mut mine, others) = saved.into_iter().partition(|w| match &w.profile {
            Some(folder) => *folder == profile.folder,
            // Saved without knowing its profile: its title is all there is.
            None => w.window_title != HIDDEN_TITLE && titles.contains(&w.window_title.as_str()),
        });
        saved = others;
        take_current_titles(&mut mine, titles);
        for w in &mut mine {
            w.profile = Some(profile.folder.clone());
        }
        kept.append(&mut mine);
    }
    kept
}

/// Restore finds the place of a window by its title, which has often changed
/// since it was saved: windows whose title is gone take the `titles` left over.
fn take_current_titles(windows: &mut [cf_browser::SavedWindow], mut titles: Vec<&str>) {
    let mut renamed = Vec::new();
    for w in windows {
        match titles.iter().position(|t| *t == w.window_title) {
            Some(i) => drop(titles.remove(i)),
            None => renamed.push(w),
        }
    }
    for (w, title) in renamed.into_iter().zip(titles) {
        w.window_title = title.into();
    }
}

/// Repositories that could not be inspected this time (`result.failed_repos`:
/// offline drive, Git timed out) keep their state from `previous`, so they stay
/// tracked: later saves take their repository list from the newest snapshot,
/// and one failed inspection would otherwise drop a repository for good. The
/// capture is already marked partial, with a warning for each.
pub fn keep_uninspected_repos(result: &mut CaptureResult, previous: Option<&SnapshotPayload>) {
    let Some(previous) = previous else { return };
    for repo in &result.failed_repos {
        let path = repo.to_string_lossy();
        if let Some(old) = previous.git.iter().find(|g| g.repository_path == path) {
            result.payload.git.push(old.clone());
        }
    }
}

/// Work out what each captured editor or File Explorer window has open (a
/// folder, solution or project), so restore can reopen it. Windows that can't
/// be matched with confidence are saved without one (and reported), never
/// guessed. Each JetBrains IDE is its own application, saved separately.
fn attach_open_paths(
    payload: &mut SnapshotPayload,
    handles: &[isize],
    sources: &cf_detect::Sources,
    rules: &CaptureConfig,
    warnings: &mut Vec<String>,
) {
    if sources.terminal {
        // Folder reports of PowerShell tabs that have ended: tidied on every
        // capture, whether or not a terminal is open now.
        cf_windows::clean_shell_reports();
    }
    for i in 0..payload.applications.len() {
        let id = payload.applications[i].application_id.clone();
        let Some(app) = cf_detect::APPS.iter().find(|a| (a.is_app)(&id)) else {
            continue;
        };
        let is_office = cf_detect::is_office(app.adapter_id);
        let titles: Vec<(String, isize)> = payload
            .windows
            .iter()
            .zip(handles)
            .filter(|(w, _)| w.application_id == id)
            .map(|(w, &h)| {
                // Never store an Office document path when the user marked its
                // title as private via `hidden_title_patterns`.
                let title = if is_office && rules.title_is_hidden(&w.title) {
                    String::new()
                } else {
                    w.title.clone()
                };
                (title, h)
            })
            .collect();
        let windows: Vec<cf_detect::OpenWindow> = titles
            .iter()
            .map(|(title, handle)| cf_detect::OpenWindow {
                title,
                handle: *handle,
            })
            .collect();
        let Some(state) = app.detect(&windows, sources) else {
            continue;
        };
        warnings.extend(app.unmatched_warning(&state));
        if state.path_count() > 0 {
            let saved = &mut payload.applications[i];
            // Keep what is already saved there (a Store app's package id).
            let mut value = state.to_value();
            if let (Some(old), Some(new)) = (saved.adapter_state.as_object(), value.as_object_mut())
            {
                for (k, v) in old {
                    new.entry(k.clone()).or_insert_with(|| v.clone());
                }
            }
            saved.adapter_id = Some(app.adapter_id.to_string());
            saved.adapter_state = value;
        }
    }
}

/// The captured windows of one application as the browser matcher needs them:
/// title, top-left corner, and the scale (DPI / 96) of the monitor they are on.
fn desktop_windows(
    payload: &SnapshotPayload,
    application_id: &str,
) -> Vec<cf_browser::saved::DesktopWindow> {
    payload
        .windows
        .iter()
        .filter(|w| w.application_id == application_id)
        .map(|w| {
            let scale = w
                .monitor_id
                .as_deref()
                .and_then(|id| payload.monitors.iter().find(|m| m.id == id))
                .and_then(|m| m.dpi)
                .map_or(1.0, |dpi| f64::from(dpi) / 96.0);
            cf_browser::saved::DesktopWindow {
                title: w.title.clone(),
                x: w.rect.x,
                y: w.rect.y,
                scale,
            }
        })
        .collect()
}

/// Apply privacy settings before host persistence and again at capture time,
/// including when the CLI uses a separate configuration.
pub fn filter_live_tabs(
    state: &mut cf_browser::LiveState,
    cfg: &BrowserConfig,
    rules: &CaptureConfig,
) {
    if !cfg.capture_tabs {
        state.windows.clear();
        return;
    }
    let excluded: Vec<_> = cfg
        .excluded_url_patterns
        .iter()
        .map(|s| s.to_lowercase())
        .collect();
    let private = |title: &str| rules.title_is_hidden(title) || rules.title_is_excluded(title);
    for window in &mut state.windows {
        // An excluded title leaves the whole window out of the capture, so its
        // other tabs have no window to go with either.
        let active = window.tabs.iter().find(|t| t.active);
        if (window.active_title.iter())
            .chain(active.map(|t| &t.title))
            .any(|t| rules.title_is_excluded(t))
        {
            window.active_title = None;
            window.tabs.clear();
            continue;
        }
        let mut hide_active = window.active_title.as_deref().is_some_and(private);
        window.tabs.retain(|tab| {
            let url = tab.url.to_lowercase();
            let hide = private(&tab.title) || excluded.iter().any(|s| url.contains(s));
            hide_active |= tab.active && hide;
            !hide
        });
        if hide_active {
            window.active_title = None;
            window.title_hidden = true;
        }
    }
}

/// How to tell which profile folder (`Profile 2`) something is in, given the
/// browser's application id. `None` when it can't be told.
struct ProfileLookup<'a> {
    /// By the profile id a connected extension reports.
    of_extension: &'a dyn Fn(&str, &str) -> Option<String>,
    /// By the window's index in `payload.windows`.
    of_window: &'a dyn Fn(&str, usize) -> Option<String>,
}

/// Attach the tabs open in each captured browser to its windows. Uses the live
/// state kept by the browser extension; without it only the windows are saved,
/// and the browser, or the profile it isn't connected in, is returned as one
/// whose tabs are unknown.
///
/// Last come the windows (places in `payload.windows`) no picture may be taken
/// of. The extension says nothing about a private window, so one it should know
/// and doesn't may be private.
fn attach_browser_tabs(
    payload: &mut SnapshotPayload,
    cfg: &BrowserConfig,
    rules: &CaptureConfig,
    dir: &std::path::Path,
    profiles: &ProfileLookup<'_>,
    warnings: &mut Vec<String>,
    summary: &mut Vec<(String, usize, usize)>,
) -> (Vec<String>, Vec<UnreadProfile>, Vec<usize>) {
    let mut private = Vec::new();
    let mut unread = Vec::new();
    let mut unread_profiles = Vec::new();
    for i in 0..payload.applications.len() {
        let id = payload.applications[i].application_id.clone();
        if !cf_browser::is_browser(&id) {
            continue;
        }
        let name = cf_browser::BROWSERS
            .iter()
            .find(|(b, _)| *b == id)
            .map_or(id.as_str(), |(_, n)| *n)
            .to_string();
        let mut live = cf_browser::read_live_states(dir, &id);
        for state in &mut live {
            filter_live_tabs(state, cfg, rules);
        }
        if live.is_empty() {
            warnings.push(format!(
                "{name}: tabs were not saved because the ContextFlow extension isn't connected (check Settings in the app, or run `contextflow browser status`)"
            ));
            unread.push(id);
            continue;
        }
        let desktop = desktop_windows(payload, &id);
        // Which profile folder each window is in, so it reopens there. Looked
        // up once per extension connection (one per profile).
        let folders: BTreeMap<&str, String> = live
            .iter()
            .filter_map(|s| {
                let folder = (profiles.of_extension)(&id, &s.profile_id)?;
                Some((s.profile_id.as_str(), folder))
            })
            .collect();
        let profile_of = |profile_id: &str| folders.get(profile_id).cloned();
        let result = cf_browser::saved::match_windows(&id, &desktop, &live, &[], &profile_of);
        let not_connected = profiles_not_connected(payload, &id, profiles, &folders, &result);
        if !not_connected.is_empty() {
            warnings.push(format!(
                "{name}: the tabs of {} profile(s) were not saved because the ContextFlow extension isn't connected there",
                not_connected.len()
            ));
        }
        private.extend(maybe_private(
            payload,
            &id,
            profiles,
            &result,
            &not_connected,
        ));
        unread_profiles.extend(not_connected);
        let unknown = result
            .state
            .windows
            .iter()
            .filter(|w| w.profile.is_none())
            .count();
        if live.len() > 1 && unknown > 0 {
            warnings.push(format!(
                "{name}: {unknown} window(s) are in a profile that couldn't be worked out and will reopen in whichever profile {name} picks"
            ));
        }
        if result.unmatched_live > 0 {
            warnings.push(format!(
                "{name}: {} open window(s) couldn't be matched to a desktop window and were not saved (minimized to the tray, or on another desktop?)",
                result.unmatched_live
            ));
        }
        let tabs = result.state.tab_count();
        if tabs > 0 {
            summary.push((name, result.state.windows.len(), tabs));
            let app = &mut payload.applications[i];
            app.adapter_id = Some(cf_browser::ADAPTER_ID.to_string());
            app.adapter_state = result.state.to_value();
        }
    }
    (unread, unread_profiles, private)
}

/// The windows (places in `payload.windows`) of a connected browser that may be
/// private: those the extension doesn't report, except in a profile where it
/// isn't connected, and those whose front tab isn't saved. Of two with the same
/// title of which only one is reported, nobody can tell which it is.
fn maybe_private(
    payload: &SnapshotPayload,
    browser: &str,
    profiles: &ProfileLookup<'_>,
    matched: &cf_browser::saved::MatchResult,
    not_connected: &[UnreadProfile],
) -> Vec<usize> {
    let windows: Vec<(usize, &str)> = (payload.windows.iter().enumerate())
        .filter(|(_, w)| w.application_id == browser)
        .map(|(i, w)| (i, w.title.as_str()))
        .collect();
    let shown: Vec<usize> = (matched.state.windows.iter().zip(&matched.desktop))
        .filter(|(w, _)| w.active_tab.is_some())
        .map(|(_, &d)| d)
        .collect();
    let elsewhere = |i: usize| {
        (profiles.of_window)(browser, i)
            .is_some_and(|f| not_connected.iter().any(|p| p.folder == f))
    };
    (windows.iter().enumerate())
        .filter(|&(d, &(i, title))| {
            !elsewhere(i)
                && (!shown.contains(&d)
                    || (windows.iter().enumerate())
                        .any(|(o, &(_, t))| t == title && !shown.contains(&o)))
        })
        .map(|(_, &(i, _))| i)
        .collect()
}

/// The profiles of a browser with a window on the desktop that no connected
/// extension answers for. `connected` are the folders of those that do.
fn profiles_not_connected(
    payload: &SnapshotPayload,
    browser: &str,
    profiles: &ProfileLookup<'_>,
    connected: &BTreeMap<&str, String>,
    matched: &cf_browser::saved::MatchResult,
) -> Vec<UnreadProfile> {
    let windows: Vec<(Option<String>, &str)> = (payload.windows.iter().enumerate())
        .filter(|(_, w)| w.application_id == browser)
        .map(|(i, w)| ((profiles.of_window)(browser, i), w.title.as_str()))
        .collect();
    // An extension whose folder can't be told is known by the windows it has.
    let answered = |folder: &String| {
        connected.values().any(|c| c == folder)
            || (matched.state.windows.iter().zip(&matched.desktop))
                .any(|(w, &d)| w.profile.is_none() && windows[d].0.as_ref() == Some(folder))
    };
    let mut open: BTreeMap<&String, Vec<String>> = BTreeMap::new();
    for (folder, title) in &windows {
        if let Some(folder) = folder.as_ref().filter(|f| !answered(f)) {
            open.entry(folder).or_default().push((*title).to_string());
        }
    }
    open.into_iter()
        .map(|(folder, titles)| UnreadProfile {
            browser: browser.to_string(),
            folder: folder.clone(),
            titles,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_window_your_rules_hide_is_counted_and_no_other() {
        let mut rules = CaptureConfig {
            excluded_processes: vec!["CharMap.exe".into()],
            excluded_title_patterns: vec!["private".into()],
            always_on: vec!["spotify".into()],
            ..Default::default()
        };
        let look = |rules: &CaptureConfig, only: &[&str], app: &str, title: &str| {
            let only: Vec<String> = only.iter().map(|o| o.to_string()).collect();
            let excluded = rules.normalized_excluded_processes();
            verdict(app, title, &only, rules, &excluded)
        };
        // By program, by title, and by both at once.
        assert_eq!(
            look(&rules, &[], "charmap", "Characters"),
            Verdict::Excluded
        );
        assert_eq!(
            look(&rules, &[], "notepad", "Private - Notepad"),
            Verdict::Excluded
        );
        assert_eq!(look(&rules, &[], "charmap", "private"), Verdict::Excluded);
        assert_eq!(look(&rules, &[], "spotify", "Song"), Verdict::Excluded);
        assert_eq!(look(&rules, &[], "notepad", "Notes"), Verdict::Save);
        // Never saved, whatever the rules say: not the rules' doing.
        rules.excluded_processes.push("contextflow".into());
        for own in BUILTIN_EXCLUDED_PROCESSES {
            assert_eq!(look(&rules, &[], own, "private"), Verdict::Ignored);
        }
        // Not asked for.
        assert_eq!(look(&rules, &["notepad"], "charmap", ""), Verdict::Ignored);
        assert_eq!(look(&rules, &["charmap"], "charmap", ""), Verdict::Excluded);
        assert_eq!(look(&rules, &["notepad"], "notepad", ""), Verdict::Save);
        // No rules at all.
        let none = CaptureConfig::default();
        assert_eq!(look(&none, &[], "charmap", "private"), Verdict::Save);
    }

    #[test]
    fn private_tabs_and_active_titles_are_removed_before_persistence() {
        let mut state: cf_browser::LiveState = serde_json::from_value(serde_json::json!({
            "browser":"chrome", "profile_id":"p", "updated_at":"2026-01-01T00:00:00Z",
            "windows":[{"focused":true, "state":"normal", "active_title":"Bank", "tabs":[
                {"title":"Bank","url":"https://private.example","active":true,"pinned":false},
                {"title":"Page","url":"https://example.org/?TOKEN=abc","active":false,"pinned":false},
                {"title":"Keep","url":"https://example.org/","active":false,"pinned":false}
            ]}]
        })).unwrap();
        let mut cfg = cf_config::Config::default();
        cfg.capture.hidden_title_patterns.push("bank".into());
        cfg.browser.excluded_url_patterns.push("token=".into());
        filter_live_tabs(&mut state, &cfg.browser, &cfg.capture);
        assert_eq!(state.windows[0].active_title, None);
        assert_eq!(state.windows[0].tabs.len(), 1);
        assert_eq!(state.windows[0].tabs[0].title, "Keep");
        // Filtered again at capture time, after the host stored it: the window
        // must still be known as one that lost its title.
        filter_live_tabs(&mut state, &cfg.browser, &cfg.capture);
        assert!(state.windows[0].title_hidden);
        cfg.browser.capture_tabs = false;
        filter_live_tabs(&mut state, &cfg.browser, &cfg.capture);
        assert!(state.windows.is_empty());
    }

    /// Hiding the tab in front used to lose every tab of its window: without
    /// its title, the window couldn't be matched to one on the desktop.
    #[test]
    fn a_private_tab_in_front_does_not_lose_the_other_tabs() {
        let live = |active: &str| -> cf_browser::LiveState {
            serde_json::from_value(serde_json::json!({
                "browser":"chrome", "profile_id":"p", "updated_at":"2026-01-01T00:00:00Z",
                "windows":[{"focused":true, "state":"normal", "active_title":active, "tabs":[
                    {"title":active,"url":"https://mail.google.com/","active":true,"pinned":false},
                    {"title":"Docs","url":"https://docs.rs/","active":false,"pinned":false},
                    {"title":"News","url":"https://news.example/","active":false,"pinned":false}
                ]}]
            }))
            .unwrap()
        };
        let desktop = [cf_browser::saved::DesktopWindow {
            title: "Inbox - Google Chrome".into(),
            x: 0,
            y: 0,
            scale: 1.0,
        }];
        let saved_tabs = |cfg: &cf_config::Config| {
            let mut state = live("Inbox");
            filter_live_tabs(&mut state, &cfg.browser, &cfg.capture);
            cf_browser::saved::match_windows("chrome", &desktop, &[state], &[], &|_| None)
                .state
                .windows
                .into_iter()
                .flat_map(|w| w.tabs)
                .map(|t| t.title)
                .collect::<Vec<_>>()
        };
        let mut by_url = cf_config::Config::default();
        by_url.browser.excluded_url_patterns = vec!["mail.google.com".into()];
        assert_eq!(saved_tabs(&by_url), ["Docs", "News"]);

        let mut by_title = cf_config::Config::default();
        by_title.capture.hidden_title_patterns = vec!["inbox".into()];
        assert_eq!(saved_tabs(&by_title), ["Docs", "News"]);

        // An excluded title leaves out the window itself, so its tabs must not
        // end up in another window.
        let mut excluded = cf_config::Config::default();
        excluded.capture.excluded_title_patterns = vec!["inbox".into()];
        assert!(saved_tabs(&excluded).is_empty());
    }

    /// Chrome open with the extension disconnected, after a save with tabs.
    #[test]
    fn a_disconnected_extension_does_not_lose_the_saved_tabs() {
        let tab = |url: &str| cf_browser::SavedTab {
            url: url.into(),
            title: url.into(),
            pinned: false,
            group: None,
        };
        let chrome = |state: serde_json::Value| ApplicationState {
            application_id: "chrome".into(),
            executable_path: r"C:\chrome.exe".into(),
            launch_arguments: vec![],
            working_directory: None,
            adapter_id: state
                .is_object()
                .then(|| cf_browser::ADAPTER_ID.to_string()),
            adapter_state: state,
        };
        let saved = cf_browser::BrowserAppState {
            schema_version: 1,
            browser: "chrome".into(),
            windows: vec![cf_browser::SavedWindow {
                window_title: "Docs - Google Chrome".into(),
                tabs: vec![tab("https://bank.example/"), tab("https://docs.rs/")],
                active_tab: Some(1),
                profile: None,
            }],
        };
        let previous = SnapshotPayload {
            applications: vec![chrome(saved.to_value())],
            ..Default::default()
        };
        // What the last save's tabs are after a capture with these live files.
        let tabs_after = |cfg: &cf_config::Config, live: &std::path::Path| {
            let mut payload = SnapshotPayload {
                applications: vec![chrome(serde_json::Value::Null)],
                windows: vec![WindowState {
                    application_id: "chrome".into(),
                    title: "News - Google Chrome".into(),
                    window_class: None,
                    monitor_id: None,
                    rect: cf_core::Rect {
                        x: 0,
                        y: 0,
                        width: 800,
                        height: 600,
                    },
                    display_state: DisplayState::Normal,
                    process_group: None,
                }],
                ..Default::default()
            };
            let (unread_browsers, unread_profiles, _) = attach_browser_tabs(
                &mut payload,
                &cfg.browser,
                &cfg.capture,
                live,
                &ProfileLookup {
                    of_extension: &|_, _| None,
                    of_window: &|_, _| None,
                },
                &mut Vec::new(),
                &mut Vec::new(),
            );
            let mut result = CaptureResult {
                payload,
                status: CaptureStatus::Complete,
                warnings: vec![],
                browser_tabs: vec![],
                excluded_windows: 0,
                excluded_apps: Vec::new(),
                minimized_windows: 0,
                window_ids: vec![],
                windows_failed: false,
                failed_repos: vec![],
                unread_browsers,
                unread_profiles,
                no_picture: Vec::new(),
            };
            keep_unread_tabs(&mut result, Some(&previous), &cfg.browser, &cfg.capture);
            cf_browser::BrowserAppState::from_value(&result.payload.applications[0].adapter_state)
        };
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = cf_config::Config::default();
        // Under the title the window has now, or restore can't place it.
        let mut expected = saved.clone();
        expected.windows[0].window_title = "News - Google Chrome".into();
        assert_eq!(tabs_after(&cfg, dir.path()), Some(expected));

        // A page made private since is not saved again.
        cfg.browser.excluded_url_patterns = vec!["bank.example".into()];
        let kept = tabs_after(&cfg, dir.path()).unwrap();
        assert_eq!(kept.windows[0].tabs, [tab("https://docs.rs/")]);
        assert_eq!(kept.windows[0].active_tab, Some(0));

        // Connected, with no tabs to save: that is known, so nothing is kept.
        let live = cf_browser::LiveState {
            browser: "chrome".into(),
            profile_id: "p1".into(),
            updated_at: chrono::Utc::now(),
            host_id: None,
            windows: vec![],
        };
        cf_browser::state::write_state(dir.path(), &live).unwrap();
        assert_eq!(tabs_after(&cfg, dir.path()), None);
    }

    /// What is saved for Chrome when the last save had the windows `saved`
    /// (title, profile folder; one tab each), the windows `open` (the same) are
    /// on the desktop, and the extension reports the windows `connected`
    /// (profile id, titles). Returns (title, first tab, profile) of each window.
    fn after_a_save(
        saved: &[(&str, Option<&str>)],
        open: &[(&str, &str)],
        connected: &[(&str, &[&str])],
    ) -> Vec<(String, String, Option<String>)> {
        saved_and_private(saved, open, connected).0
    }

    /// The same, and the places in `open` of the windows that may be private.
    /// Pages titled "Secret" are excluded.
    #[allow(clippy::type_complexity)]
    fn saved_and_private(
        saved: &[(&str, Option<&str>)],
        open: &[(&str, &str)],
        connected: &[(&str, &[&str])],
    ) -> (Vec<(String, String, Option<String>)>, Vec<usize>) {
        let page = |title: &str| format!("https://{}.example/", title.to_lowercase());
        let shown = |title: &str| format!("{title} - Google Chrome");
        let chrome = |adapter_state| ApplicationState {
            application_id: "chrome".into(),
            executable_path: r"C:\chrome.exe".into(),
            launch_arguments: vec![],
            working_directory: None,
            adapter_id: Some(cf_browser::ADAPTER_ID.to_string()),
            adapter_state,
        };
        let windows = (saved.iter())
            .map(|(title, profile)| cf_browser::SavedWindow {
                window_title: shown(title),
                tabs: vec![cf_browser::SavedTab {
                    url: page(title),
                    title: (*title).into(),
                    pinned: false,
                    group: None,
                }],
                active_tab: Some(0),
                profile: profile.map(String::from),
            })
            .collect();
        let previous = cf_browser::BrowserAppState {
            schema_version: 1,
            browser: "chrome".into(),
            windows,
        };
        let previous = SnapshotPayload {
            applications: vec![chrome(previous.to_value())],
            ..Default::default()
        };
        let rect = cf_core::Rect {
            x: 0,
            y: 0,
            width: 800,
            height: 600,
        };
        let mut payload = SnapshotPayload {
            applications: vec![chrome(serde_json::Value::Null)],
            windows: (open.iter())
                .map(|(title, _)| WindowState {
                    application_id: "chrome".into(),
                    title: shown(title),
                    window_class: None,
                    monitor_id: None,
                    rect,
                    display_state: DisplayState::Normal,
                    process_group: None,
                })
                .collect(),
            ..Default::default()
        };
        let live = tempfile::tempdir().unwrap();
        for (profile_id, titles) in connected {
            let windows: Vec<_> = (titles.iter())
                .map(|t| {
                    serde_json::json!({"focused": false, "state": "normal", "active_title": t,
                        "tabs": [{"title": t, "url": page(t), "active": true, "pinned": false}]})
                })
                .collect();
            let state: cf_browser::LiveState = serde_json::from_value(serde_json::json!({
                "browser": "chrome", "profile_id": profile_id,
                "updated_at": chrono::Utc::now(), "windows": windows
            }))
            .unwrap();
            cf_browser::state::write_state(live.path(), &state).unwrap();
        }
        let mut cfg = cf_config::Config::default();
        cfg.browser.excluded_url_patterns = vec!["secret.example".into()];
        let (unread_browsers, unread_profiles, private) = attach_browser_tabs(
            &mut payload,
            &cfg.browser,
            &cfg.capture,
            live.path(),
            &ProfileLookup {
                of_extension: &|_, id| match id {
                    "home-id" => Some("Default".into()),
                    "work-id" => Some("Profile 2".into()),
                    _ => None,
                },
                of_window: &|_, i| Some(open[i].1.into()),
            },
            &mut Vec::new(),
            &mut Vec::new(),
        );
        let mut result = CaptureResult {
            payload,
            status: CaptureStatus::Complete,
            warnings: vec![],
            browser_tabs: vec![],
            excluded_windows: 0,
            excluded_apps: Vec::new(),
            minimized_windows: 0,
            window_ids: vec![],
            windows_failed: false,
            failed_repos: vec![],
            unread_browsers,
            unread_profiles,
            no_picture: Vec::new(),
        };
        keep_unread_tabs(&mut result, Some(&previous), &cfg.browser, &cfg.capture);
        let state = &result.payload.applications[0].adapter_state;
        let kept = (cf_browser::BrowserAppState::from_value(state).into_iter())
            .flat_map(|s| s.windows)
            .map(|w| {
                let title = w.window_title.replace(" - Google Chrome", "");
                (title, w.tabs[0].url.clone(), w.profile)
            })
            .collect();
        (kept, private)
    }

    #[test]
    fn windows_the_extension_does_not_vouch_for_get_no_picture() {
        let private = |open: &[(&str, &str)], reported: &[&str]| {
            saved_and_private(&[], open, &[("home-id", reported)]).1
        };
        let home = |t: &'static str| (t, "Default");
        assert!(private(&[home("Home")], &["Home"]).is_empty());
        // An incognito window: the extension says nothing about it.
        assert_eq!(private(&[home("Home"), home("Bank")], &["Home"]), [1]);
        // Two that look the same, of which one is not reported.
        assert_eq!(private(&[home("Home"), home("Home")], &["Home"]), [0, 1]);
        // The page in front is one that is never saved.
        let front = [home("Home"), home("Secret")];
        assert_eq!(private(&front, &["Home", "Secret"]), [1]);
        // Nothing can be said about a profile without the extension.
        let other = [home("Home"), ("Work", "Profile 2")];
        assert!(private(&other, &["Home"]).is_empty());
    }

    fn entry(title: &str, page: &str, profile: Option<&str>) -> (String, String, Option<String>) {
        let url = format!("https://{page}.example/");
        (title.into(), url, profile.map(String::from))
    }

    const HOME: Option<&str> = Some("Default");
    const WORK: Option<&str> = Some("Profile 2");

    /// Two profiles open, the extension connected in only one of them.
    #[test]
    fn a_disconnected_profile_does_not_lose_its_saved_tabs() {
        let saved = [("Home", HOME), ("Work", WORK)];
        let home: &[(&str, &[&str])] = &[("home-id", &["Home"])];
        let both = [entry("Home", "home", HOME), entry("Work", "work", WORK)];
        let open = [("Home", "Default"), ("Work", "Profile 2")];
        assert_eq!(after_a_save(&saved, &open, home), both);

        // Its window shows another page by now: kept under the title it has.
        let renamed = [("Home", "Default"), ("Mail", "Profile 2")];
        assert_eq!(
            after_a_save(&saved, &renamed, home),
            [entry("Home", "home", HOME), entry("Mail", "work", WORK)]
        );

        // The connected profile has no tabs to save itself.
        assert_eq!(
            after_a_save(&saved, &open, &[("home-id", &[])]),
            [entry("Work", "work", WORK)]
        );

        // Saved without its profile: known by the title its window still has.
        let unknown = [("Home", None), ("Work", None)];
        assert_eq!(after_a_save(&unknown, &open, home), both);
    }

    #[test]
    fn a_closed_profile_does_not_come_back() {
        let saved = [("Home", HOME), ("Work", WORK)];
        let home: &[(&str, &[&str])] = &[("home-id", &["Home"])];
        let only_home = [entry("Home", "home", HOME)];
        assert_eq!(
            after_a_save(&saved, &[("Home", "Default")], home),
            only_home
        );

        // A window of the connected profile that has no tabs to save (a new
        // tab, a private window) is not one of the closed profile.
        let and_new_tab = [("Home", "Default"), ("New Tab", "Default")];
        assert_eq!(after_a_save(&saved, &and_new_tab, home), only_home);

        // A third profile that is disconnected doesn't bring it back either.
        let and_third = [("Home", "Default"), ("Club", "Profile 3")];
        assert_eq!(after_a_save(&saved, &and_third, home), only_home);

        // Connected, with one of its windows closed.
        let two = [("Home", HOME), ("Work", WORK), ("Old", WORK)];
        assert_eq!(
            after_a_save(
                &two,
                &[("Home", "Default"), ("Work", "Profile 2")],
                &[("home-id", &["Home"]), ("work-id", &["Work"])],
            ),
            [entry("Home", "home", HOME), entry("Work", "work", WORK)]
        );
    }

    /// The folder of a connected profile can't always be told. Its old tabs
    /// must not be saved next to the ones it has now.
    #[test]
    fn a_connected_profile_without_a_known_folder_is_not_taken_for_disconnected() {
        assert_eq!(
            after_a_save(
                &[("Old", HOME)],
                &[("Home", "Default")],
                &[("unknown-id", &["Home"])],
            ),
            [entry("Home", "home", None)]
        );
    }

    #[test]
    fn windows_say_which_copy_of_a_program_they_belonged_to() {
        let window = |app: &str| WindowState {
            application_id: app.into(),
            title: "Fir".into(),
            window_class: None,
            monitor_id: None,
            rect: cf_core::Rect {
                x: 0,
                y: 0,
                width: 400,
                height: 300,
            },
            display_state: DisplayState::Normal,
            process_group: None,
        };
        // `notes` runs twice, one copy with two windows; `code` runs once.
        let mut windows = ["notes", "code", "notes", "code", "notes"].map(window);
        number_copies(&mut windows, &[900, 40, 70, 40, 900]);
        let groups = windows.each_ref().map(|w| w.process_group);
        assert_eq!(groups, [Some(0), None, Some(1), None, Some(0)]);

        // Nothing is written for a program with one process, so its snapshots
        // stay byte for byte what they were.
        let json = |w: &WindowState| serde_json::to_string(w).unwrap();
        assert!(!json(&windows[1]).contains("process_group"));
        // The same desk later, with other process ids, is the same snapshot.
        let mut later = ["notes", "code", "notes", "code", "notes"].map(window);
        number_copies(&mut later, &[12, 8, 5000, 8, 12]);
        assert_eq!(later, windows);
    }

    #[test]
    fn application_ids_are_lowercase_stems() {
        assert_eq!(
            application_id(r"C:\Program Files\Microsoft VS Code\Code.exe"),
            "code"
        );
        assert_eq!(application_id(r"C:\Windows\explorer.exe"), "explorer");
    }

    #[test]
    fn browser_windows_carry_position_and_monitor_scale() {
        use cf_core::{DisplayState, MonitorInfo, Rect};
        let rect = |x| Rect {
            x,
            y: 40,
            width: 800,
            height: 600,
        };
        let monitor = |id: &str, dpi| MonitorInfo {
            id: id.into(),
            primary: false,
            rect: rect(0),
            work_area: rect(0),
            dpi,
        };
        let win = |app: &str, title: &str, x, mon: Option<&str>| WindowState {
            application_id: app.into(),
            title: title.into(),
            window_class: None,
            monitor_id: mon.map(String::from),
            rect: rect(x),
            display_state: DisplayState::Normal,
            process_group: None,
        };
        let payload = SnapshotPayload {
            monitors: vec![monitor("HI", Some(144)), monitor("LO", Some(96))],
            windows: vec![
                win("chrome", "A - Google Chrome", 100, Some("HI")),
                win("chrome", "B - Google Chrome", 2000, Some("LO")),
                win("chrome", "C - Google Chrome", 3000, Some("GONE")),
                win("chrome", "D - Google Chrome", 4000, None),
                win("code", "not a browser window", 5, Some("HI")),
            ],
            ..Default::default()
        };
        let d = desktop_windows(&payload, "chrome");
        let got: Vec<(&str, i32, i32, f64)> = d
            .iter()
            .map(|w| (w.title.as_str(), w.x, w.y, w.scale))
            .collect();
        assert_eq!(
            got,
            vec![
                ("A - Google Chrome", 100, 40, 1.5), // 144 dpi = 150%
                ("B - Google Chrome", 2000, 40, 1.0),
                ("C - Google Chrome", 3000, 40, 1.0), // monitor no longer known
                ("D - Google Chrome", 4000, 40, 1.0),
            ]
        );
    }

    #[test]
    fn excluded_processes_never_appear() {
        // Exclude every program that has a window open on this machine now. A
        // window that opens during the test may still be captured, so the check
        // is that no excluded program appears, not that the capture is empty.
        // (An empty title pattern matches nothing, so it can't be used here.)
        let excluded: Vec<String> = cf_windows::enumerate_windows()
            .unwrap_or_default()
            .iter()
            .filter_map(|w| w.executable_path.as_deref())
            .map(cf_engine::application_id)
            .collect();
        let rules = CaptureConfig {
            excluded_processes: excluded.clone(),
            ..Default::default()
        };
        let r = capture(CaptureOptions {
            only: &[],
            repos: &[],
            notes: vec![],
            include_windows: true,
            unminimize: false,
            rules: &rules,
            git_timeout: Duration::from_secs(5),
            browser: &BrowserConfig::default(),
            browser_state_dir: None,
            detect: cf_detect::Sources::default(),
        });
        for app in &r.payload.applications {
            assert!(
                !excluded.contains(&app.application_id),
                "{} was excluded but captured",
                app.application_id
            );
        }
        for w in &r.payload.windows {
            assert!(!excluded.contains(&w.application_id));
        }
    }

    /// The same desk captured twice must give the same hash, so "identical
    /// to the previous version" means what it says.
    #[test]
    fn the_same_desk_hashes_the_same() {
        let rules = CaptureConfig::default();
        let browser = BrowserConfig::default();
        let once = || {
            capture(CaptureOptions {
                only: &[],
                repos: &[],
                notes: vec!["same note".into()],
                include_windows: false,
                unminimize: false,
                rules: &rules,
                git_timeout: Duration::from_secs(5),
                browser: &browser,
                browser_state_dir: None,
                detect: cf_detect::Sources::default(),
            })
            .payload
        };
        let (a, b) = (once(), once());
        // Nothing that changes from one capture to the next (such as how long
        // it took) may be saved alongside the content.
        assert_eq!(
            a.metadata.keys().collect::<Vec<_>>(),
            ["contextflow_version"]
        );
        assert_eq!(
            cf_core::hash::content_hash(&a).unwrap(),
            cf_core::hash::content_hash(&b).unwrap()
        );
    }

    #[test]
    fn office_capture_respects_opt_in_setting_and_privacy_rules() {
        let dir = tempfile::tempdir().unwrap();
        let report = dir.path().join("Report.docx");
        let secret = dir.path().join("Salary Plan.docx");
        std::fs::write(&report, b"doc").unwrap();
        std::fs::write(&secret, b"sec").unwrap();

        let make_payload = |titles: &[&str]| SnapshotPayload {
            applications: vec![ApplicationState {
                application_id: "winword".into(),
                executable_path: r"C:\Apps\WINWORD.EXE".into(),
                launch_arguments: vec![],
                working_directory: None,
                adapter_id: None,
                adapter_state: serde_json::Value::Null,
            }],
            windows: titles
                .iter()
                .map(|t| WindowState {
                    application_id: "winword".into(),
                    title: (*t).into(),
                    window_class: Some("OpusApp".into()),
                    monitor_id: None,
                    rect: cf_core::Rect {
                        x: 0,
                        y: 0,
                        width: 800,
                        height: 600,
                    },
                    display_state: DisplayState::Normal,
                    process_group: None,
                })
                .collect(),
            ..Default::default()
        };

        // 1. Default config leaves Office detection off (`OfficeSource::Off`).
        let default_cfg = cf_config::Config::default();
        let opts_off = CaptureOptions::from_config(&default_cfg, &[], vec![]);
        assert!(matches!(
            opts_off.detect.office,
            cf_detect::OfficeSource::Off
        ));

        let mut p_off = make_payload(&["Report.docx - Word"]);
        let mut warnings = Vec::new();
        attach_open_paths(
            &mut p_off,
            &[1],
            &opts_off.detect,
            &default_cfg.capture,
            &mut warnings,
        );
        assert_eq!(p_off.applications[0].adapter_id, None);
        assert!(warnings.is_empty(), "off means no Office warnings");

        // 2. Enabled config turns on Office detection.
        let mut enabled_cfg = cf_config::Config::default();
        enabled_cfg.capture.office_documents = true;
        let opts_on = CaptureOptions::from_config(&enabled_cfg, &[], vec![]);
        assert!(matches!(
            opts_on.detect.office,
            cf_detect::OfficeSource::Registry
        ));

        // 3. With mock MRU: matches clear document, skips hidden-title private
        //    document without leaking its path, and warns on unsaved window.
        let mru = |p: &std::path::Path| {
            format!("[F00000000][T01DB4A1234567890][O00000000]*{}", p.display())
        };
        let sources = cf_detect::Sources {
            office: cf_detect::OfficeSource::Mock {
                word: vec![mru(&report), mru(&secret)],
                excel: vec![],
                powerpoint: vec![],
            },
            ..Default::default()
        };
        let rules = CaptureConfig {
            hidden_title_patterns: vec!["salary".into()],
            office_documents: true,
            ..Default::default()
        };
        let mut p = make_payload(&[
            "Report.docx - Word",
            "Salary Plan.docx - Word",
            "Document1 - Word",
        ]);
        let mut warnings = Vec::new();
        attach_open_paths(&mut p, &[1, 2, 3], &sources, &rules, &mut warnings);
        assert_eq!(
            p.applications[0].adapter_id.as_deref(),
            Some(cf_detect::WORD)
        );
        let (_, state) = cf_detect::saved(
            p.applications[0].adapter_id.as_deref(),
            &p.applications[0].adapter_state,
        )
        .unwrap();
        assert_eq!(
            state.windows[0].path.as_deref(),
            Some(report.to_string_lossy().as_ref())
        );
        assert_eq!(
            state.windows[1].path, None,
            "hidden title must not store document path"
        );
        assert_eq!(state.windows[2].path, None, "unsaved Document1");
        assert_eq!(
            warnings,
            vec!["Word: the document for 1 window(s) could not be worked out; they will reopen without one"]
        );
    }
}
