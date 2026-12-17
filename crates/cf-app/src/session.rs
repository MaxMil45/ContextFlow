//! Resolve paths and run a restore: the flow shared by `contextflow restore`
//! and the desktop launcher.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result};
use chrono::Utc;

use cf_cleanup::{CleanupPlan, TargetResult, WindowsProcesses};
use cf_config::Config;
use cf_core::{CleanupTarget, Context, ContextId, Snapshot};
use cf_engine::{RestoreOptions, RestoreRun, WindowsDesktop};
use cf_storage::{Database, RestoreStepRecord};

pub struct Paths {
    pub config: PathBuf,
    pub db: PathBuf,
    pub logs: PathBuf,
    pub backups: PathBuf,
}

pub fn default_config_path() -> Result<PathBuf> {
    Ok(cf_config::project_dirs()
        .context("could not determine the per-user config directory")?
        .config_dir()
        .join("config.toml"))
}

/// Work out where everything lives. `db_override` beats the config file, which
/// beats the per-user default. Logs and backups sit next to the database.
pub fn resolve_paths(
    db_override: Option<PathBuf>,
    config_path: PathBuf,
    cfg: &Config,
) -> Result<Paths> {
    let db = match db_override.or_else(|| cfg.storage.database_path.clone()) {
        Some(p) => p,
        None => cf_config::project_dirs()
            .context("could not determine the per-user data directory")?
            .data_dir()
            .join("contextflow.db"),
    };
    let base = db
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    Ok(Paths {
        config: config_path,
        logs: base.join("logs"),
        backups: cfg
            .storage
            .backup_dir
            .clone()
            .unwrap_or_else(|| base.join("backups")),
        db,
    })
}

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

/// Wait (up to [`CAPTURE_WAIT`]) for a background capture that is reading the
/// desktop to finish. Call while holding [`RESTORE_LOCK`].
fn wait_for_background_capture(log: &mut dyn FnMut(&str)) {
    if !cf_windows::is_instance_locked(CAPTURE_LOCK) {
        return;
    }
    log("waiting for a background save to finish");
    let began = Instant::now();
    while cf_windows::is_instance_locked(CAPTURE_LOCK) {
        if began.elapsed() >= CAPTURE_WAIT {
            tracing::warn!("a background save was still running; going ahead");
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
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

pub struct RestoreArgs {
    pub version: Option<u32>,
    pub only: Vec<String>,
    pub dry_run: bool,
    pub timeout: Duration,
    /// Most saved tabs reopened per browser window.
    pub max_tabs_per_window: usize,
    /// Longest the whole restore may take.
    pub overall_timeout: Duration,
    /// Set from another thread to stop the restore early (the desktop app's
    /// Cancel button). Applications already started are left running.
    pub cancel: Option<Arc<AtomicBool>>,
    /// Don't close any programs (the workspaces' cleanup rules are ignored).
    pub skip_cleanup: bool,
    /// Programs that belong to every workspace: cleanup never closes them.
    pub always_on: Vec<String>,
    /// A note for the workspace being left, saved with it.
    pub leave_note: Option<String>,
    /// With no version chosen, prefer the newest snapshot saved with the screens
    /// connected now (see [`crate::display`]).
    pub match_display: bool,
    /// Save the workspace being left first, with these settings (`None` = don't).
    /// Every way of switching passes the loaded config, so they all behave the
    /// same; `auto_save_on_switch` in it can still turn saving off.
    pub save_before_leaving: Option<Config>,
}

impl RestoreArgs {
    /// The settings of an ordinary switch to a workspace's usual snapshot,
    /// with everything the config decides filled in. Every front end starts
    /// from this and changes only what was asked for, so they cannot drift
    /// apart. `app_timeout_secs` is the longest wait for one application's
    /// windows (30 seconds unless given).
    pub fn new(cfg: &Config, app_timeout_secs: Option<u64>) -> Self {
        Self {
            version: None,
            only: Vec::new(),
            dry_run: false,
            timeout: Duration::from_secs(app_timeout_secs.unwrap_or(30).clamp(1, 600)),
            max_tabs_per_window: cfg.browser.max_tabs_per_window,
            overall_timeout: cfg.timeouts.restore_overall(),
            cancel: None,
            skip_cleanup: false,
            always_on: cfg.capture.normalized_always_on(),
            leave_note: None,
            match_display: cfg.app.match_display_setup,
            // A switch saves where you are first, however it was started.
            save_before_leaving: Some(cfg.clone()),
        }
    }
}

/// Which side of a workspace a cleanup belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CleanupPhase {
    /// Closing programs when leaving a workspace.
    Leaving,
    /// Closing programs when entering a workspace.
    Entering,
}

/// One cleanup that ran during a restore.
#[derive(Debug, Clone)]
pub struct CleanupReport {
    pub phase: CleanupPhase,
    /// The workspace whose rules were applied.
    pub workspace: String,
    pub results: Vec<TargetResult>,
}

impl CleanupReport {
    /// Results worth telling the user about: a program still running, or one
    /// that could not be closed.
    pub fn problems(&self) -> impl Iterator<Item = &TargetResult> {
        self.results.iter().filter(|r| {
            matches!(
                r.outcome,
                cf_cleanup::Outcome::StillRunning | cf_cleanup::Outcome::Failed
            )
        })
    }
}

/// Everything a restore did.
pub struct RestoreOutcome {
    pub context: Context,
    pub snapshot: Snapshot,
    pub run: RestoreRun,
    /// Cleanups that ran first: leaving the previous workspace, entering this one.
    pub cleanups: Vec<CleanupReport>,
    /// What happened to the workspace that was left.
    pub left: crate::autosave::AutoSave,
    /// Set when a layout saved for the current screens was chosen over the newest.
    pub layout_note: Option<String>,
    /// Start and stop commands that ran (stop for the one left, start for this one).
    pub commands: Vec<crate::commands::CommandResult>,
}

/// The result of leaving a workspace without entering another.
pub struct LeaveOutcome {
    /// The workspace that was left; `None` when none was active.
    pub workspace: Option<String>,
    pub cleanup: Option<CleanupReport>,
    pub saved: crate::autosave::AutoSave,
    /// Its stop commands that ran.
    pub commands: Vec<crate::commands::CommandResult>,
}

/// Application ids a snapshot uses: cleanup never closes these.
pub fn snapshot_app_ids(snapshot: &Snapshot) -> HashSet<String> {
    snapshot
        .payload
        .applications
        .iter()
        .map(|a| a.application_id.clone())
        .collect()
}

/// One side of a workspace's cleanup, ready to run.
struct CleanupJob {
    phase: CleanupPhase,
    workspace: String,
    targets: Vec<CleanupTarget>,
}

fn cleanup_intro(phase: CleanupPhase) -> &'static str {
    match phase {
        CleanupPhase::Leaving => "closing programs from the workspace you're leaving",
        CleanupPhase::Entering => "closing distracting programs",
    }
}

/// Close the programs of one job. Never touches a protected program or one in
/// `keep`.
fn execute_cleanup(
    job: &CleanupJob,
    keep: &HashSet<String>,
    cancel: Option<Arc<AtomicBool>>,
) -> CleanupReport {
    let results = cf_cleanup::run(
        &WindowsProcesses,
        &job.targets,
        keep,
        &cf_cleanup::RunOptions {
            cancel,
            ..Default::default()
        },
    );
    tracing::info!(
        workspace = %job.workspace,
        closed = results
            .iter()
            .filter(|r| matches!(
                r.outcome,
                cf_cleanup::Outcome::Closed | cf_cleanup::Outcome::Terminated
            ))
            .count(),
        "workspace cleanup finished"
    );
    CleanupReport {
        phase: job.phase,
        workspace: job.workspace.clone(),
        results,
    }
}

fn run_cleanup(
    phase: CleanupPhase,
    workspace: &str,
    targets: &[CleanupTarget],
    keep: &HashSet<String>,
    log: &mut dyn FnMut(&str),
) -> Option<CleanupReport> {
    if targets.is_empty() {
        return None;
    }
    log(cleanup_intro(phase));
    let job = CleanupJob {
        phase,
        workspace: workspace.to_string(),
        targets: targets.to_vec(),
    };
    Some(execute_cleanup(&job, keep, None))
}

/// A program named by an earlier job is left out of the later ones: it is
/// already being closed, and asking twice would only report a second, confusing
/// outcome (or try to end a process that has just gone).
fn drop_repeats(jobs: &mut [CleanupJob]) {
    let mut seen: HashSet<String> = HashSet::new();
    for job in jobs {
        let named: Vec<String> = job
            .targets
            .iter()
            .map(|t| t.process.to_lowercase())
            .collect();
        let mut keep_flags = named.iter().map(|n| !seen.contains(n));
        job.targets.retain(|_| keep_flags.next().unwrap_or(true));
        seen.extend(named);
    }
}

/// Run `work` for every item at once, each on its own thread, and return the
/// results in the order of `items`. An item whose thread panicked has no result.
fn in_parallel<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    std::thread::scope(|scope| {
        let handles: Vec<_> = items
            .iter()
            .map(|item| {
                let work = &work;
                scope.spawn(move || work(item))
            })
            .collect();
        handles
            .into_iter()
            .filter_map(|h| {
                h.join()
                    .map_err(|_| tracing::warn!("a cleanup stopped unexpectedly"))
                    .ok()
            })
            .collect()
    })
}

