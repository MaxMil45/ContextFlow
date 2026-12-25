//! The taskbar id (`AppUserModelID`) a program gave one of its windows.
//!
//! Browsers give the windows of each profile their own, so it says which
//! profile a window belongs to without asking the browser. Only read here.

use std::collections::HashMap;
use std::ffi::c_void;

use windows::core::BSTR;
use windows::Win32::Foundation::HWND;
use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};

pub(crate) fn window_app_ids(windows: Vec<isize>) -> HashMap<isize, String> {
    if windows.is_empty() {
        return HashMap::new();
    }
    crate::com::on_sta_thread("window-app-ids", move || {
        windows
            .into_iter()
            .filter_map(|w| Some((w, app_id(w)?)))
            .collect()
    })
    .unwrap_or_default()
}

fn app_id(window: isize) -> Option<String> {
    // SAFETY: read-only calls. A handle that is no longer a window is an error.
    let value = unsafe {
        let store: IPropertyStore =
            SHGetPropertyStoreForWindow(HWND(window as *mut c_void)).ok()?;
        store.GetValue(&PKEY_AppUserModel_ID).ok()?
    };
    let id = BSTR::try_from(&value).ok()?.to_string();
    (!id.is_empty()).then_some(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow};

    /// A window of this test, never shown.
    fn hidden_window() -> isize {
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        // SAFETY: a system class, no parent, no visible style.
        unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                0,
                0,
                0,
                10,
                10,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            ) as isize
        }
    }

    #[test]
    fn the_id_given_to_a_window_is_read_back() {
        let (named, plain) = (hidden_window(), hidden_window());
        assert!(named != 0 && plain != 0);
        // SAFETY: our own window, destroyed below on the thread that made it.
        unsafe {
            let store: IPropertyStore =
                SHGetPropertyStoreForWindow(HWND(named as *mut c_void)).unwrap();
            store
                .SetValue(
                    &PKEY_AppUserModel_ID,
                    &PROPVARIANT::from("Test.UserData.Profile2"),
                )
                .unwrap();
        }
        let ids = window_app_ids(vec![named, plain, 0]);
        unsafe {
            DestroyWindow(named as _);
            DestroyWindow(plain as _);
        }
        assert_eq!(
            ids,
            HashMap::from([(named, "Test.UserData.Profile2".to_string())])
        );
    }
}
