use std::cell::RefCell;
use std::collections::HashSet;
use std::time::Duration;

use cf_core::RestoreStatus;
use cf_core::{ApplicationState, DisplayState, MonitorInfo, Rect, SnapshotPayload, WindowState};
use cf_windows::DiscoveredWindow;

use super::*;

pub(crate) fn r(x: i32, y: i32, w: i32, h: i32) -> Rect {
    Rect {
        x,
        y,
        width: w,
        height: h,
    }
}

pub(crate) fn app(id: &str) -> ApplicationState {
    ApplicationState {
        application_id: id.into(),
        executable_path: format!(r"C:\Apps\{id}.exe"),
        launch_arguments: vec![],
        working_directory: None,
        adapter_id: None,
        adapter_state: serde_json::Value::Null,
    }
}

pub(crate) fn saved_window(app: &str, title: &str, rect: Rect, monitor: &str) -> WindowState {
    WindowState {
        application_id: app.into(),
        title: title.into(),
        window_class: None,
        monitor_id: Some(monitor.into()),
        rect,
        display_state: DisplayState::Normal,
        process_group: None,
    }
}

pub(crate) fn open_window(hwnd: isize, app: &str, title: &str) -> DiscoveredWindow {
    DiscoveredWindow {
        hwnd,
        process_id: hwnd as u32,
        executable_path: Some(format!(r"C:\Apps\{app}.exe")),
        title: title.into(),
        class_name: "C".into(),
        rect: r(0, 0, 100, 100),
        display_state: DisplayState::Normal,
        monitor_id: None,
    }
}

pub(crate) fn monitor(id: &str, primary: bool, rect: Rect) -> MonitorInfo {
    MonitorInfo {
        id: id.into(),
        primary,
        rect,
        work_area: rect,
        dpi: None,
    }
}

pub(crate) type EnvLaunch = (String, Vec<(String, String)>);

/// A scripted desktop. Launching an app makes its configured windows appear.
#[derive(Default)]
pub(crate) struct Fake {
    pub(crate) monitors: Vec<MonitorInfo>,
    /// Windows already open before restore.
    pub(crate) open: RefCell<Vec<DiscoveredWindow>>,
    /// Windows open on other virtual desktops before restore.
    pub(crate) other_desktop: Vec<DiscoveredWindow>,
    /// If true, `other_desktop_windows()` returns an error.
    pub(crate) other_desktop_fails: bool,
    /// Windows that appear when an app (by id) is launched.
    pub(crate) on_launch: Vec<(String, Vec<DiscoveredWindow>)>,
    /// When set, each start of any app shows the next of these instead.
    pub(crate) starts: Option<RefCell<Vec<Vec<DiscoveredWindow>>>>,
    pub(crate) missing_exes: HashSet<String>,
    /// Document paths that no longer exist on disk (for `Desktop::file_exists`).
    pub(crate) missing_files: HashSet<String>,
    /// Folders that can't be opened, and why.
    pub(crate) missing_folders: Vec<(String, FolderState)>,
    /// How many times a saved path was looked at on disk.
    pub(crate) disk_probes: std::cell::Cell<usize>,
    /// Sub-folders by parent folder, for `list_dirs`: (parent path, folder names).
    pub(crate) dirs: Vec<(String, Vec<String>)>,
    /// When set, only these exact paths exist (overrides `missing_exes`).
    pub(crate) existing_paths: Option<HashSet<String>>,
    /// Full path of every executable launched.
    pub(crate) launched_paths: RefCell<Vec<String>>,
    /// Arguments passed to every `launch` call, in order.
    pub(crate) launched_args: RefCell<Vec<Vec<String>>>,
    /// Everything done, in order: "launch:<app>", "open:<number of urls>"
    /// and "place:<window>".
    pub(crate) events: RefCell<Vec<String>>,
    pub(crate) launch_fails: HashSet<String>,
    /// Store apps the fake knows: (application id, package id).
    pub(crate) packaged: Vec<(String, String)>,
    pub(crate) packaged_launched: RefCell<Vec<String>>,
    /// Tabs open in the running browser, as the extension reports (None = no extension).
    pub(crate) live_urls: Option<Vec<String>>,
    /// Open tabs with the profile folder each is in (wins over `live_urls`).
    pub(crate) live_profile_urls: Option<Vec<(Option<String>, String)>>,
    /// The profile each pin request was for.
    pub(crate) pin_profiles: RefCell<Vec<Option<String>>>,
    /// Windows that appear, one per call, when a browser window is opened.
    pub(crate) browser_windows: RefCell<Vec<DiscoveredWindow>>,
    pub(crate) browser_opens: RefCell<Vec<Vec<String>>>,
    /// The profile each browser window was opened in, in the same order.
    pub(crate) browser_profiles: RefCell<Vec<Option<String>>>,
    /// The groups asked for with each request, in the same order.
    pub(crate) group_requests: RefCell<Vec<Vec<cf_browser::request::GroupRequest>>>,
    /// Pin requests left for the extension: (browser, addresses).
    pub(crate) pin_requests: RefCell<Vec<(String, Vec<String>)>>,
    /// Arguments of every `open_app_window` call (e.g. VS Code folders).
    pub(crate) app_window_opens: RefCell<Vec<Vec<String>>>,
    /// Environment passed to each `launch_with_env` / `open_app_window_with_env`: (app_id, env).
    pub(crate) launched_envs: RefCell<Vec<EnvLaunch>>,
    pub(crate) denied: HashSet<isize>,
    pub(crate) launched: RefCell<Vec<String>>,
    pub(crate) placed: RefCell<Vec<(isize, Rect, DisplayState)>>,
    /// Windows raised, in order, and windows given the focus.
    pub(crate) raised: RefCell<Vec<isize>>,
    pub(crate) focused: RefCell<Vec<isize>>,
    /// When set, a launched app's windows appear this long after the launch
    /// instead of at once (a slow-starting program).
    pub(crate) appear_after: Option<Duration>,
    /// Windows launched but not shown yet: (when they appear, the window).
    pub(crate) late: RefCell<Vec<(std::time::Instant, DiscoveredWindow)>>,
    /// When true, placing a window moves it in `open`, as on a real desktop.
    pub(crate) place_moves: bool,
    /// This window is moved a little by its app just after it is first placed
    /// (as browsers sometimes do), so the second placement has work to do.
    pub(crate) nudged_by_app: Option<isize>,
    pub(crate) nudge_pending: RefCell<bool>,
}