/// Run `background` on a thread of its own while `foreground` runs here.
/// Returns both results, and how long `background` was still running after
/// `foreground` had finished (zero when it was done first). A panic in
/// `background` gives its default result: it must not take the restore down.
fn alongside<T, R: Default + Send>(
    background: impl FnOnce() -> R + Send,
    foreground: impl FnOnce() -> T,
) -> (T, R, Duration) {
    std::thread::scope(|scope| {
        let handle = scope.spawn(background);
        let out = foreground();
        let waited = Instant::now();
        let back = handle.join().unwrap_or_else(|_| {
            tracing::warn!("the cleanup stopped unexpectedly");
            R::default()
        });
        (out, back, waited.elapsed())
    })
}

/// How long [`preview_cleanup`] watches programs to estimate their CPU use
/// when no recent baseline reading is cached yet.
const CPU_SAMPLE: Duration = Duration::from_millis(600);

/// A sample younger than this is reused, so opening several workspaces (or both
/// sides of one) does not repeat the measurement.
const SAMPLE_MAX_AGE: Duration = Duration::from_secs(3);

/// A previous raw process snapshot within this window lets a fresh reading
/// compute CPU use from the delta in a single scan with zero sleep.
const DELTA_MIN_AGE: Duration = Duration::from_millis(200);
const DELTA_MAX_AGE: Duration = Duration::from_secs(15);

/// The running programs with memory and recent CPU use, measured at most once
/// per [`SAMPLE_MAX_AGE`]. Concurrent callers wait for the one measurement in
/// progress instead of each starting their own.
pub fn running_apps_cached() -> Vec<cf_cleanup::RunningApp> {
    running_apps_sampled(false)
}

