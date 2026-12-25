//! Running read-only shell COM queries without touching the caller's thread.

use std::time::Duration;

use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};

/// Longest time to wait for the shell before giving up.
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

/// Run `query` on a short-lived STA thread, so the caller's COM apartment is
/// untouched. `None` when it did not finish in time: a stalled shell must not
/// hang a capture or a restore.
pub(crate) fn on_sta_thread<T: Send + 'static>(
    name: &str,
    query: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            // SAFETY: this thread is ours and owns its apartment.
            let _com = Com(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok());
            let _ = tx.send(query());
        })
        .ok()?;
    // Intentionally never join on timeout: a stuck RPC call must not hang us.
    rx.recv_timeout(SHELL_TIMEOUT).ok()
}
