//! Workspace cleanup: close the programs that distract from a workspace, or
//! that it no longer needs, and report what that gives back.
//!
//! This is a workspace tool, not a task manager. It only ever acts on programs
//! the user listed in a workspace's rules, never on critical system programs
//! (see [`protection`]), and it always tells you what it did to each one.
//!
//! Everything goes through [`Processes`], so the logic is testable without
//! touching real processes.

mod protection;
mod real;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use cf_core::{CleanupTarget, CloseMode};
use cf_windows::ProcessInfo;
use serde::Serialize;

pub use protection::protected_reason;
pub use real::WindowsProcesses;

/// Why ending a process failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminateError {
    pub message: String,
    pub permission_denied: bool,
}

/// The system, as far as cleanup needs it.
pub trait Processes {
    fn list(&self) -> Vec<ProcessInfo>;
    /// Ask a process to close; returns how many windows were asked.
    fn request_close(&self, pid: u32) -> usize;
    /// End `pid`, verifying its creation time when provided so a reused PID
    /// cannot kill an unrelated newly spawned process.
    fn terminate(&self, pid: u32, expected_started_at: Option<u64>) -> Result<(), TerminateError>;
    /// Whether the process is showing a dialog box, or still shows a window
    /// after being asked to close (most likely asking "save your
    /// changes?"). Ending it then would throw that work away.
    fn has_open_prompt(&self, pid: u32) -> bool;
    /// Creation time of `pid` (100 ns ticks), if still running and inspectable.
    fn started_at(&self, pid: u32) -> Option<u64>;
    /// The session cleanup may act in; processes in other sessions are left alone.
    fn own_session(&self) -> Option<u32>;
    /// ContextFlow itself and the programs that started it: never closed.
    fn protected_pids(&self) -> HashSet<u32>;
    fn logical_cpus(&self) -> usize;
    fn sleep(&self, d: Duration);
    /// Wait up to `timeout` for any of `targets` (`(pid, started_at)`) to exit.
    /// Defaults to sleeping `timeout` (used by tests and non-Windows).
    fn wait_for_exit(&self, _targets: &[(u32, u64)], timeout: Duration) {
        self.sleep(timeout);
    }
    /// The ids of every running process. Returns `Err` when the OS snapshot
    /// itself failed, so cleanup never mistakes a snapshot error for "exited".
    fn pids(&self) -> Result<HashSet<u32>, String> {
        Ok(self.list().iter().map(|p| p.pid).collect())
    }
}

/// All running processes of one program (same executable name).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RunningApp {
    /// Executable name without `.exe`, lower case: what rules refer to.
    pub process: String,
    /// Executable file name as the system shows it, e.g. `Discord.exe`.
    pub display_name: String,
    pub process_count: usize,
    /// Memory in use, in bytes (working set).
    pub ram_bytes: u64,
    /// Share of the whole CPU used over the sampling window, in percent.
    pub cpu_percent: f32,
    /// Set when cleanup would refuse to close it.
    pub protected: Option<String>,
    /// The distinct executable files running under this name, so a rule can
    /// show exactly what it would close (two programs can share a name).
    pub executables: Vec<String>,
}

fn stem(name: &str) -> String {
    let lower = name.to_lowercase();
    lower.strip_suffix(".exe").unwrap_or(&lower).to_string()
}

/// A process cleanup may consider: in our session, inspectable, not ContextFlow
/// or its parents.
fn eligible(p: &ProcessInfo, own_session: Option<u32>, protected: &HashSet<u32>) -> bool {
    p.path.is_some()
        && p.pid > 4
        && !protected.contains(&p.pid)
        && matches!((own_session, p.session_id), (Some(own), Some(s)) if own == s)
}

/// Programs that are running ContextFlow: the name of every process that
/// started it (a terminal, the app that launched it). Closing any process of
/// such a program could end ContextFlow itself, so the whole program is
/// protected, not only the one process.
fn host_programs(list: &[ProcessInfo], protected: &HashSet<u32>) -> HashSet<String> {
    list.iter()
        .filter(|p| protected.contains(&p.pid))
        .map(|p| stem(&p.name))
        .collect()
}