/// [`running_apps_cached`], or a new measurement when `fresh` (the Refresh button).
///
/// When a prior raw process snapshot exists between [`DELTA_MIN_AGE`] and
/// [`DELTA_MAX_AGE`] old, CPU% is computed directly from the delta against one
/// new snapshot (zero blocking sleep).
pub fn running_apps_sampled(fresh: bool) -> Vec<cf_cleanup::RunningApp> {
    use cf_cleanup::Processes as _;
    use std::sync::{Mutex, OnceLock};
    struct State {
        cached: Option<(Instant, Vec<cf_cleanup::RunningApp>)>,
        baseline: Option<(Instant, Vec<cf_windows::ProcessInfo>)>,
    }
    static CACHE: OnceLock<Mutex<State>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| {
        Mutex::new(State {
            cached: None,
            baseline: None,
        })
    });
    let mut state = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, apps)) = state.cached.as_ref().filter(|_| !fresh) {
        if at.elapsed() < SAMPLE_MAX_AGE {
            return apps.clone();
        }
    }
    let own_session = WindowsProcesses.own_session();
    let protected_pids = WindowsProcesses.protected_pids();
    let cpus = WindowsProcesses.logical_cpus();
    let apps = if let Some((prev_at, prev)) = state.baseline.as_ref() {
        let elapsed = prev_at.elapsed();
        if elapsed >= DELTA_MIN_AGE && elapsed <= DELTA_MAX_AGE {
            let after = WindowsProcesses.list();
            let apps = cf_cleanup::running_apps_from_samples(
                prev,
                &after,
                elapsed,
                own_session,
                &protected_pids,
                cpus,
            );
            state.baseline = Some((Instant::now(), after));
            apps
        } else {
            let before = WindowsProcesses.list();
            let started = Instant::now();
            std::thread::sleep(CPU_SAMPLE);
            let after = WindowsProcesses.list();
            let apps = cf_cleanup::running_apps_from_samples(
                &before,
                &after,
                started.elapsed(),
                own_session,
                &protected_pids,
                cpus,
            );
            state.baseline = Some((Instant::now(), after));
            apps
        }
    } else {
        let before = WindowsProcesses.list();
        let started = Instant::now();
        std::thread::sleep(CPU_SAMPLE);
        let after = WindowsProcesses.list();
        let apps = cf_cleanup::running_apps_from_samples(
            &before,
            &after,
            started.elapsed(),
            own_session,
            &protected_pids,
            cpus,
        );
        state.baseline = Some((Instant::now(), after));
        apps
    };
    state.cached = Some((Instant::now(), apps.clone()));
    apps
}

/// A workspace's rules for one side, and the programs it keeps open.
/// Entering: the programs of the snapshot a restore would use are kept.
/// Leaving: the next workspace isn't known, so nothing is kept.
fn cleanup_inputs(
    db: &Database,
    workspace: &str,
    phase: CleanupPhase,
    always_on: &[String],
) -> Result<(Context, Vec<CleanupTarget>, HashSet<String>)> {
    let ctx = db.find_context(workspace)?;
    let config = db.cleanup_config(ctx.id)?;
    let (targets, keep) = match phase {
        CleanupPhase::Entering => {
            let version = db.pinned_version(ctx.id)?;
            let keep = db
                .get_snapshot(ctx.id, version)
                .map(|s| snapshot_app_ids(&s))
                .unwrap_or_default();
            (config.on_enter, keep)
        }
        CleanupPhase::Leaving => (config.on_exit, HashSet::new()),
    };
    let mut keep = keep;
    keep.extend(always_on.iter().cloned());
    Ok((ctx, targets, keep))
}

/// The cleanup a switch into `ctx` (restoring `snapshot`) runs: the "when
/// leaving" rules of the workspace being left, then the "when entering" rules
/// of this one, each program once. The programs the snapshot restores, and the
/// always-on ones, are kept. Also says whether a workspace is being left.
/// Shared by the switch and its preview, so the preview shows what it does.
fn switch_cleanup(
    db: &Database,
    ctx: &Context,
    snapshot: &cf_core::Snapshot,
    always_on: &[String],
) -> Result<(Vec<CleanupJob>, HashSet<String>, bool)> {
    let mut keep = snapshot_app_ids(snapshot);
    keep.extend(always_on.iter().cloned());
    let mut jobs = Vec::new();
    let mut leaves = false;
    let previous: Option<ContextId> = db.active_context()?.filter(|p| *p != ctx.id);
    if let Some(previous) = previous {
        if let Ok(prev_ctx) = db.find_context(&previous.to_string()) {
            jobs.push(CleanupJob {
                phase: CleanupPhase::Leaving,
                workspace: prev_ctx.name,
                targets: db.cleanup_config(previous)?.on_exit,
            });
            leaves = true;
        }
    }
    jobs.push(CleanupJob {
        phase: CleanupPhase::Entering,
        workspace: ctx.name.clone(),
        targets: db.cleanup_config(ctx.id)?.on_enter,
    });
    drop_repeats(&mut jobs);
    jobs.retain(|j| !j.targets.is_empty());
    Ok((jobs, keep, leaves))
}

/// What switching into `workspace` with snapshot `version` (None: the one a
/// restore picks by default) would close, both sides together, without doing it.
pub fn preview_switch_cleanup(
    db: &Database,
    workspace: &str,
    version: Option<u32>,
    always_on: &[String],
    fresh: bool,
) -> Result<CleanupPlan> {
    let ctx = db.find_context(workspace)?;
    let version = match version {
        Some(v) => Some(v),
        None => db.pinned_version(ctx.id)?,
    };
    let snapshot = db.get_snapshot(ctx.id, version)?;
    let (jobs, keep, _) = switch_cleanup(db, &ctx, &snapshot, always_on)?;
    let targets: Vec<CleanupTarget> = jobs.into_iter().flat_map(|j| j.targets).collect();
    Ok(plan_now(&targets, &keep, fresh))
}

/// What a workspace's cleanup would do right now, without doing it.
pub fn preview_cleanup(
    db: &Database,
    workspace: &str,
    phase: CleanupPhase,
    always_on: &[String],
) -> Result<CleanupPlan> {
    preview_cleanup_sampled(db, workspace, phase, always_on, false)
}