impl Desktop for Fake {
    fn windows(&self) -> Result<Vec<DiscoveredWindow>, String> {
        let now = std::time::Instant::now();
        let mut late = self.late.borrow_mut();
        let (due, waiting): (Vec<_>, Vec<_>) = late.drain(..).partition(|(at, _)| *at <= now);
        *late = waiting;
        self.open
            .borrow_mut()
            .extend(due.into_iter().map(|(_, w)| w));
        if self.nudge_pending.replace(false) {
            for w in self.open.borrow_mut().iter_mut() {
                if Some(w.hwnd) == self.nudged_by_app {
                    w.rect.x += 7;
                }
            }
        }
        Ok(self.open.borrow().clone())
    }
    fn other_desktop_windows(&self) -> Result<Vec<DiscoveredWindow>, String> {
        if self.other_desktop_fails {
            Err("virtual desktop manager unavailable".into())
        } else {
            Ok(self.other_desktop.clone())
        }
    }
    fn monitors(&self) -> Result<Vec<MonitorInfo>, String> {
        Ok(self.monitors.clone())
    }
    fn exe_exists(&self, path: &str) -> bool {
        self.disk_probes.set(self.disk_probes.get() + 1);
        // Windows file names are case-insensitive.
        if let Some(existing) = &self.existing_paths {
            return existing.iter().any(|p| p.eq_ignore_ascii_case(path));
        }
        !self.missing_exes.contains(&application_id(path))
    }
    fn file_exists(&self, path: &str) -> bool {
        !cf_detect::is_network_path(path)
            && !self
                .missing_files
                .iter()
                .any(|p| p.eq_ignore_ascii_case(path))
    }
    fn folders(&self, paths: &[String]) -> Vec<FolderState> {
        self.disk_probes.set(self.disk_probes.get() + 1);
        let state = |p: &String| self.missing_folders.iter().find(|(m, _)| m == p);
        (paths.iter())
            .map(|p| state(p).map_or(FolderState::There, |(_, s)| *s))
            .collect()
    }
    fn list_dirs(&self, dir: &str) -> Vec<String> {
        self.disk_probes.set(self.disk_probes.get() + 1);
        self.dirs
            .iter()
            .find(|(parent, _)| parent == dir)
            .map(|(_, names)| names.clone())
            .unwrap_or_default()
    }
    fn open_app_window(&self, _exe: &str, args: &[String]) -> Result<(), String> {
        self.app_window_opens.borrow_mut().push(args.to_vec());
        let mut queue = self.browser_windows.borrow_mut();
        if !queue.is_empty() {
            let w = queue.remove(0);
            match self.appear_after {
                Some(after) => self
                    .late
                    .borrow_mut()
                    .push((std::time::Instant::now() + after, w)),
                None => self.open.borrow_mut().push(w),
            }
        }
        Ok(())
    }
    fn open_browser_window(
        &self,
        _exe: &str,
        profile: Option<&str>,
        urls: &[String],
    ) -> Result<(), String> {
        self.browser_profiles
            .borrow_mut()
            .push(profile.map(String::from));
        self.browser_opens.borrow_mut().push(urls.to_vec());
        self.events
            .borrow_mut()
            .push(format!("open:{}", urls.len()));
        let mut queue = self.browser_windows.borrow_mut();
        if !queue.is_empty() {
            let w = queue.remove(0);
            match self.appear_after {
                Some(after) => self
                    .late
                    .borrow_mut()
                    .push((std::time::Instant::now() + after, w)),
                None => self.open.borrow_mut().push(w),
            }
        }
        Ok(())
    }
    fn live_browser_urls(&self, _browser: &str) -> Option<Vec<(Option<String>, String)>> {
        if let Some(by_profile) = &self.live_profile_urls {
            return Some(by_profile.clone());
        }
        self.live_urls
            .clone()
            .map(|urls| urls.into_iter().map(|u| (None, u)).collect())
    }
    fn request_pins(
        &self,
        browser: &str,
        profile: Option<&str>,
        urls: &[String],
        groups: &[cf_browser::request::GroupRequest],
    ) {
        self.pin_profiles
            .borrow_mut()
            .push(profile.map(str::to_string));
        self.group_requests.borrow_mut().push(groups.to_vec());
        self.events.borrow_mut().push(format!("pin:{}", urls.len()));
        self.pin_requests
            .borrow_mut()
            .push((browser.to_string(), urls.to_vec()));
    }
    fn packaged_app_id(&self, exe: &str) -> Option<String> {
        let id = application_id(exe);
        self.packaged
            .iter()
            .find(|(app, _)| *app == id)
            .map(|(_, aumid)| aumid.clone())
    }
    fn launch_packaged(&self, aumid: &str) -> Result<(), String> {
        let (app, _) = self
            .packaged
            .iter()
            .find(|(_, a)| a == aumid)
            .ok_or("unknown package")?;
        self.packaged_launched.borrow_mut().push(aumid.to_string());
        for (id, wins) in &self.on_launch {
            if id == app {
                self.open.borrow_mut().extend(wins.clone());
            }
        }
        Ok(())
    }
    fn open_app_window_with_env(
        &self,
        exe: &str,
        args: &[String],
        env: &[(String, String)],
    ) -> Result<(), String> {
        self.launched_envs
            .borrow_mut()
            .push((application_id(exe), env.to_vec()));
        self.open_app_window(exe, args)
    }
    fn launch_with_env(
        &self,
        exe: &str,
        args: &[String],
        cwd: Option<&str>,
        env: &[(String, String)],
    ) -> Result<u32, String> {
        self.launched_envs
            .borrow_mut()
            .push((application_id(exe), env.to_vec()));
        self.launch(exe, args, cwd)
    }
    fn launch(&self, exe: &str, args: &[String], _cwd: Option<&str>) -> Result<u32, String> {
        let id = application_id(exe);
        if self.launch_fails.contains(&id) {
            return Err("access is denied".into());
        }
        self.launched.borrow_mut().push(id.clone());
        self.launched_paths.borrow_mut().push(exe.to_string());
        self.launched_args.borrow_mut().push(args.to_vec());
        self.events.borrow_mut().push(format!("launch:{id}"));
        if let Some(starts) = &self.starts {
            let mut starts = starts.borrow_mut();
            if !starts.is_empty() {
                self.open.borrow_mut().extend(starts.remove(0));
            }
        }
        for (app, wins) in &self.on_launch {
            if *app == id {
                match self.appear_after {
                    Some(after) => {
                        let at = std::time::Instant::now() + after;
                        self.late
                            .borrow_mut()
                            .extend(wins.iter().map(|w| (at, w.clone())));
                    }
                    None => self.open.borrow_mut().extend(wins.clone()),
                }
            }
        }
        Ok(1)
    }
    fn raise(&self, hwnd: isize) {
        self.raised.borrow_mut().push(hwnd);
    }
    fn focus(&self, hwnd: isize) {
        self.focused.borrow_mut().push(hwnd);
    }
    fn place(&self, hwnd: isize, rect: Rect, state: DisplayState) -> Result<(), PlaceError> {
        if self.denied.contains(&hwnd) {
            return Err(PlaceError::AccessDenied);
        }
        let first = !self.placed.borrow().iter().any(|(h, _, _)| *h == hwnd);
        self.placed.borrow_mut().push((hwnd, rect, state));
        self.events.borrow_mut().push(format!("place:{hwnd}"));
        if self.place_moves {
            for w in self.open.borrow_mut().iter_mut().filter(|w| w.hwnd == hwnd) {
                w.rect = rect;
            }
        }
        if first && self.nudged_by_app == Some(hwnd) {
            *self.nudge_pending.borrow_mut() = true;
        }
        Ok(())
    }
}

pub(crate) fn fast() -> RestoreOptions {
    RestoreOptions {
        timeout: Duration::from_millis(300),
        settle: Duration::from_millis(20),
        ..Default::default()
    }
}

pub(crate) fn payload() -> SnapshotPayload {
    SnapshotPayload {
        applications: vec![app("code"), app("chrome"), app("notes")],
        windows: vec![
            saved_window("code", "main.rs", r(0, 0, 1000, 800), "M1"),
            saved_window("chrome", "Docs", r(1000, 0, 900, 800), "M1"),
            saved_window("notes", "Todo", r(100, 100, 400, 300), "M1"),
        ],
        ..Default::default()
    }
}

pub(crate) fn run(d: &Fake, p: &SnapshotPayload, o: &RestoreOptions) -> RestoreRun {
    restore(d, p, o, &mut |_| {})
}

pub(crate) fn step<'a>(run: &'a RestoreRun, app: &str) -> &'a StepReport {
    run.steps.iter().find(|s| s.application_id == app).unwrap()
}

#[test]
fn launches_apps_and_places_windows() {
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        on_launch: vec![
            (
                "code".into(),
                vec![open_window(1, "code", "main.rs - Code")],
            ),
            (
                "chrome".into(),
                vec![open_window(2, "chrome", "Docs - Chrome")],
            ),
            ("notes".into(), vec![open_window(3, "notes", "Todo")]),
        ],
        ..Default::default()
    };
    let result = run(&d, &payload(), &fast());
    assert_eq!(result.overall, RestoreStatus::Success, "{result:#?}");
    assert_eq!(d.launched.borrow().len(), 3);
    let placed = d.placed.borrow();
    assert!(placed.contains(&(1, r(0, 0, 1000, 800), DisplayState::Normal)));
    assert!(placed.contains(&(3, r(100, 100, 400, 300), DisplayState::Normal)));
    // The run says where its time went, phase by phase.
    let names: Vec<&str> = result.phases.iter().map(|(n, _)| *n).collect();
    assert_eq!(names, ["scan", "start", "wait", "place"]);
    let wait = result.phases[2].1;
    assert!(
        wait >= 20,
        "waiting for windows to settle is counted: {wait}"
    );
}

#[test]
fn missing_app_is_reported_and_others_still_restore() {
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        missing_exes: ["chrome".to_string()].into(),
        on_launch: vec![
            ("code".into(), vec![open_window(1, "code", "main.rs")]),
            ("notes".into(), vec![open_window(3, "notes", "Todo")]),
        ],
        ..Default::default()
    };
    let result = run(&d, &payload(), &fast());
    let chrome = step(&result, "chrome");
    assert_eq!(chrome.status, RestoreStatus::Failed);
    assert_eq!(chrome.code, Some("EXE_NOT_FOUND"));
    assert!(chrome.message.contains("Install it again"), "what to do");
    let order: Vec<&str> = (result.steps.iter())
        .map(|s| s.application_id.as_str())
        .collect();
    assert_eq!(order, ["chrome", "code", "notes"], "the failure leads");
    assert_eq!(step(&result, "code").status, RestoreStatus::Success);
    assert_eq!(step(&result, "notes").status, RestoreStatus::Success);
    assert_eq!(result.overall, RestoreStatus::PartialSuccess);
    assert_eq!(result.problems().count(), 1);
}