const HOST_REASON: &str = "it is running ContextFlow";

/// Aggregate two process snapshots taken `elapsed` apart into grouped
/// [`RunningApp`] summaries with memory and CPU share.
pub fn running_apps_from_samples(
    before: &[ProcessInfo],
    after: &[ProcessInfo],
    elapsed: Duration,
    own_session: Option<u32>,
    protected_pids: &HashSet<u32>,
    logical_cpus: usize,
) -> Vec<RunningApp> {
    let hosts = host_programs(before, protected_pids);
    let elapsed = elapsed.max(Duration::from_millis(1));
    let cpu_before: HashMap<u32, u64> = before.iter().map(|p| (p.pid, p.cpu_time_100ns)).collect();
    let cpus = logical_cpus.max(1) as f64;
    // 100 ns ticks used by all processes over the window, as a share of the
    // CPU time available (window length x number of logical processors).
    let available_ticks = elapsed.as_secs_f64() * 10_000_000.0 * cpus;

    let mut groups: BTreeMap<String, RunningApp> = BTreeMap::new();
    for p in after
        .iter()
        .filter(|p| eligible(p, own_session, protected_pids))
    {
        let used = p
            .cpu_time_100ns
            .saturating_sub(cpu_before.get(&p.pid).copied().unwrap_or(p.cpu_time_100ns));
        let key = stem(&p.name);
        let g = groups.entry(key.clone()).or_insert_with(|| RunningApp {
            process: key,
            display_name: p.name.clone(),
            process_count: 0,
            ram_bytes: 0,
            cpu_percent: 0.0,
            protected: None,
            executables: Vec::new(),
        });
        if g.protected.is_none() {
            g.protected = protected_reason(&p.name, p.path.as_deref())
                .or_else(|| hosts.contains(&stem(&p.name)).then_some(HOST_REASON))
                .map(String::from);
        }
        if let Some(path) = &p.path {
            if !g.executables.iter().any(|e| e.eq_ignore_ascii_case(path)) {
                g.executables.push(path.clone());
            }
        }
        g.process_count += 1;
        g.ram_bytes += p.ram_bytes;
        g.cpu_percent += (used as f64 / available_ticks * 100.0) as f32;
    }
    let mut apps: Vec<RunningApp> = groups.into_values().collect();
    apps.sort_by(|a, b| {
        b.ram_bytes
            .cmp(&a.ram_bytes)
            .then(a.process.cmp(&b.process))
    });
    apps
}

/// The programs that are running now, grouped by name, with their memory and
/// recent CPU use (measured over `sample`). Programs cleanup would refuse to
/// close are included but marked, so the UI can show them greyed out.
pub fn running_apps(procs: &dyn Processes, sample: Duration) -> Vec<RunningApp> {
    let own_session = procs.own_session();
    let protected_pids = procs.protected_pids();
    let before = procs.list();
    let started = Instant::now();
    procs.sleep(sample);
    let after = procs.list();
    running_apps_from_samples(
        &before,
        &after,
        started.elapsed(),
        own_session,
        &protected_pids,
        procs.logical_cpus(),
    )
}

/// What would happen to one listed program.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PlannedAction {
    /// Running now; would be closed.
    Close {
        process_count: usize,
        ram_bytes: u64,
        cpu_percent: f32,
    },
    NotRunning,
    /// Critical system program: never closed.
    Protected {
        reason: String,
    },
    /// The workspace being entered needs it, so it is left alone.
    KeptByWorkspace,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PlanItem {
    pub process: String,
    pub display_name: String,
    pub mode: CloseMode,
    pub action: PlannedAction,
    /// Executable files the rule matches right now (empty when not running).
    pub executables: Vec<String>,
}