/// [`preview_cleanup`], measuring again when `fresh`.
pub fn preview_cleanup_sampled(
    db: &Database,
    workspace: &str,
    phase: CleanupPhase,
    always_on: &[String],
    fresh: bool,
) -> Result<CleanupPlan> {
    let (_, targets, keep) = cleanup_inputs(db, workspace, phase, always_on)?;
    Ok(plan_now(&targets, &keep, fresh))
}

/// The plan for `targets` against what is running now.
fn plan_now(targets: &[CleanupTarget], keep: &HashSet<String>, fresh: bool) -> CleanupPlan {
    // No rules, nothing to preview: skip the CPU measurement, which waits
    // CPU_SAMPLE (it was most of a dry run's time for a workspace without rules).
    if targets.is_empty() {
        return cf_cleanup::plan(targets, keep, &[]);
    }
    // Check one cheap process snapshot first: if none of the listed targets
    // are currently running, there is no CPU to measure and no reason to sleep
    // for `CPU_SAMPLE`.
    let running_now = cf_windows::list_processes().unwrap_or_default();
    let target_names: HashSet<String> = targets
        .iter()
        .map(|t| {
            let lower = t.process.to_lowercase();
            lower.strip_suffix(".exe").unwrap_or(&lower).to_string()
        })
        .collect();
    let any_target_running = running_now.iter().any(|p| {
        let lower = p.name.to_lowercase();
        let stem = lower.strip_suffix(".exe").unwrap_or(&lower);
        p.path.is_some() && target_names.contains(stem)
    });
    if !any_target_running {
        return cf_cleanup::plan(targets, keep, &[]);
    }
    let apps = running_apps_sampled(fresh);
    cf_cleanup::plan(targets, keep, &apps)
}

/// Run one side of a workspace's cleanup now, on request (not as part of a
/// restore). The active workspace is not changed.
pub fn run_cleanup_now(
    db: &Database,
    workspace: &str,
    phase: CleanupPhase,
    always_on: &[String],
    log: &mut dyn FnMut(&str),
) -> Result<CleanupReport> {
    let (ctx, targets, keep) = cleanup_inputs(db, workspace, phase, always_on)?;
    Ok(
        run_cleanup(phase, &ctx.name, &targets, &keep, log).unwrap_or(CleanupReport {
            phase,
            workspace: ctx.name,
            results: Vec::new(),
        }),
    )
}

/// Leave the active workspace without entering another: run its "when
/// leaving" cleanup and clear it. `None` when no workspace is active.
pub fn leave_active_workspace(
    db: &mut Database,
    save: Option<&Config>,
    note: Option<&str>,
    log: &mut dyn FnMut(&str),
) -> Result<LeaveOutcome> {
    if db.active_context()?.is_none() {
        return Ok(LeaveOutcome {
            workspace: None,
            cleanup: None,
            saved: Default::default(),
            commands: Vec::new(),
        });
    }
    let _restore_lock = match cf_windows::try_lock_instance(RESTORE_LOCK)? {
        Some(lock) => lock,
        None => return Err(RestoreBusy.into()),
    };
    wait_for_background_capture(log);
    let Some(active) = db.active_context()? else {
        return Ok(LeaveOutcome {
            workspace: None,
            cleanup: None,
            saved: Default::default(),
            commands: Vec::new(),
        });
    };
    // Save where you are before anything closes.
    let mut saved = match save {
        Some(cfg) => crate::autosave::save_active(db, cfg, None, note, log),
        None => Default::default(),
    };
    let ctx = db.find_context(&active.to_string())?;
    let may_close = leave_rules_may_run(&mut saved, log);
    // Its stop commands run before anything is closed (they may need the programs).
    let commands = if may_close && db.is_trusted(ctx.id).unwrap_or(false) {
        let specs = db.workspace_commands(ctx.id).unwrap_or_default().on_leave;
        let env = db.workspace_env(ctx.id).unwrap_or_default();
        let limit = crate::commands::Limit::new(crate::commands::PHASE_LIMIT, None);
        crate::commands::run_all(&specs, &env, &ctx.name, "stop", &limit, log)
    } else {
        Vec::new()
    };
    let config = db.cleanup_config(active)?;
    let report = if may_close {
        run_cleanup(
            CleanupPhase::Leaving,
            &ctx.name,
            &config.on_exit,
            &save
                .map(|c| c.capture.normalized_always_on().into_iter().collect())
                .unwrap_or_default(),
            log,
        )
    } else {
        None
    };
    db.set_active_context(None)?;
    let _ = db.record_event(
        cf_storage::EventKind::Leave,
        Some(ctx.id),
        None,
        saved.saved_version,
        note,
    );
    Ok(LeaveOutcome {
        workspace: Some(ctx.name),
        cleanup: report,
        saved,
        commands,
    })
}

/// The windows open now, as (handle, process id, application id).
fn open_windows() -> Vec<crate::autosave::OpenWindow> {
    cf_windows::enumerate_windows()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|w| {
            let app = cf_engine::application_id(w.executable_path.as_deref()?);
            Some((w.hwnd, w.process_id, app))
        })
        .collect()
}

/// Whether anything may close or stop the programs of the workspace being
/// left: its stop commands, its "when leaving" rules and the "when entering"
/// rules of the workspace coming up. Not when saving it failed: what was open
/// would then be lost twice, its layout unsaved and the programs (some
/// force-closed) gone. The save's note then says why nothing was closed.
fn leave_rules_may_run(saved: &mut crate::autosave::AutoSave, log: &mut dyn FnMut(&str)) -> bool {
    if !saved.problem {
        return true;
    }
    const SKIPPED: &str =
        "Its stop commands and cleanup rules were skipped, so nothing was closed.";
    log("Saving it failed, so its stop commands and cleanup rules were skipped: nothing was closed.");
    saved.note = Some(match saved.note.take() {
        Some(note) => format!("{note} {SKIPPED}"),
        None => SKIPPED.to_string(),
    });
    false
}