#[test]
fn launch_failure_and_window_timeout_are_isolated() {
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        launch_fails: ["code".to_string()].into(),
        // chrome starts but never shows a window; notes works.
        on_launch: vec![("notes".into(), vec![open_window(3, "notes", "Todo")])],
        ..Default::default()
    };
    let result = run(&d, &payload(), &fast());
    assert_eq!(step(&result, "code").code, Some("LAUNCH_FAILED"));
    assert_eq!(step(&result, "chrome").code, Some("WINDOW_TIMEOUT"));
    assert_eq!(step(&result, "notes").status, RestoreStatus::Success);
}

#[test]
fn restoring_twice_does_not_launch_duplicates() {
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        open: RefCell::new(vec![
            open_window(1, "code", "main.rs"),
            open_window(2, "chrome", "Docs"),
            open_window(3, "notes", "Todo"),
        ]),
        ..Default::default()
    };
    let result = run(&d, &payload(), &fast());
    assert!(d.launched.borrow().is_empty(), "nothing should be launched");
    assert_eq!(d.placed.borrow().len(), 3, "windows are just repositioned");
    assert_eq!(result.overall, RestoreStatus::Success);
    assert!(step(&result, "code").message.contains("already running"));
}

#[test]
fn missing_monitor_moves_window_onto_available_display() {
    // The saved window lived on a second monitor at x=2000 that is gone now.
    let p = SnapshotPayload {
        applications: vec![app("code")],
        windows: vec![saved_window(
            "code",
            "main.rs",
            r(2100, 100, 1200, 800),
            "M2",
        )],
        ..Default::default()
    };
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        on_launch: vec![("code".into(), vec![open_window(1, "code", "main.rs")])],
        ..Default::default()
    };
    let result = run(&d, &p, &fast());
    assert_eq!(result.overall, RestoreStatus::Success);
    let (_, rect, _) = d.placed.borrow()[0];
    assert!(
        rect.x >= 0 && rect.right() <= 1920,
        "window must be reachable, got {rect:?}"
    );
}

#[test]
fn fewer_windows_than_saved_is_partial() {
    let p = SnapshotPayload {
        applications: vec![app("code")],
        windows: vec![
            saved_window("code", "a.rs", r(0, 0, 500, 500), "M1"),
            saved_window("code", "b.rs", r(500, 0, 500, 500), "M1"),
        ],
        ..Default::default()
    };
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        on_launch: vec![("code".into(), vec![open_window(1, "code", "welcome")])],
        ..Default::default()
    };
    let result = run(&d, &p, &fast());
    let s = step(&result, "code");
    assert_eq!(s.status, RestoreStatus::PartialSuccess);
    assert!(s.message.contains("1 of 2"), "{}", s.message);
}

/// The run names every window it put in place, found open or opened, and no
/// other: an extra window of the same program (left open by another
/// workspace) or one that couldn't be moved is not among them.
#[test]
fn the_windows_put_in_place_are_reported() {
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        open: RefCell::new(vec![
            open_window(1, "code", "main.rs"),
            open_window(2, "chrome", "Docs"),
            open_window(9, "chrome", "Another workspace's tabs"),
        ]),
        denied: [1].into(),
        on_launch: vec![("notes".into(), vec![open_window(3, "notes", "Todo")])],
        ..Default::default()
    };
    let result = run(&d, &payload(), &fast());
    let mut placed = result.placed_windows.clone();
    placed.sort();
    assert_eq!(placed, vec![2, 3]);
}

#[test]
fn elevated_windows_require_user_intervention() {
    let p = SnapshotPayload {
        applications: vec![app("code")],
        windows: vec![saved_window("code", "x", r(0, 0, 500, 500), "M1")],
        ..Default::default()
    };
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        denied: [1].into(),
        on_launch: vec![("code".into(), vec![open_window(1, "code", "x")])],
        ..Default::default()
    };
    let result = run(&d, &p, &fast());
    assert_eq!(
        step(&result, "code").status,
        RestoreStatus::RequiresUserIntervention
    );
}

#[test]
fn only_filter_and_dry_run() {
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        missing_exes: ["chrome".to_string()].into(),
        ..Default::default()
    };
    let opts = RestoreOptions {
        dry_run: true,
        only: vec!["Code".into(), "chrome".into()],
        ..fast()
    };
    let result = run(&d, &payload(), &opts);
    assert_eq!(result.steps.len(), 2, "notes is filtered out");
    assert_eq!(step(&result, "code").code, Some("DRY_RUN"));
    assert_eq!(step(&result, "chrome").code, Some("EXE_NOT_FOUND"));
    assert!(d.launched.borrow().is_empty() && d.placed.borrow().is_empty());
}

/// An unapproved import is previewed from the snapshot alone: none of its
/// saved paths (which may be on a network share) is looked at.
#[test]
fn an_unapproved_preview_never_looks_at_saved_paths() {
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        ..Default::default()
    };
    let opts = RestoreOptions {
        dry_run: true,
        describe_only: true,
        ..fast()
    };
    let result = run(&d, &payload(), &opts);
    assert!(result.steps.iter().all(|s| s.code == Some("DRY_RUN")));
    assert_eq!(d.disk_probes.get(), 0);
    assert!(d.launched.borrow().is_empty() && d.placed.borrow().is_empty());
}

#[test]
fn store_apps_without_a_package_id_are_skipped() {
    let mut store = app("applicationframehost");
    store.executable_path = r"C:\Windows\System32\ApplicationFrameHost.exe".into();
    let mut packaged = app("windowsterminal");
    packaged.executable_path = r"C:\Program Files\WindowsApps\Terminal\wt.exe".into();
    let p = SnapshotPayload {
        applications: vec![store, packaged],
        ..Default::default()
    };
    let d = Fake::default();
    let result = run(&d, &p, &fast());
    assert!(result
        .steps
        .iter()
        .all(|s| s.status == RestoreStatus::Skipped && s.code == Some("UNSUPPORTED_APP")));
    assert!(d.launched.borrow().is_empty());
    assert_eq!(result.overall, RestoreStatus::Success);
}

fn store_app(id: &str) -> ApplicationState {
    let mut a = app(id);
    a.executable_path = format!(r"C:\Program Files\WindowsApps\{id}_1.0_x64__pub\{id}.exe");
    a
}

#[test]
fn store_apps_start_by_package_id_and_get_placed() {
    let p = SnapshotPayload {
        applications: vec![store_app("teams")],
        windows: vec![saved_window("teams", "Chat", r(200, 100, 900, 700), "M1")],
        ..Default::default()
    };
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        packaged: vec![("teams".into(), "Teams_pub!Teams".into())],
        on_launch: vec![("teams".into(), vec![open_window(7, "teams", "Chat")])],
        ..Default::default()
    };
    let result = run(&d, &p, &fast());
    assert_eq!(result.overall, RestoreStatus::Success, "{result:#?}");
    assert_eq!(*d.packaged_launched.borrow(), vec!["Teams_pub!Teams"]);
    assert!(d.launched.borrow().is_empty(), "never launched by exe path");
    assert_eq!(d.placed.borrow()[0].1, r(200, 100, 900, 700));
}

#[test]
fn saved_package_id_wins_and_survives_app_updates() {
    // The install folder changed after an update, but the saved id still works
    // and nothing is reported as "not found".
    let mut a = store_app("teams");
    a.adapter_state = serde_json::json!({ "aumid": "Teams_pub!Teams" });
    let p = SnapshotPayload {
        applications: vec![a],
        ..Default::default()
    };
    let d = Fake {
        packaged: vec![("other".into(), "Teams_pub!Teams".into())],
        on_launch: vec![("other".into(), vec![open_window(1, "teams", "x")])],
        missing_exes: ["teams".to_string()].into(),
        ..Default::default()
    };
    let result = run(&d, &p, &fast());
    assert_eq!(*d.packaged_launched.borrow(), vec!["Teams_pub!Teams"]);
    assert_ne!(result.steps[0].code, Some("EXE_NOT_FOUND"));
}