/// What a cleanup would do, and what it would give back.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CleanupPlan {
    pub items: Vec<PlanItem>,
    /// Memory that would be freed (programs that would be closed), in bytes.
    pub ram_bytes: u64,
    /// CPU that would be freed, as a share of the whole CPU, in percent.
    pub cpu_percent: f32,
}

impl CleanupPlan {
    pub fn closing(&self) -> usize {
        self.items
            .iter()
            .filter(|i| matches!(i.action, PlannedAction::Close { .. }))
            .count()
    }
}

/// Preview `targets`. `keep` holds the programs the workspace itself uses
/// (never closed, even if listed). `apps` comes from [`running_apps`].
pub fn plan(targets: &[CleanupTarget], keep: &HashSet<String>, apps: &[RunningApp]) -> CleanupPlan {
    let keep_norm: HashSet<String> = keep.iter().map(|k| stem(k)).collect();
    let by_name: HashMap<&str, &RunningApp> =
        apps.iter().map(|a| (a.process.as_str(), a)).collect();
    let mut items = Vec::new();
    let (mut ram, mut cpu) = (0u64, 0f32);
    for t in targets {
        let key = stem(&t.process);
        let running = by_name.get(key.as_str());
        let display_name = running.map_or_else(|| format!("{key}.exe"), |a| a.display_name.clone());
        // Protection is by name too, so a protected program is refused even
        // when it isn't running or can't be inspected.
        let action = if let Some(reason) = protected_reason(&format!("{key}.exe"), None) {
            PlannedAction::Protected {
                reason: reason.into(),
            }
        } else if keep_norm.contains(&key) {
            PlannedAction::KeptByWorkspace
        } else {
            match running {
                None => PlannedAction::NotRunning,
                Some(a) => match &a.protected {
                    Some(reason) => PlannedAction::Protected {
                        reason: reason.clone(),
                    },
                    None => {
                        ram += a.ram_bytes;
                        cpu += a.cpu_percent;
                        PlannedAction::Close {
                            process_count: a.process_count,
                            ram_bytes: a.ram_bytes,
                            cpu_percent: a.cpu_percent,
                        }
                    }
                },
            }
        };
        items.push(PlanItem {
            process: t.process.clone(),
            display_name,
            mode: t.mode,
            action,
            executables: running.map(|a| a.executables.clone()).unwrap_or_default(),
        });
    }
    CleanupPlan {
        items,
        ram_bytes: ram,
        cpu_percent: cpu,
    }
}

/// What happened to one listed program.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// Closed when asked.
    Closed,
    /// Did not close when asked, so it was ended (force mode).
    Terminated,
    /// Asked to close but still running (graceful mode): many apps hide to the
    /// tray, or ask to save first.
    StillRunning,
    NotRunning,
    Protected,
    KeptByWorkspace,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TargetResult {
    pub process: String,
    pub mode: CloseMode,
    pub outcome: Outcome,
    pub message: String,
    /// At least one of its processes was closed or ended, whatever the
    /// outcome says about the rest (one may still be asking to save).
    #[serde(skip)]
    pub closed_some: bool,
}

/// Timing of a cleanup run.
#[derive(Debug, Clone)]
pub struct RunOptions {
    /// How long a program gets to close after being asked.
    pub close_wait: Duration,
    pub poll: Duration,
    /// Set when the switch is cancelled: nothing more is asked to close, the
    /// wait ends, and nothing is force-ended.
    pub cancel: Option<Arc<AtomicBool>>,
}

impl Default for RunOptions {
    fn default() -> Self {
        Self {
            close_wait: Duration::from_secs(6),
            poll: Duration::from_millis(250),
            cancel: None,
        }
    }
}

impl RunOptions {
    fn cancelled(&self) -> bool {
        self.cancel
            .as_ref()
            .is_some_and(|c| c.load(Ordering::Relaxed))
    }
}

const CANCELLED: &str = "left open: the switch was cancelled";

