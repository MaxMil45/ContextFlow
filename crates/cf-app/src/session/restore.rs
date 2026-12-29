//! Full workspace switch & restore orchestration and phase timing.

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use chrono::Utc;

use cf_engine::{RestoreOptions, RestoreRun, WindowsDesktop};
use cf_storage::{Database, RestoreStepRecord};

use super::cleanup::{
    alongside, cleanup_intro, execute_cleanup, in_parallel, leave_rules_may_run, switch_cleanup,
    CleanupJob,
};
use super::locks::{wait_for_background_capture, RestoreBusy, RESTORE_LOCK};
use super::{RestoreArgs, RestoreOutcome};

/// The windows open now, as (handle, process id, application id).
fn open_windows() -> Vec<crate::autosave::OpenWindow> {
    let open = crate::put_away::open_now();
    open.into_iter().map(|w| w.id).collect()
}

/// End the phase that began at `mark` and start timing the next one.
fn lap(phases: &mut Vec<(&'static str, u64)>, mark: &mut Instant, name: &'static str) {
    phases.push((name, mark.elapsed().as_millis() as u64));
    *mark = Instant::now();
}

/// The phase that only waits for the cleanup after the desk is ready. It is
/// listed, but not counted in "ready in": the windows were already in place.
pub const CLEANUP_PHASE: &str = "cleanup";

/// How the line of [`describe_phases`] starts.
const READY_IN: &str = "ready in ";

/// Where the time of a switch went, for the log and the health check:
/// "ready in 6.2 s, first window after 0.4 s: prepare 12 ms, save 310 ms, ...".
/// `first_window_ms` counts from the start of the switch. The cleanup wait
/// ([`CLEANUP_PHASE`]) is shown but left out of the "ready in" total.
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
        "{READY_IN}{}{first}: {}",
        time(
            phases
                .iter()
                .filter(|(name, _)| name.as_ref() != CLEANUP_PHASE)
                .map(|(_, ms)| ms)
                .sum()
        ),
        parts.join(", ")
    )
}

/// Whether a progress line is the one [`describe_phases`] wrote.
pub fn is_timing(line: &str) -> bool {
    line.starts_with(READY_IN)
}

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

fn is_cancelled(cancel: &Option<Arc<AtomicBool>>) -> bool {
    cancel
        .as_ref()
        .is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed))
}

fn cancelled_restore_run() -> RestoreRun {
    RestoreRun {
        steps: Vec::new(),
        overall: cf_core::RestoreStatus::Skipped,
        phases: Vec::new(),
        first_window_ms: None,
        placed_windows: Vec::new(),
        moved_windows: Vec::new(),
        missing_windows: Vec::new(),
        observations: Vec::new(),
    }
}

/// Park the workspace that was just left, if that was asked for. Before it is
/// left, a switch can still fail or be cancelled, and Resume would then offer
/// the workspace you never went away from. Returns its name. Not being able to
/// costs only the entry for Resume, never the switch.
fn park_left(db: &Database, args: &RestoreArgs) -> Option<String> {
    let id = args.park?;
    let done = db
        .find_context(&id.to_string())
        .map_err(anyhow::Error::from)
        .and_then(|ctx| {
            crate::park::park(db, id, args.leave_note.as_deref())?;
            Ok(ctx.name)
        });
    done.inspect_err(|e| tracing::warn!("could not park the workspace: {e:#}"))
        .ok()
}

