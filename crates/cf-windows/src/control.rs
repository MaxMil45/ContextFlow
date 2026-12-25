//! Window control: placing windows and showing message boxes (Windows only).

use crate::text::wide;
use std::mem::{size_of, zeroed};

use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromRect, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowLongPtrW, GetWindowPlacement, GetWindowRect,
    GetWindowThreadProcessId, IsHungAppWindow, IsIconic, IsWindow, IsWindowVisible, IsZoomed,
    MessageBoxW, SetForegroundWindow, SetWindowPlacement, SetWindowPos, ShowWindow,
    ShowWindowAsync, GWL_EXSTYLE, HWND_NOTOPMOST, HWND_TOP, HWND_TOPMOST, MB_ICONINFORMATION,
    MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SW_RESTORE, SW_SHOWMAXIMIZED, SW_SHOWMINNOACTIVE, SW_SHOWNOACTIVATE, SW_SHOWNORMAL,
    WINDOWPLACEMENT, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};

use cf_core::{DisplayState, Rect};

/// Offset from a monitor's screen coordinates to its workspace coordinates
/// (`SetWindowPlacement` / `GetWindowPlacement` use workspace coordinates for
/// ordinary windows, shifted by a top or left taskbar; a bottom taskbar is 0,0).
pub(crate) fn monitor_workspace_offset(mi: &MONITORINFO) -> (i32, i32) {
    (
        mi.rcWork.left.saturating_sub(mi.rcMonitor.left),
        mi.rcWork.top.saturating_sub(mi.rcMonitor.top),
    )
}

pub(crate) fn workspace_to_screen(rect: Rect, offset: (i32, i32)) -> Rect {
    Rect {
        x: rect.x.saturating_add(offset.0),
        y: rect.y.saturating_add(offset.1),
        ..rect
    }
}

pub(crate) fn screen_to_workspace(rect: Rect, offset: (i32, i32)) -> Rect {
    Rect {
        x: rect.x.saturating_sub(offset.0),
        y: rect.y.saturating_sub(offset.1),
        ..rect
    }
}

