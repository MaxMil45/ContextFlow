//! Which programs started a process (Windows only).

use std::collections::{HashMap, HashSet};
use std::mem::zeroed;

use windows_sys::Win32::Foundation::{CloseHandle, FILETIME};
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};

/// Longest chain followed; real launch chains are two or three deep.
const MAX_DEPTH: usize = 8;

struct ProcessInfo {
    path: Option<String>,
    started: Option<u64>,
}

unsafe fn process_info(pid: u32, buf: &mut Vec<u16>) -> ProcessInfo {
    let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if handle.is_null() {
        return ProcessInfo {
            path: None,
            started: None,
        };
    }
    let path = crate::processes::query_image_path_with_buf(handle, buf);
    let (mut created, mut exited, mut kernel, mut user): (FILETIME, FILETIME, FILETIME, FILETIME) =
        (zeroed(), zeroed(), zeroed(), zeroed());
    let started = (GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user) != 0)
        .then(|| (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime));
    CloseHandle(handle);
    ProcessInfo { path, started }
}

/// Snapshot of every running process's parent PID, taken once and reused
/// across multiple [`ProcessTree::ancestors`] queries during a capture.
pub struct ProcessTree {
    parents: HashMap<u32, u32>,
}

impl ProcessTree {
    pub fn snapshot() -> Self {
        let parents = crate::processes::snapshot()
            .unwrap_or_default()
            .into_iter()
            .map(|e| (e.pid, e.parent))
            .collect();
        Self { parents }
    }

    /// Executable paths of the processes that started `pid`: its parent first,
    /// then the parent's parent, and so on. The chain stops at a process that
    /// has exited, can't be inspected, was already visited, or started *after*
    /// its supposed child (its process id was reused by an unrelated program).
    pub fn ancestors(&self, pid: u32) -> Vec<String> {
        let mut out = Vec::new();
        let mut visited = HashSet::new();
        visited.insert(pid);
        let mut buf = vec![0u16; 512];
        unsafe {
            let mut child = process_info(pid, &mut buf);
            let mut current = pid;
            for _ in 0..MAX_DEPTH {
                let Some(&parent) = self.parents.get(&current) else {
                    break;
                };
                if parent == 0 || !visited.insert(parent) {
                    break;
                }
                let info = process_info(parent, &mut buf);
                let (Some(path), Some(started)) = (info.path.clone(), info.started) else {
                    break;
                };
                if child.started.is_some_and(|c| started > c) {
                    break;
                }
                out.push(path);
                current = parent;
                child = info;
            }
        }
        out
    }
}

/// Executable paths of the processes that started `pid`: its parent first,
/// then the parent's parent, and so on.
pub fn process_ancestors(pid: u32) -> Vec<String> {
    ProcessTree::snapshot().ancestors(pid)
}
