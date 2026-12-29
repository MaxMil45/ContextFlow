//! A small picture of one window, as Windows has it drawn.
//!
//! `PrintWindow` with `PW_RENDERFULLCONTENT` gives the window's own content,
//! also where other windows cover it, and never anything of those windows.
//! Windows.Graphics.Capture gives the same, but needs a 3D device, starts
//! slower and can flash a yellow border around the window.

use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetMonitorInfoW,
    MonitorFromWindow, SelectObject, SetStretchBltMode, StretchBlt, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, DIB_RGB_COLORS, HALFTONE, HBITMAP, HDC, HGDIOBJ, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    SRCCOPY,
};
use windows_sys::Win32::Storage::Xps::PrintWindow;
use windows_sys::Win32::UI::HiDpi::{GetWindowDpiAwarenessContext, SetThreadDpiAwarenessContext};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetWindowDisplayAffinity, GetWindowRect, GetWindowThreadProcessId, IsHungAppWindow, IsIconic,
    IsWindowVisible, IsZoomed, SendMessageTimeoutW, PW_RENDERFULLCONTENT, SMTO_ABORTIFHUNG,
    SMTO_BLOCK, WDA_NONE, WM_NULL,
};

use crate::WindowPicture;

/// How long a program may take to answer before its window is left out.
const ANSWERS_WITHIN_MS: u32 = 40;
/// Larger than any real window; a wrong size must not ask for gigabytes.
const LARGEST_SIDE: i32 = 16_384;

/// A bitmap of 32-bit pixels, top row first, in a device context of its own.
struct Canvas {
    dc: HDC,
    bitmap: HBITMAP,
    before: HGDIOBJ,
    bits: *mut u8,
    width: i32,
    height: i32,
}

impl Canvas {
    fn new(width: i32, height: i32) -> Option<Self> {
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return None;
            }
            let mut info: BITMAPINFO = zeroed();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..zeroed()
            };
            let mut bits: *mut c_void = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() || bits.is_null() {
                DeleteDC(dc);
                return None;
            }
            let before = SelectObject(dc, bitmap);
            Some(Self {
                dc,
                bitmap,
                before,
                bits: bits.cast(),
                width,
                height,
            })
        }
    }

    fn rgb(&self) -> Vec<u8> {
        let bytes = self.width as usize * self.height as usize * 4;
        let bgrx = unsafe {
            GdiFlush();
            std::slice::from_raw_parts(self.bits, bytes)
        };
        bgrx.as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[2], p[1], p[0]])
            .collect()
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.before);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

/// Whether a picture of the window may be taken now: it is on screen, still
/// belongs to `pid`, and its program allows it. Not being able to ask is a no.
unsafe fn allowed(hwnd: HWND, pid: u32) -> bool {
    let mut owner = 0;
    GetWindowThreadProcessId(hwnd, &mut owner);
    let mut affinity = u32::MAX;
    owner == pid
        && pid != 0
        && IsWindowVisible(hwnd) != 0
        && IsIconic(hwnd) == 0
        && GetWindowDisplayAffinity(hwnd, &mut affinity) != 0
        && affinity == WDA_NONE
}

/// The part of the window to keep, measured from its top left corner: without
/// Windows' invisible border, and of a maximized one only what its display shows.
unsafe fn visible_part(hwnd: HWND, whole: &RECT) -> RECT {
    let mut seen = *whole;
    let mut frame: RECT = zeroed();
    let got = DwmGetWindowAttribute(
        hwnd,
        DWMWA_EXTENDED_FRAME_BOUNDS as _,
        &mut frame as *mut RECT as *mut c_void,
        size_of::<RECT>() as u32,
    );
    let mut keep = |r: &RECT| {
        let cut = RECT {
            left: seen.left.max(r.left),
            top: seen.top.max(r.top),
            right: seen.right.min(r.right),
            bottom: seen.bottom.min(r.bottom),
        };
        if cut.right > cut.left && cut.bottom > cut.top {
            seen = cut;
        }
    };
    if got >= 0 {
        keep(&frame);
    }
    if IsZoomed(hwnd) != 0 {
        let mut monitor: MONITORINFO = zeroed();
        monitor.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(
            MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
            &mut monitor,
        ) != 0
        {
            keep(&monitor.rcWork);
        }
    }
    RECT {
        left: seen.left - whole.left,
        top: seen.top - whole.top,
        right: seen.right - whole.left,
        bottom: seen.bottom - whole.top,
    }
}

/// The size the program itself believes its window has. A program that knows
/// nothing of display scaling draws at that size and Windows enlarges it.
unsafe fn own_size(hwnd: HWND) -> Option<(i32, i32)> {
    let before = SetThreadDpiAwarenessContext(GetWindowDpiAwarenessContext(hwnd));
    let mut own: RECT = zeroed();
    let got = GetWindowRect(hwnd, &mut own) != 0;
    if !before.is_null() {
        SetThreadDpiAwarenessContext(before);
    }
    got.then_some((own.right - own.left, own.bottom - own.top))
}

