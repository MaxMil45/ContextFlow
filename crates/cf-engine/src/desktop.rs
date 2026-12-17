use std::cell::{Cell, RefCell};
use std::path::Path;
use std::time::{Duration, Instant};

use cf_core::{DisplayState, MonitorInfo, Rect, WindowState};
use cf_windows::{DiscoveredWindow, PlatformError};

#[derive(Debug)]
pub enum PlaceError {
    /// The window belongs to a more privileged (elevated) process.
    AccessDenied,
    Other(String),
}

/// Everything the restore engine needs from the operating system. A trait so
/// tests can use a scripted fake instead of opening real windows.
pub trait Desktop {
    fn windows(&self) -> Result<Vec<DiscoveredWindow>, String>;
    /// Top-level windows open on other Windows virtual desktops (never moved
    /// or closed; used so restore avoids launching a second copy).
    fn other_desktop_windows(&self) -> Result<Vec<DiscoveredWindow>, String> {
        Ok(Vec::new())
    }
    fn monitors(&self) -> Result<Vec<MonitorInfo>, String>;
    fn exe_exists(&self, path: &str) -> bool;
    /// Names of the immediate sub-folders of `dir` (empty if it can't be read).
    fn list_dirs(&self, dir: &str) -> Vec<String>;
    fn launch(&self, exe: &str, args: &[String], cwd: Option<&str>) -> Result<u32, String>;
    /// Like [`launch`], passing workspace environment variables to the child.
    fn launch_with_env(
        &self,
        exe: &str,
        args: &[String],
        cwd: Option<&str>,
        env: &[(String, String)],
    ) -> Result<u32, String> {
        let _ = env;
        self.launch(exe, args, cwd)
    }
    /// Package id (`Family!AppId`) of a Microsoft Store app's executable.
    fn packaged_app_id(&self, exe: &str) -> Option<String>;
    /// Start a Microsoft Store app by its package id.
    fn launch_packaged(&self, app_user_model_id: &str) -> Result<(), String>;
    /// Start `exe` with `args` to open another window of an app that is
    /// already known to be safe to launch (no shell, no inherited console).
    fn open_app_window(&self, exe: &str, args: &[String]) -> Result<(), String>;
    /// Like [`open_app_window`], passing workspace environment variables when
    /// ContextFlow is cold-starting the app.
    fn open_app_window_with_env(
        &self,
        exe: &str,
        args: &[String],
        env: &[(String, String)],
    ) -> Result<(), String> {
        let _ = env;
        self.open_app_window(exe, args)
    }
    /// Open a new browser window showing `urls` (one tab each, in order).
    fn open_browser_window(
        &self,
        exe: &str,
        profile: Option<&str>,
        urls: &[String],
    ) -> Result<(), String>;
    /// Page keys (`cf_browser::page_key`: the normalised address, plus the
    /// fragment when the tab has one) of the tabs open right now in `browser`, each with
    /// the profile folder it is open in (`None`: not known), or `None` when the
    /// extension isn't connected and so the answer is unknown.
    fn live_browser_urls(&self, browser: &str) -> Option<Vec<(Option<String>, String)>>;
    /// Ask the browser extension to pin these tabs once they are open (the
    /// command line can't), in the `profile` folder's window (`None`: any).
    /// Best effort: without the extension nothing happens.
    fn request_pins(
        &self,
        browser: &str,
        profile: Option<&str>,
        urls: &[String],
        groups: &[cf_browser::request::GroupRequest],
    );
    fn place(&self, hwnd: isize, rect: Rect, state: DisplayState) -> Result<(), PlaceError>;
    /// Put a window above the others without activating it.
    fn raise(&self, hwnd: isize);
    /// Give a window the keyboard focus, if the system allows it.
    fn focus(&self, hwnd: isize);
    /// Whether `hwnd` still refers to an open window. Defaults to scanning
    /// `self.windows()` so fakes need not override it; the real desktop uses
    /// Win32 `IsWindow` directly without an extra full enumeration.
    fn is_window_alive(&self, hwnd: isize) -> bool {
        self.windows()
            .map(|ws| ws.iter().any(|w| w.hwnd == hwnd))
            .unwrap_or(true)
    }
    /// Told when `saved` (a window of the snapshot being restored) has been
    /// put on `hwnd`, so the stacking order can be rebuilt at the end.
    fn placed(&self, _saved: &WindowState, _hwnd: isize) {}
}

