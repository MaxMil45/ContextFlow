use crate::text::from_wide;
use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::{size_of, zeroed};

use windows_sys::Win32::Foundation::{
    CloseHandle, BOOL, ERROR_INSUFFICIENT_BUFFER, HWND, LPARAM, RECT,
};
use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromRect, MonitorFromWindow, HDC, HMONITOR,
    MONITORINFO, MONITORINFOEXW, MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForMonitor, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    MDT_EFFECTIVE_DPI,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindow, GetWindowLongPtrW, GetWindowPlacement, GetWindowRect,
    GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
    IsZoomed, GWL_EXSTYLE, GW_OWNER, WINDOWPLACEMENT, WS_EX_TOOLWINDOW,
};

use cf_core::{DisplayState, MonitorInfo, Rect};

use crate::{DiscoveredWindow, Result};

const MONITORINFOF_PRIMARY: u32 = 1;
const DWM_CLOAKED_SHELL: u32 = 2;

pub fn init_dpi_awareness() {
    // Fails harmlessly if awareness was already set (e.g. by the app manifest).
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

fn rect_from(r: &RECT) -> Rect {
    Rect {
        x: r.left,
        y: r.top,
        width: r.right - r.left,
        height: r.bottom - r.top,
    }
}

unsafe extern "system" fn collect_hwnd(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let handles = &mut *(lparam as *mut Vec<HWND>);
    handles.push(hwnd);
    1
}

pub(crate) unsafe fn cloaked_reason(hwnd: HWND) -> u32 {
    let mut cloaked: u32 = 0;
    let hr = DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED as _,
        &mut cloaked as *mut u32 as *mut c_void,
        size_of::<u32>() as u32,
    );
    if hr >= 0 {
        cloaked
    } else {
        0
    }
}

unsafe fn is_cloaked(hwnd: HWND) -> bool {
    cloaked_reason(hwnd) != 0
}

unsafe fn window_text(hwnd: HWND) -> String {
    let len = GetWindowTextLengthW(hwnd);
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; len as usize + 1];
    let copied = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    from_wide(&buf[..copied.max(0) as usize])
}

pub fn window_title(hwnd: isize) -> String {
    unsafe { window_text(hwnd as HWND) }
}

unsafe fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    from_wide(&buf[..n.max(0) as usize])
}

unsafe fn process_image_path(pid: u32) -> Option<String> {
    let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if handle.is_null() {
        return None; // e.g. elevated or protected process
    }
    // Fast stack buffer covers >99.9% of paths with zero heap allocation; fall
    // back to a 32 KiB heap buffer only for extended-length paths.
    let mut stack = [0u16; 512];
    let mut size = stack.len() as u32;
    if QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, stack.as_mut_ptr(), &mut size) != 0 {
        CloseHandle(handle);
        return Some(from_wide(&stack[..size as usize]));
    }
    let out = if std::io::Error::last_os_error().raw_os_error()
        == Some(ERROR_INSUFFICIENT_BUFFER as i32)
    {
        let mut buf = vec![0u16; 32_768];
        let mut big = buf.len() as u32;
        (QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut big) != 0)
            .then(|| from_wide(&buf[..big as usize]))
    } else {
        None
    };
    CloseHandle(handle);
    out
}

unsafe fn monitor_device_name(hmon: HMONITOR) -> Option<(String, MONITORINFO)> {
    let mut info: MONITORINFOEXW = zeroed();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(hmon, &mut info as *mut MONITORINFOEXW as *mut MONITORINFO) == 0 {
        return None;
    }
    Some((from_wide(&info.szDevice), info.monitorInfo))
}

