//! Windows display-change, wake-from-sleep, and session-state listeners and queries.
//!
//! `WM_DISPLAYCHANGE` and `WM_POWERBROADCAST` are broadcast only to top-level
//! windows (never `HWND_MESSAGE` message-only windows), so this module creates
//! an invisible, non-activating tool window on a dedicated message-loop thread.

use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::JoinHandle;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::RemoteDesktop::{
    WTSRegisterSessionNotification, WTSUnRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION,
};
use windows_sys::Win32::System::StationsAndDesktops::{
    CloseDesktop, GetUserObjectInformationW, OpenInputDesktop, UOI_NAME,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetLastInputInfo, LASTINPUTINFO, VK_LBUTTON, VK_RBUTTON,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetGUIThreadInfo,
    GetMessageW, GetSystemMetrics, GetWindowLongPtrW, PostMessageW, PostQuitMessage,
    RegisterClassW, SetWindowLongPtrW, TranslateMessage, GUITHREADINFO, GUI_INMOVESIZE,
    GWLP_USERDATA, MSG, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND, SM_REMOTECONTROL,
    SM_REMOTESESSION, WM_CLOSE, WM_DESTROY, WM_DISPLAYCHANGE, WM_NCDESTROY, WM_POWERBROADCAST,
    WM_WTSSESSION_CHANGE, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
    WTS_SESSION_LOCK, WTS_SESSION_UNLOCK,
};

use crate::text::wide;
use crate::DisplayEvent;

/// `DESKTOP_READOBJECTS` access right for `OpenInputDesktop`.
const DESKTOP_READOBJECTS: u32 = 0x0001;

struct WatcherContext {
    tx: mpsc::Sender<DisplayEvent>,
    locked: Arc<AtomicBool>,
}