/// A desktop that adds up how long the engine spends in each kind of call, so
/// a restore can say where its time went.
pub(crate) struct Timed<'a> {
    inner: &'a dyn Desktop,
    /// The snapshot's windows, top of the stack first: a window's place in
    /// this list is its place in the stack.
    stack_order: &'a [WindowState],
    /// (place in the stack, window) for each window of the snapshot put on one.
    stack: RefCell<Vec<(usize, isize)>>,
    /// Every window put in place, minimized ones too, first time first.
    claimed: RefCell<Vec<isize>>,
    began: Instant,
    /// When the first window was put in place, after `began`.
    first_placed: Cell<Option<Duration>>,
    scan: Cell<Duration>,
    start: Cell<Duration>,
    place: Cell<Duration>,
}

impl<'a> Timed<'a> {
    pub(crate) fn new(inner: &'a dyn Desktop, stack_order: &'a [WindowState]) -> Self {
        Self {
            inner,
            stack_order,
            stack: RefCell::default(),
            claimed: RefCell::default(),
            began: Instant::now(),
            first_placed: Cell::default(),
            scan: Cell::default(),
            start: Cell::default(),
            place: Cell::default(),
        }
    }

    /// Put the windows that were placed back in their saved stacking order,
    /// bottom to top, and give the top live one the focus. Minimized windows
    /// are left alone: raising one would bring it back up.
    pub(crate) fn restore_stack(&self) {
        let mut stack = self.stack.borrow().clone();
        // Lowest rank = topmost in the saved stack. Keep each handle at its
        // highest-priority rank (handling non-adjacent duplicates from early
        // placement + settle/recheck), then raise bottom to top.
        stack.sort_by_key(|&(rank, _)| rank);
        let mut seen = std::collections::HashSet::with_capacity(stack.len());
        stack.retain(|&(_, hwnd)| seen.insert(hwnd));
        stack.reverse();
        for &(_, hwnd) in &stack {
            self.raise(hwnd);
        }
        let top = stack
            .iter()
            .rev()
            .map(|&(_, h)| h)
            .find(|&h| self.inner.is_window_alive(h))
            .or_else(|| stack.last().map(|&(_, h)| h));
        if let Some(top) = top {
            self.focus(top);
        }
    }

    /// The windows put in place, each once (see [`crate::RestoreRun::placed_windows`]).
    pub(crate) fn placed_windows(&self) -> Vec<isize> {
        let mut seen = std::collections::HashSet::new();
        let mut windows = self.claimed.borrow().clone();
        windows.retain(|h| seen.insert(*h));
        windows
    }

    /// Milliseconds until the first window was in place, if one was.
    pub(crate) fn first_placed_ms(&self) -> Option<u64> {
        self.first_placed.get().map(|d| d.as_millis() as u64)
    }

    /// `total` split into phases, in milliseconds: reading the desktop
    /// (`scan`), starting programs (`start`), moving windows (`place`), and
    /// everything else, which is waiting for windows to appear (`wait`).
    pub(crate) fn phases(&self, total: Duration) -> Vec<(&'static str, u64)> {
        let (scan, start, place) = (self.scan.get(), self.start.get(), self.place.get());
        let wait = total.saturating_sub(scan + start + place);
        [
            ("scan", scan),
            ("start", start),
            ("wait", wait),
            ("place", place),
        ]
        .map(|(name, d)| (name, d.as_millis() as u64))
        .to_vec()
    }
}

fn timed<T>(sum: &Cell<Duration>, f: impl FnOnce() -> T) -> T {
    let began = Instant::now();
    let out = f();
    sum.set(sum.get() + began.elapsed());
    out
}