/// Restore a workspace's snapshot onto the real desktop and record the run.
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
                let chosen = crate::display::pick(db, ctx.id, &current)?;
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
                wait_for_background_capture(log)?;
                Some(lock)
            }
            None => return Err(RestoreBusy.into()),
        }
    };

    lap(&mut phases, &mut mark, "prepare");

    let active = db.active_context()?;
    if let Some(expected) = args.park {
        if active != Some(expected) {
            return Err(cf_storage::StorageError::Conflict(
                "the active workspace changed; nothing was switched".into(),
            )
            .into());
        }
    }
    let was_in = active.filter(|p| *p != ctx.id);
    let switching = !args.dry_run && !args.layout_only && args.only.is_empty();
    let mut commands = Vec::new();

    // Already cancelled before any side effect: skip saving, cleanup, restore,
    // and history writes altogether.
    if !args.dry_run && is_cancelled(&args.cancel) {
        return Ok(RestoreOutcome {
            context: ctx,
            snapshot,
            run: cancelled_restore_run(),
            cleanups: Vec::new(),
            left: Default::default(),
            layout_note,
            commands,
            cleanup_wait_ms: 0,
            parked: None,
        });
    }

    // Check the destination's secrets before stopping the current workspace.
    // A layout-only restore never launches apps or commands, so secrets aren't needed.
    let target_env = if !args.dry_run && !args.layout_only && db.is_trusted(ctx.id)? {
        db.workspace_env(ctx.id)?
    } else {
        cf_core::WorkspaceEnv::default()
    };

    // Save the workspace we're leaving before its leave rules close anything. A
    // dry run, layout-only pass, or retry of a few programs isn't a switch.
    let mut left = match &args.save_before_leaving {
        Some(cfg) if !args.dry_run && !args.layout_only && args.only.is_empty() => {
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
                    let prev_env = db.workspace_env(prev.id)?;
                    let limit = crate::commands::Limit::new(
                        crate::commands::PHASE_LIMIT,
                        args.cancel.clone(),
                    );
                    let ran = crate::commands::run_all(
                        &specs, &prev_env, &prev.name, "stop", &limit, log,
                    );
                    // Cancelled before any started: nothing was stopped.
                    left_previous = ran.iter().any(|c| c.started);
                    commands.extend(ran);
                }
            }
        }
    }

    // If cancelled during auto-save or stop commands, skip switch_cleanup,
    // open_windows, alongside/cf_engine::restore, and restore_runs history writes.
    if !args.dry_run && is_cancelled(&args.cancel) {
        let mut parked = None;
        if switching && left_previous {
            db.set_active_context(None)?;
            if let Some(prev) = was_in {
                let _ = db.record_event(
                    cf_storage::EventKind::Leave,
                    Some(prev),
                    None,
                    left.saved_version,
                    args.leave_note.as_deref(),
                );
            }
            parked = park_left(db, args);
        }
        return Ok(RestoreOutcome {
            context: ctx,
            snapshot,
            run: cancelled_restore_run(),
            cleanups: Vec::new(),
            left,
            layout_note,
            commands,
            cleanup_wait_ms: 0,
            parked,
        });
    }

    // What to close: leave the workspace we were in, then close what this one
    // doesn't want. Programs this snapshot restores are never closed, and a
    // partial restore (--only) isn't a workspace switch. It is closed while the
    // new desk is coming up (see below), not before: a program that is slow to
    // close must not delay it.
    let mut jobs: Vec<CleanupJob> = Vec::new();
    let mut keep = HashSet::new();
    if !args.dry_run && !args.skip_cleanup && !args.layout_only && args.only.is_empty() && may_close
    {
        (jobs, keep) = switch_cleanup(db, &ctx, &snapshot, &args.always_on)?;
        for job in &jobs {
            log(cleanup_intro(job.phase));
        }
    }

    lap(&mut phases, &mut mark, "stop");

    let started = Utc::now();
    let app_settle = db
        .app_settle_hints()
        .unwrap_or_default()
        .into_iter()
        .map(|(app, ms)| (app, Duration::from_millis(ms)))
        .collect();
    let mut opts = RestoreOptions {
        timeout: args.timeout,
        app_settle,
        only: args.only.clone(),
        dry_run: args.dry_run,
        // An unapproved import is only described (see `describe_only`).
        describe_only: args.dry_run && !db.is_trusted(ctx.id).unwrap_or(false),
        max_tabs_per_window: args.max_tabs_per_window,
        overall_timeout: args.overall_timeout,
        cancel: args.cancel.clone(),
        finish_early: args.finish_early.clone(),
        env: target_env.clone(),
        layout_only: args.layout_only,
        no_focus: args.no_focus,
        office_documents: args.office_documents,
        ..Default::default()
    };
    if switching {
        crate::put_away::bring_back(db, ctx.id, &crate::put_away::open_now(), &mut |h| {
            cf_windows::unminimize_window(h)
        });
    }
    opts.same_windows = crate::same_windows::still_open(db, &snapshot);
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
    // The workspace left is really left only if cleanup closed something:
    // when nothing was open, all are protected or kept, or the cleanup was
    // cancelled first, a switch that then fails keeps you where you were.
    // The entering rules of the new workspace count too: what they closed may
    // have been the old workspace's, so its desk is no longer as it was.
    left_previous |= was_in.is_some()
        && cleanups.iter().any(|r| {
            r.results.iter().any(|t| {
                t.closed_some
                    || matches!(
                        t.outcome,
                        cf_cleanup::Outcome::Closed | cf_cleanup::Outcome::Terminated
                    )
            })
        });
    // The engine counts from its own start; the switch began earlier.
    let before_engine: u64 = phases.iter().map(|(_, ms)| ms).sum();
    let first_window_ms = run.first_window_ms.map(|ms| before_engine + ms);
    phases.extend(run.phases.iter().copied());
    // Time spent waiting for the cleanup after the desk was ready: zero when
    // it finished first.
    let cleanup_wait_ms = cleanup_wait.as_millis() as u64;
    phases.push((CLEANUP_PHASE, cleanup_wait_ms));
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
        // The programs have already been started: failing to write the
        // history (the snapshot was deleted meanwhile, say) must not skip
        // entering the workspace and its start commands below.
        if let Err(e) = db.record_restore_run(
            snapshot.id,
            started,
            Utc::now(),
            run.overall.as_str(),
            &records,
        ) {
            tracing::warn!("recording the restore in its history failed: {e}");
            log(&format!(
                "note: this restore could not be added to its history: {e}"
            ));
        }
    }
    // Remember where we are, so the next restore knows what to leave. A restore
    // that achieved nothing or was cancelled doesn't enter the workspace.
    let cancelled = args
        .cancel
        .as_ref()
        .is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed));
    let mut parked = None;
    if switching {
        let entered = !cancelled && run.overall != cf_core::RestoreStatus::Failed;
        if entered {
            db.set_active_context(Some(ctx.id))?;
            // Read before `remember_entry` replaces the record. A workspace
            // whose save failed is left where it is, like its leave rules.
            let left_desk = was_in.filter(|_| may_close).and_then(|prev| {
                Some(crate::put_away::Left {
                    workspace: prev,
                    saved: db.get_snapshot(prev, None).ok()?.payload,
                    not_its_own: crate::autosave::open_on_entry(db, prev),
                })
            });
            // What was already open and the restore didn't take over (the
            // programs of the workspace just left, say) is not this
            // workspace's: its automatic saves leave it out.
            let open_after = crate::put_away::open_now();
            let handles: Vec<_> = open_after.iter().map(|w| w.id.clone()).collect();
            let mut foreign = crate::autosave::foreign_windows(
                &snapshot.payload,
                &open_before,
                &run.placed_windows,
                &handles,
            );
            // Its own from last time, even if the version restored (a pinned
            // one, say) doesn't list them.
            let own = crate::put_away::windows_of(db, ctx.id);
            foreign.retain(|w| !own.contains(w));
            crate::autosave::remember_entry(db, ctx.id, &foreign);
            crate::missing::remember(
                db,
                ctx.id,
                &snapshot.payload,
                &run,
                &[],
                &open_before,
                &handles,
            );
            let rules = args
                .put_away
                .as_ref()
                .map(|capture| crate::put_away::Rules {
                    capture,
                    closing: jobs
                        .iter()
                        .flat_map(|j| &j.targets)
                        .map(|t| crate::workspace::normalize_process_stem(&t.process))
                        .collect(),
                });
            let away = crate::put_away::settle(
                db,
                ctx.id,
                left_desk.as_ref(),
                &run.placed_windows,
                &foreign,
                &open_after,
                rules.as_ref(),
                &mut |h| cf_windows::minimize_window(h),
            );
            if away > 0 {
                log(&format!("put {away} window(s) of the last workspace away"));
            }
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
        // The timeline shows only what happened: a switch that failed or was
        // cancelled did not enter the workspace, though it may have left one.
        if entered {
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
        } else if let (true, Some(prev)) = (left_previous, was_in) {
            let _ = db.record_event(
                cf_storage::EventKind::Leave,
                Some(prev),
                None,
                left.saved_version,
                args.leave_note.as_deref(),
            );
        }
        if was_in.is_some() && (entered || left_previous) {
            parked = park_left(db, args);
        }
        // It failed or was cancelled, but this is the workspace you were in
        // and still are: its automatic saves go on.
        if !entered && active == Some(ctx.id) && !left_previous {
            let open = open_windows();
            let payload = &snapshot.payload;
            crate::missing::remember(db, ctx.id, payload, &run, &[], &[], &open);
        }
    } else if !args.dry_run && !args.layout_only && active == Some(ctx.id) {
        // A few programs tried once more.
        let open = open_windows();
        let payload = &snapshot.payload;
        crate::missing::remember(db, ctx.id, payload, &run, &args.only, &[], &open);
    }
    Ok(RestoreOutcome {
        context: ctx,
        snapshot,
        run,
        cleanups,
        left,
        layout_note,
        commands,
        cleanup_wait_ms,
        parked,
    })
}