#[test]
fn running_store_app_is_repositioned_not_skipped() {
    let p = SnapshotPayload {
        applications: vec![store_app("claude")],
        windows: vec![saved_window("claude", "Claude", r(10, 10, 800, 600), "M1")],
        ..Default::default()
    };
    // No package id is known, but the app is already open so it does not matter.
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        open: RefCell::new(vec![open_window(5, "claude", "Claude")]),
        ..Default::default()
    };
    let result = run(&d, &p, &fast());
    assert_eq!(result.steps[0].status, RestoreStatus::Success);
    assert_eq!(d.placed.borrow().len(), 1);
}

#[test]
fn relative_or_non_exe_paths_are_never_launched() {
    let mut relative = app("evil");
    relative.executable_path = "evil.exe".into();
    let mut script = app("script");
    script.executable_path = r"C:\Apps\script.bat".into();
    let p = SnapshotPayload {
        applications: vec![relative, script],
        ..Default::default()
    };
    let d = Fake::default();
    let result = run(&d, &p, &fast());
    assert_eq!(result.steps.len(), 2);
    assert!(
        result
            .steps
            .iter()
            .all(|s| s.status == RestoreStatus::Failed && s.code == Some("UNSAFE_PATH")),
        "{result:#?}"
    );
    assert!(d.launched.borrow().is_empty(), "nothing may be started");
}

#[test]
fn updated_app_is_found_in_its_new_version_folder() {
    let base = r"C:\Users\u\AppData\Local\Discord";
    let mut discord = app("discord");
    discord.executable_path = format!(r"{base}\app-1.0.9\Discord.exe");
    let p = SnapshotPayload {
        applications: vec![discord],
        windows: vec![saved_window("discord", "Friends", r(0, 0, 800, 600), "M1")],
        ..Default::default()
    };
    let new_exe = format!(r"{base}\app-1.0.10\Discord.exe");
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        // The 1.0.9 folder is gone; only 1.0.10 has the program.
        dirs: vec![(
            base.to_string(),
            vec!["app-1.0.9".into(), "app-1.0.10".into(), "packages".into()],
        )],
        existing_paths: Some([new_exe.clone()].into()),
        on_launch: vec![("discord".into(), vec![open_window(1, "discord", "Friends")])],
        ..Default::default()
    };
    let result = run(&d, &p, &fast());
    assert_eq!(result.overall, RestoreStatus::Success, "{result:#?}");
    assert_eq!(result.steps[0].status, RestoreStatus::Success);
    let launched = d.launched_paths.borrow();
    assert_eq!(launched.len(), 1);
    assert!(launched[0].contains("app-1.0.10"), "launched {launched:?}");
    assert_eq!(launched[0], new_exe);
}

#[test]
fn saved_path_wins_when_it_still_exists() {
    let base = r"C:\Users\u\AppData\Local\Discord";
    let saved = format!(r"{base}\app-1.0.9\Discord.exe");
    let mut discord = app("discord");
    discord.executable_path = saved.clone();
    let p = SnapshotPayload {
        applications: vec![discord],
        ..Default::default()
    };
    let d = Fake {
        dirs: vec![(
            base.to_string(),
            vec!["app-1.0.9".into(), "app-1.0.10".into()],
        )],
        // Both exist: the saved one is used, not the newer one.
        existing_paths: Some([saved.clone(), format!(r"{base}\app-1.0.10\Discord.exe")].into()),
        on_launch: vec![("discord".into(), vec![open_window(1, "discord", "x")])],
        ..Default::default()
    };
    run(&d, &p, &fast());
    assert_eq!(*d.launched_paths.borrow(), vec![saved]);
}

#[test]
fn missing_app_with_no_newer_folder_is_still_reported() {
    let base = r"C:\Users\u\AppData\Local\Discord";
    let mut discord = app("discord");
    discord.executable_path = format!(r"{base}\app-1.0.9\Discord.exe");
    let p = SnapshotPayload {
        applications: vec![discord],
        ..Default::default()
    };
    let d = Fake {
        dirs: vec![(
            base.to_string(),
            vec!["app-1.0.9".into(), "packages".into()],
        )],
        existing_paths: Some(HashSet::new()),
        ..Default::default()
    };
    let result = run(&d, &p, &fast());
    assert_eq!(result.steps[0].code, Some("EXE_NOT_FOUND"));
    assert!(d.launched.borrow().is_empty());
}

#[test]
fn ordinary_apps_start_before_browser_tabs() {
    // The browser is listed first, but its slow window-opening must wait.
    let mut p = chrome_payload();
    p.applications.push(app("code"));
    p.windows
        .push(saved_window("code", "main.rs", r(0, 0, 500, 500), "M1"));
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        browser_windows: RefCell::new(vec![
            open_window(11, "chrome", "x"),
            open_window(12, "chrome", "y"),
        ]),
        on_launch: vec![("code".into(), vec![open_window(1, "code", "main.rs")])],
        ..Default::default()
    };
    let result = run(&d, &p, &fast());
    let events = d.events.borrow();
    let launch_code = events
        .iter()
        .position(|e| e == "launch:code")
        .expect("code was launched");
    let first_open = events
        .iter()
        .position(|e| e.starts_with("open:"))
        .expect("browser windows were opened");
    assert!(launch_code < first_open, "order was {events:?}");
    assert_eq!(result.overall, RestoreStatus::Success, "{result:#?}");
    // Reports still follow the snapshot's order.
    assert_eq!(result.steps[0].application_id, "chrome");
}

#[test]
fn overall_timeout_bounds_the_whole_restore() {
    // Three apps start but never show a window; each would wait 10 s on its own.
    let p = SnapshotPayload {
        applications: vec![app("a"), app("b"), app("c")],
        ..Default::default()
    };
    let d = Fake::default();
    let opts = RestoreOptions {
        timeout: Duration::from_secs(10),
        overall_timeout: Duration::from_millis(200),
        ..fast()
    };
    let started = std::time::Instant::now();
    let result = run(&d, &p, &opts);
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "took {:?}",
        started.elapsed()
    );
    assert_eq!(result.steps.len(), 3);
    assert!(
        result
            .steps
            .iter()
            .all(|s| s.status == RestoreStatus::Failed),
        "{result:#?}"
    );
    assert_eq!(result.overall, RestoreStatus::Failed);
}

#[test]
fn cancel_before_start_launches_nothing() {
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let opts = RestoreOptions {
        cancel: Some(cancel),
        ..fast()
    };
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        ..Default::default()
    };
    let result = run(&d, &payload(), &opts);
    assert_eq!(result.steps.len(), 3);
    assert!(
        result
            .steps
            .iter()
            .all(|s| s.status == RestoreStatus::Skipped && s.code == Some("CANCELLED")),
        "{result:#?}"
    );
    assert!(d.launched.borrow().is_empty() && d.events.borrow().is_empty());
    // A cancelled restore that restored nothing must not report Success.
    assert_eq!(result.overall, RestoreStatus::Failed);
}

#[test]
fn maximized_state_is_applied() {
    let mut w = saved_window("code", "x", r(100, 100, 800, 600), "M1");
    w.display_state = DisplayState::Maximized;
    let p = SnapshotPayload {
        applications: vec![app("code")],
        windows: vec![w],
        ..Default::default()
    };
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        on_launch: vec![("code".into(), vec![open_window(1, "code", "x")])],
        ..Default::default()
    };
    run(&d, &p, &fast());
    assert_eq!(d.placed.borrow()[0].2, DisplayState::Maximized);
}

include!("tests_browser.rs");

include!("tests_vscode.rs");

include!("tests_vstudio.rs");

/// The "R" report: Steam was saved by its window's helper process.
/// Restore must start Steam.exe, then still find and place the helper's window.
#[test]
fn helper_process_is_started_through_its_app() {
    let helper = r"C:\Program Files (x86)\Steam\bin\cef\cef.win64\steamwebhelper.exe";
    let steam = r"C:\Program Files (x86)\Steam\Steam.exe";
    let mut a = app("steamwebhelper");
    a.executable_path = helper.into();
    let payload = SnapshotPayload {
        applications: vec![a],
        windows: vec![saved_window(
            "steamwebhelper",
            "Steam",
            r(69, 519, 1515, 900),
            "M1",
        )],
        ..Default::default()
    };
    let mut window = open_window(7, "steamwebhelper", "Steam");
    window.executable_path = Some(helper.into());
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 2560, 1440))],
        existing_paths: Some([helper.to_string(), steam.to_string()].into()),
        on_launch: vec![("steam".into(), vec![window])],
        ..Default::default()
    };
    let result = run(&d, &payload, &fast());
    let launched = d.launched_paths.borrow();
    assert_eq!(launched.len(), 1);
    assert!(launched[0].eq_ignore_ascii_case(steam), "{launched:?}");
    assert_eq!(result.overall, RestoreStatus::Success, "{result:#?}");
    assert_eq!(d.placed.borrow()[0].0, 7);
}