/// `part` of a window `whole` pixels large, as it is in a drawing of `own` pixels.
fn scaled(part: RECT, whole: (i32, i32), own: (i32, i32)) -> RECT {
    let x = |v: i32| (v as i64 * own.0 as i64 / whole.0 as i64) as i32;
    let y = |v: i32| (v as i64 * own.1 as i64 / whole.1 as i64) as i32;
    RECT {
        left: x(part.left),
        top: y(part.top),
        right: x(part.right),
        bottom: y(part.bottom),
    }
}

pub fn window_picture(hwnd: isize, pid: u32, max_width: u32) -> Option<WindowPicture> {
    let hwnd = hwnd as HWND;
    unsafe {
        if !allowed(hwnd, pid) || IsHungAppWindow(hwnd) != 0 {
            return None;
        }
        // PrintWindow waits for the program, however long that takes.
        let mut answer = 0;
        if SendMessageTimeoutW(
            hwnd,
            WM_NULL,
            0,
            0,
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            ANSWERS_WITHIN_MS,
            &mut answer,
        ) == 0
        {
            return None;
        }
        let mut whole: RECT = zeroed();
        if GetWindowRect(hwnd, &mut whole) == 0 {
            return None;
        }
        let (width, height) = (whole.right - whole.left, whole.bottom - whole.top);
        if !(1..=LARGEST_SIDE).contains(&width) || !(1..=LARGEST_SIDE).contains(&height) {
            return None;
        }
        let own = own_size(hwnd)?;
        if !(1..=LARGEST_SIDE).contains(&own.0) || !(1..=LARGEST_SIDE).contains(&own.1) {
            return None;
        }
        let part = scaled(visible_part(hwnd, &whole), (width, height), own);
        let (from_w, from_h) = (part.right - part.left, part.bottom - part.top);
        if from_w < 1 || from_h < 1 {
            return None;
        }
        let full = Canvas::new(own.0, own.1)?;
        if PrintWindow(hwnd, full.dc, PW_RENDERFULLCONTENT) == 0 {
            return None;
        }
        let to_w = from_w.min(max_width.max(1) as i32);
        let to_h = ((from_h as i64 * to_w as i64 / from_w as i64) as i32).max(1);
        let small = Canvas::new(to_w, to_h)?;
        SetStretchBltMode(small.dc, HALFTONE);
        if StretchBlt(
            small.dc, 0, 0, to_w, to_h, full.dc, part.left, part.top, from_w, from_h, SRCCOPY,
        ) == 0
        {
            return None;
        }
        let rgb = small.rgb();
        // It may have been hidden or closed to capturing in the meantime.
        allowed(hwnd, pid).then_some(WindowPicture {
            width: to_w as u32,
            height: to_h as u32,
            rgb,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kept_part_follows_the_size_the_program_draws_at() {
        let part = RECT {
            left: 9,
            top: 0,
            right: 741,
            bottom: 531,
        };
        let same = scaled(part, (750, 540), (750, 540));
        assert_eq!((same.left, same.right, same.bottom), (9, 741, 531));
        let small = scaled(part, (750, 540), (500, 360));
        assert_eq!((small.left, small.right, small.bottom), (6, 494, 354));
    }

    #[test]
    fn a_window_that_is_not_there_gives_no_picture() {
        assert!(window_picture(0, 0, 640).is_none());
        assert!(window_picture(1, 4, 640).is_none());
    }

    #[test]
    fn a_program_that_does_not_answer_is_given_up_on() {
        use std::sync::mpsc;
        use std::time::{Duration, Instant};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
            WS_VISIBLE,
        };
        let (made, window) = mpsc::channel();
        let (done, wait) = mpsc::channel::<()>();
        // It has a window and never looks at its messages.
        let busy = std::thread::spawn(move || unsafe {
            let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
            let hwnd = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                class.as_ptr(),
                null_mut(),
                WS_POPUP | WS_VISIBLE,
                0,
                0,
                40,
                40,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
            );
            made.send(hwnd as isize).unwrap();
            let _ = wait.recv_timeout(Duration::from_secs(10));
            DestroyWindow(hwnd);
        });
        let hwnd = window.recv().unwrap();
        let pid = std::process::id();
        assert!(unsafe { allowed(hwnd as HWND, pid) });
        let began = Instant::now();
        assert!(window_picture(hwnd, pid, 640).is_none());
        let took = began.elapsed();
        assert!(took < Duration::from_secs(1), "{took:?}");
        drop(done);
        busy.join().unwrap();
    }
}