/// End the phase that began at `mark` and start timing the next one.
fn lap(phases: &mut Vec<(&'static str, u64)>, mark: &mut Instant, name: &'static str) {
    phases.push((name, mark.elapsed().as_millis() as u64));
    *mark = Instant::now();
}

/// Where the time of a switch went, for the log and the health check:
/// "ready in 6.2 s, first window after 0.4 s: prepare 12 ms, save 310 ms, ...".
/// `first_window_ms` counts from the start of the switch.
pub fn describe_phases<S: AsRef<str>>(phases: &[(S, u64)], first_window_ms: Option<u64>) -> String {
    let time = |ms: u64| match ms {
        0..=999 => format!("{ms} ms"),
        _ => format!("{:.1} s", ms as f64 / 1000.0),
    };
    let parts: Vec<String> = phases
        .iter()
        .map(|(name, ms)| format!("{} {}", name.as_ref(), time(*ms)))
        .collect();
    let first = first_window_ms
        .map(|ms| format!(", first window after {}", time(ms)))
        .unwrap_or_default();
    format!(
        "ready in {}{first}: {}",
        time(phases.iter().map(|(_, ms)| ms).sum()),
        parts.join(", ")
    )
}

/// Restore a workspace's snapshot onto the real desktop and record the run.
/// How windows behaved while the engine waited for them (kind `recheck` or
/// `settle`), kept as extra steps of the run. Readers of the history pick the
/// kinds they know, so these change nothing they show; they are there to tune
/// the waits from real switches.
fn observation_records(
    observations: &[cf_engine::Observation],
) -> impl Iterator<Item = RestoreStepRecord> + '_ {
    observations.iter().map(|o| RestoreStepRecord {
        component_type: o.kind.into(),
        component_identifier: o.application_id.clone(),
        status: o.status.into(),
        error_code: None,
        error_message: None,
        duration_ms: o.ms,
    })
}

