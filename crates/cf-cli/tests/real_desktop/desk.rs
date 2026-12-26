//! The runner's desktop, read and changed with plain Win32 calls.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::ptr::null_mut;
use std::time::{Duration, Instant};

use cf_core::Rect;
use windows_sys::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromRect, MONITORINFO, MONITORINFOEXW, MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::StationsAndDesktops::{
    GetProcessWindowStation, GetThreadDesktop, GetUserObjectInformationW, UOI_NAME,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::app::App;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Normal,
    Maximized,
    Minimized,
}

/// One open window.
#[derive(Debug, Clone)]
pub struct Seen {
    pub hwnd: isize,
    pub app: String,
    pub title: String,
    pub class: String,
    pub rect: Rect,
    /// Where it goes back to when it is no longer maximized or minimized.
    pub normal: Rect,
    pub state: State,
    pub screen: String,
}

impl Seen {
    pub fn identity(&self) -> (&str, &str, &str) {
        (&self.app, &self.title, &self.class)
    }
}

fn text(buf: &[u16], len: i32) -> String {
    String::from_utf16_lossy(&buf[..len.max(0) as usize])
}

fn rect(r: &RECT) -> Rect {
    Rect {
        x: r.left,
        y: r.top,
        width: r.right - r.left,
        height: r.bottom - r.top,
    }
}

unsafe extern "system" fn collect(hwnd: HWND, out: LPARAM) -> BOOL {
    (*(out as *mut Vec<HWND>)).push(hwnd);
    1
}

fn exe_of(pid: u32) -> Option<PathBuf> {
    // SAFETY: the handle is checked and closed; the buffer length is passed.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(process, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(process);
        (ok != 0).then(|| PathBuf::from(text(&buf, len as i32)))
    }
}

/// Every visible top-level window of `apps`, with or without a title.
pub fn look(apps: &[&App]) -> Vec<Seen> {
    let mut handles: Vec<HWND> = Vec::new();
    let mut out = Vec::new();
    // SAFETY: plain queries; a window that is gone returns zeros.
    unsafe {
        EnumWindows(Some(collect), &mut handles as *mut Vec<HWND> as LPARAM);
        for hwnd in handles {
            if IsWindowVisible(hwnd) == 0 {
                continue;
            }
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            let Some(exe) = exe_of(pid) else { continue };
            let app = exe.file_stem().unwrap_or_default().to_string_lossy();
            let app = app.to_lowercase();
            let mut buf = [0u16; 256];
            let title = {
                let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), 256);
                text(&buf, n)
            };
            let n = GetClassNameW(hwnd, buf.as_mut_ptr(), 256);
            let class = text(&buf, n);
            if !apps.iter().any(|a| a.id == app && a.class == class) {
                continue;
            }
            let mut live: RECT = std::mem::zeroed();
            GetWindowRect(hwnd, &mut live);
            let mut wp: WINDOWPLACEMENT = std::mem::zeroed();
            wp.length = size_of::<WINDOWPLACEMENT>() as u32;
            GetWindowPlacement(hwnd, &mut wp);
            let state = if IsIconic(hwnd) != 0 {
                State::Minimized
            } else if IsZoomed(hwnd) != 0 {
                State::Maximized
            } else {
                State::Normal
            };
            // A minimized window is parked far outside every screen.
            let on = if state == State::Minimized {
                &wp.rcNormalPosition
            } else {
                &live
            };
            let mut info: MONITORINFOEXW = std::mem::zeroed();
            info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            GetMonitorInfoW(
                MonitorFromRect(on, MONITOR_DEFAULTTONEAREST),
                &mut info as *mut MONITORINFOEXW as *mut MONITORINFO,
            );
            let end = info.szDevice.iter().position(|&c| c == 0).unwrap_or(0);
            out.push(Seen {
                hwnd: hwnd as isize,
                app,
                title,
                class,
                rect: rect(&live),
                normal: rect(&wp.rcNormalPosition),
                state,
                screen: text(&info.szDevice, end as i32),
            });
        }
    }
    out
}

/// Processes of `apps`, including any that have no window (yet).
pub fn processes(apps: &[&App]) -> usize {
    let named = |name: &str| {
        let name = name.to_lowercase();
        apps.iter()
            .any(|a| a.id == name.strip_suffix(".exe").unwrap_or(&name))
    };
    cf_windows::list_processes()
        .expect("list processes")
        .iter()
        .filter(|p| named(&p.name))
        .count()
}