/// Handle to the background display-event window. Dropping it closes the window
/// and stops the message-loop thread.
pub struct DisplayEventWatcher {
    hwnd: Arc<AtomicIsize>,
    locked: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl DisplayEventWatcher {
    /// Whether the watcher last observed a session-lock event. Combined with
    /// [`is_workstation_locked`] to catch locks that happened before startup too.
    pub fn is_session_locked(&self) -> bool {
        self.locked.load(Ordering::Relaxed) || is_workstation_locked()
    }

    /// Stop the hidden listener window and wait briefly for its thread to end.
    pub fn stop(mut self) {
        self.signal_close();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }

    fn signal_close(&self) {
        let raw = self.hwnd.swap(0, Ordering::SeqCst);
        if raw != 0 {
            // SAFETY: `WM_CLOSE` is safely queued to the window's thread.
            unsafe {
                PostMessageW(raw as HWND, WM_CLOSE, 0, 0);
            }
        }
    }
}

impl Drop for DisplayEventWatcher {
    fn drop(&mut self) {
        self.signal_close();
    }
}

/// Start listening for `WM_DISPLAYCHANGE`, wake from sleep (`WM_POWERBROADCAST`),
/// and lock/unlock (`WM_WTSSESSION_CHANGE`) on a background thread.
pub fn watch(tx: mpsc::Sender<DisplayEvent>) -> std::io::Result<DisplayEventWatcher> {
    let locked = Arc::new(AtomicBool::new(is_workstation_locked()));
    let hwnd_slot = Arc::new(AtomicIsize::new(0));
    let (ready_tx, ready_rx) = mpsc::sync_channel::<std::io::Result<isize>>(1);

    let thread_locked = locked.clone();
    let thread_hwnd = hwnd_slot.clone();
    let thread = std::thread::Builder::new()
        .name("cf-display-events".into())
        .spawn(move || {
            run_message_loop(tx, thread_locked, thread_hwnd, ready_tx);
        })?;

    match ready_rx.recv() {
        Ok(Ok(raw)) => {
            hwnd_slot.store(raw, Ordering::SeqCst);
            Ok(DisplayEventWatcher {
                hwnd: hwnd_slot,
                locked,
                thread: Some(thread),
            })
        }
        Ok(Err(e)) => Err(e),
        Err(_) => Err(std::io::Error::other("display watcher failed to start")),
    }
}

fn run_message_loop(
    tx: mpsc::Sender<DisplayEvent>,
    locked: Arc<AtomicBool>,
    hwnd_slot: Arc<AtomicIsize>,
    ready_tx: mpsc::SyncSender<std::io::Result<isize>>,
) {
    let class_name = wide("ContextFlowDisplayWatcher");
    unsafe {
        let hinstance = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance,
            lpszClassName: class_name.as_ptr(),
            ..zeroed()
        };
        // Ignore ERROR_CLASS_ALREADY_EXISTS if a second watcher is created in tests.
        RegisterClassW(&wc);

        // Hidden unowned top-level window (never shown, never in taskbar):
        // top-level is required to receive broadcast WM_DISPLAYCHANGE and
        // WM_POWERBROADCAST messages.
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class_name.as_ptr(),
            class_name.as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            hinstance,
            null(),
        );
        if hwnd.is_null() {
            let err = std::io::Error::last_os_error();
            let _ = ready_tx.send(Err(err));
            return;
        }
        // Attach context only after creation succeeds; WM_NCDESTROY frees it.
        let ctx = Box::new(WatcherContext { tx, locked });
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(ctx) as isize);
        let _ = WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION);
        hwnd_slot.store(hwnd as isize, Ordering::SeqCst);
        let _ = ready_tx.send(Ok(hwnd as isize));

        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        hwnd_slot.store(0, Ordering::SeqCst);
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_DISPLAYCHANGE => {
            with_ctx(hwnd, |ctx| {
                let _ = ctx.tx.send(DisplayEvent::DisplayChanged);
            });
            0
        }
        WM_POWERBROADCAST => {
            let event = wparam as u32;
            if event == PBT_APMRESUMEAUTOMATIC || event == PBT_APMRESUMESUSPEND {
                with_ctx(hwnd, |ctx| {
                    let _ = ctx.tx.send(DisplayEvent::PowerResumed);
                });
            }
            1
        }
        WM_WTSSESSION_CHANGE => {
            let event = wparam as u32;
            if event == WTS_SESSION_LOCK {
                with_ctx(hwnd, |ctx| {
                    ctx.locked.store(true, Ordering::Relaxed);
                    let _ = ctx.tx.send(DisplayEvent::SessionLocked(true));
                });
            } else if event == WTS_SESSION_UNLOCK {
                with_ctx(hwnd, |ctx| {
                    ctx.locked.store(false, Ordering::Relaxed);
                    let _ = ctx.tx.send(DisplayEvent::SessionLocked(false));
                });
            }
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            let _ = WTSUnRegisterSessionNotification(hwnd);
            PostQuitMessage(0);
            0
        }
        WM_NCDESTROY => {
            let ptr = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *mut WatcherContext;
            if !ptr.is_null() {
                drop(Box::from_raw(ptr));
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn with_ctx(hwnd: HWND, f: impl FnOnce(&WatcherContext)) {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const WatcherContext;
    if !ptr.is_null() {
        f(&*ptr);
    }
}

/// Whether this session is a Remote Desktop (RDP) or remotely shadowed session.
pub fn is_remote_session() -> bool {
    unsafe { GetSystemMetrics(SM_REMOTESESSION) != 0 || GetSystemMetrics(SM_REMOTECONTROL) != 0 }
}

/// Whether the workstation appears locked or showing a secure desktop (UAC,
/// lock screen, secure screensaver).
pub fn is_workstation_locked() -> bool {
    unsafe {
        let desk = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
        if desk.is_null() {
            return true;
        }
        let mut buf = [0u16; 64];
        let mut needed = 0u32;
        let ok = GetUserObjectInformationW(
            desk,
            UOI_NAME,
            buf.as_mut_ptr() as *mut c_void,
            (buf.len() * size_of::<u16>()) as u32,
            &mut needed,
        );
        CloseDesktop(desk);
        if ok == 0 {
            return true;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let name = String::from_utf16_lossy(&buf[..len]);
        !name.eq_ignore_ascii_case("Default")
    }
}

/// Whether the user appears to be dragging/resizing a window or holding a
/// mouse button down right now.
pub fn is_user_dragging() -> bool {
    unsafe {
        let mut info: GUITHREADINFO = zeroed();
        info.cbSize = size_of::<GUITHREADINFO>() as u32;
        if GetGUIThreadInfo(0, &mut info) != 0 && (info.flags & GUI_INMOVESIZE) != 0 {
            return true;
        }
        let down = |vk: u16| (GetAsyncKeyState(i32::from(vk)) as u16 & 0x8000) != 0;
        down(VK_LBUTTON) || down(VK_RBUTTON)
    }
}

/// Tick count (`LASTINPUTINFO::dwTime`, in milliseconds) of the most recent
/// keyboard or mouse input event in this session, or `None` if unavailable.
pub fn last_input_tick_ms() -> Option<u32> {
    unsafe {
        let mut info: LASTINPUTINFO = zeroed();
        info.cbSize = size_of::<LASTINPUTINFO>() as u32;
        (GetLastInputInfo(&mut info) != 0).then_some(info.dwTime)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watcher_starts_and_stops_cleanly() {
        let (tx, _rx) = mpsc::channel();
        let watcher = watch(tx).expect("display watcher should start");
        watcher.stop();
    }
}