unsafe fn target_workspace_rect(hwnd: HWND, rect: Rect, screen_target: &RECT) -> RECT {
    let is_tool = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_TOOLWINDOW as isize != 0;
    let placed = if is_tool {
        rect
    } else {
        let mon = MonitorFromRect(screen_target, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(mon, &mut mi) != 0 {
            screen_to_workspace(rect, monitor_workspace_offset(&mi))
        } else {
            rect
        }
    };
    RECT {
        left: placed.x,
        top: placed.y,
        right: placed.x.saturating_add(placed.width),
        bottom: placed.y.saturating_add(placed.height),
    }
}
fn rects_equal(a: &RECT, b: &RECT) -> bool {
    a.left == b.left && a.top == b.top && a.right == b.right && a.bottom == b.bottom
}

/// Whether `hwnd` is already in `state` at `target` (and `screen_target` when
/// normal) on the target monitor. Checking this before `SetWindowPlacement`
/// avoids synchronous UI-thread IPC on windows that have not moved.
unsafe fn already_placed(
    hwnd: HWND,
    target: &RECT,
    screen_target: &RECT,
    state: DisplayState,
    other_monitor: bool,
) -> bool {
    if other_monitor {
        return false;
    }
    let cur_state = if IsIconic(hwnd) != 0 {
        DisplayState::Minimized
    } else if IsZoomed(hwnd) != 0 {
        DisplayState::Maximized
    } else {
        DisplayState::Normal
    };
    if cur_state != state {
        return false;
    }
    let mut cur: WINDOWPLACEMENT = zeroed();
    cur.length = size_of::<WINDOWPLACEMENT>() as u32;
    if GetWindowPlacement(hwnd, &mut cur) == 0 || !rects_equal(&cur.rcNormalPosition, target) {
        return false;
    }
    if state == DisplayState::Normal {
        let mut live: RECT = zeroed();
        if GetWindowRect(hwnd, &mut live) == 0 || !rects_equal(&live, screen_target) {
            return false;
        }
    }
    true
}

/// Whether `hwnd` still refers to an existing window that is shown.
pub fn is_visible_window(hwnd: isize) -> bool {
    // SAFETY: plain Win32 query; invalid handles return 0.
    unsafe { IsWindowVisible(hwnd as HWND) != 0 }
}

/// Put `hwnd` in `rect` with `state`, updating its normal (restored)
/// rectangle (the one the window returns to when un-maximized).
///
/// A window that is already maximized or minimized can't be moved to another
/// monitor in one `SetWindowPlacement` call: Windows only updates the position
/// it will return to and leaves it maximized where it is. Browsers open new
/// windows maximized on the monitor last used, so that would put every window
/// on one screen. Such a window is first restored onto the target monitor,
/// placed again (its size may have been rescaled if that monitor has a
/// different DPI), and only then maximized or minimized.
pub fn place_window(hwnd: isize, rect: Rect, state: DisplayState) -> std::io::Result<()> {
    place_window_inner(hwnd, rect, state, false).map(|_| ())
}

/// Like [`place_window`], without activating normal or minimized windows, and
/// reporting whether the window actually moved or changed state (`Ok(false)`
/// when it was already in place).
pub fn place_window_quiet(hwnd: isize, rect: Rect, state: DisplayState) -> std::io::Result<bool> {
    place_window_inner(hwnd, rect, state, true)
}

fn place_window_inner(
    hwnd: isize,
    rect: Rect,
    state: DisplayState,
    no_activate: bool,
) -> std::io::Result<bool> {
    unsafe {
        let hwnd = hwnd as HWND;
        if IsWindow(hwnd) == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "the window no longer exists",
            ));
        }
        let screen_target = RECT {
            left: rect.x,
            top: rect.y,
            right: rect.x.saturating_add(rect.width),
            bottom: rect.y.saturating_add(rect.height),
        };
        let target = target_workspace_rect(hwnd, rect, &screen_target);
        let final_cmd = match state {
            DisplayState::Normal if no_activate => SW_SHOWNOACTIVATE,
            DisplayState::Normal => SW_SHOWNORMAL,
            DisplayState::Maximized => SW_SHOWMAXIMIZED,
            DisplayState::Minimized => SW_SHOWMINNOACTIVE,
        } as u32;

        let other_monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)
            != MonitorFromRect(&screen_target, MONITOR_DEFAULTTONEAREST);
        if already_placed(hwnd, &target, &screen_target, state, other_monitor) {
            return Ok(false);
        }
        // Don't block the entire restore on a hung window's message loop.
        if IsHungAppWindow(hwnd) != 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "the window is not responding",
            ));
        }

        let not_normal = IsZoomed(hwnd) != 0 || IsIconic(hwnd) != 0;
        if not_normal && (other_monitor || state == DisplayState::Normal) {
            // Restore it onto the target monitor first; twice, because crossing
            // to a monitor with another DPI makes the window rescale itself.
            for _ in 0..2 {
                set_placement(hwnd, &target, SW_SHOWNOACTIVATE as u32)?;
            }
        }
        set_placement(hwnd, &target, final_cmd)?;
        // A normal window that just crossed to a monitor with another DPI may
        // have resized itself; put it back to the saved size.
        if state == DisplayState::Normal && other_monitor {
            set_placement(hwnd, &target, final_cmd)?;
        }
    }
    Ok(true)
}

/// Minimize `hwnd` without activating another window. The request is posted, so
/// a window that is not responding can't hold the switch up. Unlike
/// `place_window`, Windows remembers that it was maximized. A window of a
/// program running as administrator refuses it: `false`.
pub fn minimize_window(hwnd: isize) -> bool {
    // SAFETY: plain Win32 call; a stale handle just fails.
    unsafe { ShowWindowAsync(hwnd as HWND, SW_SHOWMINNOACTIVE) != 0 }
}

/// Bring a minimized window back, maximized if it was. Not posted: a placement
/// that follows must come after it.
pub fn unminimize_window(hwnd: isize) -> bool {
    let window = hwnd as HWND;
    // SAFETY: plain Win32 calls; a stale handle just fails.
    unsafe {
        if IsWindow(window) == 0 || IsIconic(window) == 0 || IsHungAppWindow(window) != 0 {
            return false;
        }
        ShowWindow(window, SW_RESTORE);
        IsIconic(window) == 0
    }
}