pub fn restore_workspace(
    db: &mut Database,
    workspace: &str,
    args: &RestoreArgs,
    log: &mut dyn FnMut(&str),
) -> Result<RestoreOutcome> {
    // Per-phase timings: prepare, save, stop commands, then the engine's own
    // phases, then the wait for the cleanup.
    let mut phases = Vec::new();
    let mut mark = Instant::now();
    let ctx = db.find_context(workspace)?;

    // Imported workspaces can name any program to start, so they must be
    // reviewed and approved first. A dry run only reads, so it is always allowed.
    if !args.dry_run && !db.is_trusted(ctx.id)? {
        anyhow::bail!(
            "'{name}' was imported from a file and has not been approved. Review it with: contextflow workspace trust \"{name}\"",
            name = ctx.name
        );
    }
    // Which snapshot: an explicit --version, else the pinned one, else the
    // newest one saved with these screens, else the latest.
    let mut layout_note = None;
    let version = match args.version {
        Some(v) => Some(v),
        None => match db.pinned_version(ctx.id)? {
            Some(p) => Some(p),
            None if args.match_display => {
                let current = cf_windows::enumerate_monitors().unwrap_or_default();
                let candidates: Vec<(u32, Vec<cf_core::MonitorInfo>)> = db
                    .list_snapshots(ctx.id)?
                    .iter()
                    .take(crate::display::LOOKBACK)
                    .filter_map(|s| {
                        db.get_snapshot(ctx.id, Some(s.version))
                            .ok()
                            .map(|full| (s.version, full.payload.monitors))
                    })
                    .collect();
                let chosen = crate::display::pick(&candidates, &current);
                if let Some(v) = chosen {
                    let msg = format!("using v{v}, the newest layout saved with these screens");
                    log(&msg);
                    layout_note = Some(msg);
                }
                chosen
            }
            None => None,
        },
    };
    let snapshot = db.get_snapshot(ctx.id, version)?;

    // Refuse to act on a snapshot that fails its integrity check.
    let check = db.verify_snapshot(ctx.id, Some(snapshot.version))?;
    if !check.ok() {
        anyhow::bail!(
            "snapshot v{} of '{}' failed its integrity check and was not restored",
            snapshot.version,
            ctx.name
        );
    }

    // Only one real restore at a time: a second double-click would otherwise
    // see "not running" and start every app again. The guard is held until this
    // function returns (and the OS frees it if the process dies).
    let _restore_lock = if args.dry_run {
        None
    } else {
        match cf_windows::try_lock_instance(RESTORE_LOCK)? {
            Some(lock) => {
                wait_for_background_capture(log);
                Some(lock)
            }
            None => return Err(RestoreBusy.into()),
        }
    };

    lap(&mut phases, &mut mark, "prepare");

    let was_in = db.active_context()?.filter(|p| *p != ctx.id);
    let switching = !args.dry_run && args.only.is_empty();
    let mut commands = Vec::new();

    // Save the workspace we're leaving before its leave rules close anything. A
    // dry run or a retry of a few programs isn't a switch.
    let mut left = match &args.save_before_leaving {
        Some(cfg) if !args.dry_run && args.only.is_empty() => {
            crate::autosave::save_active(db, cfg, Some(ctx.id), args.leave_note.as_deref(), log)
        }
        _ => Default::default(),
    };
    lap(&mut phases, &mut mark, "save");
    // Nothing of the workspace being left is stopped or closed when saving it
    // failed (see `leave_rules_may_run`).
    let may_close = leave_rules_may_run(&mut left, log);

    // Whether anything of the workspace we were in was undone (its stop
    // commands ran, or its leave rules are queued). If this restore then fails,
    // we are no longer in that workspace either.
    let mut left_previous = false;

    // The stop commands of the workspace we're leaving, before anything closes.
    // They share one minute and stop at Cancel, so they can't hold the new desk
    // back for long.
    if switching && may_close {
        if let Some(prev) = was_in.and_then(|p| db.find_context(&p.to_string()).ok()) {
            if db.is_trusted(prev.id).unwrap_or(false) {
                let specs = db.workspace_commands(prev.id).unwrap_or_default().on_leave;
                if !specs.is_empty() {
                    let prev_env = db.workspace_env(prev.id).unwrap_or_default();
                    let limit = crate::commands::Limit::new(
                        crate::commands::PHASE_LIMIT,
                        args.cancel.clone(),
                    );
                    commands.extend(crate::commands::run_all(
                        &specs, &prev_env, &prev.name, "stop", &limit, log,
                    ));
                    left_previous = true;
                }
            }
        }
    }

    // What to close: leave the workspace we were in, then close what this one
    // doesn't want. Programs this snapshot restores are never closed, and a
    // partial restore (--only) isn't a workspace switch. It is closed while the
    // new desk is coming up (see below), not before: a program that is slow to
    // close must not delay it.
    let mut jobs: Vec<CleanupJob> = Vec::new();
    let mut keep = HashSet::new();
    if !args.dry_run && !args.skip_cleanup && args.only.is_empty() && may_close {
        let (planned, kept, leaves) = switch_cleanup(db, &ctx, &snapshot, &args.always_on)?;
        (jobs, keep) = (planned, kept);
        left_previous |= leaves;
        for job in &jobs {
            log(cleanup_intro(job.phase));
        }
    }

    lap(&mut phases, &mut mark, "stop");

    let started = Utc::now();
    // Only trusted workspaces may supply environment variables (and never on dry run).
    let target_env = if !args.dry_run && db.is_trusted(ctx.id).unwrap_or(false) {
        db.workspace_env(ctx.id).unwrap_or_default()
    } else {
        cf_core::WorkspaceEnv::default()
    };
    let app_settle = db
        .app_settle_hints()
        .unwrap_or_default()
        .into_iter()
        .map(|(app, ms)| (app, Duration::from_millis(ms)))
        .collect();
    let opts = RestoreOptions {
        timeout: args.timeout,
        app_settle,
        only: args.only.clone(),
        dry_run: args.dry_run,
        // An unapproved import is only described (see `describe_only`).
        describe_only: args.dry_run && !db.is_trusted(ctx.id).unwrap_or(false),
        max_tabs_per_window: args.max_tabs_per_window,
        overall_timeout: args.overall_timeout,
        cancel: args.cancel.clone(),
        env: target_env.clone(),
        ..Default::default()
    };
    // What is open before the new desk comes up: whatever of it the restore
    // doesn't take over isn't this workspace's (see `remember_entry` below).
    let open_before = if switching {
        open_windows()
    } else {
        Vec::new()
    };
    // The cleanup runs on its own thread while the desk comes up. The first
    // thing it can affect is the report, so it is waited for before that.
    let (run, cleanups, cleanup_wait) = alongside(
        || {
            in_parallel(&jobs, |job| {
                execute_cleanup(job, &keep, args.cancel.clone())
            })
        },
        || cf_engine::restore(&WindowsDesktop, &snapshot.payload, &opts, log),
    );
    // The engine counts from its own start; the switch began earlier.
    let before_engine: u64 = phases.iter().map(|(_, ms)| ms).sum();
    let first_window_ms = run.first_window_ms.map(|ms| before_engine + ms);
    phases.extend(run.phases.iter().copied());
    // Time spent waiting for the cleanup after the desk was ready: zero when
    // it finished first.
    phases.push(("cleanup", cleanup_wait.as_millis() as u64));
    let timing = describe_phases(&phases, first_window_ms);

    tracing::info!(
        workspace = %ctx.name,
        version = snapshot.version,
        overall = run.overall.as_str(),
        dry_run = args.dry_run,
        timing = %timing,
        "restore finished"
    );
    if !args.dry_run {
        log(&timing);
        let phase_records = phases.iter().map(|(name, ms)| RestoreStepRecord {
            component_type: "phase".into(),
            component_identifier: (*name).into(),
            status: "success".into(),
            error_code: None,
            error_message: None,
            duration_ms: *ms,
        });
        let first_window = first_window_ms.map(|ms| RestoreStepRecord {
            component_type: "milestone".into(),
            component_identifier: "first_window".into(),
            status: "success".into(),
            error_code: None,
            error_message: None,
            duration_ms: ms,
        });
        let records: Vec<RestoreStepRecord> = run
            .steps
            .iter()
            .map(|s| RestoreStepRecord {
                component_type: "application".into(),
                component_identifier: s.application_id.clone(),
                status: s.status.as_str().into(),
                error_code: s.code.map(String::from),
                error_message: (!s.message.is_empty()).then(|| s.message.clone()),
                duration_ms: s.duration_ms,
            })
            .chain(phase_records)
            .chain(first_window)
            .chain(observation_records(&run.observations))
            .collect();
        db.record_restore_run(
            snapshot.id,
            started,
            Utc::now(),
            run.overall.as_str(),
            &records,
        )?;
    }
    // Remember where we are, so the next restore knows what to leave. A restore
    // that achieved nothing or was cancelled doesn't enter the workspace.
    let cancelled = args
        .cancel
        .as_ref()
        .is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed));
    if switching {
        if !cancelled && run.overall != cf_core::RestoreStatus::Failed {
            db.set_active_context(Some(ctx.id))?;
            // What was already open and the restore didn't take over (the
            // programs of the workspace just left, say) is not this
            // workspace's: its automatic saves leave it out.
            let foreign = crate::autosave::foreign_windows(
                &snapshot.payload,
                &open_before,
                &run.placed_windows,
                &open_windows(),
            );
            crate::autosave::remember_entry(db, ctx.id, &foreign);
            // Its start commands, once its programs are back (trusted is checked above).
            let specs = db.workspace_commands(ctx.id).unwrap_or_default().on_enter;
            let limit =
                crate::commands::Limit::new(crate::commands::PHASE_LIMIT, args.cancel.clone());
            commands.extend(crate::commands::run_all(
                &specs,
                &target_env,
                &ctx.name,
                "start",
                &limit,
                log,
            ));
            // Back in it: no longer parked, unless Cancel came during its start
            // commands (then Resume can still finish the job). A failure here
            // costs only the stack entry.
            let cancelled_late = args
                .cancel
                .as_ref()
                .is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed));
            if !cancelled_late {
                let _ = crate::park::resumed(db, ctx.id);
            }
        } else if left_previous {
            db.set_active_context(None)?;
        }
        let kind = if was_in.is_some() {
            cf_storage::EventKind::Switch
        } else {
            cf_storage::EventKind::Restore
        };
        let _ = db.record_event(
            kind,
            Some(ctx.id),
            was_in,
            Some(snapshot.version),
            args.leave_note.as_deref(),
        );
    }
    Ok(RestoreOutcome {
        context: ctx,
        snapshot,
        run,
        cleanups,
        left,
        layout_note,
        commands,
    })
}

