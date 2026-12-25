//! Virtual desktop queries through Windows' documented `IVirtualDesktopManager`
//! COM interface.
//!
//! Only read-only queries (`IsWindowOnCurrentVirtualDesktop`) are used; they
//! work across processes for top-level windows.

use std::collections::HashSet;
use std::ffi::c_void;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Shell::{IVirtualDesktopManager, VirtualDesktopManager};

/// Return the subset of `candidates` that Windows reports are not on the
/// current virtual desktop. Errors (untracked windows, missing shell, timeout)
/// count as "not on another desktop" so a restore never gets false positives.
pub(crate) fn filter_other_desktop(candidates: Vec<isize>) -> HashSet<isize> {
    if candidates.is_empty() {
        return HashSet::new();
    }
    crate::com::on_sta_thread("virtual-desktop-check", move || query(candidates))
        .unwrap_or_default()
}

fn query(candidates: Vec<isize>) -> HashSet<isize> {
    // SAFETY: plain COM calls, on a thread where COM is initialised.
    let Ok(vdm): windows::core::Result<IVirtualDesktopManager> =
        (unsafe { CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_INPROC_SERVER) })
    else {
        return HashSet::new();
    };

    let mut on_other = HashSet::new();
    for raw in candidates {
        let hwnd = HWND(raw as *mut c_void);
        // Only an explicit `S_OK` + `FALSE` qualifies. Errors (e.g.
        // TYPE_E_ELEMENTNOTFOUND for untracked frames) and `TRUE` (current
        // desktop or pinned to all desktops) are excluded.
        if let Ok(on_current) = unsafe { vdm.IsWindowOnCurrentVirtualDesktop(hwnd) } {
            if !on_current.as_bool() {
                on_other.insert(raw);
            }
        }
    }
    on_other
}