/// Look until `done`, for at most 20 seconds; the last look either way.
fn look_until(apps: &[&App], done: impl Fn(&[Seen]) -> bool) -> Vec<Seen> {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        let seen = look(apps);
        if done(&seen) || Instant::now() >= end {
            return seen;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// [`look_until`], where not getting there is an error.
pub fn wait_until(apps: &[&App], done: impl Fn(&[Seen]) -> bool) -> Result<(), String> {
    let seen = look_until(apps, &done);
    if done(&seen) {
        Ok(())
    } else {
        Err(format!("still {} windows open after 20 s", seen.len()))
    }
}

/// Start each of `apps` once and wait for all their windows.
pub fn open(apps: &[&App], exe: impl Fn(&App) -> PathBuf) -> Result<Vec<Seen>, String> {
    let before = look(apps).len();
    for app in apps {
        start(&exe(app), &[])?;
    }
    let want = before + apps.iter().map(|a| a.titles.len()).sum::<usize>();
    let seen = look_until(apps, |s| s.len() == want);
    if seen.len() == want {
        Ok(seen)
    } else {
        Err(format!("{} windows opened, expected {want}", seen.len()))
    }
}

pub fn start(exe: &Path, args: &[&str]) -> Result<(), String> {
    let mut start = Command::new(exe);
    start.args(args);
    // A command prompt that reads from nothing ends at once.
    let started = if exe.ends_with("cmd.exe") {
        cf_windows::spawn_in_new_console(&mut start)
    } else {
        start
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
    };
    started
        .map(drop)
        .map_err(|e| format!("could not start {}: {e}", exe.display()))
}

/// Start `app` once for each of `titles`, giving it that title, and wait for
/// all the windows.
pub fn open_copies(app: &App, exe: &Path, titles: &[&str]) -> Result<Vec<Seen>, String> {
    for title in titles {
        start(exe, &[title])?;
    }
    let seen = look_until(&[app], |s| s.len() == titles.len());
    if seen.len() == titles.len() {
        Ok(seen)
    } else {
        Err(format!(
            "{} windows opened, expected {}",
            seen.len(),
            titles.len()
        ))
    }
}

/// Close every window of `apps` as its X button does, and wait until the
/// programs are gone.
pub fn close(apps: &[&App]) -> Result<(), String> {
    let end = Instant::now() + Duration::from_secs(20);
    while processes(apps) > 0 {
        if Instant::now() >= end {
            return Err(format!("{} test programs did not close", processes(apps)));
        }
        for w in look(apps) {
            // SAFETY: posting to a window that is gone fails harmlessly.
            unsafe { PostMessageW(w.hwnd as HWND, WM_CLOSE, 0, 0) };
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

/// Close every window of `apps`, for programs that go on running without one.
pub fn close_windows(apps: &[&App]) -> Result<(), String> {
    for w in look(apps) {
        close_window(w.hwnd);
    }
    wait_until(apps, <[Seen]>::is_empty)?;
    // Some end only a moment later, and a start before that goes wrong.
    std::thread::sleep(Duration::from_millis(1500));
    Ok(())
}

/// Put a window somewhere, as a person dragging it would.
pub fn put(hwnd: isize, to: Rect, state: State) {
    // SAFETY: plain window calls on a window of a test program.
    unsafe {
        let hwnd = hwnd as HWND;
        ShowWindow(hwnd, SW_SHOWNORMAL);
        SetWindowPos(
            hwnd,
            null_mut(),
            to.x,
            to.y,
            to.width,
            to.height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
        match state {
            State::Normal => {}
            State::Maximized => drop(ShowWindow(hwnd, SW_SHOWMAXIMIZED)),
            State::Minimized => drop(ShowWindow(hwnd, SW_SHOWMINNOACTIVE)),
        }
    }
}

/// Wait for a window titled `title` of process `pid`; its handle.
pub fn wait_for_window(pid: u32, title: &str) -> Option<isize> {
    let end = Instant::now() + Duration::from_secs(60);
    while Instant::now() < end {
        let found = cf_windows::enumerate_windows()
            .unwrap_or_default()
            .into_iter()
            .find(|w| w.process_id == pid && w.title == title);
        if let Some(w) = found {
            return Some(w.hwnd);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    None
}

pub fn close_window(hwnd: isize) {
    // SAFETY: posting to a window that is gone fails harmlessly.
    unsafe { PostMessageW(hwnd as HWND, WM_CLOSE, 0, 0) };
}

/// Which session and desktop this runs on, for the report.
pub fn describe_session() -> String {
    // SAFETY: plain queries; buffer lengths are passed in bytes.
    unsafe {
        let name = |object| {
            let mut buf = [0u16; 128];
            let mut need = 0;
            GetUserObjectInformationW(object, UOI_NAME, buf.as_mut_ptr().cast(), 256, &mut need);
            let end = buf.iter().position(|&c| c == 0).unwrap_or(0);
            text(&buf, end as i32)
        };
        let mut session = 0;
        ProcessIdToSessionId(std::process::id(), &mut session);
        format!(
            "session {session}, desktop {}\\{}, locked: {}, remote: {}",
            name(GetProcessWindowStation()),
            name(GetThreadDesktop(GetCurrentThreadId())),
            cf_windows::is_workstation_locked(),
            cf_windows::is_remote_session(),
        )
    }
}

/// Save a picture of the whole screen. Only for people to look at.
pub fn picture(to: &Path) {
    let script = format!(
        "Add-Type -AssemblyName System.Windows.Forms,System.Drawing; \
         $b=[Windows.Forms.SystemInformation]::VirtualScreen; \
         $i=New-Object Drawing.Bitmap $b.Width,$b.Height; \
         [Drawing.Graphics]::FromImage($i).CopyFromScreen($b.Location,[Drawing.Point]::Empty,$b.Size); \
         $i.Save('{}')",
        to.display()
    );
    let mut cmd = Command::new("powershell");
    std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000); // no window
    match cmd.args(["-NoProfile", "-Command", &script]).status() {
        Ok(s) if s.success() => {}
        other => println!("no picture {}: {other:?}", to.display()),
    }
}
