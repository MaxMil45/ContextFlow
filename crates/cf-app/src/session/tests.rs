use std::time::Duration;

use cf_core::CleanupTarget;

use super::cleanup::{
    alongside, drop_repeats, in_parallel, leave_after_save, leave_rules_may_run, CleanupJob,
};
use super::sampling::CPU_SAMPLE;
use super::{
    background_capture, describe_phases, is_timing, preview_cleanup_sampled,
    preview_switch_cleanup, restore_running, restore_workspace, run_cleanup_now, CleanupPhase,
    RestoreArgs, RestoreBusy, CAPTURE_LOCK, RESTORE_LOCK,
};

/// A workspace without cleanup rules is previewed at once: there is
/// nothing to measure, so the CPU sample is not taken.
#[test]
fn a_workspace_without_rules_is_previewed_without_measuring() {
    let db = cf_storage::Database::open_in_memory().unwrap();
    db.create_context("plain", None).unwrap();
    let began = std::time::Instant::now();
    let plan = preview_cleanup_sampled(&db, "plain", CleanupPhase::Entering, &[], true).unwrap();
    assert!(plan.items.is_empty());
    assert!(
        began.elapsed() < CPU_SAMPLE / 2,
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
            on_enter: vec![CleanupTarget {
                process: "definitely_not_running_cf_probe_xyz".into(),
                mode: cf_core::CloseMode::Graceful,
            }],
            on_exit: Vec::new(),
        },
    )
    .unwrap();
    let began = std::time::Instant::now();
    let plan = preview_cleanup_sampled(&db, "rules", CleanupPhase::Entering, &[], true).unwrap();
    assert_eq!(plan.items.len(), 1);
    assert_eq!(plan.items[0].action, cf_cleanup::PlannedAction::NotRunning);
    assert!(
        began.elapsed() < CPU_SAMPLE / 2,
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
        let plan = preview_switch_cleanup(&db, "Entered", version, &[], false).unwrap();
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
    let Some(held) = cf_windows::try_lock_instance(RESTORE_LOCK).unwrap() else {
        return; // a real restore is running on this machine; nothing to test
    };
    assert!(restore_running());
    drop(held);
    assert!(!restore_running());
    assert!(
        cf_windows::try_lock_instance(RESTORE_LOCK)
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
    let Some(restoring) = cf_windows::try_lock_instance(RESTORE_LOCK).unwrap() else {
        return;
    };
    assert!(background_capture().is_none());
    assert!(
        !cf_windows::is_instance_locked(CAPTURE_LOCK),
        "a refused capture must not keep its lock"
    );
    drop(restoring);

    let Some(capturing) = background_capture() else {
        return; // a real restore or checkpoint is running on this machine
    };
    assert!(cf_windows::is_instance_locked(CAPTURE_LOCK));
    assert!(background_capture().is_none(), "only one at a time");
    drop(capturing);
    assert!(!cf_windows::is_instance_locked(CAPTURE_LOCK));
    // Looking left nothing behind: the lock can still be taken.
    assert!(cf_windows::try_lock_instance(CAPTURE_LOCK)
        .unwrap()
        .is_some());
}

/// A workspace whose save failed must not have its programs closed: its
/// layout would be lost and its programs too.
#[test]
fn leave_rules_are_skipped_only_when_saving_failed() {
    let mut lines = Vec::new();
    let mut fine = crate::autosave::AutoSave {
        note: Some("Nothing had changed since its last save.".into()),
        ..Default::default()
    };
    assert!(leave_rules_may_run(&mut fine, &mut |l| lines.push(l.to_string())));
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
    assert!(!leave_rules_may_run(&mut failed, &mut |l| lines.push(l.to_string())));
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
    drop_repeats(&mut jobs);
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
fn a_repeat_that_force_closes_is_not_weakened_to_asking() {
    use cf_core::CloseMode::{Force, Graceful};
    let mut jobs = vec![
        job(CleanupPhase::Leaving, &["docker", "steam", "discord"]),
        job(CleanupPhase::Entering, &["Docker.exe", "steam"]),
    ];
    jobs[0].targets[2].mode = Force;
    jobs[1].targets[0].mode = Force;
    drop_repeats(&mut jobs);
    let modes: Vec<_> = jobs[0].targets.iter().map(|t| t.mode).collect();
    // Docker takes the entering rule's Force; nothing else changes.
    assert_eq!(modes, [Force, Graceful, Force]);
    assert!(jobs[1].targets.is_empty());
}

#[test]
fn jobs_run_at_the_same_time_and_results_keep_their_order() {
    // Each job waits until the other has started: only possible if they
    // run together.
    let barrier = std::sync::Barrier::new(2);
    let out = in_parallel(&[1, 2], |n| {
        barrier.wait();
        *n * 10
    });
    assert_eq!(out, [10, 20]);
}

#[test]
fn a_job_that_crashes_does_not_lose_the_others() {
    let out = in_parallel(&[1, 2, 3], |n| {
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
    let (seen, back, _) = alongside(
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
    let (_, _, waited) = alongside(|| std::thread::sleep(Duration::from_millis(200)), || ());
    assert!(waited >= Duration::from_millis(100), "{waited:?}");

    let (_, _, waited) = alongside(|| (), || std::thread::sleep(Duration::from_millis(100)));
    assert!(
        waited < Duration::from_millis(50),
        "{waited:?}: it was done first"
    );
}

#[test]
fn a_failing_background_job_does_not_take_the_restore_down() {
    let (out, back, _) = alongside(|| -> Vec<u8> { panic!("cleanup crashed") }, || "restored");
    assert_eq!(out, "restored");
    assert!(back.is_empty());
}

#[test]
fn phases_are_described_with_their_total() {
    let phases = [("save", 310), ("wait", 5100), ("place", 0)];
    assert_eq!(
        describe_phases(&phases, None),
        "ready in 5.4 s: save 310 ms, wait 5.1 s, place 0 ms"
    );
    assert!(is_timing(&describe_phases(&phases, None)));
    assert!(!is_timing("waiting for “Notes”"));
    assert_eq!(
        describe_phases(&phases, Some(420)),
        "ready in 5.4 s, first window after 420 ms: save 310 ms, wait 5.1 s, place 0 ms"
    );
}

#[test]
fn waiting_for_the_cleanup_is_listed_but_not_counted_as_ready() {
    // A program that hides to the tray kept the cleanup going for 6.1 s after
    // the windows were already in place: the desk was ready in 12 ms.
    let phases = [("scan", 2), ("place", 10), ("cleanup", 6100)];
    assert_eq!(
        describe_phases(&phases, Some(2)),
        "ready in 12 ms, first window after 2 ms: scan 2 ms, place 10 ms, cleanup 6.1 s"
    );
}

#[test]
fn drop_repeats_normalizes_exe_suffixes() {
    let mut jobs = vec![
        job(CleanupPhase::Leaving, &["Docker.EXE", "steam"]),
        job(CleanupPhase::Entering, &["docker", "STEAM.exe", "discord"]),
    ];
    drop_repeats(&mut jobs);
    let names = |j: &CleanupJob| {
        j.targets
            .iter()
            .map(|t| t.process.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&jobs[0]), ["Docker.EXE", "steam"]);
    assert_eq!(names(&jobs[1]), ["discord"]);
}

#[test]
fn run_cleanup_now_rejects_mismatched_expected_and_untrusted_workspaces() {
    use cf_core::{CleanupConfig, CloseMode};
    let db = cf_storage::Database::open_in_memory().unwrap();
    let ctx = db.create_context("Focus", None).unwrap();
    db.set_cleanup_config(
        ctx.id,
        CleanupConfig {
            on_enter: vec![CleanupTarget {
                process: "definitely_not_running_cf_probe_xyz".into(),
                mode: CloseMode::Graceful,
            }],
            on_exit: Vec::new(),
        },
    )
    .unwrap();

    // Mismatched `expected` must return Conflict and close nothing.
    let wrong = vec![CleanupTarget {
        process: "definitely_not_running_cf_probe_xyz".into(),
        mode: CloseMode::Force,
    }];
    let err = run_cleanup_now(
        &db,
        "Focus",
        CleanupPhase::Entering,
        &[],
        Some(&wrong),
        None,
        &mut |_| {},
    )
    .unwrap_err();
    assert!(
        matches!(
            err.downcast_ref::<cf_storage::StorageError>(),
            Some(cf_storage::StorageError::Conflict(_))
        ),
        "{err:#}"
    );

    // Untrusted imported workspace must also be rejected.
    db.set_trusted(ctx.id, false).unwrap();
    let err = run_cleanup_now(
        &db,
        "Focus",
        CleanupPhase::Entering,
        &[],
        None,
        None,
        &mut |_| {},
    )
    .unwrap_err();
    assert!(
        matches!(
            err.downcast_ref::<cf_storage::StorageError>(),
            Some(cf_storage::StorageError::Conflict(_))
        ),
        "{err:#}"
    );
}

/// "Run now" must not close programs while a switch is running.
#[cfg(windows)]
#[test]
fn run_cleanup_now_is_refused_while_a_restore_runs() {
    let db = cf_storage::Database::open_in_memory().unwrap();
    db.create_context("Focus", None).unwrap();
    // Held here, or by another test or a real restore: busy either way.
    let _held = cf_windows::try_lock_instance(RESTORE_LOCK).unwrap();
    let err = run_cleanup_now(
        &db,
        "Focus",
        CleanupPhase::Entering,
        &[],
        None,
        None,
        &mut |_| {},
    )
    .unwrap_err();
    assert!(err.downcast_ref::<RestoreBusy>().is_some(), "{err:#}");
}

#[test]
fn leave_keeps_active_context_when_save_fails_and_clears_when_ok() {
    let mut db = cf_storage::Database::open_in_memory().unwrap();
    let ctx = db.create_context("Work", None).unwrap();
    db.set_active_context(Some(ctx.id)).unwrap();

    // Failed auto-save must leave active_context intact and log no Leave event.
    let failed = crate::autosave::AutoSave {
        from: Some("Work".into()),
        note: Some("It could not be saved: disk full.".into()),
        problem: true,
        ..Default::default()
    };
    let out = leave_after_save(
        &mut db,
        &ctx,
        failed,
        None,
        Some("stopping"),
        Some(&[]),
        &mut |_| {},
    )
    .unwrap();
    assert!(out.saved.problem);
    assert!(out.cleanup.is_none());
    assert_eq!(
        db.active_context().unwrap(),
        Some(ctx.id),
        "failed save must not clear active_context"
    );
    assert!(
        db.recent_events(10).unwrap().is_empty(),
        "failed save must not record EventKind::Leave"
    );

    // Successful save clears active_context and records EventKind::Leave.
    let ok_save = crate::autosave::AutoSave {
        from: Some("Work".into()),
        saved_version: Some(2),
        ..Default::default()
    };
    let out = leave_after_save(
        &mut db,
        &ctx,
        ok_save,
        None,
        Some("done for day"),
        Some(&[]),
        &mut |_| {},
    )
    .unwrap();
    assert!(!out.saved.problem);
    assert_eq!(db.active_context().unwrap(), None);
    let events = db.recent_events(10).unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, cf_storage::EventKind::Leave);
}

#[test]
fn already_cancelled_restore_short_circuits_without_writing_history() {
    let mut db = cf_storage::Database::open_in_memory().unwrap();
    let prev = db.create_context("Prev", None).unwrap();
    let next = db.create_context("Next", None).unwrap();
    db.create_snapshot(
        next.id,
        cf_core::SnapshotPayload::default(),
        cf_core::CaptureStatus::Complete,
    )
    .unwrap();
    db.set_active_context(Some(prev.id)).unwrap();

    let mut args = RestoreArgs::new(&cf_config::Config::default(), None);
    args.cancel = Some(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
        true,
    )));

    let out = match restore_workspace(&mut db, "Next", &args, &mut |_| {}) {
        Ok(out) => out,
        Err(e) if e.downcast_ref::<RestoreBusy>().is_some() => return,
        Err(e) => panic!("unexpected error: {e:#}"),
    };
    assert_eq!(out.run.overall, cf_core::RestoreStatus::Skipped);
    assert!(out.run.steps.is_empty());
    assert!(out.cleanups.is_empty());
    assert!(
        db.recent_restore_runs(next.id, 10).unwrap().is_empty(),
        "already-cancelled restore must not pollute restore_runs history"
    );
    assert_eq!(
        db.active_context().unwrap(),
        Some(prev.id),
        "already-cancelled restore must keep the previous active workspace"
    );
}

/// The desk preview draws what `snapshot_to_restore` picks. A restore has to
/// pick the same version, or the picture would show something else.
#[test]
fn a_restore_uses_the_version_the_preview_shows() {
    let mut db = cf_storage::Database::open_in_memory().unwrap();
    let ctx = db.create_context("Work", None).unwrap();
    for _ in 0..3 {
        // Nothing to start or move: this touches no window.
        let empty = cf_core::SnapshotPayload::default();
        db.create_snapshot(ctx.id, empty, cf_core::CaptureStatus::Complete)
            .unwrap();
    }
    let mut both = |version: Option<u32>| {
        let args = RestoreArgs {
            dry_run: true,
            version,
            ..RestoreArgs::new(&cf_config::Config::default(), None)
        };
        let ctx = db.find_context("Work").unwrap();
        let (shown, _) = crate::display::snapshot_to_restore(
            &db,
            &ctx,
            args.version,
            args.match_display,
            Vec::new,
        )
        .unwrap();
        let out = restore_workspace(&mut db, "Work", &args, &mut |_| {}).unwrap();
        (shown.version, out.snapshot.version)
    };
    assert_eq!(both(None), (3, 3));
    assert_eq!(both(Some(1)), (1, 1));
}

/// Variables that can't be read (from another Windows account, say) are only
/// needed by stop commands, and must not trap you in a workspace without any.
#[test]
fn unreadable_variables_do_not_keep_you_from_leaving() {
    let mut db = cf_storage::Database::open_in_memory().unwrap();
    let ctx = db.create_context("Work", None).unwrap();
    db.set_active_context(Some(ctx.id)).unwrap();
    db.raw_connection()
        .execute("UPDATE contexts SET env_json = 'garbage'", [])
        .unwrap();
    assert!(db.workspace_env(ctx.id).is_err());
    let saved = crate::autosave::AutoSave::default();
    let out = leave_after_save(&mut db, &ctx, saved, None, None, Some(&[]), &mut |_| {});
    assert_eq!(out.unwrap().workspace.as_deref(), Some("Work"));
    assert_eq!(db.active_context().unwrap(), None);
}

/// A workspace used to be parked before the switch, so one that never happened
/// left it in the Resume list while you were still in it.
#[test]
fn a_workspace_is_parked_only_once_it_has_been_left() {
    let mut db = cf_storage::Database::open_in_memory().unwrap();
    let here = db.create_context("Here", None).unwrap();
    let there = db.create_context("There", None).unwrap();
    // Nothing to start or move: this touches no window.
    let empty = cf_core::SnapshotPayload::default();
    db.create_snapshot(there.id, empty, cf_core::CaptureStatus::Complete)
        .unwrap();
    db.set_active_context(Some(here.id)).unwrap();
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let args = RestoreArgs {
        park: Some(here.id),
        leave_note: Some("half way".into()),
        save_before_leaving: None,
        cancel: Some(cancel.clone()),
        ..RestoreArgs::new(&cf_config::Config::default(), None)
    };
    let names = |db: &cf_storage::Database| -> Vec<String> {
        let all = crate::park::parked(db);
        all.into_iter().map(|c| c.name).collect()
    };

    let out = match restore_workspace(&mut db, "There", &args, &mut |_| {}) {
        Err(e) if e.is::<RestoreBusy>() => return, // another test has the lock
        out => out.unwrap(),
    };
    assert_eq!(out.parked, None);
    assert!(names(&db).is_empty(), "cancelled: still in it");

    cancel.store(false, std::sync::atomic::Ordering::Relaxed);
    let out = match restore_workspace(&mut db, "There", &args, &mut |_| {}) {
        Err(e) if e.is::<RestoreBusy>() => return,
        out => out.unwrap(),
    };
    assert_eq!(out.parked.as_deref(), Some("Here"));
    assert_eq!(names(&db), ["Here"]);
    assert_eq!(db.active_context().unwrap(), Some(there.id));

    // Not the workspace that was meant to be parked: nothing happens.
    assert!(restore_workspace(&mut db, "Here", &args, &mut |_| {}).is_err());
    assert_eq!(db.active_context().unwrap(), Some(there.id));
}

/// Leaving an untrusted workspace during a switch must not queue its Focus
/// rules (including force-close), matching `leave_after_save` and stop commands.
#[test]
fn switch_cleanup_skips_untrusted_previous_workspace() {
    use cf_core::{CleanupConfig, CloseMode};
    let mut db = cf_storage::Database::open_in_memory().unwrap();
    let prev = db.create_context("UntrustedPrev", None).unwrap();
    let next = db.create_context("TrustedNext", None).unwrap();
    db.set_cleanup_config(
        prev.id,
        CleanupConfig {
            on_enter: Vec::new(),
            on_exit: vec![CleanupTarget {
                process: "cf_probe_untrusted_force_xyz".into(),
                mode: CloseMode::Force,
            }],
        },
    )
    .unwrap();
    db.set_trusted(prev.id, false).unwrap();
    db.set_active_context(Some(prev.id)).unwrap();
    let snap = db
        .create_snapshot(
            next.id,
            cf_core::SnapshotPayload::default(),
            cf_core::CaptureStatus::Complete,
        )
        .unwrap();

    let (jobs, _) = super::cleanup::switch_cleanup(&db, &next, &snap, &[]).unwrap();
    assert!(
        jobs.is_empty(),
        "untrusted leaving workspace's Focus rules must not be queued: {:?}",
        jobs.iter()
            .map(|j| (&j.workspace, &j.targets))
            .collect::<Vec<_>>()
    );
}