impl Desktop for Timed<'_> {
    fn windows(&self) -> Result<Vec<DiscoveredWindow>, String> {
        timed(&self.scan, || self.inner.windows())
    }
    fn other_desktop_windows(&self) -> Result<Vec<DiscoveredWindow>, String> {
        timed(&self.scan, || self.inner.other_desktop_windows())
    }
    fn monitors(&self) -> Result<Vec<MonitorInfo>, String> {
        timed(&self.scan, || self.inner.monitors())
    }
    fn exe_exists(&self, path: &str) -> bool {
        self.inner.exe_exists(path)
    }
    fn list_dirs(&self, dir: &str) -> Vec<String> {
        self.inner.list_dirs(dir)
    }
    fn launch(&self, exe: &str, args: &[String], cwd: Option<&str>) -> Result<u32, String> {
        timed(&self.start, || self.inner.launch(exe, args, cwd))
    }
    fn launch_with_env(
        &self,
        exe: &str,
        args: &[String],
        cwd: Option<&str>,
        env: &[(String, String)],
    ) -> Result<u32, String> {
        timed(&self.start, || {
            self.inner.launch_with_env(exe, args, cwd, env)
        })
    }
    fn packaged_app_id(&self, exe: &str) -> Option<String> {
        self.inner.packaged_app_id(exe)
    }
    fn launch_packaged(&self, app_user_model_id: &str) -> Result<(), String> {
        timed(&self.start, || {
            self.inner.launch_packaged(app_user_model_id)
        })
    }
    fn open_app_window(&self, exe: &str, args: &[String]) -> Result<(), String> {
        timed(&self.start, || self.inner.open_app_window(exe, args))
    }
    fn open_app_window_with_env(
        &self,
        exe: &str,
        args: &[String],
        env: &[(String, String)],
    ) -> Result<(), String> {
        timed(&self.start, || {
            self.inner.open_app_window_with_env(exe, args, env)
        })
    }
    fn open_browser_window(
        &self,
        exe: &str,
        profile: Option<&str>,
        urls: &[String],
    ) -> Result<(), String> {
        timed(&self.start, || {
            self.inner.open_browser_window(exe, profile, urls)
        })
    }
    fn live_browser_urls(&self, browser: &str) -> Option<Vec<(Option<String>, String)>> {
        self.inner.live_browser_urls(browser)
    }
    fn request_pins(
        &self,
        browser: &str,
        profile: Option<&str>,
        urls: &[String],
        groups: &[cf_browser::request::GroupRequest],
    ) {
        self.inner.request_pins(browser, profile, urls, groups);
    }
    fn raise(&self, hwnd: isize) {
        timed(&self.place, || self.inner.raise(hwnd));
    }
    fn focus(&self, hwnd: isize) {
        timed(&self.place, || self.inner.focus(hwnd));
    }
    fn is_window_alive(&self, hwnd: isize) -> bool {
        self.inner.is_window_alive(hwnd)
    }
    fn placed(&self, saved: &WindowState, hwnd: isize) {
        self.claimed.borrow_mut().push(hwnd);
        // Minimized windows stay minimized; they are not part of the stack.
        if saved.display_state == DisplayState::Minimized {
            return;
        }
        // Prefer exact pointer match (distinguishes identical windows), falling
        // back to value match for cloned `WindowState`s inside `Recheck`s.
        let rank = self
            .stack_order
            .iter()
            .position(|w| std::ptr::eq(w, saved))
            .or_else(|| self.stack_order.iter().position(|w| w == saved));
        if let Some(rank) = rank {
            self.stack.borrow_mut().push((rank, hwnd));
        }
    }
    fn place(&self, hwnd: isize, rect: Rect, state: DisplayState) -> Result<(), PlaceError> {
        let placed = timed(&self.place, || self.inner.place(hwnd, rect, state));
        if placed.is_ok() && self.first_placed.get().is_none() {
            self.first_placed.set(Some(self.began.elapsed()));
        }
        placed
    }
}

/// The real desktop.
pub struct WindowsDesktop;

/// The start of a browser's command line for a new window: in the profile
/// `profile` names, when it is a plain folder name. A snapshot may come from an
/// import, so the name is checked here and never trusted: an unsafe one is
/// ignored and the browser picks its own profile.
pub(crate) fn browser_args(profile: Option<&str>) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(folder) = profile.filter(|p| cf_browser::profiles::is_safe_folder(p)) {
        args.push(format!("--profile-directory={folder}"));
    }
    args.push("--new-window".to_string());
    args
}

impl Desktop for WindowsDesktop {
    fn windows(&self) -> Result<Vec<DiscoveredWindow>, String> {
        cf_windows::enumerate_windows().map_err(|e| e.to_string())
    }

    fn other_desktop_windows(&self) -> Result<Vec<DiscoveredWindow>, String> {
        cf_windows::enumerate_other_desktop_windows().map_err(|e| e.to_string())
    }

    fn monitors(&self) -> Result<Vec<MonitorInfo>, String> {
        cf_windows::enumerate_monitors().map_err(|e| e.to_string())
    }

    fn exe_exists(&self, path: &str) -> bool {
        Path::new(path).is_file()
    }