/// Put `hwnd` above the other windows without activating it. Raising a series
/// of windows from the bottom of a saved stack to its top rebuilds that stack.
///
/// A plain "move to the top" (`HWND_TOP`) is quietly ignored by Windows for a
/// window of another program that is not in front: it returns success and
/// nothing moves, so an app that was already open stayed under a window
/// (Steam's, say) it should have been above. Making the window top-most and
/// at once ordinary again does move it to the top of the ordinary windows,
/// with no activation and no flicker. A window that is top-most on purpose
/// (an always-on-top tool) is left top-most: it is only moved to the top.
pub fn raise_window(hwnd: isize) -> std::io::Result<()> {
    let window = hwnd as HWND;
    // `SWP_ASYNCWINDOWPOS` posts the z-order change to the target window's
    // thread without blocking our restore thread on a busy UI loop.
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
    // SAFETY: plain Win32 calls; a stale handle just fails.
    unsafe {
        if IsWindow(window) == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "the window no longer exists",
            ));
        }
        if IsHungAppWindow(window) != 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "the window is not responding",
            ));
        }
        let top_most_on_purpose =
            GetWindowLongPtrW(window, GWL_EXSTYLE) & WS_EX_TOPMOST as isize != 0;
        if top_most_on_purpose {
            if SetWindowPos(window, HWND_TOP, 0, 0, 0, 0, flags) == 0 {
                return Err(std::io::Error::last_os_error());
            }
            return Ok(());
        }
        if SetWindowPos(window, HWND_TOPMOST, 0, 0, 0, 0, flags) == 0 {
            return Err(std::io::Error::last_os_error());
        }
        // Back to an ordinary window: at the top of the ordinary ones.
        if SetWindowPos(window, HWND_NOTOPMOST, 0, 0, 0, 0, flags) == 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Give `hwnd` the keyboard focus. Windows only lets the program the user is
/// working in take the focus, and a switch can start from a program that is
/// not in front (the tray app after its picker closed, say). When the plain
/// call is refused, the calling thread joins the input queue of the window in
/// front for the moment of the call, which Windows treats as the same user
/// action, unless that window is not responding (then nothing is joined).
/// Returns whether the window ended up in front.
pub fn focus_window(hwnd: isize) -> bool {
    let target = hwnd as HWND;
    // SAFETY: plain Win32 calls; stale handles just fail.
    unsafe {
        if IsWindow(target) == 0 || IsIconic(target) != 0 {
            return false;
        }
        if SetForegroundWindow(target) != 0 {
            return true;
        }
        let front = GetForegroundWindow();
        let front_thread = if front.is_null() {
            0
        } else {
            GetWindowThreadProcessId(front, std::ptr::null_mut())
        };
        let ours = GetCurrentThreadId();
        // Joining the input queue of a program that is not answering can hang
        // this thread too, so a hung window in front is left alone.
        if front_thread == 0 || front_thread == ours || IsHungAppWindow(front) != 0 {
            return false;
        }
        if AttachThreadInput(ours, front_thread, 1) == 0 {
            return false;
        }
        let done = SetForegroundWindow(target) != 0;
        AttachThreadInput(ours, front_thread, 0);
        done
    }
}

unsafe fn set_placement(hwnd: HWND, rect: &RECT, show_cmd: u32) -> std::io::Result<()> {
    let mut wp: WINDOWPLACEMENT = zeroed();
    wp.length = size_of::<WINDOWPLACEMENT>() as u32;
    wp.showCmd = show_cmd;
    wp.rcNormalPosition = *rect;
    if SetWindowPlacement(hwnd, &wp) == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// Show a modal message box (used by the windowless launcher to report problems).
pub fn message_box(title: &str, text: &str, warning: bool) {
    let (t, x) = (wide(title), wide(text));
    let icon = if warning {
        MB_ICONWARNING
    } else {
        MB_ICONINFORMATION
    };
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            x.as_ptr(),
            t.as_ptr(),
            MB_OK | icon | MB_SETFOREGROUND,
        );
    }
}