#[test]
fn windows_saved_on_a_larger_display_keep_their_share_of_a_smaller_one() {
    let mut p = payload();
    p.monitors = vec![monitor("M1", true, r(0, 0, 3840, 2200))];
    p.windows = vec![
        saved_window("code", "main.rs", r(0, 0, 1920, 2160), "M1"),
        saved_window("chrome", "Docs", r(1920, 0, 1920, 2160), "M1"),
    ];
    p.applications.truncate(2);
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        open: RefCell::new(vec![
            open_window(1, "code", "main.rs - Code"),
            open_window(2, "chrome", "Docs - Chrome"),
        ]),
        ..Default::default()
    };
    run(&d, &p, &fast());
    let placed = d.placed.borrow();
    let at = |hwnd| placed.iter().find(|p| p.0 == hwnd).unwrap().1;
    assert_eq!((at(1).x, at(1).width), (0, 960), "{placed:?}");
    assert_eq!((at(2).x, at(2).width), (960, 960), "{placed:?}");
}

#[test]
fn unplugged_display_keeps_both_windows_on_the_laptop_across_repeated_restores() {
    let payload = SnapshotPayload {
        applications: vec![app("notes")],
        monitors: vec![
            monitor("laptop", true, r(0, 0, 1280, 720)),
            monitor("external", false, r(-2560, 0, 2560, 1440)),
        ],
        windows: vec![
            saved_window("notes", "Left", r(-2560, 0, 1280, 1440), "external"),
            saved_window("notes", "Right", r(-1280, 0, 1280, 1440), "external"),
        ],
        ..Default::default()
    };
    let d = Fake {
        monitors: vec![monitor("laptop", true, r(0, 0, 1280, 720))],
        open: RefCell::new(vec![
            open_window(2, "notes", "Right"),
            open_window(1, "notes", "Left"),
        ]),
        ..Default::default()
    };
    for _ in 0..3 {
        d.placed.borrow_mut().clear();
        run(&d, &payload, &fast());
        let placed = d.placed.borrow();
        for (hwnd, x) in [(1, 0), (2, 640)] {
            assert!(
                placed.contains(&(hwnd, r(x, 0, 640, 720), DisplayState::Normal)),
                "{placed:?}"
            );
        }
        d.open.borrow_mut().reverse();
    }
}

#[test]
fn two_windows_with_the_same_title_keep_their_own_places() {
    // Two "Notes" windows saved left and right. They are open already, but the
    // right-hand one is listed first (it is in front), as happens whenever the
    // user clicked the other window last. Each must end up in its own place.
    let payload = SnapshotPayload {
        applications: vec![app("notes")],
        windows: vec![
            saved_window("notes", "Notes", r(0, 0, 900, 800), "M1"),
            saved_window("notes", "Notes", r(1000, 0, 800, 700), "M1"),
        ],
        ..Default::default()
    };
    let mut left = open_window(1, "notes", "Notes");
    left.rect = r(5, 3, 900, 800);
    let mut right = open_window(2, "notes", "Notes");
    right.rect = r(1010, 0, 800, 700);
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        open: RefCell::new(vec![right, left]),
        ..Default::default()
    };
    run(&d, &payload, &fast());
    let placed = d.placed.borrow();
    assert!(
        placed.contains(&(1, r(0, 0, 900, 800), DisplayState::Normal)),
        "{placed:?}"
    );
    assert!(
        placed.contains(&(2, r(1000, 0, 800, 700), DisplayState::Normal)),
        "{placed:?}"
    );
}

/// Collects the progress lines a restore logs.
fn run_logged(d: &Fake, p: &SnapshotPayload, o: &RestoreOptions) -> (RestoreRun, Vec<String>) {
    let mut lines = Vec::new();
    let run = restore(d, p, o, &mut |m| lines.push(m.to_string()));
    (run, lines)
}

#[test]
fn running_apps_are_in_place_before_anything_starts() {
    // "notes" is already open; "code" and "chrome" have to be started.
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        open: RefCell::new(vec![open_window(3, "notes", "Todo")]),
        on_launch: vec![
            ("code".into(), vec![open_window(1, "code", "main.rs")]),
            ("chrome".into(), vec![open_window(2, "chrome", "Docs")]),
        ],
        ..Default::default()
    };
    let result = run(&d, &payload(), &fast());
    assert_eq!(result.overall, RestoreStatus::Success, "{result:#?}");
    let events = d.events.borrow();
    assert_eq!(events[0], "place:3", "order was {events:?}");
    assert!(result.first_window_ms.is_some());
}

#[test]
fn apps_come_back_in_the_order_their_windows_were_stacked() {
    // Saved top to bottom: notes, then chrome, then code.
    let mut p = payload();
    p.windows.reverse();
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        ..Default::default()
    };
    run(&d, &p, &fast());
    assert_eq!(*d.launched.borrow(), ["notes", "chrome", "code"]);
}

#[test]
fn a_started_app_is_placed_while_a_browser_is_still_opening() {
    // Chrome's window never appears, so opening it waits the full timeout;
    // "code" must be in place long before that wait ends.
    let mut p = chrome_payload();
    p.applications.push(app("code"));
    p.windows
        .push(saved_window("code", "main.rs", r(0, 0, 500, 500), "M1"));
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        on_launch: vec![("code".into(), vec![open_window(1, "code", "main.rs")])],
        ..Default::default()
    };
    let (result, lines) = run_logged(&d, &p, &fast());
    let code = lines.iter().position(|l| l.starts_with("code is back"));
    let chrome = lines
        .iter()
        .position(|l| l.starts_with("chrome didn't come back"));
    assert!(
        matches!((code, chrome), (Some(c), Some(b)) if c < b),
        "lines were {lines:?}"
    );
    assert_eq!(step(&result, "code").status, RestoreStatus::Success);
}

#[test]
fn progress_counts_what_is_back() {
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        missing_exes: ["chrome".to_string()].into(),
        on_launch: vec![
            ("code".into(), vec![open_window(1, "code", "main.rs")]),
            ("notes".into(), vec![open_window(3, "notes", "Todo")]),
        ],
        ..Default::default()
    };
    let (_, lines) = run_logged(&d, &payload(), &fast());
    let progress: Vec<&String> = lines.iter().filter(|l| l.contains(" of 3)")).collect();
    assert_eq!(progress.len(), 3, "lines were {lines:?}");
    assert!(progress[0].starts_with("chrome didn't come back (1 of 3)"));
    assert!(progress.iter().any(|l| l.ends_with("(3 of 3)")));

    // A dry run says what it would do, not what came back.
    let (run, lines) = run_logged(
        &d,
        &payload(),
        &RestoreOptions {
            dry_run: true,
            ..fast()
        },
    );
    assert!(lines.iter().all(|l| !l.contains(" of 3)")), "{lines:?}");
    assert_eq!(run.first_window_ms, None, "nothing was placed");
}

/// A new browser window is placed the moment it appears, the next one is
/// opened without a pause, and each is placed once more afterwards.
#[test]
fn new_browser_windows_are_placed_at_once_and_again_later() {
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        browser_windows: RefCell::new(vec![
            open_window(11, "chrome", "Drive"),
            open_window(12, "chrome", "Docs"),
        ]),
        ..Default::default()
    };
    // A long settle shows there is no pause: with the old pause the second
    // window would only open after it.
    let opts = RestoreOptions {
        settle: Duration::from_millis(400),
        ..fast()
    };
    let started = std::time::Instant::now();
    let result = run(&d, &chrome_payload(), &opts);
    assert_eq!(result.overall, RestoreStatus::Success, "{result:#?}");
    let events = d.events.borrow();
    assert_eq!(
        *events,
        ["open:2", "place:11", "open:1", "place:12", "place:11", "place:12"],
        "placed at once, the next opened straight away, then each placed again"
    );
    // One recheck wait (400 ms), not one pause per window (2 x 400 ms).
    assert!(
        started.elapsed() < Duration::from_millis(750),
        "took {:?}",
        started.elapsed()
    );
}

