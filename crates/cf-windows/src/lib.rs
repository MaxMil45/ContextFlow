//! Windows platform integration: top-level window and monitor discovery,
//! application launching, window placement, process inspection, and virtual
//! desktop support.
//!
//! Window handles (`hwnd`) are exposed for the current session only and must
//! never be persisted: Windows reuses them.

use std::path::Path;

use cf_core::{DisplayState, MonitorInfo, Rect};
use serde::Serialize;
use thiserror::Error;

#[cfg(windows)]
mod ancestry;
#[cfg(windows)]
mod app_id;
#[cfg(windows)]
mod com;
#[cfg(windows)]
mod control;
#[cfg(windows)]
mod display_events;
#[cfg(windows)]
mod imp;
#[cfg(windows)]
mod lock;
#[cfg(windows)]
mod picture;
#[cfg(windows)]
mod processes;
#[cfg(windows)]
mod registry;
#[cfg(windows)]
mod shells;
#[cfg(windows)]
mod text;
#[cfg(windows)]
mod vdesktop;

#[cfg(windows)]
pub use display_events::DisplayEventWatcher;
#[cfg(windows)]
pub use lock::InstanceLock;

/// A display, power-resume, or lock-state notification from Windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayEvent {
    DisplayChanged,
    PowerResumed,
    SessionLocked(bool),
}

/// Placeholder so callers compile off Windows.
#[cfg(not(windows))]
pub struct DisplayEventWatcher;

#[cfg(not(windows))]
impl DisplayEventWatcher {
    pub fn is_session_locked(&self) -> bool {
        false
    }
    pub fn stop(self) {}
}

/// Start listening for Windows display-change, wake-from-sleep, and session
/// lock/unlock events. Off Windows this returns `PlatformError::Unsupported`.
pub fn watch_display_events(
    tx: std::sync::mpsc::Sender<DisplayEvent>,
) -> Result<DisplayEventWatcher> {
    #[cfg(windows)]
    {
        display_events::watch(tx).map_err(Into::into)
    }
    #[cfg(not(windows))]
    {
        let _ = tx;
        Err(PlatformError::Unsupported)
    }
}

