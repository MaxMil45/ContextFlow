//! Cross-process locks coordinating restores and captures across the tray app,
//! CLI, and desktop launcher.

use std::time::{Duration, Instant};

use anyhow::Result;

/// Name of the lock that lets only one restore run at a time.
pub const RESTORE_LOCK: &str = r"Local\ContextFlow.Restore";

/// Whether a restore is running right now, started by anything: the app, the
/// desktop icon, the CLI. It only looks at [`RESTORE_LOCK`], so checking never
/// makes a restore that is starting at that moment fail as busy.
pub fn restore_running() -> bool {
    cf_windows::is_instance_locked(RESTORE_LOCK)
}

/// Held by a background capture (the checkpoint) for as long as it reads the
/// desktop. A restore waits for it, so a capture that started a moment before a
/// switch never saves a desk that is half way through changing.
pub const CAPTURE_LOCK: &str = r"Local\ContextFlow.Capture";

/// Whether a capture/save is running right now (checkpoint, quick capture,
/// UI capture, or CLI capture). Read-only check, never contends on the lock.
pub fn capture_running() -> bool {
    cf_windows::is_instance_locked(CAPTURE_LOCK)
}

/// Longest a restore waits for a background capture that is already running.
const CAPTURE_WAIT: Duration = Duration::from_secs(20);

/// The right to take a background capture now: `None` while a restore runs (or
/// another background capture does). Keep it until the capture is saved.
///
/// The capture lock is taken before looking for a restore, and a restore takes
/// its own lock before waiting for this one, so whichever comes second always
/// sees the first: a capture never overlaps a restore.
pub fn background_capture() -> Option<cf_windows::InstanceLock> {
    let guard = cf_windows::try_lock_instance(CAPTURE_LOCK).ok().flatten()?;
    (!restore_running()).then_some(guard)
}

/// Acquire [`CAPTURE_LOCK`] for an explicit user/CLI capture.
///
/// Refuses immediately with [`RestoreBusy`] if a restore holds [`RESTORE_LOCK`].
/// If another capture holds [`CAPTURE_LOCK`], waits briefly (up to [`CAPTURE_WAIT`])
/// for it to finish rather than failing spuriously on a concurrent checkpoint or
/// parallel CLI invocation.
pub fn acquire_capture_lock() -> Result<cf_windows::InstanceLock> {
    if restore_running() {
        return Err(RestoreBusy.into());
    }
    let began = Instant::now();
    loop {
        if let Some(guard) = cf_windows::try_lock_instance(CAPTURE_LOCK)? {
            if restore_running() {
                return Err(RestoreBusy.into());
            }
            return Ok(guard);
        }
        if restore_running() || began.elapsed() >= CAPTURE_WAIT {
            return Err(RestoreBusy.into());
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// Wait (up to [`CAPTURE_WAIT`]) for a background capture that is reading the
/// desktop to finish. Call while holding [`RESTORE_LOCK`]. Fails if it is still
/// running then: going ahead would let it save its older view of the desk
/// after the switch has saved a newer one.
pub(crate) fn wait_for_background_capture(log: &mut dyn FnMut(&str)) -> Result<()> {
    if !cf_windows::is_instance_locked(CAPTURE_LOCK) {
        return Ok(());
    }
    log("waiting for a background save to finish");
    let began = Instant::now();
    while cf_windows::is_instance_locked(CAPTURE_LOCK) {
        if began.elapsed() >= CAPTURE_WAIT {
            tracing::warn!("a background save was still running; not switching");
            anyhow::bail!("a background save is still running; try again in a moment");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

/// Returned when another restore already holds [`RESTORE_LOCK`].
#[derive(Debug)]
pub struct RestoreBusy;

impl std::fmt::Display for RestoreBusy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "another ContextFlow restore is already running")
    }
}

impl std::error::Error for RestoreBusy {}
