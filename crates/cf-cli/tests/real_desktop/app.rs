//! The disposable programs. Which one a copy of this test is, and how it
//! behaves, follows from its file name. Like many real programs they don't
//! remember where they were: Windows chooses the first place.

use std::ptr::{null, null_mut};
use std::time::Duration;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::CreateSolidBrush;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::desk;

pub const CLASS: &str = "DisposableDeskWindow";

/// Asks a program that runs only once for another window.
const ANOTHER_WINDOW: u32 = WM_APP + 1;

pub struct App {
    /// File name without `.exe`; ContextFlow's id for the program.
    pub id: &'static str,
    /// One window per title, all in one process.
    pub titles: &'static [&'static str],
    /// How long it takes to show its first window.
    pub first_ms: u64,
    /// How long each further window takes after the one before.
    /// A `slow.txt` beside the program, holding a number, replaces it.
    pub next_ms: u64,
    color: u32,
    /// Only windows of this class: some programs have others that aren't theirs
    /// to the user (the taskbar belongs to Explorer).
    pub class: &'static str,
}

impl App {
    /// A program that is on the machine already.
    pub const fn installed(id: &'static str, class: &'static str) -> Self {
        App {
            id,
            titles: &[],
            first_ms: 0,
            next_ms: 0,
            color: 0,
            class,
        }
    }
}

/// An ordinary program, one with two windows, and one that is slow to appear.
pub const DESK: [App; 3] = [
    App {
        id: "amberdesk",
        titles: &["Amber Desk"],
        first_ms: 0,
        next_ms: 0,
        color: 0x0066_BBFF,
        class: CLASS,
    },
    App {
        id: "birchnotes",
        titles: &["Birch Notes - Plan", "Birch Notes - Ideas"],
        first_ms: 0,
        next_ms: 400,
        color: 0x0099_CC99,
        class: CLASS,
    },
    App {
        id: "cedarboard",
        titles: &["Cedar Board"],
        first_ms: 3000,
        next_ms: 0,
        color: 0x00CC_9966,
        class: CLASS,
    },
];

/// One window per start, titled by its first argument; for the cases where the
/// same program was started more than once.
///
/// A `single.txt` beside it makes it a program that runs only once: a second
/// start ends at once, after asking the first for another window if the file
/// says `window`.
pub const TWICE: App = App {
    id: "dovepad",
    titles: &["Dove Pad"],
    first_ms: 0,
    next_ms: 0,
    color: 0x00CC_99CC,
    class: CLASS,
};

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// If this copy is named after one of the programs, be it until its windows
/// are closed.
pub fn run_as_test_window() -> bool {
    let exe = std::env::current_exe().unwrap_or_default();
    let stem = exe.file_stem().unwrap_or_default().to_string_lossy();
    let Some(app) = DESK.iter().chain([&TWICE]).find(|a| a.id == stem) else {
        return false;
    };
    if let Ok(how) = std::fs::read_to_string(exe.with_file_name("single.txt")) {
        if let Some(first) = desk::look(&[app]).first() {
            if how.trim() == "window" {
                // SAFETY: posting to a window that is gone fails harmlessly.
                unsafe { PostMessageW(first.hwnd as HWND, ANOTHER_WINDOW, 0, 0) };
            }
            return true;
        }
    }
    let next_ms = std::fs::read_to_string(exe.with_file_name("slow.txt"))
        .ok()
        .and_then(|ms| ms.trim().parse().ok())
        .unwrap_or(app.next_ms);
    cf_windows::init_dpi_awareness();
    std::thread::sleep(Duration::from_millis(app.first_ms));
    // SAFETY: standard window creation and message loop on this thread.
    unsafe {
        let class = wide(CLASS);
        let instance = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(window_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: null_mut(),
            hCursor: null_mut(),
            hbrBackground: CreateSolidBrush(app.color),
            lpszMenuName: null(),
            lpszClassName: class.as_ptr(),
        };
        RegisterClassW(&wc);
        let first_title = std::env::args().nth(1);
        open(first_title.as_deref().unwrap_or(app.titles[0]));
        let mut rest = app.titles[1..].iter();
        if app.titles.len() > 1 {
            SetTimer(null_mut(), 0, next_ms as u32, None);
        }
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if msg.message == WM_TIMER && msg.hwnd.is_null() {
                match rest.next() {
                    Some(title) => drop(open(title)),
                    None => drop(KillTimer(null_mut(), msg.wParam)),
                }
                continue;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    true
}

unsafe fn open(title: &str) -> HWND {
    CreateWindowExW(
        0,
        wide(CLASS).as_ptr(),
        wide(title).as_ptr(),
        WS_OVERLAPPEDWINDOW | WS_VISIBLE,
        CW_USEDEFAULT,
        CW_USEDEFAULT,
        420,
        300,
        null_mut(),
        null_mut(),
        GetModuleHandleW(null()),
        null(),
    )
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == ANOTHER_WINDOW {
        open(TWICE.titles[0]);
        return 0;
    }
    if msg == WM_DESTROY {
        // The last window closes the program.
        let class = wide(CLASS);
        let mut other = null_mut();
        loop {
            other = FindWindowExW(null_mut(), other, class.as_ptr(), null());
            if other.is_null() {
                PostQuitMessage(0);
                break;
            }
            let mut pid = 0;
            GetWindowThreadProcessId(other, &mut pid);
            if other != hwnd && pid == std::process::id() {
                break;
            }
        }
        return 0;
    }
    DefWindowProcW(hwnd, msg, w, l)
}