#[cfg(test)]
mod tests {
    /// A workspace without cleanup rules is previewed at once: there is
    /// nothing to measure, so the CPU sample is not taken.
    #[test]
    fn a_workspace_without_rules_is_previewed_without_measuring() {
        let db = cf_storage::Database::open_in_memory().unwrap();
        db.create_context("plain", None).unwrap();
        let began = std::time::Instant::now();
        let plan =
            super::preview_cleanup_sampled(&db, "plain", super::CleanupPhase::Entering, &[], true)
                .unwrap();
        assert!(plan.items.is_empty());
        assert!(
            began.elapsed() < super::CPU_SAMPLE / 2,
            "took {:?}",
            began.elapsed()
        );
    }

    #[test]
    fn a_workspace_with_unmatched_rules_is_previewed_without_measuring() {
        let db = cf_storage::Database::open_in_memory().unwrap();
        let ctx = db.create_context("rules", None).unwrap();
        db.set_cleanup_config(
            ctx.id,
            cf_core::CleanupConfig {
                on_enter: vec![cf_core::CleanupTarget {
                    process: "definitely_not_running_cf_probe_xyz".into(),
                    mode: cf_core::CloseMode::Graceful,
                }],
                on_exit: Vec::new(),
            },
        )
        .unwrap();
        let began = std::time::Instant::now();
        let plan =
            super::preview_cleanup_sampled(&db, "rules", super::CleanupPhase::Entering, &[], true)
                .unwrap();
        assert_eq!(plan.items.len(), 1);
        assert_eq!(plan.items[0].action, cf_cleanup::PlannedAction::NotRunning);
        assert!(
            began.elapsed() < super::CPU_SAMPLE / 2,
            "took {:?}",
            began.elapsed()
        );
    }

    /// The preview of a switch shows both sides (the workspace left and the
    /// one entered), for the version previewed, as the switch runs them.
    #[test]
    fn a_switch_preview_shows_both_sides_for_the_previewed_version() {
        use cf_core::{CleanupConfig, CloseMode};
        let rule = |p: &str| CleanupTarget {
            process: p.into(),
            mode: CloseMode::Graceful,
        };
        let mut db = cf_storage::Database::open_in_memory().unwrap();
        let left = db.create_context("Left", None).unwrap();
        let entered = db.create_context("Entered", None).unwrap();
        db.set_cleanup_config(
            left.id,
            CleanupConfig {
                on_enter: Vec::new(),
                on_exit: vec![rule("cf_probe_left_xyz")],
            },
        )
        .unwrap();
        db.set_cleanup_config(
            entered.id,
            CleanupConfig {
                on_enter: vec![rule("cf_probe_entered_xyz"), rule("cf_probe_kept_xyz")],
                on_exit: Vec::new(),
            },
        )
        .unwrap();
        // v1 restores the "kept" program; v2 doesn't.
        let mut with_kept = cf_core::SnapshotPayload::default();
        with_kept.applications.push(cf_core::ApplicationState {
            application_id: "cf_probe_kept_xyz".into(),
            executable_path: r"C:\x\cf_probe_kept_xyz.exe".into(),
            launch_arguments: Vec::new(),
            working_directory: None,
            adapter_id: None,
            adapter_state: serde_json::Value::Null,
        });
        db.create_snapshot(entered.id, with_kept, cf_core::CaptureStatus::Complete)
            .unwrap();
        db.create_snapshot(
            entered.id,
            cf_core::SnapshotPayload::default(),
            cf_core::CaptureStatus::Complete,
        )
        .unwrap();
        db.set_active_context(Some(left.id)).unwrap();

        let names = |version| {
            let plan = super::preview_switch_cleanup(&db, "Entered", version, &[], false).unwrap();
            plan.items
                .into_iter()
                .map(|i| (i.process, i.action))
                .collect::<Vec<_>>()
        };
        let v1 = names(Some(1));
        assert_eq!(v1.len(), 3, "{v1:?}");
        assert_eq!(
            v1[0].0, "cf_probe_left_xyz",
            "the side being left comes first"
        );
        assert!(
            matches!(v1[2].1, cf_cleanup::PlannedAction::KeptByWorkspace),
            "{v1:?}"
        );
        let v2 = names(Some(2));
        assert!(
            matches!(v2[2].1, cf_cleanup::PlannedAction::NotRunning),
            "{v2:?}"
        );
    }

    /// A checkpoint must see a restore held by anyone, and checking must not
    /// keep the lock.
    #[cfg(windows)]
    #[test]
    fn a_running_restore_is_seen_and_checking_leaves_the_lock_free() {
        let Some(held) = cf_windows::try_lock_instance(super::RESTORE_LOCK).unwrap() else {
            return; // a real restore is running on this machine; nothing to test
        };
        assert!(super::restore_running());
        drop(held);
        assert!(!super::restore_running());
        assert!(
            cf_windows::try_lock_instance(super::RESTORE_LOCK)
                .unwrap()
                .is_some(),
            "checking released the lock again"
        );
    }