    fn list_dirs(&self, dir: &str) -> Vec<String> {
        std::fs::read_dir(dir)
            .map(|entries| {
                entries
                    .flatten()
                    .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn launch(&self, exe: &str, args: &[String], cwd: Option<&str>) -> Result<u32, String> {
        cf_windows::launch_process(exe, args, cwd).map_err(|e| e.to_string())
    }

    fn launch_with_env(
        &self,
        exe: &str,
        args: &[String],
        cwd: Option<&str>,
        env: &[(String, String)],
    ) -> Result<u32, String> {
        cf_windows::launch_process_with_env(exe, args, cwd, env).map_err(|e| e.to_string())
    }

    fn packaged_app_id(&self, exe: &str) -> Option<String> {
        cf_windows::packaged_app_id(exe)
    }

    fn launch_packaged(&self, app_user_model_id: &str) -> Result<(), String> {
        cf_windows::launch_packaged(app_user_model_id).map_err(|e| e.to_string())
    }

    fn open_app_window(&self, exe: &str, args: &[String]) -> Result<(), String> {
        cf_windows::launch_process(exe, args, None)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    fn open_app_window_with_env(
        &self,
        exe: &str,
        args: &[String],
        env: &[(String, String)],
    ) -> Result<(), String> {
        cf_windows::launch_process_with_env(exe, args, None, env)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    fn open_browser_window(
        &self,
        exe: &str,
        profile: Option<&str>,
        urls: &[String],
    ) -> Result<(), String> {
        // Only plain web addresses ever reach the command line, so none can be
        // mistaken for a browser option.
        if let Some(bad) = urls.iter().find(|u| !cf_browser::is_restorable_url(u)) {
            return Err(format!("refusing to open '{}'", cf_core::redact::url(bad)));
        }
        let mut args = browser_args(profile);
        args.extend(urls.iter().cloned());
        cf_windows::launch_process(exe, &args, None)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    fn live_browser_urls(&self, browser: &str) -> Option<Vec<(Option<String>, String)>> {
        let user_data = cf_browser::profiles::user_data_dir(browser);
        let profile_of = |profile_id: &str| {
            cf_browser::profiles::profile_folder(
                user_data.as_deref()?,
                cf_browser::install::EXTENSION_ID,
                profile_id,
            )
        };
        cf_browser::live_urls_by_profile(&cf_browser::default_state_dir()?, browser, &profile_of)
    }

    fn request_pins(
        &self,
        browser: &str,
        profile: Option<&str>,
        urls: &[String],
        groups: &[cf_browser::request::GroupRequest],
    ) {
        let Some(dir) = cf_browser::request::default_request_dir() else {
            return;
        };
        let now = chrono::Utc::now();
        match cf_browser::request::write_request_for(&dir, browser, profile, urls, groups, now) {
            Ok(_) => {}
            Err(e) => tracing::debug!(browser, error = %e, "could not leave a pin request"),
        }
    }

    fn raise(&self, hwnd: isize) {
        if let Err(e) = cf_windows::raise_window(hwnd) {
            tracing::debug!(hwnd, error = %e, "could not raise a window");
        }
    }

    fn focus(&self, hwnd: isize) {
        if !cf_windows::focus_window(hwnd) {
            tracing::debug!(hwnd, "Windows did not allow giving a window the focus");
        }
    }

    fn is_window_alive(&self, hwnd: isize) -> bool {
        cf_windows::is_window(hwnd)
    }

    fn place(&self, hwnd: isize, rect: Rect, state: DisplayState) -> Result<(), PlaceError> {
        match cf_windows::place_window(hwnd, rect, state) {
            Ok(()) => Ok(()),
            Err(PlatformError::Os(e)) if e.raw_os_error() == Some(5) => {
                Err(PlaceError::AccessDenied)
            }
            Err(e) => Err(PlaceError::Other(e.to_string())),
        }
    }
}

#[cfg(test)]
mod browser_args_tests {
    use super::browser_args;

    #[test]
    fn a_new_window_opens_in_its_profile_when_it_is_a_plain_folder_name() {
        assert_eq!(browser_args(None), ["--new-window"]);
        assert_eq!(
            browser_args(Some("Profile 2")),
            ["--profile-directory=Profile 2", "--new-window"]
        );
        // From an imported snapshot: never put on a command line.
        for bad in ["x --incognito", r"..\x", "a;b", "--evil", ""] {
            assert_eq!(browser_args(Some(bad)), ["--new-window"], "{bad}");
        }
    }
}