unsafe fn build_discovered_window(
    hwnd: HWND,
    title: String,
    class: String,
    paths: &mut HashMap<u32, Option<String>>,
) -> Option<DiscoveredWindow> {
    let mut r: RECT = zeroed();
    if GetWindowRect(hwnd, &mut r) == 0 {
        return None;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if pid == 0 {
        return None;
    }
    let executable_path = paths
        .entry(pid)
        .or_insert_with(|| process_image_path(pid))
        .clone();

    let display_state = if IsIconic(hwnd) != 0 {
        DisplayState::Minimized
    } else if IsZoomed(hwnd) != 0 {
        DisplayState::Maximized
    } else {
        DisplayState::Normal
    };

    // For maximized/minimized windows store the *restored* rectangle in
    // screen coordinates, so restoring can place the window and then
    // maximize/minimize it correctly even with a top or left taskbar.
    // For minimized windows (whose live rect is at -32000,-32000), resolve
    // the monitor from `rcNormalPosition` so we get the right display and
    // taskbar workspace offset.
    let mut rect = rect_from(&r);
    let mut mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    if display_state != DisplayState::Normal {
        let mut wp: WINDOWPLACEMENT = zeroed();
        wp.length = size_of::<WINDOWPLACEMENT>() as u32;
        if GetWindowPlacement(hwnd, &mut wp) != 0 {
            let normal = rect_from(&wp.rcNormalPosition);
            if normal.width > 0 && normal.height > 0 {
                if display_state == DisplayState::Minimized {
                    mon = MonitorFromRect(&wp.rcNormalPosition, MONITOR_DEFAULTTONEAREST);
                }
                let monitor = monitor_device_name(mon);
                let is_tool = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_TOOLWINDOW as isize != 0;
                rect = if is_tool {
                    normal
                } else if let Some((_, mi)) = &monitor {
                    crate::control::workspace_to_screen(
                        normal,
                        crate::control::monitor_workspace_offset(mi),
                    )
                } else {
                    normal
                };
                return Some(DiscoveredWindow {
                    hwnd: hwnd as isize,
                    process_id: pid,
                    executable_path,
                    title,
                    class_name: class,
                    rect,
                    display_state,
                    monitor_id: monitor.map(|(name, _)| name),
                });
            }
        }
    }
    let monitor_id = monitor_device_name(mon).map(|(name, _)| name);

    Some(DiscoveredWindow {
        hwnd: hwnd as isize,
        process_id: pid,
        executable_path,
        title,
        class_name: class,
        rect,
        display_state,
        monitor_id,
    })
}

pub fn enumerate_windows() -> Result<Vec<DiscoveredWindow>> {
    let mut handles: Vec<HWND> = Vec::new();
    unsafe {
        if EnumWindows(Some(collect_hwnd), &mut handles as *mut Vec<HWND> as LPARAM) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
    }

    let mut out = Vec::new();
    let mut paths = HashMap::new();
    for hwnd in handles {
        unsafe {
            // User-facing top-level windows only: visible, unowned, not cloaked
            // (hidden UWP frames / other virtual desktops), with a title.
            if IsWindowVisible(hwnd) == 0
                || !GetWindow(hwnd, GW_OWNER).is_null()
                || is_cloaked(hwnd)
            {
                continue;
            }
            let title = window_text(hwnd);
            if title.trim().is_empty() {
                continue;
            }
            // The desktop itself ("Program Manager") is not a window to restore.
            let class = class_name(hwnd);
            if class == "Progman" || class == "WorkerW" {
                continue;
            }
            if let Some(win) = build_discovered_window(hwnd, title, class, &mut paths) {
                out.push(win);
            }
        }
    }
    Ok(out)
}

/// Top-level windows that are open on another Windows virtual desktop.
///
/// Only shell-cloaked (`DWM_CLOAKED_SHELL`), non-UWP-frame windows that
/// `IVirtualDesktopManager::IsWindowOnCurrentVirtualDesktop` explicitly
/// confirms are off the current desktop are returned, so suspended Store frames
/// and untracked windows never produce false positives.
pub fn enumerate_other_desktop_windows() -> Result<Vec<DiscoveredWindow>> {
    let mut handles: Vec<HWND> = Vec::new();
    unsafe {
        if EnumWindows(Some(collect_hwnd), &mut handles as *mut Vec<HWND> as LPARAM) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
    }

    let mut candidates: Vec<(HWND, String, String)> = Vec::new();
    for hwnd in handles {
        unsafe {
            if IsWindowVisible(hwnd) == 0
                || !GetWindow(hwnd, GW_OWNER).is_null()
                || cloaked_reason(hwnd) != DWM_CLOAKED_SHELL
            {
                continue;
            }
            let title = window_text(hwnd);
            if title.trim().is_empty() {
                continue;
            }
            let class = class_name(hwnd);
            if matches!(
                class.as_str(),
                "Progman" | "WorkerW" | "ApplicationFrameWindow" | "Windows.UI.Core.CoreWindow"
            ) {
                continue;
            }
            candidates.push((hwnd, title, class));
        }
    }
    if candidates.is_empty() {
        return Ok(Vec::new());
    }

    let raw_handles: Vec<isize> = candidates.iter().map(|(h, _, _)| *h as isize).collect();
    let other_desktop = crate::vdesktop::filter_other_desktop(raw_handles);
    if other_desktop.is_empty() {
        return Ok(Vec::new());
    }

    let mut out = Vec::new();
    let mut paths = HashMap::new();
    for (hwnd, title, class) in candidates {
        if !other_desktop.contains(&(hwnd as isize)) {
            continue;
        }
        if let Some(win) = unsafe { build_discovered_window(hwnd, title, class, &mut paths) } {
            out.push(win);
        }
    }
    Ok(out)
}

unsafe extern "system" fn collect_monitor(
    hmon: HMONITOR,
    _hdc: HDC,
    _clip: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let monitors = &mut *(lparam as *mut Vec<HMONITOR>);
    monitors.push(hmon);
    1
}

pub fn enumerate_monitors() -> Result<Vec<MonitorInfo>> {
    let mut handles: Vec<HMONITOR> = Vec::new();
    unsafe {
        if EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(collect_monitor),
            &mut handles as *mut Vec<HMONITOR> as LPARAM,
        ) == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
    }

    let mut out = Vec::new();
    for hmon in handles {
        unsafe {
            let Some((id, info)) = monitor_device_name(hmon) else {
                continue;
            };
            let (mut dpi_x, mut dpi_y) = (0u32, 0u32);
            let dpi = (GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) >= 0)
                .then_some(dpi_x);
            out.push(MonitorInfo {
                id,
                primary: info.dwFlags & MONITORINFOF_PRIMARY != 0,
                rect: rect_from(&info.rcMonitor),
                work_area: rect_from(&info.rcWork),
                dpi,
            });
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}
