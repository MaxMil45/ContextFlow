//! Workspace cleanup orchestration, previews, manual cleanup, and leaving a workspace.

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;

use cf_cleanup::{CleanupPlan, WindowsProcesses};
use cf_config::Config;
use cf_core::{CleanupTarget, CloseMode, Context, ContextId, Snapshot};
use cf_storage::Database;

use super::locks::{wait_for_background_capture, RestoreBusy, RESTORE_LOCK};
use super::sampling::plan_now;
use super::{CleanupPhase, CleanupReport, LeaveOutcome};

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
pub(super) struct CleanupJob {
    pub(super) phase: CleanupPhase,
    pub(super) workspace: String,
    pub(super) targets: Vec<CleanupTarget>,
}

pub(super) fn cleanup_intro(phase: CleanupPhase) -> &'static str {
    match phase {
        CleanupPhase::Leaving => "closing programs from the workspace you're leaving",
        CleanupPhase::Entering => "closing distracting programs",
    }
}

/// Close the programs of one job. Never touches a protected program or one in
/// `keep`.
pub(super) fn execute_cleanup(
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
/// outcome (or try to end a process that has just gone). The one that is kept
/// takes the stronger of the two ways: a rule that says to force close still
/// does, when an earlier job would only have asked.
pub(super) fn drop_repeats(jobs: &mut [CleanupJob]) {
    let name = |t: &CleanupTarget| crate::workspace::normalize_process_stem(&t.process);
    for later in 1..jobs.len() {
        let (earlier, rest) = jobs.split_at_mut(later);
        rest[0].targets.retain(|t| {
            let mut repeat = false;
            for first in earlier.iter_mut().flat_map(|j| &mut j.targets) {
                if name(first) == name(t) {
                    repeat = true;
                    if t.mode == CloseMode::Force {
                        first.mode = CloseMode::Force;
                    }
                }
            }
            !repeat
        });
    }
}

/// Run `work` for every item at once, each on its own thread, and return the
/// results in the order of `items`. An item whose thread panicked has no result.
pub(super) fn in_parallel<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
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
pub(super) fn alongside<T, R: Default + Send>(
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
/// always-on ones, are kept. Shared by the switch and its preview, so the preview shows what it does.
pub(super) fn switch_cleanup(
    db: &Database,
    ctx: &Context,
    snapshot: &Snapshot,
    always_on: &[String],
) -> Result<(Vec<CleanupJob>, HashSet<String>)> {
    let mut keep = snapshot_app_ids(snapshot);
    keep.extend(always_on.iter().cloned());
    let mut jobs = Vec::new();
    let previous: Option<ContextId> = db.active_context()?.filter(|p| *p != ctx.id);
    if let Some(previous) = previous {
        if let Ok(prev_ctx) = db.find_context(&previous.to_string()) {
            // Match `leave_after_save` and stop commands: never run Focus rules
            // belonging to an unapproved workspace. (`ctx` itself is checked by
            // `restore_workspace` before any real switch, while previews still
            // list its rules.)
            if db.is_trusted(previous).unwrap_or(false) {
                jobs.push(CleanupJob {
                    phase: CleanupPhase::Leaving,
                    workspace: prev_ctx.name,
                    targets: db.cleanup_config(previous)?.on_exit,
                });
            }
        }
    }
    jobs.push(CleanupJob {
        phase: CleanupPhase::Entering,
        workspace: ctx.name.clone(),
        targets: db.cleanup_config(ctx.id)?.on_enter,
    });
    drop_repeats(&mut jobs);
    jobs.retain(|j| !j.targets.is_empty());
    Ok((jobs, keep))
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
    let (jobs, keep) = switch_cleanup(db, &ctx, &snapshot, always_on)?;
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

/// Run one side of a workspace's cleanup now, on request (not as part of a
/// restore). The active workspace is not changed.
/// With `expected`, the rules the person confirmed: if the saved rules differ
/// (an edit landed after the preview), nothing is closed. With `only`, just
/// those programs (the ones the confirmation listed) may be closed: one that
/// started after the preview is left alone.
/// Refused with [`RestoreBusy`] while a restore or a leave is running.
pub fn run_cleanup_now(
    db: &Database,
    workspace: &str,
    phase: CleanupPhase,
    always_on: &[String],
    expected: Option<&[CleanupTarget]>,
    only: Option<&[String]>,
    log: &mut dyn FnMut(&str),
) -> Result<CleanupReport> {
    let (ctx, mut targets, keep) = cleanup_inputs(db, workspace, phase, always_on)?;
    if !db.is_trusted(ctx.id)? {
        return Err(cf_storage::StorageError::Conflict(
            "approve this imported workspace before running its focus rules".into(),
        )
        .into());
    }
    if expected.is_some_and(|e| e != targets.as_slice()) {
        return Err(cf_storage::StorageError::Conflict(
            "the rules changed since you looked; nothing was closed".into(),
        )
        .into());
    }
    if let Some(only) = only {
        targets.retain(|t| only.contains(&t.process));
    }
    // Held until the programs are closed: a switch started elsewhere must not
    // run at the same time.
    let _restore_lock = match cf_windows::try_lock_instance(RESTORE_LOCK)? {
        Some(lock) => lock,
        None => return Err(RestoreBusy.into()),
    };
    wait_for_background_capture(log)?;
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
    expected: Option<ContextId>,
    confirmed: Option<&[CleanupTarget]>,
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
    wait_for_background_capture(log)?;
    let Some(active) = db.active_context()? else {
        return Ok(LeaveOutcome {
            workspace: None,
            cleanup: None,
            saved: Default::default(),
            commands: Vec::new(),
        });
    };
    // The person confirmed leaving one workspace; if something switched to
    // another meanwhile, don't save and close that one instead.
    if expected.is_some_and(|e| e != active) {
        return Err(cf_storage::StorageError::Conflict(
            "the active workspace changed; nothing was left or closed".into(),
        )
        .into());
    }
    // Save where you are before anything closes.
    let saved = match save {
        Some(cfg) => crate::autosave::save_active(db, cfg, None, note, log),
        None => Default::default(),
    };
    let ctx = db.find_context(&active.to_string())?;
    leave_after_save(db, &ctx, saved, save, note, confirmed, log)
}

/// Complete a leave after auto-save has run. Kept separate so tests can verify
/// failed-save and succeeded-save state transitions without touching the desktop.
pub(super) fn leave_after_save(
    db: &mut Database,
    ctx: &Context,
    mut saved: crate::autosave::AutoSave,
    save: Option<&Config>,
    note: Option<&str>,
    confirmed: Option<&[CleanupTarget]>,
    log: &mut dyn FnMut(&str),
) -> Result<LeaveOutcome> {
    let may_close = leave_rules_may_run(&mut saved, log);
    let trusted = db.is_trusted(ctx.id).unwrap_or(false);
    // Its stop commands run before anything is closed (they may need the programs).
    let commands = if may_close && trusted {
        let specs = db.workspace_commands(ctx.id).unwrap_or_default().on_leave;
        if specs.is_empty() {
            Vec::new()
        } else {
            // Only the stop commands need these: without any, variables that
            // can't be read must not keep you from leaving.
            let env = db.workspace_env(ctx.id)?;
            let limit = crate::commands::Limit::new(crate::commands::PHASE_LIMIT, None);
            crate::commands::run_all(&specs, &env, &ctx.name, "stop", &limit, log)
        }
    } else {
        Vec::new()
    };
    let config = db.cleanup_config(ctx.id)?;
    // With `confirmed` (what the Leave dialog listed, and how), only those
    // programs may be closed, and only that way: a rule added or changed since
    // closes nothing.
    let on_exit: Vec<CleanupTarget> = match confirmed {
        None => config.on_exit,
        Some(ok) => config
            .on_exit
            .into_iter()
            .filter(|t| ok.contains(t))
            .collect(),
    };
    let report = if may_close && trusted {
        run_cleanup(
            CleanupPhase::Leaving,
            &ctx.name,
            &on_exit,
            &save
                .map(|c| c.capture.normalized_always_on().into_iter().collect())
                .unwrap_or_default(),
            log,
        )
    } else {
        None
    };
    // Only clear the active workspace and record Leave when saving succeeded
    // (or wasn't attempted). If auto-save failed, keep the workspace active so
    // autosave protection stays intact and the open desk is not orphaned.
    if may_close {
        db.set_active_context(None)?;
        let _ = db.record_event(
            cf_storage::EventKind::Leave,
            Some(ctx.id),
            None,
            saved.saved_version,
            note,
        );
    }
    Ok(LeaveOutcome {
        workspace: Some(ctx.name.clone()),
        cleanup: report,
        saved,
        commands,
    })
}

/// Whether anything may close or stop the programs of the workspace being
/// left: its stop commands, its "when leaving" rules and the "when entering"
/// rules of the workspace coming up. Not when saving it failed: what was open
/// would then be lost twice, its layout unsaved and the programs (some
/// force-closed) gone. The save's note then says why nothing was closed.
pub(super) fn leave_rules_may_run(
    saved: &mut crate::autosave::AutoSave,
    log: &mut dyn FnMut(&str),
) -> bool {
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
