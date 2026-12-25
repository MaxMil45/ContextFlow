//! Read-only Windows Registry (`HKEY_CURRENT_USER`) enumeration helpers.
//!
//! Only `KEY_ENUMERATE_SUB_KEYS` and `KEY_QUERY_VALUE` are ever requested; this
//! module never creates, modifies or deletes registry keys or values.

use std::ptr;

use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegEnumValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER,
    KEY_ENUMERATE_SUB_KEYS, KEY_QUERY_VALUE, REG_SZ,
};

const MAX_SUBKEYS: u32 = 64;
const MAX_VALUES: u32 = 256;
const MAX_NAME_CHARS: usize = 256;
const MAX_VALUE_CHARS: usize = 4096;

struct ReadOnlyKey(HKEY);

impl ReadOnlyKey {
    fn open(subkey: &str, access: u32) -> Option<Self> {
        let wide: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
        let mut hkey: HKEY = ptr::null_mut();
        // SAFETY: NUL-terminated UTF-16 subkey; opened read-only and closed on Drop.
        let rc = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, wide.as_ptr(), 0, access, &mut hkey) };
        (rc == ERROR_SUCCESS && !hkey.is_null()).then_some(Self(hkey))
    }
}

impl Drop for ReadOnlyKey {
    fn drop(&mut self) {
        // SAFETY: `self.0` was opened by `RegOpenKeyExW` and is closed exactly once.
        unsafe {
            RegCloseKey(self.0);
        }
    }
}

/// Immediate subkey names under `HKCU\<subkey>` (read-only, bounded).
pub(crate) fn enum_hkcu_subkeys(subkey: &str) -> Vec<String> {
    let Some(key) = ReadOnlyKey::open(subkey, KEY_ENUMERATE_SUB_KEYS) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut name_buf = [0u16; MAX_NAME_CHARS];
    for index in 0..MAX_SUBKEYS {
        let mut name_len = name_buf.len() as u32;
        // SAFETY: `key.0` is valid and `name_buf` has `name_len` UTF-16 slots.
        let rc = unsafe {
            RegEnumKeyExW(
                key.0,
                index,
                name_buf.as_mut_ptr(),
                &mut name_len,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        if rc == ERROR_NO_MORE_ITEMS {
            break;
        }
        if rc == ERROR_MORE_DATA {
            continue;
        }
        if rc != ERROR_SUCCESS {
            break;
        }
        if let Ok(name) = String::from_utf16(&name_buf[..name_len as usize]) {
            out.push(name);
        }
    }
    out
}

/// `(name, value)` pairs for `REG_SZ` values directly under `HKCU\<subkey>`
/// (read-only, bounded; non-`REG_SZ` and oversized values are skipped).
pub(crate) fn read_hkcu_string_values(subkey: &str) -> Vec<(String, String)> {
    let Some(key) = ReadOnlyKey::open(subkey, KEY_QUERY_VALUE) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut name_buf = [0u16; MAX_NAME_CHARS];
    let mut data_buf = vec![0u16; MAX_VALUE_CHARS];
    let max_bytes = (data_buf.len() * 2) as u32;
    for index in 0..MAX_VALUES {
        let mut name_len = name_buf.len() as u32;
        let mut data_len = max_bytes;
        let mut val_type = 0u32;
        // SAFETY: `key.0` is valid; buffers match `name_len` (u16) and `data_len` (bytes).
        let rc = unsafe {
            RegEnumValueW(
                key.0,
                index,
                name_buf.as_mut_ptr(),
                &mut name_len,
                ptr::null_mut(),
                &mut val_type,
                data_buf.as_mut_ptr().cast::<u8>(),
                &mut data_len,
            )
        };
        if rc == ERROR_NO_MORE_ITEMS {
            break;
        }
        if rc == ERROR_MORE_DATA {
            continue;
        }
        if rc != ERROR_SUCCESS {
            break;
        }
        if val_type != REG_SZ {
            continue;
        }
        let Ok(name) = String::from_utf16(&name_buf[..name_len as usize]) else {
            continue;
        };
        let byte_len = data_len as usize;
        if byte_len == 0 || !byte_len.is_multiple_of(2) || byte_len > data_buf.len() * 2 {
            continue;
        }
        if let Ok(value) = String::from_utf16(&data_buf[..byte_len / 2]) {
            let value = value.trim_end_matches('\0');
            if !value.is_empty() {
                out.push((name, value.to_string()));
            }
        }
    }
    out
}
