//! Virtual desktop queries through Windows' documented `IVirtualDesktopManager`
//! COM interface.
//!
//! Only read-only queries (`IsWindowOnCurrentVirtualDesktop`) are used; they
//! work across processes for top-level windows. Calls run on a short-lived STA
//! thread with a bounded timeout so the caller's COM apartment is untouched and
//! a stalled shell cannot wedge restore.

use std::collections::HashSet;
use std::ffi::c_void;
use std::time::Duration;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Shell::{IVirtualDesktopManager, VirtualDesktopManager};

/// Longest time to wait for `IVirtualDesktopManager` before giving up.
const SHELL_TIMEOUT: Duration = Duration::from_secs(3);

/// Releases COM on this thread when dropped, if this thread initialised it.
struct Com(bool);

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: paired with the successful CoInitializeEx below.
            unsafe { CoUninitialize() };
        }
    }
}

/// Return the subset of `candidates` that Windows reports are not on the
/// current virtual desktop. Errors (untracked windows, missing shell, timeout)
/// count as "not on another desktop" so a restore never gets false positives.
pub(crate) fn filter_other_desktop(candidates: Vec<isize>) -> HashSet<isize> {
    if candidates.is_empty() {
        return HashSet::new();
    }
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let spawned = std::thread::Builder::new()
        .name("virtual-desktop-check".into())
        .spawn(move || {
            let _ = tx.send(query(candidates));
        });
    if spawned.is_err() {
        return HashSet::new();
    }
    // Intentionally never join on timeout: a stuck RPC call must not hang restore.
    rx.recv_timeout(SHELL_TIMEOUT).unwrap_or_default()
}

fn query(candidates: Vec<isize>) -> HashSet<isize> {
    // SAFETY: plain COM calls on a dedicated STA thread that owns its apartment.
    let _com = Com(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok());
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