    /// A background capture and a restore never overlap: the capture is refused
    /// while a restore holds its lock, and the capture lock is seen while held.
    /// Looking at a lock must not take it.
    #[cfg(windows)]
    #[test]
    fn a_background_capture_and_a_restore_never_overlap() {
        // Tests run in parallel and another one takes the restore lock too.
        let Some(restoring) = cf_windows::try_lock_instance(super::RESTORE_LOCK).unwrap() else {
            return;
        };
        assert!(super::background_capture().is_none());
        assert!(
            !cf_windows::is_instance_locked(super::CAPTURE_LOCK),
            "a refused capture must not keep its lock"
        );
        drop(restoring);

        let Some(capturing) = super::background_capture() else {
            return; // a real restore or checkpoint is running on this machine
        };
        assert!(cf_windows::is_instance_locked(super::CAPTURE_LOCK));
        assert!(super::background_capture().is_none(), "only one at a time");
        drop(capturing);
        assert!(!cf_windows::is_instance_locked(super::CAPTURE_LOCK));
        // Looking left nothing behind: the lock can still be taken.
        assert!(cf_windows::try_lock_instance(super::CAPTURE_LOCK)
            .unwrap()
            .is_some());
    }

    use super::{CleanupJob, CleanupPhase};
    use cf_core::CleanupTarget;
    use std::time::Duration;

    /// A workspace whose save failed must not have its programs closed: its
    /// layout would be lost and its programs too.
    #[test]
    fn leave_rules_are_skipped_only_when_saving_failed() {
        let mut lines = Vec::new();
        let mut fine = crate::autosave::AutoSave {
            note: Some("Nothing had changed since its last save.".into()),
            ..Default::default()
        };
        assert!(super::leave_rules_may_run(&mut fine, &mut |l| lines.push(l.to_string())));
        assert_eq!(
            fine.note.as_deref(),
            Some("Nothing had changed since its last save.")
        );
        assert!(lines.is_empty());

        let mut failed = crate::autosave::AutoSave {
            note: Some("It could not be saved: the disk is full.".into()),
            problem: true,
            ..Default::default()
        };
        assert!(!super::leave_rules_may_run(&mut failed, &mut |l| lines.push(l.to_string())));
        assert_eq!(
            failed.note.as_deref(),
            Some("It could not be saved: the disk is full. Its stop commands and cleanup rules were skipped, so nothing was closed.")
        );
        assert_eq!(lines.len(), 1);
    }

    fn target(name: &str) -> CleanupTarget {
        CleanupTarget {
            process: name.into(),
            mode: Default::default(),
        }
    }

    fn job(phase: CleanupPhase, names: &[&str]) -> CleanupJob {
        CleanupJob {
            phase,
            workspace: "w".into(),
            targets: names.iter().map(|n| target(n)).collect(),
        }
    }

    #[test]
    fn a_program_in_both_jobs_is_closed_by_the_first_only() {
        let mut jobs = vec![
            job(CleanupPhase::Leaving, &["Docker", "steam"]),
            job(CleanupPhase::Entering, &["discord", "DOCKER", "steam"]),
        ];
        super::drop_repeats(&mut jobs);
        let names = |j: &CleanupJob| {
            j.targets
                .iter()
                .map(|t| t.process.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&jobs[0]), ["Docker", "steam"]);
        assert_eq!(names(&jobs[1]), ["discord"]);
    }

    #[test]
    fn jobs_run_at_the_same_time_and_results_keep_their_order() {
        // Each job waits until the other has started: only possible if they
        // run together.
        let barrier = std::sync::Barrier::new(2);
        let out = super::in_parallel(&[1, 2], |n| {
            barrier.wait();
            *n * 10
        });
        assert_eq!(out, [10, 20]);
    }

    #[test]
    fn a_job_that_crashes_does_not_lose_the_others() {
        let out = super::in_parallel(&[1, 2, 3], |n| {
            assert!(*n != 2, "boom");
            *n
        });
        assert_eq!(out, [1, 3]);
    }

    /// The background work runs *while* the foreground does: it reports back
    /// to a foreground that is still waiting. Run one after the other, the
    /// foreground would time out.
    #[test]
    fn the_background_work_runs_while_the_foreground_does() {
        let (tx, rx) = std::sync::mpsc::channel();
        let (seen, back, _) = super::alongside(
            move || {
                tx.send("background").unwrap();
                vec![1, 2]
            },
            || rx.recv_timeout(Duration::from_secs(5)).ok(),
        );
        assert_eq!(seen, Some("background"));
        assert_eq!(back, vec![1, 2]);
    }

    #[test]
    fn the_wait_for_slow_background_work_is_measured() {
        let (_, _, waited) =
            super::alongside(|| std::thread::sleep(Duration::from_millis(200)), || ());
        assert!(waited >= Duration::from_millis(100), "{waited:?}");

        let (_, _, waited) =
            super::alongside(|| (), || std::thread::sleep(Duration::from_millis(100)));
        assert!(
            waited < Duration::from_millis(50),
            "{waited:?}: it was done first"
        );
    }

    #[test]
    fn a_failing_background_job_does_not_take_the_restore_down() {
        let (out, back, _) =
            super::alongside(|| -> Vec<u8> { panic!("cleanup crashed") }, || "restored");
        assert_eq!(out, "restored");
        assert!(back.is_empty());
    }

    #[test]
    fn phases_are_described_with_their_total() {
        let phases = [("save", 310), ("wait", 5100), ("place", 0)];
        assert_eq!(
            super::describe_phases(&phases, None),
            "ready in 5.4 s: save 310 ms, wait 5.1 s, place 0 ms"
        );
        assert_eq!(
            super::describe_phases(&phases, Some(420)),
            "ready in 5.4 s, first window after 420 ms: save 310 ms, wait 5.1 s, place 0 ms"
        );
    }
}