/// A started app's window goes into place as soon as it shows, and again
/// once its windows have settled.
#[test]
fn a_started_app_is_placed_when_it_shows_and_again_when_settled() {
    let p = SnapshotPayload {
        applications: vec![app("notes")],
        windows: vec![saved_window("notes", "Todo", r(100, 100, 400, 300), "M1")],
        ..Default::default()
    };
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        on_launch: vec![("notes".into(), vec![open_window(3, "notes", "Todo")])],
        ..Default::default()
    };
    let (result, _) = run_logged(&d, &p, &fast());
    assert_eq!(result.overall, RestoreStatus::Success, "{result:#?}");
    let placed = d.placed.borrow();
    assert_eq!(placed.len(), 2, "{placed:?}");
    assert!(placed
        .iter()
        .all(|(h, rect, _)| *h == 3 && *rect == r(100, 100, 400, 300)));
}

/// A window that shows late is noticed soon after it appears: the wait
/// between looks stays short, so no more than a moment is lost after the app
/// is ready (it used to grow to half a second).
#[test]
fn a_slow_window_is_noticed_soon_after_it_appears() {
    let p = SnapshotPayload {
        applications: vec![app("notes")],
        windows: vec![saved_window("notes", "Todo", r(100, 100, 400, 300), "M1")],
        ..Default::default()
    };
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        on_launch: vec![("notes".into(), vec![open_window(3, "notes", "Todo")])],
        appear_after: Some(Duration::from_millis(700)),
        ..Default::default()
    };
    let opts = RestoreOptions {
        timeout: Duration::from_secs(5),
        ..fast()
    };
    let started = std::time::Instant::now();
    let result = run(&d, &p, &opts);
    let took = started.elapsed();
    assert_eq!(result.overall, RestoreStatus::Success, "{result:#?}");
    // 700 ms to appear + 20 ms settle, plus at most two short polls (and
    // headroom for a busy test machine). With 500 ms polls this took ~1.3 s.
    assert!(took < Duration::from_millis(950), "took {took:?}");
}

/// A started app's run records how long its windows kept changing after the
/// first one showed, so the settle wait can be tuned from real switches.
#[test]
fn how_long_a_started_app_took_to_settle_is_recorded() {
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        on_launch: vec![
            ("code".into(), vec![open_window(1, "code", "main.rs")]),
            ("chrome".into(), vec![open_window(2, "chrome", "Docs")]),
            ("notes".into(), vec![open_window(3, "notes", "Todo")]),
        ],
        ..Default::default()
    };
    let result = run(&d, &payload(), &fast());
    let mut settled: Vec<(&str, &str)> = result
        .observations
        .iter()
        .filter(|o| o.kind == "settle")
        .map(|o| (o.application_id.as_str(), o.status))
        .collect();
    settled.sort();
    assert_eq!(
        settled,
        [
            ("chrome", "settled"),
            ("code", "settled"),
            ("notes", "settled")
        ]
    );
    // Their one window never changed after it showed.
    assert!(result
        .observations
        .iter()
        .filter(|o| o.kind == "settle")
        .all(|o| o.ms == 0));
}

/// An app with a learned settle hint finishes after its hint instead of
/// waiting out the conservative 1.5 s default.
#[test]
fn per_app_settle_hint_shortens_wait_for_steady_apps() {
    let p = SnapshotPayload {
        applications: vec![app("notepad")],
        windows: vec![saved_window("notepad", "Notes", r(10, 10, 600, 400), "M1")],
        ..Default::default()
    };
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        on_launch: vec![("notepad".into(), vec![open_window(1, "notepad", "Notes")])],
        place_moves: true,
        ..Default::default()
    };
    let mut app_settle = std::collections::HashMap::new();
    app_settle.insert("notepad".into(), Duration::from_millis(80));
    let opts = RestoreOptions {
        settle: Duration::from_millis(1500),
        app_settle,
        ..fast()
    };
    let began = std::time::Instant::now();
    let result = run(&d, &p, &opts);
    assert_eq!(result.overall, RestoreStatus::Success, "{result:#?}");
    // Generous bound for slow CI runners: still far below the 1500 ms default.
    assert!(
        began.elapsed() < Duration::from_millis(1000),
        "took {:?}, expected adaptive settle (~80 ms) instead of 1500 ms",
        began.elapsed()
    );
    // Settled within a learned, shorter wait: flagged so it isn't learned from.
    let settles: Vec<_> = result
        .observations
        .iter()
        .filter(|o| o.kind == "settle")
        .map(|o| (o.application_id.as_str(), o.status))
        .collect();
    assert_eq!(settles, [("notepad", "settled_early")]);
}

/// The learned wait is only for when every saved window is there. A second
/// window that takes longer than usual is waited for as if nothing had been
/// learned, and put in place.
#[test]
fn a_learned_wait_does_not_leave_a_slower_second_window_behind() {
    let p = SnapshotPayload {
        applications: vec![app("notepad")],
        windows: vec![
            saved_window("notepad", "Plan", r(10, 10, 600, 400), "M1"),
            saved_window("notepad", "Ideas", r(700, 10, 500, 300), "M1"),
        ],
        ..Default::default()
    };
    let later = std::time::Instant::now() + Duration::from_millis(300);
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        on_launch: vec![("notepad".into(), vec![open_window(1, "notepad", "Plan")])],
        late: RefCell::new(vec![(later, open_window(2, "notepad", "Ideas"))]),
        place_moves: true,
        ..Default::default()
    };
    let opts = RestoreOptions {
        timeout: Duration::from_secs(10),
        settle: Duration::from_millis(1500),
        app_settle: [("notepad".to_string(), Duration::from_millis(40))].into(),
        ..Default::default()
    };
    let result = run(&d, &p, &opts);
    assert_eq!(result.overall, RestoreStatus::Success, "{result:#?}");
    let ideas = (2, r(700, 10, 500, 300), DisplayState::Normal);
    assert!(d.placed.borrow().contains(&ideas));
}

// ------------------------------------------------- stacking order and focus

/// The saved stack, top first: notes, chrome, code. Whatever order the apps
/// were placed in, they end up raised from the bottom to the top, and the top
/// window has the focus.
#[test]
fn the_saved_stacking_order_is_rebuilt_and_the_top_window_gets_the_focus() {
    let mut p = payload(); // windows: code, chrome, notes (top first)
    p.windows.reverse(); // now notes, chrome, code
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        on_launch: vec![
            ("code".into(), vec![open_window(1, "code", "main.rs")]),
            ("chrome".into(), vec![open_window(2, "chrome", "Docs")]),
            ("notes".into(), vec![open_window(3, "notes", "Todo")]),
        ],
        ..Default::default()
    };
    let result = run(&d, &p, &fast());
    assert_eq!(result.overall, RestoreStatus::Success, "{result:#?}");
    assert_eq!(
        *d.raised.borrow(),
        [1, 2, 3],
        "bottom (code) first, top (notes) last"
    );
    assert_eq!(*d.focused.borrow(), [3]);
}

#[test]
fn minimized_windows_are_not_raised_and_never_take_the_focus() {
    let mut p = payload();
    p.windows[0].display_state = DisplayState::Minimized; // code, the top window
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        on_launch: vec![
            ("code".into(), vec![open_window(1, "code", "main.rs")]),
            ("chrome".into(), vec![open_window(2, "chrome", "Docs")]),
            ("notes".into(), vec![open_window(3, "notes", "Todo")]),
        ],
        ..Default::default()
    };
    run(&d, &p, &fast());
    assert!(!d.raised.borrow().contains(&1), "{:?}", d.raised.borrow());
    assert_eq!(
        *d.focused.borrow(),
        [2],
        "the topmost window that is showing"
    );
}

#[test]
fn a_dry_run_or_a_cancelled_restore_changes_no_stacking() {
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        open: RefCell::new(vec![open_window(3, "notes", "Todo")]),
        ..Default::default()
    };
    run(
        &d,
        &payload(),
        &RestoreOptions {
            dry_run: true,
            ..fast()
        },
    );
    assert!(d.raised.borrow().is_empty() && d.focused.borrow().is_empty());

    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    run(
        &d,
        &payload(),
        &RestoreOptions {
            cancel: Some(cancel),
            ..fast()
        },
    );
    assert!(d.raised.borrow().is_empty() && d.focused.borrow().is_empty());
}