/// What a cleanup needs to know about the system, read once at its start.
struct System {
    list: Vec<ProcessInfo>,
    own_session: Option<u32>,
    protected: HashSet<u32>,
    /// Programs running ContextFlow itself.
    hosts: HashSet<String>,
}

impl System {
    fn read(procs: &dyn Processes) -> Self {
        let list = procs.list();
        let protected = procs.protected_pids();
        let hosts = host_programs(&list, &protected);
        Self {
            list,
            own_session: procs.own_session(),
            protected,
            hosts,
        }
    }

    fn matching(&self, process: &str) -> Vec<&ProcessInfo> {
        self.list
            .iter()
            .filter(|p| {
                p.pid > 4
                    && !self.protected.contains(&p.pid)
                    && matches!((self.own_session, p.session_id), (Some(own), Some(s)) if own == s)
                    && stem(&p.name) == process
            })
            .collect()
    }

    /// The top process of the tree `pid` belongs to within the program
    /// `process`: its ancestor furthest up that is still the same program.
    /// A browser or editor window runs in a dozen processes under one.
    fn tree_root(&self, process: &str, pid: u32) -> u32 {
        let same: HashMap<u32, &ProcessInfo> = self
            .matching(process)
            .into_iter()
            .map(|p| (p.pid, p))
            .collect();
        let mut at = pid;
        // Bounded by the number of processes, so reused ids can't loop.
        for _ in 0..same.len() {
            let Some(me) = same.get(&at) else { break };
            match same.get(&me.parent_pid) {
                // A "parent" that started later only has a reused id.
                Some(parent)
                    if parent.pid != at && parent.started_at_100ns <= me.started_at_100ns =>
                {
                    at = parent.pid
                }
                _ => break,
            }
        }
        at
    }
}

fn result(t: &CleanupTarget, outcome: Outcome, message: impl Into<String>) -> TargetResult {
    TargetResult {
        process: t.process.clone(),
        mode: t.mode,
        outcome,
        message: message.into(),
        closed_some: false,
    }
}

/// A program that was asked to close, and what became of it so far.
struct Asked<'a> {
    /// How many of its processes were running when it was asked.
    matched: usize,
    target: &'a CleanupTarget,
    /// Windows that were asked to close.
    asked: usize,
    /// Its processes that are still running, paired with their creation times.
    remaining: Vec<(u32, u64)>,
    /// Why some of them could not be ended, if they could not.
    errors: Vec<TerminateError>,
    /// Processes that were left running because they, or another process of
    /// the same instance of the program, are showing a dialog.
    held_back: Vec<u32>,
    /// The switch was cancelled before all of it was asked or ended.
    cancelled: bool,
    /// At least one process was force-terminated (so even if the final
    /// `pids()` check fails, we know this target closed something).
    terminated_any: bool,
}

impl Asked<'_> {
    /// Whether it is worth waiting for. With nothing to ask (no window) in force
    /// mode, waiting would only delay ending it.
    fn waits(&self) -> bool {
        !self.remaining.is_empty() && (self.asked > 0 || self.target.mode == CloseMode::Graceful)
    }
}

/// Why a program must not be touched, or the `(pid, started_at)` pairs to close.
fn check(
    system: &System,
    t: &CleanupTarget,
    keep: &HashSet<String>,
) -> Result<Vec<(u32, u64)>, TargetResult> {
    let key = stem(&t.process);
    if let Some(reason) = protected_reason(&format!("{key}.exe"), None) {
        return Err(result(
            t,
            Outcome::Protected,
            format!("not closed: {reason}"),
        ));
    }
    if keep.contains(&key) {
        return Err(result(
            t,
            Outcome::KeptByWorkspace,
            "left open: the workspace you're entering uses it",
        ));
    }
    if system.hosts.contains(&key) {
        return Err(result(
            t,
            Outcome::Protected,
            format!("not closed: {HOST_REASON}"),
        ));
    }
    let matched = system.matching(&key);
    if matched.is_empty() {
        return Err(result(t, Outcome::NotRunning, "not running"));
    }
    // Check path-based protection (e.g. C:\Windows\...) and refuse to touch
    // any process whose executable path or start time could not be inspected
    // (elevated/protected processes).
    let mut pids = Vec::with_capacity(matched.len());
    for p in matched {
        if let Some(reason) = protected_reason(&p.name, p.path.as_deref()) {
            return Err(result(
                t,
                Outcome::Protected,
                format!("not closed: {reason}"),
            ));
        }
        let (Some(_path), Some(started)) = (p.path.as_deref(), p.started_at_100ns) else {
            return Err(result(
                t,
                Outcome::Protected,
                "not closed: could not inspect its executable or start time (it may be elevated or protected)",
            ));
        };
        pids.push((p.pid, started));
    }
    Ok(pids)
}

