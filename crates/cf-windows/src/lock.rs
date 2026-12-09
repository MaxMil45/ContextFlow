//! Cross-process single-instance lock built on a named Windows mutex
//! (Windows only).
//!
//! The mutex is owned by the kernel, so it is released automatically when the
//! process exits or crashes; a stale lock file can never block the user.

use crate::text::wide;
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS,
};
use windows_sys::Win32::System::Threading::{CreateMutexW, OpenMutexW};

/// The `SYNCHRONIZE` access right: enough to open a mutex just to see it exists.
const SYNCHRONIZE: u32 = 0x0010_0000;

/// Whether some process holds the lock called `name`. Only opens an existing
/// mutex, never creates one, so checking can't make someone else's
/// [`try_lock`] fail at the same moment.
///
/// A lock taken by a program run as administrator can't be opened by one that
/// isn't ("access denied"), but it is there all the same: that counts as held.
pub fn is_locked(name: &str) -> bool {
    let name = wide(name);
    // SAFETY: `name` is NUL-terminated and outlives the call.
    let handle = unsafe { OpenMutexW(SYNCHRONIZE, 0, name.as_ptr()) };
    if handle.is_null() {
        // SAFETY: reads the thread's last error set by OpenMutexW just above.
        return unsafe { GetLastError() } == ERROR_ACCESS_DENIED;
    }
    // SAFETY: the handle was just opened and is closed once.
    unsafe {
        CloseHandle(handle);
    }
    true
}

/// Holds the named mutex until dropped.
pub struct InstanceLock(isize);

impl Drop for InstanceLock {
    fn drop(&mut self) {
        // SAFETY: the handle came from CreateMutexW and is closed exactly once.
        unsafe {
            CloseHandle(self.0 as _);
        }
    }
}

/// Try to take the lock called `name` (use a `Local\` prefix so it is
/// per-session). Returns `Ok(None)` if another process already holds it.
pub fn try_lock(name: &str) -> std::io::Result<Option<InstanceLock>> {
    let name = wide(name);
    // SAFETY: `name` is NUL-terminated and outlives the call; a null security
    // descriptor means the default one.
    let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
    if handle.is_null() {
        let error = std::io::Error::last_os_error();
        // Held by a program run as administrator (see `is_locked`).
        if error.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) {
            return Ok(None);
        }
        return Err(error);
    }
    // SAFETY: reads the thread's last error set by CreateMutexW just above.
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        // Someone else created it first. Drop our extra handle.
        unsafe {
            CloseHandle(handle);
        }
        return Ok(None);
    }
    Ok(Some(InstanceLock(handle as isize)))
}