/// Windows that were reopened for tabs or folders are in the stack too, at the
/// place of the saved window they took.
#[test]
fn reopened_browser_windows_take_their_place_in_the_stack() {
    // chrome_payload windows: Drive (top), Docs. Reopened as 11 and 12.
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        browser_windows: RefCell::new(vec![
            open_window(11, "chrome", "Drive"),
            open_window(12, "chrome", "Docs"),
        ]),
        ..Default::default()
    };
    run(&d, &chrome_payload(), &fast());
    assert_eq!(*d.raised.borrow(), [12, 11]);
    assert_eq!(*d.focused.borrow(), [11]);
}

#[test]
fn app_on_another_virtual_desktop_is_left_there_and_not_launched() {
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        other_desktop: vec![open_window(77, "chrome", "Docs")],
        ..Default::default()
    };
    let report = run(&d, &chrome_payload(), &fast());
    assert_eq!(report.overall, RestoreStatus::Success);
    assert_eq!(report.steps.len(), 1);
    assert_eq!(report.steps[0].status, RestoreStatus::Skipped);
    assert_eq!(report.steps[0].code, Some("OTHER_DESKTOP"));
    assert!(report.steps[0].message.contains("another virtual desktop"));
    assert!(report.steps[0].message.contains("saved tabs weren't added"));
    assert!(d.launched.borrow().is_empty());
    assert!(d.browser_opens.borrow().is_empty());
    assert!(d.placed.borrow().is_empty());
}

#[test]
fn dry_run_reports_app_on_another_virtual_desktop() {
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        other_desktop: vec![open_window(77, "notes", "Todo")],
        ..Default::default()
    };
    let report = run(
        &d,
        &payload(),
        &RestoreOptions {
            dry_run: true,
            only: vec!["notes".into()],
            ..fast()
        },
    );
    let notes = step(&report, "notes");
    assert_eq!(notes.status, RestoreStatus::Skipped);
    assert_eq!(notes.code, Some("OTHER_DESKTOP"));
    assert!(notes.message.contains("would be left there"));
}

#[test]
fn current_desktop_window_takes_priority_over_other_desktop() {
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        open: RefCell::new(vec![open_window(10, "notes", "Todo")]),
        other_desktop: vec![open_window(77, "notes", "Other desktop note")],
        ..Default::default()
    };
    let report = run(
        &d,
        &payload(),
        &RestoreOptions {
            only: vec!["notes".into()],
            ..fast()
        },
    );
    let notes = step(&report, "notes");
    assert_eq!(notes.status, RestoreStatus::Success);
    assert_eq!(notes.code, None);
    assert_eq!(d.placed.borrow().len(), 1);
    assert_eq!(d.placed.borrow()[0].0, 10);
}

#[test]
fn other_desktop_scan_error_does_not_block_restore() {
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        other_desktop_fails: true,
        on_launch: vec![("notes".into(), vec![open_window(10, "notes", "Todo")])],
        ..Default::default()
    };
    let report = run(
        &d,
        &payload(),
        &RestoreOptions {
            only: vec!["notes".into()],
            ..fast()
        },
    );
    let notes = step(&report, "notes");
    assert_eq!(report.overall, RestoreStatus::Success);
    assert_eq!(notes.status, RestoreStatus::Success);
    assert_eq!(*d.launched.borrow(), ["notes"]);
    assert_eq!(notes.code, Some("DESKTOP_SCAN_FAILED"));
    assert!(notes
        .message
        .contains("other virtual desktops could not be checked"));
}

#[test]
fn desktop_scan_warning_is_only_for_apps_that_started() {
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        other_desktop_fails: true,
        launch_fails: ["code".to_string()].into(),
        // chrome starts but never shows a window.
        ..Default::default()
    };
    let report = run(&d, &payload(), &fast());
    let code = step(&report, "code");
    assert_eq!(code.code, Some("LAUNCH_FAILED"));
    assert!(!code.message.contains("another copy"), "{}", code.message);
    let chrome = step(&report, "chrome");
    assert_eq!(chrome.code, Some("WINDOW_TIMEOUT"));
    assert!(
        chrome.message.contains("another copy"),
        "{}",
        chrome.message
    );
}

#[test]
fn desktop_scan_warning_preserves_dry_run_and_skips_layout_only() {
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        other_desktop_fails: true,
        ..Default::default()
    };
    for layout_only in [false, true] {
        let report = run(
            &d,
            &payload(),
            &RestoreOptions {
                only: vec!["notes".into()],
                dry_run: true,
                layout_only,
                ..fast()
            },
        );
        let notes = step(&report, "notes");
        if !layout_only {
            assert_eq!(notes.code, Some("DRY_RUN"));
        }
        assert_eq!(
            notes
                .message
                .contains("other virtual desktops could not be checked"),
            !layout_only
        );
        assert!(d.launched.borrow().is_empty());
    }
}

#[test]
fn explorer_on_another_virtual_desktop_does_not_suppress_this_desktops_folders() {
    let mut ex = app("explorer");
    ex.executable_path = r"C:\Windows\explorer.exe".into();
    let p = SnapshotPayload {
        applications: vec![ex],
        windows: vec![saved_window(
            "explorer",
            "docs - File Explorer",
            r(0, 0, 800, 600),
            "M1",
        )],
        ..Default::default()
    };
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        other_desktop: vec![open_window(77, "explorer", "Downloads - File Explorer")],
        on_launch: vec![(
            "explorer".into(),
            vec![open_window(10, "explorer", "docs - File Explorer")],
        )],
        ..Default::default()
    };
    let report = run(&d, &p, &fast());
    let ex_step = step(&report, "explorer");
    assert_eq!(ex_step.status, RestoreStatus::Success);
    assert_eq!(ex_step.code, None);
    assert_eq!(*d.launched.borrow(), ["explorer"]);
}

#[test]
fn workspace_env_is_passed_only_to_freshly_started_editors_and_terminals() {
    let env = WorkspaceEnv::default()
        .upsert("API_KEY", "secret-val".into())
        .unwrap();
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        on_launch: vec![
            ("code".into(), vec![open_window(1, "code", "main.rs")]),
            ("chrome".into(), vec![open_window(2, "chrome", "Docs")]),
            ("notes".into(), vec![open_window(3, "notes", "Todo")]),
        ],
        ..Default::default()
    };
    let report = run(&d, &payload(), &RestoreOptions { env, ..fast() });
    assert_eq!(report.overall, RestoreStatus::Success);
    // Only `code` receives workspace env; `chrome` and `notes` do not.
    let envs = d.launched_envs.borrow();
    assert_eq!(envs.len(), 1);
    assert_eq!(envs[0].0, "code");
    assert_eq!(envs[0].1, vec![("API_KEY".into(), "secret-val".into())]);
}

#[test]
fn already_running_editor_does_not_receive_workspace_env_for_extra_folders() {
    let env = WorkspaceEnv::default()
        .upsert("API_KEY", "secret-val".into())
        .unwrap();
    let mut code = app("code");
    code.adapter_id = Some(cf_detect::VSCODE.into());
    code.adapter_state = serde_json::json!({
        "schema_version": 1,
        "windows": [
            { "window_title": "a - Visual Studio Code", "name": "a", "path": "file:///C:/work/a" },
            { "window_title": "b - Visual Studio Code", "name": "b", "path": "file:///C:/work/b" }
        ]
    });
    let p = SnapshotPayload {
        applications: vec![code],
        windows: vec![
            saved_window("code", "a - Visual Studio Code", r(0, 0, 800, 600), "M1"),
            saved_window("code", "b - Visual Studio Code", r(800, 0, 800, 600), "M1"),
        ],
        ..Default::default()
    };
    // Case 1: already running -> `open_app_window` called without env.
    let d_running = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        open: RefCell::new(vec![open_window(1, "code", "a - Visual Studio Code")]),
        browser_windows: RefCell::new(vec![open_window(2, "code", "b - Visual Studio Code")]),
        ..Default::default()
    };
    run(
        &d_running,
        &p,
        &RestoreOptions {
            env: env.clone(),
            ..fast()
        },
    );
    assert!(d_running.launched_envs.borrow().is_empty());

    // Case 2: cold start -> `open_app_window_with_env` called with env.
    let d_cold = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        browser_windows: RefCell::new(vec![
            open_window(11, "code", "a - Visual Studio Code"),
            open_window(12, "code", "b - Visual Studio Code"),
        ]),
        ..Default::default()
    };
    run(&d_cold, &p, &RestoreOptions { env, ..fast() });
    assert_eq!(d_cold.launched_envs.borrow().len(), 2);
    assert_eq!(d_cold.launched_envs.borrow()[0].0, "code");
}