/// Whether this session is a Remote Desktop (RDP) or shadowed session.
pub fn is_remote_session() -> bool {
    #[cfg(windows)]
    {
        display_events::is_remote_session()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Whether the workstation screen is locked or on a secure desktop.
pub fn is_workstation_locked() -> bool {
    #[cfg(windows)]
    {
        display_events::is_workstation_locked()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Whether the user is currently dragging/resizing a window or holding a mouse button.
pub fn is_user_dragging() -> bool {
    #[cfg(windows)]
    {
        display_events::is_user_dragging()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Tick count (in milliseconds) of the most recent keyboard or mouse input
/// event in this session (`GetLastInputInfo`), or `None` off Windows / on error.
pub fn last_input_tick_ms() -> Option<u32> {
    #[cfg(windows)]
    {
        display_events::last_input_tick_ms()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// The program that owns window `hwnd`, and the folder each shell running in it
/// is in, first tab first (see the `shells` module for what that means for
/// PowerShell). `None` when the window is gone or this isn't Windows.
pub fn window_shell_folders(hwnd: isize) -> Option<(u64, Vec<String>)> {
    #[cfg(windows)]
    {
        shells::window_shell_folders(hwnd)
    }
    #[cfg(not(windows))]
    {
        let _ = hwnd;
        None
    }
}

/// Delete the folder reports of PowerShell shells that have ended (see the
/// `shells` module). Does nothing off Windows.
pub fn clean_shell_reports() {
    #[cfg(windows)]
    shells::clean_reports();
}

/// Placeholder so callers compile off Windows; it never excludes anything.
#[cfg(not(windows))]
pub struct InstanceLock;

#[derive(Debug, Error)]
pub enum PlatformError {
    #[error("this operation is only supported on Windows")]
    Unsupported,
    #[error("operating system error: {0}")]
    Os(#[from] std::io::Error),
}

pub type Result<T, E = PlatformError> = std::result::Result<T, E>;

/// A visible, user-facing top-level window found on the desktop.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DiscoveredWindow {
    /// Session-only handle. Do not store.
    pub hwnd: isize,
    pub process_id: u32,
    pub executable_path: Option<String>,
    pub title: String,
    pub class_name: String,
    pub rect: Rect,
    pub display_state: DisplayState,
    pub monitor_id: Option<String>,
}

/// A picture of one window: rows of red, green and blue bytes, top row first.
#[derive(Clone, PartialEq, Eq)]
pub struct WindowPicture {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

/// A picture of what window `hwnd` of process `pid` shows, at most `max_width`
/// pixels wide, without anything that lies over it. `None` when it is
/// minimized, hidden or gone, when its program doesn't answer, and when it
/// asked Windows not to be captured. Can still block on a program that stops
/// answering halfway: call it from a thread that may be left behind.
pub fn window_picture(hwnd: isize, pid: u32, max_width: u32) -> Option<WindowPicture> {
    #[cfg(windows)]
    {
        picture::window_picture(hwnd, pid, max_width)
    }
    #[cfg(not(windows))]
    {
        let _ = (hwnd, pid, max_width);
        None
    }
}

/// The title of a window now; empty when it has none or is gone.
pub fn window_title(hwnd: isize) -> String {
    #[cfg(windows)]
    {
        imp::window_title(hwnd)
    }
    #[cfg(not(windows))]
    {
        let _ = hwnd;
        String::new()
    }
}

/// Opt this process into per-monitor-v2 DPI awareness so that all coordinates
/// are physical pixels. Call once, before any window or monitor query.
pub fn init_dpi_awareness() {
    #[cfg(windows)]
    imp::init_dpi_awareness();
}

pub fn enumerate_windows() -> Result<Vec<DiscoveredWindow>> {
    #[cfg(windows)]
    {
        imp::enumerate_windows()
    }
    #[cfg(not(windows))]
    {
        Err(PlatformError::Unsupported)
    }
}

/// Top-level windows currently open on other Windows virtual desktops.
///
/// Separate from [`enumerate_windows`] so capture, diff, and placement continue
/// to see only the current desktop, while restore can avoid launching a second
/// copy of an app that is already open on another virtual desktop.
pub fn enumerate_other_desktop_windows() -> Result<Vec<DiscoveredWindow>> {
    #[cfg(windows)]
    {
        imp::enumerate_other_desktop_windows()
    }
    #[cfg(not(windows))]
    {
        Ok(Vec::new())
    }
}

/// The taskbar id (`AppUserModelID`) of each of `windows` that was given one.
/// Windows without one, or that can't be read, are left out.
pub fn window_app_ids(windows: Vec<isize>) -> std::collections::HashMap<isize, String> {
    #[cfg(windows)]
    {
        app_id::window_app_ids(windows)
    }
    #[cfg(not(windows))]
    {
        let _ = windows;
        Default::default()
    }
}

pub fn enumerate_monitors() -> Result<Vec<MonitorInfo>> {
    #[cfg(windows)]
    {
        imp::enumerate_monitors()
    }
    #[cfg(not(windows))]
    {
        Err(PlatformError::Unsupported)
    }
}

/// A running process, as listed by [`list_processes`].
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ProcessInfo {
    pub pid: u32,
    pub parent_pid: u32,
    /// Executable file name, e.g. `Discord.exe`.
    pub name: String,
    /// Full path; `None` when the process can't be inspected (elevated, protected).
    pub path: Option<String>,
    pub session_id: Option<u32>,
    /// Working set (memory currently in RAM), in bytes.
    pub ram_bytes: u64,
    /// Total CPU time used so far (kernel + user), in 100 ns units. Two
    /// readings a little apart give the CPU use in between.
    pub cpu_time_100ns: u64,
    /// Process creation time (100 ns since 1601-01-01 UTC), if readable.
    /// Used to guard against PID reuse between planning and termination.
    pub started_at_100ns: Option<u64>,
}

/// All running processes.
pub fn list_processes() -> Result<Vec<ProcessInfo>> {
    #[cfg(windows)]
    {
        processes::list_processes().map_err(Into::into)
    }
    #[cfg(not(windows))]
    {
        Err(PlatformError::Unsupported)
    }
}

/// The ids of every running process: cheap, for "is it still running?".
pub fn running_pids() -> Result<std::collections::HashSet<u32>> {
    #[cfg(windows)]
    {
        processes::running_pids().map_err(Into::into)
    }
    #[cfg(not(windows))]
    {
        Err(PlatformError::Unsupported)
    }
}

/// The executable file names of every running process, without opening any
/// process handle. Much cheaper than [`list_processes`] for quick membership checks.
pub fn running_process_names() -> Result<Vec<String>> {
    #[cfg(windows)]
    {
        processes::running_process_names().map_err(Into::into)
    }
    #[cfg(not(windows))]
    {
        Err(PlatformError::Unsupported)
    }
}

/// `pid` and every ancestor process that started it (stopping on PID reuse).
/// Cheaper than `list_processes` because it only opens the processes in the chain.
pub fn ancestor_pids(pid: u32) -> std::collections::HashSet<u32> {
    #[cfg(windows)]
    {
        processes::ancestor_pids(pid)
    }
    #[cfg(not(windows))]
    {
        let mut out = std::collections::HashSet::new();
        out.insert(pid);
        out
    }
}

/// Process creation time (100 ns since 1601-01-01 UTC), or `None` when the
/// process has exited or cannot be inspected.
pub fn process_started_at(pid: u32) -> Option<u64> {
    #[cfg(windows)]
    {
        processes::process_started_at(pid)
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
        None
    }
}

/// The login session this program runs in.
pub fn current_session() -> Option<u32> {
    #[cfg(windows)]
    {
        processes::current_session()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Ask a process to close, like its window's close button. Returns how many
/// windows were asked (0: it has no window to ask).
pub fn request_close(pid: u32) -> usize {
    #[cfg(windows)]
    {
        processes::request_close(pid)
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
        0
    }
}

/// Whether the process is showing a dialog box, such as "Save changes?", or
/// an ordinary window that may be showing that question inside it (modern apps
/// do). Meant for a program that was already asked to close.
/// Always `false` off Windows.
pub fn has_open_prompt(pid: u32) -> bool {
    #[cfg(windows)]
    {
        processes::has_open_prompt(pid)
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
        false
    }
}

/// End a process immediately; its unsaved work is lost.
pub fn terminate_process(pid: u32) -> Result<()> {
    #[cfg(windows)]
    {
        processes::terminate_process(pid).map_err(Into::into)
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
        Err(PlatformError::Unsupported)
    }
}

/// Wait up to `timeout` for any of `targets` (`(pid, started_at_100ns)`) to
/// exit, returning immediately if one exits or its PID was already reused.
/// Returns `false` off Windows or when no handles could be opened.
pub fn wait_any_exit(targets: &[(u32, u64)], timeout: std::time::Duration) -> bool {
    #[cfg(windows)]
    {
        processes::wait_any_exit(targets, timeout)
    }
    #[cfg(not(windows))]
    {
        let _ = (targets, timeout);
        false
    }
}

/// End `pid` only if its creation time still equals `expected_started_at`,
/// preventing a reused PID from killing an unrelated new process. If the
/// process has already exited (or its PID was reused), returns `Ok(())`.
pub fn terminate_process_checked(pid: u32, expected_started_at: u64) -> Result<()> {
    #[cfg(windows)]
    {
        processes::terminate_process_checked(pid, expected_started_at).map_err(Into::into)
    }
    #[cfg(not(windows))]
    {
        let _ = (pid, expected_started_at);
        Err(PlatformError::Unsupported)
    }
}

/// A single snapshot of the system's process parent map, reusable across
/// multiple [`ProcessTree::ancestors`] queries without retaking the snapshot.
#[cfg(windows)]
pub use ancestry::ProcessTree;

#[cfg(not(windows))]
pub struct ProcessTree;

#[cfg(not(windows))]
impl ProcessTree {
    pub fn snapshot() -> Self {
        Self
    }
    pub fn ancestors(&self, _pid: u32) -> Vec<String> {
        Vec::new()
    }
}

/// Executable paths of the programs that started process `pid`, parent
/// first. Empty when unknown (or not on Windows).
pub fn process_ancestors(pid: u32) -> Vec<String> {
    #[cfg(windows)]
    {
        ancestry::process_ancestors(pid)
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
        Vec::new()
    }
}

/// Whether `hwnd` still refers to a live window that is shown (not hidden, as a
/// finished splash screen may be). Always `false` off Windows.
pub fn is_visible_window(hwnd: isize) -> bool {
    #[cfg(windows)]
    {
        control::is_visible_window(hwnd)
    }
    #[cfg(not(windows))]
    {
        let _ = hwnd;
        false
    }
}

/// Place a window (see `control::place_window`). Fails with an OS error 5
/// ("access denied") for windows of elevated processes.
pub fn place_window(hwnd: isize, rect: Rect, state: DisplayState) -> Result<()> {
    #[cfg(windows)]
    {
        control::place_window(hwnd, rect, state).map_err(Into::into)
    }
    #[cfg(not(windows))]
    {
        let _ = (hwnd, rect, state);
        Err(PlatformError::Unsupported)
    }
}

/// Like [`place_window`], without activating normal/minimized windows and
/// reporting whether the window actually moved (`Ok(false)` when already placed).
pub fn place_window_quiet(hwnd: isize, rect: Rect, state: DisplayState) -> Result<bool> {
    #[cfg(windows)]
    {
        control::place_window_quiet(hwnd, rect, state).map_err(Into::into)
    }
    #[cfg(not(windows))]
    {
        let _ = (hwnd, rect, state);
        Err(PlatformError::Unsupported)
    }
}

/// Minimize a window without giving another one the focus, keeping whether it
/// was maximized. Never closes it. `false` if it is gone.
pub fn minimize_window(hwnd: isize) -> bool {
    #[cfg(windows)]
    {
        control::minimize_window(hwnd)
    }
    #[cfg(not(windows))]
    {
        let _ = hwnd;
        false
    }
}

/// Bring a minimized window back as it was, maximized or not. `false` if it is
/// gone, not minimized or not responding.
pub fn unminimize_window(hwnd: isize) -> bool {
    #[cfg(windows)]
    {
        control::unminimize_window(hwnd)
    }
    #[cfg(not(windows))]
    {
        let _ = hwnd;
        false
    }
}

/// Put a window above the others without activating it (see
/// `control::raise_window`).
pub fn raise_window(hwnd: isize) -> Result<()> {
    #[cfg(windows)]
    {
        control::raise_window(hwnd).map_err(Into::into)
    }
    #[cfg(not(windows))]
    {
        let _ = hwnd;
        Err(PlatformError::Unsupported)
    }
}

/// Give a window the keyboard focus; `false` if Windows would not allow it
/// (see `control::focus_window`).
pub fn focus_window(hwnd: isize) -> bool {
    #[cfg(windows)]
    {
        control::focus_window(hwnd)
    }
    #[cfg(not(windows))]
    {
        let _ = hwnd;
        false
    }
}

/// Whether any process holds the lock called `name` right now. It only looks:
/// unlike taking and dropping the lock, it can't make someone else's
/// [`try_lock_instance`] fail at the same moment. Always `false` off Windows.
pub fn is_instance_locked(name: &str) -> bool {
    #[cfg(windows)]
    {
        lock::is_locked(name)
    }
    #[cfg(not(windows))]
    {
        let _ = name;
        false
    }
}

/// Take a machine-wide (per login session) lock called `name`, e.g.
/// `Local\ContextFlow.Restore`. `Ok(None)` means another process holds it. The
/// lock is released when the returned guard is dropped or the process exits.
pub fn try_lock_instance(name: &str) -> Result<Option<InstanceLock>> {
    #[cfg(windows)]
    {
        lock::try_lock(name).map_err(Into::into)
    }
    #[cfg(not(windows))]
    {
        let _ = name;
        Ok(Some(InstanceLock))
    }
}

/// For an executable inside a Microsoft Store package
/// (`...\WindowsApps\<Name>_<ver>_<arch>__<publisher>\...`), return its
/// Application User Model ID (`<Name>_<publisher>!<AppId>`), read from the
/// package's `AppxManifest.xml`. `None` for anything else.
pub fn packaged_app_id(exe_path: &str) -> Option<String> {
    // A real manifest is a few KiB; refuse to load anything far bigger.
    const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
    let manifest_for = |root: &str| {
        let path = format!("{root}\\AppxManifest.xml");
        use std::io::Read;
        let mut xml = String::new();
        std::fs::File::open(path)
            .ok()?
            .take(MAX_MANIFEST_BYTES + 1)
            .read_to_string(&mut xml)
            .ok()?;
        (xml.len() as u64 <= MAX_MANIFEST_BYTES).then_some(xml)
    };
    packaged_app_id_with(exe_path, &manifest_for)
}

/// Recognize Store packages on the system drive and additional app volumes.
pub fn is_packaged_path(path: &str) -> bool {
    package_offset(&path.replace('/', "\\")).is_some()
}

fn package_offset(path: &str) -> Option<usize> {
    if !path.as_bytes().first()?.is_ascii_alphabetic() || path.as_bytes().get(1) != Some(&b':') {
        return None;
    }
    let tail = path.get(2..)?;
    for prefix in [r"\Program Files\WindowsApps\", r"\WindowsApps\"] {
        if tail
            .get(..prefix.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(prefix))
            && tail[prefix.len()..]
                .split('\\')
                .all(|part| !part.is_empty() && !part.ends_with(['.', ' ']) && !part.contains(':'))
        {
            return Some(2 + prefix.len());
        }
    }
    None
}

/// [`packaged_app_id`] with the manifest reader injected, for testing.
pub fn packaged_app_id_with(
    exe_path: &str,
    read_manifest: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    let norm = exe_path.replace('/', "\\");
    let start = package_offset(&norm)?;
    let rest = &norm[start..];
    let (folder, relative) = rest.split_once('\\')?;
    let root = &norm[..start + folder.len()];

    // Folder: Name_Version_Arch_ResourceId_PublisherId; family = Name_PublisherId.
    let parts: Vec<&str> = folder.split('_').collect();
    if parts.len() < 5 {
        return None;
    }
    let family = format!("{}_{}", parts[0], parts[parts.len() - 1]);

    let manifest = read_manifest(root)?;
    let app_id = pick_manifest_application(&manifest, relative)?;
    Some(format!("{family}!{app_id}"))
}

/// Prefer a full-trust entry when several applications share an executable.
fn pick_manifest_application(manifest: &str, relative: &str) -> Option<String> {
    use quick_xml::{events::Event, Reader};
    let wanted = relative.replace('/', "\\").to_lowercase();
    let mut reader = Reader::from_str(manifest);
    let mut first = None;
    loop {
        match reader.read_event().ok()? {
            Event::Eof => return first,
            Event::Start(tag) | Event::Empty(tag) if tag.local_name().as_ref() == "Application" => {
                let mut id = None;
                let mut matches = false;
                let mut full = false;
                for attr in tag.attributes() {
                    let attr = attr.ok()?;
                    let value = attr
                        .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                        .ok()?;
                    match attr.key.as_ref() {
                        "Id" => id = Some(value.into_owned()),
                        "Executable" => matches = value.replace('/', "\\").to_lowercase() == wanted,
                        "EntryPoint" => full = value == "Windows.FullTrustApplication",
                        _ => {}
                    }
                }
                if matches && id.is_some() {
                    if full {
                        return id;
                    }
                    if first.is_none() {
                        first = id;
                    }
                }
            }
            _ => {}
        }
    }
}

/// Start a Microsoft Store app by its Application User Model ID. If it is
/// already running, Windows brings its window forward.
pub fn launch_packaged(app_user_model_id: &str) -> std::io::Result<()> {
    let valid = !app_user_model_id.is_empty()
        && app_user_model_id.contains('!')
        && app_user_model_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-!".contains(c));
    if !valid {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "not a valid app package id",
        ));
    }
    use std::path::PathBuf;
    use std::process::{Command, Stdio};
    // explorer.exe resolves the id and activates the app, then exits.
    // Resolve from SystemRoot so CWD/PATH cannot hijack explorer.exe.
    let explorer = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join("explorer.exe");
    Command::new(explorer)
        .arg(format!("shell:AppsFolder\\{app_user_model_id}"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
}

/// Show a modal message box. No-op off Windows.
pub fn message_box(title: &str, text: &str, warning: bool) {
    #[cfg(windows)]
    control::message_box(title, text, warning);
    #[cfg(not(windows))]
    let _ = (title, text, warning);
}

/// Whether `exe` is a program that runs in a console window, as its header
/// says. `false` when that can't be read.
fn is_console_program(exe: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    const PE_OFFSET_AT: u64 = 0x3C;
    /// The signature (4 bytes) and the file header (20) come before the
    /// optional header, where the subsystem is at 68.
    const SUBSYSTEM_AT: u64 = 4 + 20 + 68;
    const CONSOLE: u16 = 3;
    let subsystem = || -> std::io::Result<u16> {
        let mut file = std::fs::File::open(exe)?;
        let mut offset = [0u8; 4];
        file.seek(SeekFrom::Start(PE_OFFSET_AT))?;
        file.read_exact(&mut offset)?;
        let mut subsystem = [0u8; 2];
        file.seek(SeekFrom::Start(
            u64::from(u32::from_le_bytes(offset)) + SUBSYSTEM_AT,
        ))?;
        file.read_exact(&mut subsystem)?;
        Ok(u16::from_le_bytes(subsystem))
    };
    subsystem().is_ok_and(|s| s == CONSOLE)
}

/// Start `cmd` in a new console window that it reads from and writes to.
///
/// `CREATE_NEW_CONSOLE` alone isn't enough: `Command` hands the child this
/// process's own standard handles when it has any (the CLI in a terminal, or
/// with its output sent to a file), so a shell would talk to those instead of
/// its new window, or end at once. The handles are put away for the moment of
/// the start; Windows then gives the child those of its new console.
#[cfg(windows)]
pub fn spawn_in_new_console(
    cmd: &mut std::process::Command,
) -> std::io::Result<std::process::Child> {
    use windows_sys::Win32::System::Console::{
        GetStdHandle, SetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
    };
    // Two at once would put back each other's empty handles.
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner());

    set_new_console(cmd);
    // SAFETY: only reads and swaps this process's standard handles. None is
    // closed, and each is put back below.
    let own = [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE].map(|which| unsafe {
        let handle = GetStdHandle(which);
        SetStdHandle(which, std::ptr::null_mut());
        (which, handle)
    });
    let child = cmd.spawn();
    for (which, handle) in own {
        // SAFETY: as above.
        unsafe { SetStdHandle(which, handle) };
    }
    child
}

/// Off Windows there are no console windows: just start it.
#[cfg(not(windows))]
pub fn spawn_in_new_console(
    cmd: &mut std::process::Command,
) -> std::io::Result<std::process::Child> {
    cmd.spawn()
}

#[cfg(windows)]
fn set_new_console(cmd: &mut std::process::Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
    cmd.creation_flags(CREATE_NEW_CONSOLE);
}

/// Immediate subkey names under `HKCU\<subkey>` (read-only, bounded).
/// Always empty off Windows.
pub fn enum_hkcu_subkeys(subkey: &str) -> Vec<String> {
    #[cfg(windows)]
    {
        registry::enum_hkcu_subkeys(subkey)
    }
    #[cfg(not(windows))]
    {
        let _ = subkey;
        Vec::new()
    }
}

/// `(name, value)` pairs for `REG_SZ` values directly under `HKCU\<subkey>`
/// (read-only, bounded; non-string and oversized values are skipped).
/// Always empty off Windows.
pub fn read_hkcu_string_values(subkey: &str) -> Vec<(String, String)> {
    #[cfg(windows)]
    {
        registry::read_hkcu_string_values(subkey)
    }
    #[cfg(not(windows))]
    {
        let _ = subkey;
        Vec::new()
    }
}

/// Start `exe` as an independent process (no shell, no inherited console) and
/// return its process id. Console programs get their own window.
pub fn launch_process(
    exe: &str,
    args: &[String],
    working_dir: Option<&str>,
) -> std::io::Result<u32> {
    launch_process_with_env(exe, args, working_dir, &[])
}

/// Like [`launch_process`], additionally setting `env` on the child process
/// only (never mutating the current process's environment).
pub fn launch_process_with_env(
    exe: &str,
    args: &[String],
    working_dir: Option<&str>,
    env: &[(String, String)],
) -> std::io::Result<u32> {
    use std::process::Command;
    if exe.contains('\0') || args.iter().any(|a| a.contains('\0')) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "launch parameters must not contain NUL characters",
        ));
    }
    for (k, v) in env {
        if k.is_empty() || k.contains('\0') || k.contains('=') {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "invalid environment variable name",
            ));
        }
        if v.contains('\0') || v.contains('\r') || v.contains('\n') {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("environment variable “{k}” contains an invalid character"),
            ));
        }
    }
    let mut cmd = Command::new(exe);
    cmd.args(args);
    if !env.is_empty() {
        cmd.envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    }
    if let Some(dir) = working_dir.filter(|d| std::path::Path::new(d).is_dir()) {
        cmd.current_dir(dir);
    }
    // Dropping the Child handle detaches it; the app keeps running after we exit.
    match spawn_detached(&mut cmd, is_console_program(Path::new(exe))) {
        Ok(child) => Ok(child.id()),
        Err(e) if e.raw_os_error() == Some(206) => Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "environment block is too large for Windows (exceeds 32 KB with inherited variables)",
        )),
        Err(e) => Err(e),
    }
}

/// Start `cmd` so that it lives on without this process. A `console` program
/// (a shell, say) works through its window, so it must not be cut off from it;
/// any other gets no standard handles of ours to hold on to.
fn spawn_detached(
    cmd: &mut std::process::Command,
    console: bool,
) -> std::io::Result<std::process::Child> {
    if console {
        return spawn_in_new_console(cmd);
    }
    #[cfg(windows)]
    set_new_console(cmd);
    let null = std::process::Stdio::null;
    cmd.stdin(null()).stdout(null()).stderr(null()).spawn()
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn system32(program: &str) -> PathBuf {
        let root = std::env::var_os("SystemRoot").unwrap();
        Path::new(&root).join("System32").join(program)
    }

    #[test]
    fn console_programs_are_told_apart_by_their_header() {
        assert!(is_console_program(&system32("cmd.exe")));
        assert!(!is_console_program(&system32("notepad.exe")));
        assert!(!is_console_program(&system32("drivers\\etc\\hosts")));
        assert!(!is_console_program(Path::new(r"C:\nowhere\x.exe")));
    }

    /// A restored shell used to get an empty input and close at once. Run as a
    /// test, this process's own handles are pipes, which it must not get either.
    #[test]
    fn a_console_program_reads_and_writes_its_own_window() {
        let dir = tempfile::tempdir().unwrap();
        let report = dir.path().join("report.txt");
        let script = "$r = [Console]::IsInputRedirected, [Console]::IsOutputRedirected, \
                      [Console]::IsErrorRedirected; \
                      [IO.File]::WriteAllText($env:CF_REPORT + '.part', ($r -join ' ')); \
                      [IO.File]::Move($env:CF_REPORT + '.part', $env:CF_REPORT)";
        launch_process_with_env(
            &system32(r"WindowsPowerShell\v1.0\powershell.exe").to_string_lossy(),
            &["-NoProfile", "-WindowStyle", "Hidden", "-Command", script].map(String::from),
            None,
            &[("CF_REPORT".into(), report.to_string_lossy().into_owned())],
        )
        .unwrap();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while !report.exists() && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert_eq!(
            std::fs::read_to_string(&report).unwrap(),
            "False False False"
        );
    }

    /// Only stale handles are used, so no real window is touched.
    #[test]
    fn raising_and_focusing_a_window_that_does_not_exist_fails_cleanly() {
        assert!(raise_window(0).is_err());
        assert!(raise_window(0x7FFF_FFF0).is_err());
        assert!(!focus_window(0));
        assert!(!focus_window(0x7FFF_FFF0));
    }

    #[test]
    fn monitors_are_discoverable() {
        init_dpi_awareness();
        let monitors = enumerate_monitors().unwrap();
        // CI runners and interactive desktops both expose at least one display.
        assert!(!monitors.is_empty());
        assert!(monitors.iter().filter(|m| m.primary).count() <= 1);
        for m in &monitors {
            assert!(m.rect.width > 0 && m.rect.height > 0);
        }
    }

    #[test]
    fn wait_any_exit_wakes_immediately_when_a_process_exits() {
        use std::process::{Command, Stdio};
        use std::time::{Duration, Instant};

        let mut child = Command::new("cmd.exe")
            .args(["/C", "exit", "0"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn cmd.exe");
        let pid = child.id();
        let started = process_started_at(pid).unwrap_or(0);
        let began = Instant::now();
        // A 10-second timeout proves WaitForMultipleObjects wakes on exit.
        assert!(wait_any_exit(&[(pid, started)], Duration::from_secs(10)));
        let _ = child.wait();
        assert!(
            began.elapsed() < Duration::from_secs(2),
            "took {:?}, expected immediate exit wakeup",
            began.elapsed()
        );
    }

    #[test]
    fn instance_lock_is_exclusive_until_dropped() {
        let name = format!(r"Local\ContextFlow.Test.{}", std::process::id());
        let first = try_lock_instance(&name).unwrap();
        assert!(first.is_some(), "first caller gets the lock");
        assert!(
            try_lock_instance(&name).unwrap().is_none(),
            "second caller is refused while it is held"
        );
        drop(first);
        assert!(
            try_lock_instance(&name).unwrap().is_some(),
            "free again after the holder drops it"
        );
    }

    /// What listing processes costs here. Run with
    /// `cargo test -p cf-windows --release process_listing_cost -- --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement, not a check"]
    fn process_listing_cost() {
        let time = |f: &dyn Fn() -> usize| {
            let start = std::time::Instant::now();
            let n = (0..5).map(|_| f()).last().unwrap_or(0);
            (n, start.elapsed() / 5)
        };
        let (n, full) = time(&|| list_processes().unwrap().len());
        let (m, ids) = time(&|| running_pids().unwrap_or_default().len());
        println!("{n} processes: full listing {full:?}, ids only {ids:?} ({m})");
    }

    /// What scanning the windows costs here. Run with
    /// `cargo test -p cf-windows --release window_scan_cost -- --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement, not a check"]
    fn window_scan_cost() {
        init_dpi_awareness();
        let start = std::time::Instant::now();
        let mut windows = Vec::new();
        for _ in 0..10 {
            windows = enumerate_windows().unwrap();
        }
        let each = start.elapsed() / 10;
        let pids: std::collections::HashSet<u32> = windows.iter().map(|w| w.process_id).collect();
        println!(
            "{} windows from {} programs: {each:?} per scan",
            windows.len(),
            pids.len()
        );
    }

    #[test]
    fn window_enumeration_does_not_fail() {
        init_dpi_awareness();
        // May legitimately be empty on a headless runner.
        let windows = enumerate_windows().unwrap();
        for w in &windows {
            assert!(!w.title.is_empty());
        }
    }
}

#[cfg(test)]
mod packaged_tests {
    use super::*;

    const TEAMS: &str = r#"<Package><Applications>
      <Application Id="MSTeamsRemoteModuleContainer" Executable="ms-teams.exe" EntryPoint="Windows.PartialTrustApplication" uap10:RuntimeBehavior="packagedClassicApp">
      <Application Id="MSTeams" Executable="ms-teams.exe" EntryPoint="Windows.FullTrustApplication">
      <Application Id="MSTeams.Update" Executable="ms-teamsupdate.exe" EntryPoint="Windows.FullTrustApplication">
    </Applications></Package>"#;

    #[test]
    fn picks_the_full_trust_entry_for_a_shared_executable() {
        let id = packaged_app_id_with(
            r"C:\Program Files\WindowsApps\MSTeams_26304.1201.5310.7985_x64__8wekyb3d8bbwe\ms-teams.exe",
            &|root| {
                assert!(root.ends_with("8wekyb3d8bbwe"));
                Some(TEAMS.into())
            },
        );
        assert_eq!(id.as_deref(), Some("MSTeams_8wekyb3d8bbwe!MSTeams"));
    }

    #[test]
    fn handles_subfolder_executables_and_other_paths() {
        let manifest = r#"<Application Id="Claude" Executable="app\Claude.exe" EntryPoint="Windows.FullTrustApplication">
                          <Application Id="SshProxy" Executable="app\resources\claude-ssh-proxy.exe">"#;
        let id = packaged_app_id_with(
            r"C:\Program Files\WindowsApps\Claude_5.11492.0.0_x64__pzs8sxrjxfjjc\app\claude.exe",
            &|_| Some(manifest.into()),
        );
        assert_eq!(id.as_deref(), Some("Claude_pzs8sxrjxfjjc!Claude"));

        let never = |_: &str| -> Option<String> { panic!("must not read") };
        assert_eq!(
            packaged_app_id_with(r"C:\Windows\notepad.exe", &never),
            None
        );
        // Unreadable manifest or unknown executable -> None, not a guess.
        assert_eq!(
            packaged_app_id_with(r"C:\Program Files\WindowsApps\A_1_x64__pub\x.exe", &|_| {
                None
            }),
            None
        );
        assert_eq!(
            packaged_app_id_with(r"C:\Program Files\WindowsApps\A_1_x64__pub\x.exe", &|_| {
                Some(manifest.into())
            }),
            None
        );
    }

    #[test]
    fn manifest_entries_inside_xml_comments_are_ignored() {
        let manifest = r#"<!-- <Application Id="Fake" Executable="app\x.exe" EntryPoint="Windows.FullTrustApplication"> -->
                          <Application Id="Real" Executable="app\x.exe">"#;
        let id = packaged_app_id_with(
            r"C:\Program Files\WindowsApps\A_1_x64__pub\app\x.exe",
            &|_| Some(manifest.into()),
        );
        assert_eq!(id.as_deref(), Some("A_pub!Real"));
        assert!(pick_manifest_application("<!-- unfinished", "x.exe").is_none());
    }

    #[test]
    fn rejects_unsafe_ids() {
        for bad in ["", "NoBang", "A!B C", "A!B&calc", "A!B\"", r"..\x!y"] {
            assert!(launch_packaged(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn packaged_app_id_handles_non_ascii_prefix_without_panicking() {
        let id = packaged_app_id_with(
            r"C:\Users\İsmail\WindowsApps\MSTeams_26304.1201.5310.7985_x64__8wekyb3d8bbwe\ms-teams.exe",
            &|_| panic!("must not read a manifest outside the package root"),
        );
        assert!(id.is_none());
        assert!(!is_packaged_path(r"C:\WindowsApps\..\fake\app.exe"));
        assert!(is_packaged_path(r"D:\WindowsApps\A_1_x64__pub\x.exe"));
    }

    #[cfg(windows)]
    #[test]
    fn workspace_and_screen_coordinates_round_trip_with_top_or_left_taskbar() {
        let screen = Rect {
            x: 100,
            y: 80,
            width: 800,
            height: 600,
        };
        for offset in [(0, 0), (0, 40), (64, 0)] {
            let ws = control::screen_to_workspace(screen, offset);
            assert_eq!((ws.x, ws.y), (screen.x - offset.0, screen.y - offset.1));
            assert_eq!(control::workspace_to_screen(ws, offset), screen);
        }
    }

    #[cfg(windows)]
    #[test]
    fn running_process_names_includes_current_process() {
        let current = std::env::current_exe()
            .unwrap()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_lowercase();
        let names = running_process_names().expect("snapshot running process names");
        assert!(
            names.iter().any(|n| n.eq_ignore_ascii_case(&current)),
            "expected {current} in running process names"
        );
    }

    #[cfg(windows)]
    #[test]
    fn other_desktop_window_enumeration_does_not_fail() {
        let windows = enumerate_other_desktop_windows().expect("enumerate other desktops");
        // Every window returned must be a real, titled, non-UWP-frame window.
        for w in &windows {
            assert!(!w.title.trim().is_empty());
            assert_ne!(w.class_name, "ApplicationFrameWindow");
            assert_ne!(w.class_name, "Windows.UI.Core.CoreWindow");
        }
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "manual probe: move a window to another virtual desktop, then run with -- --ignored --nocapture"]
    fn real_other_desktop_windows() {
        let windows = enumerate_other_desktop_windows().expect("enumerate other desktops");
        println!("{} window(s) on other virtual desktops:", windows.len());
        for w in windows {
            println!(
                "  hwnd={:#x} pid={} class={:?} exe={:?} title={:?}",
                w.hwnd, w.process_id, w.class_name, w.executable_path, w.title
            );
        }
    }
}