/// Close `targets`. Never touches a protected program or one in `keep`. A
/// failure on one program doesn't stop the others. Results are in the order of
/// `targets`.
///
/// Every program is asked to close first, and then all are waited for
/// together, so the wait is one `close_wait` however many ignore the request
/// (several apps hide to the tray instead of exiting). Closing them one after
/// another would cost a full wait for each.
pub fn run(
    procs: &dyn Processes,
    targets: &[CleanupTarget],
    keep: &HashSet<String>,
    opts: &RunOptions,
) -> Vec<TargetResult> {
    let keep_norm: HashSet<String> = keep.iter().map(|k| stem(k)).collect();
    // 1. Ask nicely, everything at once.
    let system = System::read(procs);
    let mut steps: Vec<Result<Asked, TargetResult>> = targets
        .iter()
        .map(|t| {
            let pids = check(&system, t, &keep_norm)?;
            if opts.cancelled() {
                return Err(result(t, Outcome::StillRunning, CANCELLED));
            }
            let mut asked = 0usize;
            let mut live_pids = Vec::with_capacity(pids.len());
            let mut stopped = false;
            for (p, started) in pids {
                if procs.started_at(p) == Some(started) {
                    // Checked before every request: Cancel stops the asking at once.
                    stopped = stopped || opts.cancelled();
                    if !stopped {
                        asked += procs.request_close(p);
                    }
                    live_pids.push((p, started));
                }
            }
            if live_pids.is_empty() {
                return Err(result(t, Outcome::NotRunning, "not running"));
            }
            Ok(Asked {
                target: t,
                asked,
                matched: live_pids.len(),
                remaining: live_pids,
                cancelled: stopped,
                errors: Vec::new(),
                held_back: Vec::new(),
                terminated_any: false,
            })
        })
        .collect();

    // 2. Wait for all of them together.
    let deadline = Instant::now() + opts.close_wait;
    loop {
        if let Ok(running) = procs.pids() {
            for a in steps.iter_mut().flatten() {
                a.remaining.retain(|&(p, started)| {
                    running.contains(&p) && procs.started_at(p) == Some(started)
                });
            }
        }
        let waiting: Vec<(u32, u64)> = steps
            .iter()
            .flatten()
            .filter(|a| a.waits())
            .flat_map(|a| a.remaining.iter().copied())
            .collect();
        let remaining = deadline.saturating_duration_since(Instant::now());
        if waiting.is_empty() || remaining.is_zero() || opts.cancelled() {
            break;
        }
        procs.wait_for_exit(&waiting, opts.poll.min(remaining));
    }

    // 3. What is still running: end it (force mode), all at once, and give
    // them one poll to go.
    //
    // Except a program that is showing a dialog: it is most likely asking
    // whether to save, and ending it would lose that work. It is left running
    // and reported, so the user can answer it. So is everything else in its
    // process tree: the dialog belongs to one process, but the unsaved page or
    // file is usually held by another (a browser's or an editor's child).
    let mut terminated: Vec<(u32, u64)> = Vec::new();
    for a in steps.iter_mut().flatten() {
        if a.target.mode == CloseMode::Force {
            if a.cancelled || opts.cancelled() {
                a.cancelled |= !a.remaining.is_empty();
                continue;
            }
            // Every dialog is looked for before anything is ended.
            let key = stem(&a.target.process);
            let prompting: HashSet<u32> = a
                .remaining
                .iter()
                .filter(|&&(pid, started)| {
                    procs.started_at(pid) == Some(started) && procs.has_open_prompt(pid)
                })
                .map(|&(pid, _)| system.tree_root(&key, pid))
                .collect();
            for &(pid, started) in &a.remaining {
                // Checked before every process: nothing is ended after Cancel.
                if a.cancelled || opts.cancelled() {
                    a.cancelled = true;
                    break;
                }
                if procs.started_at(pid) != Some(started) {
                    continue;
                }
                if !prompting.is_empty() && prompting.contains(&system.tree_root(&key, pid)) {
                    a.held_back.push(pid);
                    continue;
                }
                terminated.push((pid, started));
                match procs.terminate(pid, Some(started)) {
                    Ok(()) => a.terminated_any = true,
                    Err(e) => a.errors.push(e),
                }
            }
        }
    }
    if !terminated.is_empty() {
        procs.wait_for_exit(&terminated, opts.poll);
    }
    let running = procs.pids();

    steps
        .into_iter()
        .map(|step| {
            let a = match step {
                Ok(a) => a,
                Err(done) => return done,
            };
            let still = match &running {
                Ok(r) => a
                    .remaining
                    .iter()
                    .filter(|&&(p, started)| r.contains(&p) && procs.started_at(p) == Some(started))
                    .count(),
                Err(_) => a.remaining.len(),
            };
            let mut out = outcome_of(procs, &a, &running);
            out.closed_some = still < a.matched || a.terminated_any;
            out
        })
        .collect()
}

