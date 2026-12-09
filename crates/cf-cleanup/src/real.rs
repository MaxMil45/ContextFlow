//! The real system.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use cf_windows::{PlatformError, ProcessInfo};

use crate::{Processes, TerminateError};

pub struct WindowsProcesses;

impl Processes for WindowsProcesses {
    fn list(&self) -> Vec<ProcessInfo> {
        cf_windows::list_processes().unwrap_or_default()
    }

    fn request_close(&self, pid: u32) -> usize {
        cf_windows::request_close(pid)
    }

    fn terminate(&self, pid: u32, expected_started_at: Option<u64>) -> Result<(), TerminateError> {
        let Some(started) = expected_started_at else {
            return Err(TerminateError {
                message: "refused to terminate without a verified process start time".into(),
                permission_denied: false,
            });
        };
        cf_windows::terminate_process_checked(pid, started).map_err(|e| {
            let permission_denied = matches!(
                &e,
                PlatformError::Os(io)
                    if io.kind() == std::io::ErrorKind::PermissionDenied
                        || io.raw_os_error() == Some(5)
            );
            TerminateError {
                message: e.to_string(),
                permission_denied,
            }
        })
    }

    fn has_open_prompt(&self, pid: u32) -> bool {
        cf_windows::has_open_prompt(pid)
    }

    fn started_at(&self, pid: u32) -> Option<u64> {
        cf_windows::process_started_at(pid)
    }

    fn own_session(&self) -> Option<u32> {
        cf_windows::current_session()
    }

    /// This program and every program that started it (the shell, a terminal,
    /// the app that launched it): closing one would end this very run.
    /// Stops if a supposed parent started *after* its child (PID reuse).
    fn protected_pids(&self) -> HashSet<u32> {
        let list = self.list();
        let by_pid: HashMap<u32, (u32, Option<u64>)> = list
            .iter()
            .map(|p| (p.pid, (p.parent_pid, p.started_at_100ns)))
            .collect();
        let mut out = HashSet::new();
        let mut pid = std::process::id();
        let mut child_started = by_pid
            .get(&pid)
            .and_then(|&(_, s)| s)
            .or_else(|| cf_windows::process_started_at(pid));
        while out.insert(pid) {
            let Some(&(parent, _)) = by_pid.get(&pid) else {
                break;
            };
            if parent == 0 {
                break;
            }
            let parent_started = by_pid
                .get(&parent)
                .and_then(|&(_, s)| s)
                .or_else(|| cf_windows::process_started_at(parent));
            if let (Some(c), Some(p)) = (child_started, parent_started) {
                if p > c {
                    break;
                }
            }
            pid = parent;
            child_started = parent_started;
        }
        out
    }

    fn logical_cpus(&self) -> usize {
        std::thread::available_parallelism().map_or(1, usize::from)
    }

    fn sleep(&self, d: Duration) {
        std::thread::sleep(d);
    }

    /// One system snapshot of ids, without opening any process: about a third
    /// of the cost of a full listing (measured: 5 ms against 15 ms for 338
    /// processes), and it runs every quarter second while programs close.
    fn pids(&self) -> Result<HashSet<u32>, String> {
        cf_windows::running_pids().map_err(|e| e.to_string())
    }
}