#[test]
fn layout_only_repositions_running_apps_without_launching_or_adding_tabs_and_folders() {
    let mut chrome = app("chrome");
    chrome.adapter_id = Some(cf_browser::ADAPTER_ID.into());
    chrome.adapter_state = serde_json::json!({
        "schema_version": 1,
        "windows": [{
            "window_title": "Docs - Google Chrome",
            "tabs": [
                { "url": "https://example.com/a", "title": "Docs", "active": true, "pinned": true },
                { "url": "https://example.com/b", "title": "Other", "active": false, "pinned": false }
            ]
        }]
    });
    let mut code = app("code");
    code.adapter_id = Some(cf_detect::VSCODE.into());
    code.adapter_state = serde_json::json!({
        "schema_version": 1,
        "windows": [
            { "window_title": "a - Visual Studio Code", "name": "a", "path": "file:///C:/work/a" },
            { "window_title": "b - Visual Studio Code", "name": "b", "path": "file:///C:/work/b" }
        ]
    });
    let closed = app("notes");
    let p = SnapshotPayload {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        applications: vec![chrome, code, closed],
        windows: vec![
            saved_window("chrome", "Docs - Google Chrome", r(0, 0, 960, 1080), "M1"),
            saved_window("code", "a - Visual Studio Code", r(960, 0, 960, 1080), "M1"),
            saved_window("notes", "Notes", r(100, 100, 600, 500), "M1"),
        ],
        ..Default::default()
    };

    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        open: RefCell::new(vec![
            open_window(1, "chrome", "Docs - Google Chrome"),
            open_window(2, "code", "a - Visual Studio Code"),
        ]),
        missing_exes: HashSet::from(["notes".into()]),
        live_urls: Some(vec!["https://example.com/a".into()]),
        ..Default::default()
    };

    let report = run(
        &d,
        &p,
        &RestoreOptions {
            layout_only: true,
            ..fast()
        },
    );

    assert_eq!(report.overall, RestoreStatus::Success);
    assert!(d.launched.borrow().is_empty(), "must never launch apps");
    assert!(
        d.browser_opens.borrow().is_empty(),
        "must never open missing browser tabs"
    );
    assert!(
        d.app_window_opens.borrow().is_empty(),
        "must never open missing editor folders"
    );
    assert!(
        d.pin_requests.borrow().is_empty(),
        "must never send pin requests"
    );
    assert_eq!(
        d.disk_probes.get(),
        0,
        "layout-only must not probe disk for non-running apps"
    );
    assert_eq!(
        *d.placed.borrow(),
        vec![
            (1, r(0, 0, 960, 1080), DisplayState::Normal),
            (2, r(960, 0, 960, 1080), DisplayState::Normal),
        ]
    );
    // Saved stacking order puts window 1 on top (raised last) and focused.
    assert_eq!(*d.focused.borrow(), vec![1]);

    let notes_step = report
        .steps
        .iter()
        .find(|s| s.application_id == "notes")
        .unwrap();
    assert_eq!(notes_step.status, RestoreStatus::Skipped);
    assert_eq!(notes_step.code, Some("NOT_RUNNING"));
}

#[test]
fn layout_only_dry_run_and_other_desktop_behavior() {
    let mut chrome = app("chrome");
    chrome.adapter_id = Some(cf_browser::ADAPTER_ID.into());
    chrome.adapter_state = serde_json::json!({
        "schema_version": 1,
        "windows": [{
            "window_title": "Docs - Google Chrome",
            "tabs": [{ "url": "https://example.com/a", "title": "Docs", "active": true }]
        }]
    });
    let p = SnapshotPayload {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        applications: vec![chrome, app("other"), app("closed")],
        windows: vec![
            saved_window("chrome", "Docs - Google Chrome", r(0, 0, 960, 1080), "M1"),
            saved_window("other", "Other", r(0, 0, 600, 500), "M1"),
            saved_window("closed", "Closed", r(0, 0, 600, 500), "M1"),
        ],
        ..Default::default()
    };
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        open: RefCell::new(vec![open_window(1, "chrome", "Docs - Google Chrome")]),
        other_desktop: vec![open_window(2, "other", "Other")],
        ..Default::default()
    };

    let dry = run(
        &d,
        &p,
        &RestoreOptions {
            dry_run: true,
            layout_only: true,
            ..fast()
        },
    );
    assert_eq!(dry.overall, RestoreStatus::Success);
    assert!(d.placed.borrow().is_empty());
    let by_id = |id: &str| dry.steps.iter().find(|s| s.application_id == id).unwrap();
    assert_eq!(
        by_id("chrome").message,
        "already running; its windows would be repositioned"
    );
    assert_eq!(by_id("other").code, Some("OTHER_DESKTOP"));
    assert_eq!(
        by_id("other").message,
        "already open on another virtual desktop (1 window(s)); would be left there"
    );
    assert_eq!(by_id("closed").code, Some("NOT_RUNNING"));
    assert!(by_id("closed").message.contains("would be skipped"));

    // Unapproved describe_only dry run also respects layout_only without disk probes.
    let unapproved = run(
        &d,
        &p,
        &RestoreOptions {
            dry_run: true,
            describe_only: true,
            layout_only: true,
            ..fast()
        },
    );
    let closed_unapproved = unapproved
        .steps
        .iter()
        .find(|s| s.application_id == "closed")
        .unwrap();
    assert!(closed_unapproved.message.contains("layout-only"));
    assert_eq!(d.disk_probes.get(), 0);
}

#[test]
fn layout_only_with_no_focus_never_steals_focus_and_tracks_moved_windows() {
    let p = SnapshotPayload {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        applications: vec![app("chrome"), app("code")],
        windows: vec![
            saved_window("chrome", "Docs", r(0, 0, 960, 1080), "M1"),
            saved_window("code", "Editor", r(960, 0, 960, 1080), "M1"),
        ],
        ..Default::default()
    };

    // Window 1 is already in place; window 2 is scrambled.
    let mut w1 = open_window(1, "chrome", "Docs");
    w1.rect = r(0, 0, 960, 1080);
    w1.monitor_id = Some("M1".into());
    let mut w2 = open_window(2, "code", "Editor");
    w2.rect = r(10, 10, 400, 400);
    w2.monitor_id = Some("M1".into());

    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        open: RefCell::new(vec![w1.clone(), w2]),
        ..Default::default()
    };
    let report = run(
        &d,
        &p,
        &RestoreOptions {
            layout_only: true,
            no_focus: true,
            ..fast()
        },
    );
    assert_eq!(report.overall, RestoreStatus::Success);
    assert!(d.focused.borrow().is_empty(), "must never steal focus");
    assert!(d.raised.borrow().is_empty(), "must never restack windows");
    assert_eq!(
        *d.placed.borrow(),
        vec![(2, r(960, 0, 960, 1080), DisplayState::Normal)],
        "only the scrambled window should be placed"
    );
    assert_eq!(report.moved_windows, vec![2]);

    // When every window is already in place, nothing is moved.
    let mut w2_ok = open_window(2, "code", "Editor");
    w2_ok.rect = r(960, 0, 960, 1080);
    w2_ok.monitor_id = Some("M1".into());
    let d_still = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        open: RefCell::new(vec![w1, w2_ok]),
        ..Default::default()
    };
    let still = run(
        &d_still,
        &p,
        &RestoreOptions {
            layout_only: true,
            no_focus: true,
            ..fast()
        },
    );
    assert_eq!(still.overall, RestoreStatus::Success);
    assert!(d_still.placed.borrow().is_empty());
    assert!(still.moved_windows.is_empty());
}

#[test]
fn window_on_other_virtual_desktop_is_not_duplicated() {
    let p = SnapshotPayload {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        applications: vec![app("notes")],
        windows: vec![saved_window("notes", "Scratchpad", r(0, 0, 800, 600), "M1")],
        ..Default::default()
    };
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        other_desktop: vec![open_window(42, "notes", "Scratchpad")],
        ..Default::default()
    };
    let report = run(&d, &p, &fast());
    assert!(
        d.launched.borrow().is_empty(),
        "must not launch a second copy when open on another virtual desktop"
    );
    assert!(!report.steps.is_empty());
    assert_eq!(report.overall, RestoreStatus::Success);
}

include!("tests_terminal.rs");
include!("tests_office.rs");