/// What became of one asked program, from what is still `running`.
fn outcome_of(
    procs: &dyn Processes,
    a: &Asked<'_>,
    running: &Result<HashSet<u32>, String>,
) -> TargetResult {
    let t = a.target;
    if a.remaining.is_empty() {
        return result(t, Outcome::Closed, "closed");
    }
    let running = match running {
        Ok(r) => r,
        Err(err) => {
            return result(
                t,
                Outcome::Failed,
                format!("could not verify whether it exited: {err}"),
            );
        }
    };
    let left: Vec<u32> = a
        .remaining
        .iter()
        .filter(|&&(p, started)| running.contains(&p) && procs.started_at(p) == Some(started))
        .map(|&(p, _)| p)
        .collect();
    if !a.held_back.is_empty() && a.held_back.iter().any(|p| left.contains(p)) {
        return result(
            t,
            Outcome::StillRunning,
            "not ended: it still has a window open, probably asking whether to save. Answer it, then close the program",
        );
    }
    if a.cancelled && !left.is_empty() {
        return result(t, Outcome::StillRunning, CANCELLED);
    }
    if t.mode == CloseMode::Graceful {
        if left.is_empty() {
            return result(t, Outcome::Closed, "closed");
        }
        let why = if a.asked == 0 {
            "it has no window to ask"
        } else {
            "it may have hidden to the tray or be asking to save"
        };
        return result(
            t,
            Outcome::StillRunning,
            format!("still running ({why}); use force close to end it"),
        );
    }
    if left.is_empty() {
        return result(
            t,
            Outcome::Terminated,
            "did not close when asked, so it was ended",
        );
    }
    tracing::warn!(process = %t.process, errors = ?a.errors, "cleanup could not end a program");
    // Windows refuses to let a normal program end an elevated one.
    let hint = if a.errors.iter().any(|e| e.permission_denied) {
        " (it may be running as administrator)"
    } else {
        ""
    };
    result(
        t,
        Outcome::Failed,
        format!(
            "could not end it{}{hint}",
            a.errors
                .first()
                .map(|e| format!(": {}", e.message))
                .unwrap_or_default()
        ),
    )
}

#[cfg(test)]
mod tests;
