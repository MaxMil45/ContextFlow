//! Retention, deletion, migrations, export/import and backup.

use chrono::{TimeDelta, Utc};
use rusqlite::Connection;

use cf_core::{hash, CaptureStatus, DisplayState, MonitorInfo, Rect, SnapshotPayload, WindowState};
use cf_storage::{
    Database, ExportFile, KeptBecause, RetentionPolicy, SnapshotOrigin, StorageError,
    AUTO_SAVES_KEPT,
};

fn payload(n: u32) -> SnapshotPayload {
    let mut p = SnapshotPayload::default();
    p.notes.push(format!("note {n}"));
    p.windows.push(WindowState {
        application_id: "code".into(),
        title: format!("file{n}.rs"),
        window_class: None,
        monitor_id: None,
        rect: Rect {
            x: 0,
            y: 0,
            width: 800,
            height: 600,
        },
        display_state: DisplayState::Normal,
        process_group: None,
    });
    p
}

fn db_with_versions(n: u32) -> (Database, cf_core::ContextId) {
    let mut db = Database::open_in_memory().unwrap();
    let ctx = db.create_context("W", None).unwrap();
    for i in 1..=n {
        db.create_snapshot(ctx.id, payload(i), CaptureStatus::Complete)
            .unwrap();
    }
    (db, ctx.id)
}

fn versions(db: &Database, id: cf_core::ContextId) -> Vec<u32> {
    db.list_snapshots(id)
        .unwrap()
        .into_iter()
        .map(|s| s.version)
        .collect()
}

#[test]
fn the_newest_versions_are_those_of_every_workspace_and_the_pinned_ones() {
    let (mut db, first) = db_with_versions(5);
    let second = db.create_context("Other", None).unwrap().id;
    db.create_snapshot(second, payload(1), CaptureStatus::Complete)
        .unwrap();
    db.set_pinned_version(first, Some(1)).unwrap();
    let id = |context, version| db.get_snapshot(context, Some(version)).unwrap().id;
    let expected = [id(first, 5), id(first, 4), id(first, 1), id(second, 1)];
    assert_eq!(db.newest_versions(2).unwrap(), expected.into());
    db.set_pinned_version(first, None).unwrap();
    assert_eq!(db.newest_versions(2).unwrap().len(), 3);
}

#[test]
fn deleting_the_latest_never_reuses_its_version() {
    let (mut db, id) = db_with_versions(3);
    db.delete_snapshot(id, 3).unwrap();
    let s = db
        .create_snapshot(id, payload(99), CaptureStatus::Complete)
        .unwrap();
    assert_eq!(s.version, 4);
    assert_eq!(versions(&db, id), vec![4, 2, 1]);
    assert!(matches!(
        db.delete_snapshot(id, 3),
        Err(StorageError::NotFound(_))
    ));
}

#[test]
fn deleting_cascades_to_snapshots() {
    let (db, id) = db_with_versions(2);
    db.delete_snapshot(id, 1).unwrap();
    let count = |table: &str| -> i64 {
        db.raw_connection()
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(count("context_snapshots"), 1);

    db.delete_context(id).unwrap();
    assert_eq!(count("context_snapshots"), 0);
    assert!(db.find_context("W").is_err());
}

#[test]
fn keep_last_retention() {
    let (mut db, id) = db_with_versions(5);
    let policy = RetentionPolicy {
        keep_last: Some(2),
        max_age: None,
    };
    let pruned = db.prune(id, &policy, Utc::now()).unwrap();
    assert_eq!(pruned, vec![3, 2, 1]);
    assert_eq!(versions(&db, id), vec![5, 4]);
    // Idempotent.
    assert!(db.prune(id, &policy, Utc::now()).unwrap().is_empty());
}

#[test]
fn latest_is_never_pruned_even_when_everything_is_old() {
    let (mut db, id) = db_with_versions(3);
    let policy = RetentionPolicy {
        keep_last: Some(1),
        max_age: Some(TimeDelta::days(1)),
    };
    let far_future = Utc::now() + TimeDelta::days(365);
    db.prune(id, &policy, far_future).unwrap();
    assert_eq!(versions(&db, id), vec![3]);
}

#[test]
fn both_rules_must_be_broken_to_prune() {
    let (db, id) = db_with_versions(4);
    let policy = RetentionPolicy {
        keep_last: Some(1),
        max_age: Some(TimeDelta::days(30)),
    };
    // Everything is outside keep_last but nothing is older than 30 days.
    assert!(db
        .retention_candidates(id, &policy, Utc::now())
        .unwrap()
        .is_empty());
    // Thirty-one days later, the old ones qualify.
    let later = Utc::now() + TimeDelta::days(31);
    let c: Vec<u32> = db
        .retention_candidates(id, &policy, later)
        .unwrap()
        .into_iter()
        .map(|s| s.version)
        .collect();
    assert_eq!(c, vec![3, 2, 1]);
    // No rules -> nothing pruned.
    assert!(db
        .retention_candidates(id, &RetentionPolicy::default(), later)
        .unwrap()
        .is_empty());
}

#[test]
fn upgrading_a_v1_database_backfills_version_counter() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.db");
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(include_str!("../migrations/0001_initial.sql"))
            .unwrap();
        conn.pragma_update(None, "user_version", 1).unwrap();
        let json = hash::canonical_json(&payload(1)).unwrap();
        let h = hash::sha256_hex(json.as_bytes());
        conn.execute(
            "INSERT INTO contexts VALUES ('00000000-0000-4000-8000-000000000001', 'Old', NULL,
             '2026-01-01T00:00:00.000Z', '2026-01-01T00:00:00.000Z', 0)",
            [],
        )
        .unwrap();
        for v in [1, 7] {
            conn.execute(
                "INSERT INTO context_snapshots VALUES (?1, '00000000-0000-4000-8000-000000000001',
                 ?2, '2026-01-01T00:00:00.000Z', ?3, 'complete', ?4)",
                rusqlite::params![
                    format!("00000000-0000-4000-8000-00000000010{v}"),
                    v,
                    h,
                    json
                ],
            )
            .unwrap();
        }
    }
    let mut db = Database::open(&path).unwrap();
    assert_eq!(
        db.schema_version().unwrap(),
        Database::latest_schema_version()
    );
    let ctx = db.find_context("old").unwrap();
    let next = db
        .create_snapshot(ctx.id, payload(2), CaptureStatus::Complete)
        .unwrap();
    assert_eq!(next.version, 8);
    assert!(db.verify_snapshot(ctx.id, Some(1)).unwrap().ok());
    assert_eq!(db.hotkey(ctx.id).unwrap(), None);
    db.set_hotkey(ctx.id, Some("Ctrl+Alt+1")).unwrap();
    assert!(db.hotkey(ctx.id).unwrap().is_some());
}

#[test]
fn export_import_round_trip_preserves_history_and_hashes() {
    let (src, id) = db_with_versions(3);
    src.delete_snapshot(id, 2).unwrap();
    let exported = src.export_context(id).unwrap();
    let file = ExportFile::new(vec![exported], "test");
    let json = serde_json::to_string_pretty(&file).unwrap();

    let parsed: ExportFile = serde_json::from_str(&json).unwrap();
    parsed.check_header().unwrap();
    let mut dst = Database::open_in_memory().unwrap();
    let ctx = dst.import_workspace(&parsed.workspaces[0], None).unwrap();

    assert_eq!(versions(&dst, ctx.id), vec![3, 1]);
    for v in [1, 3] {
        let a = src.get_snapshot(id, Some(v)).unwrap();
        let b = dst.get_snapshot(ctx.id, Some(v)).unwrap();
        assert_eq!(a.hash, b.hash);
        assert_eq!(a.payload, b.payload);
        assert_eq!(a.created_at, b.created_at);
        assert!(dst.verify_snapshot(ctx.id, Some(v)).unwrap().ok());
    }
    // The version counter came across too: the next capture is v4, not v2.
    let s = dst
        .create_snapshot(ctx.id, payload(4), CaptureStatus::Complete)
        .unwrap();
    assert_eq!(s.version, 4);

    // Importing again clashes on the name, unless renamed.
    assert!(matches!(
        dst.import_workspace(&parsed.workspaces[0], None),
        Err(StorageError::Conflict(_))
    ));
    let copy = dst
        .import_workspace(&parsed.workspaces[0], Some("W copy"))
        .unwrap();
    assert_eq!(versions(&dst, copy.id), vec![3, 1]);
}

#[test]
fn tampered_import_writes_nothing() {
    let (src, id) = db_with_versions(2);
    let mut ws = src.export_context(id).unwrap();
    ws.snapshots[1].payload_json = ws.snapshots[1].payload_json.replace("note 2", "note X");

    let mut dst = Database::open_in_memory().unwrap();
    let err = dst.import_workspace(&ws, None).unwrap_err();
    assert!(matches!(err, StorageError::Integrity(_)), "{err}");
    assert!(dst.list_contexts(true).unwrap().is_empty());

    let file = ExportFile {
        format: "something-else".into(),
        ..ExportFile::new(vec![], "test")
    };
    assert!(file.check_header().is_err());
}

#[test]
fn backup_is_a_complete_verified_copy() {
    let dir = tempfile::tempdir().unwrap();
    let (db, id) = db_with_versions(3);
    let dest = dir.path().join("backups").join("cf-backup.db");
    db.backup_to(&dest).unwrap();
    assert!(matches!(
        db.backup_to(&dest),
        Err(StorageError::Conflict(_))
    ));

    let copy = Database::open(&dest).unwrap();
    assert!(copy.integrity_check().unwrap().is_empty());
    let ctx = copy.find_context("W").unwrap();
    assert_eq!(versions(&copy, ctx.id), vec![3, 2, 1]);
    assert_eq!(
        copy.get_snapshot(ctx.id, None).unwrap().hash,
        db.get_snapshot(id, None).unwrap().hash
    );
}

#[test]
fn backup_stays_a_single_clean_file_without_secrets_and_leaves_nothing_behind() {
    let dir = tempfile::tempdir().unwrap();
    let (db, _id) = db_with_versions(1);
    let ctx = db.find_context("W").unwrap();
    db.upsert_workspace_env_var(ctx.id, "TOKEN", "hunter2".into())
        .unwrap();
    let dest = dir.path().join("synced").join("cf-backup.db");
    db.backup_to(&dest).unwrap();

    // Only the backup is in the destination folder: no temp files, no WAL.
    let names: Vec<String> = std::fs::read_dir(dest.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["cf-backup.db"], "{names:?}");

    // It is a plain rollback-journal file, and checking it does not change that.
    assert!(cf_storage::check_file(&dest).unwrap().is_empty());
    let mode: String =
        rusqlite::Connection::open_with_flags(&dest, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap()
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .unwrap();
    assert_eq!(mode.to_lowercase(), "delete");
    let bytes = std::fs::read(&dest).unwrap();
    assert!(
        !bytes.windows(7).any(|w| w == b"hunter2"),
        "the secret must not be in the backup"
    );
}

#[test]
fn a_damaged_file_is_reported_by_the_read_only_check() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bad.db");
    std::fs::write(&path, vec![0x42u8; 8192]).unwrap();
    assert!(
        cf_storage::check_file(&path).is_err()
            || !cf_storage::check_file(&path).unwrap().is_empty()
    );
}

#[test]
fn restore_runs_are_recorded_and_deleted_with_their_snapshot() {
    use cf_storage::RestoreStepRecord;
    let (mut db, id) = db_with_versions(1);
    let snap = db.get_snapshot(id, None).unwrap();
    let step = |app: &str, status: &str| RestoreStepRecord {
        component_type: "application".into(),
        component_identifier: app.into(),
        status: status.into(),
        error_code: (status == "failed").then(|| "EXE_NOT_FOUND".to_string()),
        error_message: None,
        duration_ms: 12,
    };
    let now = Utc::now();
    db.record_restore_run(
        snap.id,
        now,
        now,
        "partial_success",
        &[
            step("code", "success"),
            step("chrome", "failed"),
            RestoreStepRecord {
                component_type: "phase".into(),
                component_identifier: "wait".into(),
                ..step("", "success")
            },
            RestoreStepRecord {
                component_type: "milestone".into(),
                component_identifier: "first_window".into(),
                status: "failed".into(),
                ..step("", "success")
            },
        ],
    )
    .unwrap();
    // Phase timings are read back on their own and are not counted as programs.
    let timing = db.last_restore_timing().unwrap().unwrap();
    assert_eq!(timing.phases, vec![("wait".to_string(), 12)]);
    assert_eq!(timing.first_window_ms, Some(12));
    let runs = db.restore_runs(snap.id).unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].overall_status, "partial_success");

    // The workspace-level history says what went wrong, per program.
    let recent = db.recent_restore_runs(id, 10).unwrap();
    assert_eq!(recent.len(), 1);
    assert_eq!(recent[0].version, 1);
    assert_eq!(recent[0].steps, 2);
    assert_eq!(
        recent[0].problems,
        vec![("chrome".to_string(), "failed".to_string(), None)]
    );

    db.delete_snapshot(id, 1).unwrap();
    let steps: i64 = db
        .raw_connection()
        .query_row("SELECT COUNT(*) FROM restore_steps", [], |r| r.get(0))
        .unwrap();
    assert_eq!(steps, 0, "history is removed with its snapshot");
}

#[test]
fn imported_workspaces_start_untrusted() {
    let (mut db, id) = db_with_versions(1);
    assert!(
        db.is_trusted(id).unwrap(),
        "workspaces made here are trusted"
    );

    let exported = db.export_context(id).unwrap();
    let copy = db.import_workspace(&exported, Some("copy")).unwrap();
    assert!(!db.is_trusted(copy.id).unwrap(), "imported ones are not");
    assert!(db.is_trusted(id).unwrap(), "the original is unaffected");

    db.set_trusted(copy.id, true).unwrap();
    assert!(db.is_trusted(copy.id).unwrap());

    let missing = cf_core::ContextId::new();
    assert!(matches!(
        db.is_trusted(missing),
        Err(StorageError::NotFound(_))
    ));
    assert!(matches!(
        db.set_trusted(missing, true),
        Err(StorageError::NotFound(_))
    ));
}

#[test]
fn pinned_version_is_protected() {
    let (mut db, id) = db_with_versions(3);
    assert_eq!(db.pinned_version(id).unwrap(), None);

    db.set_pinned_version(id, Some(1)).unwrap();
    assert_eq!(db.pinned_version(id).unwrap(), Some(1));

    // A pinned snapshot cannot be deleted...
    assert!(matches!(
        db.delete_snapshot(id, 1),
        Err(StorageError::Conflict(_))
    ));
    // ...and pruning leaves it alone, keeping the latest too.
    let policy = RetentionPolicy {
        keep_last: Some(1),
        max_age: None,
    };
    db.prune(id, &policy, Utc::now()).unwrap();
    assert_eq!(versions(&db, id), vec![3, 1]);

    // Pinning something that does not exist is refused and changes nothing.
    assert!(matches!(
        db.set_pinned_version(id, Some(9)),
        Err(StorageError::NotFound(_))
    ));
    assert_eq!(db.pinned_version(id).unwrap(), Some(1));

    // Unpinned, it can be deleted again.
    db.set_pinned_version(id, None).unwrap();
    db.delete_snapshot(id, 1).unwrap();
    assert_eq!(versions(&db, id), vec![3]);
}

#[test]
fn restore_history_is_capped_per_snapshot() {
    use cf_storage::RestoreStepRecord;
    use chrono::SecondsFormat;

    let (mut db, id) = db_with_versions(2);
    let first = db.get_snapshot(id, Some(1)).unwrap();
    let second = db.get_snapshot(id, Some(2)).unwrap();
    let step = RestoreStepRecord {
        component_type: "application".into(),
        component_identifier: "code".into(),
        status: "success".into(),
        error_code: None,
        error_message: None,
        duration_ms: 1,
    };

    // 55 runs of snapshot 1, each a second after the last; 3 of snapshot 2.
    let base = Utc::now();
    for i in 0..55 {
        let at = base + TimeDelta::seconds(i);
        db.record_restore_run(first.id, at, at, "success", std::slice::from_ref(&step))
            .unwrap();
    }
    for i in 0..3 {
        let at = base + TimeDelta::seconds(i);
        db.record_restore_run(second.id, at, at, "success", std::slice::from_ref(&step))
            .unwrap();
    }

    let count = |sql: &str| -> i64 {
        db.raw_connection()
            .query_row(sql, [], |r| r.get(0))
            .unwrap()
    };
    // Each snapshot is capped on its own: 50 + 3, not 50 in total.
    assert_eq!(count("SELECT COUNT(*) FROM restore_runs"), 53);
    assert_eq!(db.restore_runs(second.id).unwrap().len(), 3);
    // The steps of deleted runs are gone too.
    assert_eq!(count("SELECT COUNT(*) FROM restore_steps"), 53);

    // The oldest surviving run of snapshot 1 is the 6th one recorded.
    let oldest: String = db
        .raw_connection()
        .query_row(
            "SELECT started_at FROM restore_runs WHERE snapshot_id = ?1
             ORDER BY started_at ASC LIMIT 1",
            [first.id.to_string()],
            |r| r.get(0),
        )
        .unwrap();
    let sixth = (base + TimeDelta::seconds(5)).to_rfc3339_opts(SecondsFormat::Millis, true);
    assert_eq!(oldest, sixth);
}

#[test]
fn rename_keeps_snapshots_and_refuses_duplicates() {
    let (db, id) = db_with_versions(2);
    db.set_pinned_version(id, Some(1)).unwrap();
    let other = db.create_context("Other", None).unwrap();

    let renamed = db.rename_context(id, "  Renamed  ").unwrap();
    assert_eq!(renamed.name, "Renamed");
    assert_eq!(db.list_snapshots(id).unwrap().len(), 2);
    assert_eq!(db.pinned_version(id).unwrap(), Some(1));
    assert!(db.find_context("W").is_err(), "the old name is gone");

    // Only the capitalisation of its own name: fine.
    assert_eq!(db.rename_context(id, "RENAMED").unwrap().name, "RENAMED");
    // Another workspace's name, in any case: refused.
    let err = db.rename_context(id, "other").unwrap_err();
    assert!(matches!(err, StorageError::Conflict(_)), "{err}");
    assert!(db.rename_context(id, "   ").is_err());
    assert_eq!(
        db.find_context(&other.id.to_string()).unwrap().name,
        "Other"
    );
    assert!(matches!(
        db.rename_context(cf_core::ContextId::new(), "X"),
        Err(StorageError::NotFound(_))
    ));
}

#[test]
fn cleanup_rules_round_trip_and_the_active_workspace_is_remembered() {
    use cf_core::{CleanupConfig, CleanupTarget, CloseMode};
    let (db, id) = db_with_versions(1);
    assert!(db.cleanup_config(id).unwrap().is_empty());

    let saved = db
        .set_cleanup_config(
            id,
            CleanupConfig {
                on_enter: vec![CleanupTarget {
                    process: "Discord.exe".into(),
                    mode: CloseMode::Force,
                }],
                on_exit: vec![],
            },
        )
        .unwrap();
    assert_eq!(saved.on_enter[0].process, "discord");
    assert_eq!(db.cleanup_config(id).unwrap(), saved);
    // Invalid rules are refused and change nothing.
    let bad = CleanupConfig {
        on_enter: vec![CleanupTarget {
            process: r"C:\x\a.exe".into(),
            mode: CloseMode::Graceful,
        }],
        on_exit: vec![],
    };
    assert!(db.set_cleanup_config(id, bad).is_err());
    assert_eq!(db.cleanup_config(id).unwrap(), saved);
    // An empty config clears them.
    db.set_cleanup_config(id, CleanupConfig::default()).unwrap();
    assert!(db.cleanup_config(id).unwrap().is_empty());

    // Active workspace: remembered, cleared, and forgotten when it is deleted.
    assert_eq!(db.active_context().unwrap(), None);
    db.set_active_context(Some(id)).unwrap();
    assert_eq!(db.active_context().unwrap(), Some(id));
    db.set_active_context(None).unwrap();
    assert_eq!(db.active_context().unwrap(), None);
    db.set_active_context(Some(id)).unwrap();
    db.delete_context(id).unwrap();
    assert_eq!(db.active_context().unwrap(), None);
    assert!(matches!(
        db.cleanup_config(id),
        Err(StorageError::NotFound(_))
    ));
}

#[test]
fn auto_saves_never_push_out_versions_saved_on_purpose() {
    // Three saves made on purpose, then a long day of switching.
    let (mut db, id) = db_with_versions(3);
    for i in 0..12 {
        db.create_snapshot_as(
            id,
            payload(100 + i),
            CaptureStatus::Complete,
            SnapshotOrigin::Auto,
        )
        .unwrap();
    }
    let policy = RetentionPolicy {
        keep_last: Some(3),
        max_age: None,
    };
    db.prune(id, &policy, Utc::now()).unwrap();
    let left = versions(&db, id);
    for manual in [1, 2, 3] {
        assert!(
            left.contains(&manual),
            "v{manual} was saved on purpose: {left:?}"
        );
    }
    let autos = db.auto_versions(id).unwrap();
    assert_eq!(
        autos.len(),
        AUTO_SAVES_KEPT,
        "only the newest auto-saves stay"
    );
    assert!(autos.contains(&15), "the newest one is kept");
}

#[test]
fn auto_saves_are_capped_even_without_rules() {
    let (mut db, id) = db_with_versions(1);
    for i in 0..(AUTO_SAVES_KEPT as u32 + 3) {
        db.create_snapshot_as(
            id,
            payload(50 + i),
            CaptureStatus::Complete,
            SnapshotOrigin::Auto,
        )
        .unwrap();
    }
    db.prune(id, &RetentionPolicy::default(), Utc::now())
        .unwrap();
    assert_eq!(db.auto_versions(id).unwrap().len(), AUTO_SAVES_KEPT);
    assert!(versions(&db, id).contains(&1));
}

/// [`payload`], saved with one screen of this name.
fn payload_on(screen: &str, n: u32) -> SnapshotPayload {
    let rect = Rect {
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
    };
    let mut p = payload(n);
    p.monitors.push(MonitorInfo {
        id: screen.into(),
        primary: true,
        rect,
        work_area: rect,
        dpi: None,
    });
    p
}

/// A few days on the laptop screen used to delete every automatic save made at
/// the desk, so docking again brought back the laptop layout.
#[test]
fn the_newest_layout_of_each_display_setup_is_never_pruned() {
    let mut db = Database::open_in_memory().unwrap();
    let id = db.create_context("W", None).unwrap().id;
    let mut save = |screen: &str, n: u32, origin: SnapshotOrigin| {
        db.create_snapshot_as(id, payload_on(screen, n), CaptureStatus::Complete, origin)
            .unwrap();
    };
    save("TV", 1, SnapshotOrigin::Manual);
    save("DESK", 2, SnapshotOrigin::Auto);
    save("DESK", 3, SnapshotOrigin::Auto);
    for n in 4..=11 {
        save("LAPTOP", n, SnapshotOrigin::Auto);
    }
    save("LAPTOP", 12, SnapshotOrigin::Manual);

    // Only the automatic saves' own cap: the older desk layout may go.
    db.prune(id, &RetentionPolicy::default(), Utc::now())
        .unwrap();
    assert_eq!(versions(&db, id), vec![12, 11, 10, 9, 8, 7, 3, 1]);

    // The user's own rules don't remove the last one for a setup either.
    let strict = RetentionPolicy {
        keep_last: Some(1),
        max_age: None,
    };
    db.prune(id, &strict, Utc::now()).unwrap();
    assert_eq!(versions(&db, id), vec![12, 11, 10, 9, 8, 7, 3, 1]);
}

/// A version that can't be read can't be restored: the one before it is found.
#[test]
fn a_damaged_layout_is_passed_over() {
    let mut db = Database::open_in_memory().unwrap();
    let id = db.create_context("W", None).unwrap().id;
    for (n, screen) in (1..).zip(["DESK", "DESK", "LAPTOP"]) {
        db.create_snapshot(id, payload_on(screen, n), CaptureStatus::Complete)
            .unwrap();
    }
    let desk = payload_on("DESK", 0).monitors;
    assert_eq!(db.newest_with_setup(id, &desk).unwrap(), Some(2));
    // The screens can still be read, the windows can't.
    db.raw_connection()
        .execute_batch(
            r#"DROP TRIGGER trg_snapshots_immutable;
               UPDATE context_snapshots SET payload_json =
                   replace(payload_json, '"windows":[', '"windows":[7,') WHERE version_number = 2"#,
        )
        .unwrap();
    assert!(db.get_snapshot(id, Some(2)).is_err());
    assert_eq!(db.newest_with_setup(id, &desk).unwrap(), Some(1));
    assert_eq!(db.newest_per_setup(id).unwrap(), [1, 3].into());
}

/// What looking for a layout costs with many versions: only the screens of all
/// of them, against reading 20 whole ones. Run with
/// `cargo test -p cf-storage --release layout_search_cost -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement, not a check"]
fn layout_search_cost() {
    const VERSIONS: u32 = 1000;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cf.db");
    let mut db = Database::open(&path).unwrap();
    let id = db.create_context("W", None).unwrap().id;
    // A full desk: 20 windows, and a browser with 150 tabs.
    let mut desk = payload_on("LAPTOP", 0);
    desk.windows = vec![desk.windows[0].clone(); 20];
    let tab = serde_json::json!({
        "url": format!("https://docs.example/{}", "path/".repeat(15)),
        "title": "A page with a title of ordinary length - Example Docs", "pinned": false
    });
    desk.applications.push(cf_core::ApplicationState {
        application_id: "chrome".into(),
        executable_path: r"C:\chrome.exe".into(),
        launch_arguments: vec![],
        working_directory: None,
        adapter_id: Some("browser".into()),
        adapter_state: serde_json::json!({ "windows": [{ "tabs": vec![tab; 150] }] }),
    });
    for n in 0..VERSIONS {
        desk.notes = vec![format!("note {n}")];
        db.create_snapshot(id, desk.clone(), CaptureStatus::Complete)
            .unwrap();
    }
    drop(db);
    let size = serde_json::to_string(&desk).unwrap().len() / 1024;
    println!("{VERSIONS} versions of {size} KiB");
    let time = |what: &str, f: &dyn Fn(&Database)| {
        let mut runs: Vec<_> = (0..15)
            .map(|_| {
                // A new connection each time, as a restore has.
                let db = Database::open_existing(&path).unwrap();
                let start = std::time::Instant::now();
                f(&db);
                start.elapsed()
            })
            .collect();
        runs.sort_unstable();
        println!("{what}: median {:?}, slowest {:?}", runs[7], runs[14]);
    };
    time("the newest 20, read whole", &|db| {
        for s in db.list_snapshots(id).unwrap().iter().take(20) {
            db.get_snapshot(id, Some(s.version)).unwrap();
        }
    });
    let screens = |name: &str| payload_on(name, 0).monitors;
    time("the newest one fits", &|db| {
        assert!((db.newest_with_setup(id, &screens("LAPTOP")).unwrap()).is_some());
    });
    time("none fits, so all are looked at", &|db| {
        assert_eq!(db.newest_with_setup(id, &screens("DESK")).unwrap(), None);
    });
}

#[test]
fn descriptions_can_be_set_and_cleared() {
    let (db, id) = db_with_versions(1);
    let ctx = db.set_description(id, Some("  Thesis chapter 3 ")).unwrap();
    assert_eq!(ctx.description.as_deref(), Some("Thesis chapter 3"));
    let ctx = db.set_description(id, Some("   ")).unwrap();
    assert_eq!(ctx.description, None);
    assert!(db.set_description(id, Some(&"x".repeat(501))).is_err());
}

#[test]
fn workspaces_save_their_changes_unless_told_otherwise() {
    use cf_storage::SaveMode;
    let (db, id) = db_with_versions(1);
    assert_eq!(db.save_mode(id).unwrap(), SaveMode::Auto);
    db.set_save_mode(id, SaveMode::Fixed).unwrap();
    assert_eq!(db.save_mode(id).unwrap(), SaveMode::Fixed);
    let listed = db.list_overview(false).unwrap();
    assert_eq!(listed[0].save_mode, SaveMode::Fixed);
}

#[test]
fn a_workspace_shortcut_is_kept_until_it_is_cleared() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cf.db");
    let id = {
        let db = Database::open(&path).unwrap();
        let id = db.create_context("Uni", None).unwrap().id;
        assert_eq!(db.hotkey(id).unwrap(), None, "off until it is set");
        db.set_hotkey(id, Some(" Ctrl+Alt+1 ")).unwrap();
        id
    };
    // After a restart, and after a rename.
    let db = Database::open(&path).unwrap();
    db.rename_context(id, "University").unwrap();
    assert_eq!(db.hotkey(id).unwrap().as_deref(), Some("Ctrl+Alt+1"));
    let listed = db.list_overview(false).unwrap();
    assert_eq!(listed[0].hotkey.as_deref(), Some("Ctrl+Alt+1"));

    for none in [Some("  "), None] {
        db.set_hotkey(id, Some("Ctrl+Alt+1")).unwrap();
        db.set_hotkey(id, none).unwrap();
        assert_eq!(db.hotkey(id).unwrap(), None);
    }
    let gone = cf_core::ContextId::new();
    assert!(db.hotkey(gone).is_err());
    assert!(db.set_hotkey(gone, Some("Ctrl+Alt+1")).is_err());
}

#[test]
fn recent_auto_saves_survive_max_age_rule() {
    let (mut db, id) = db_with_versions(1);
    for i in 0..(AUTO_SAVES_KEPT as u32) {
        db.create_snapshot_as(
            id,
            payload(200 + i),
            CaptureStatus::Complete,
            SnapshotOrigin::Auto,
        )
        .unwrap();
    }
    // 30 days later, with a 7-day max_age rule, the newest AUTO_SAVES_KEPT
    // auto-saves must all still survive.
    let policy = RetentionPolicy {
        keep_last: None,
        max_age: Some(chrono::Duration::days(7)),
    };
    let future = Utc::now() + chrono::Duration::days(30);
    let pruned = db.prune(id, &policy, future).unwrap();
    assert!(
        !pruned.iter().any(|v| *v >= 2),
        "auto-saves within the cap must not be pruned by max_age: {pruned:?}"
    );
    assert_eq!(db.auto_versions(id).unwrap().len(), AUTO_SAVES_KEPT);
}

#[test]
fn concurrent_open_and_migration_succeeds() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("concurrent.db");
    let handles: Vec<_> = (0..6)
        .map(|_| {
            let p = path.clone();
            std::thread::spawn(move || {
                let db = Database::open(&p).unwrap();
                assert_eq!(
                    db.schema_version().unwrap(),
                    Database::latest_schema_version()
                );
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
}

/// A shortcut belongs to this PC: a workspace that arrives in a file has none.
#[test]
fn an_imported_workspace_has_no_shortcut() {
    let (mut db, id) = db_with_versions(1);
    db.set_hotkey(id, Some("Ctrl+Alt+1")).unwrap();
    let exported = db.export_context(id).unwrap();
    let copy = db.import_workspace(&exported, Some("copy")).unwrap();
    assert_eq!(db.hotkey(copy.id).unwrap(), None);
    assert!(db.hotkey(id).unwrap().is_some(), "the original keeps it");
}

#[test]
fn a_backup_has_the_same_content_until_something_worth_saving_changes() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Database::open(&dir.path().join("live.db")).unwrap();
    let a = db.create_context("Work", None).unwrap();
    db.create_snapshot(a.id, SnapshotPayload::default(), CaptureStatus::Complete)
        .unwrap();
    db.upsert_workspace_env_var(a.id, "KEY", "value".into())
        .unwrap();
    let file = dir.path().join("copy.db");
    db.backup_to(&file).unwrap();
    let before = std::fs::read(&file).unwrap();
    assert!(db.same_content(&file).unwrap());

    // What ContextFlow is doing now, and secrets, are not in it.
    db.set_state_value("session_open", Some("now")).unwrap();
    db.set_active_context(Some(a.id)).unwrap();
    db.upsert_workspace_env_var(a.id, "KEY", "other".into())
        .unwrap();
    assert!(db.same_content(&file).unwrap());

    db.set_hotkey(a.id, Some("Ctrl+Alt+1")).unwrap();
    assert!(!db.same_content(&file).unwrap(), "a changed workspace");
    db.set_hotkey(a.id, None).unwrap();
    assert!(db.same_content(&file).unwrap());
    db.create_snapshot(a.id, SnapshotPayload::default(), CaptureStatus::Complete)
        .unwrap();
    assert!(!db.same_content(&file).unwrap(), "a new version");

    assert_eq!(std::fs::read(&file).unwrap(), before, "only read");
    assert!(!dir.path().join("copy.db-wal").exists());
    std::fs::write(&file, "not a database").unwrap();
    assert!(db.same_content(&file).is_err());
}

/// The rule behind the app's "Delete older versions".
const DELETE_OLDER: RetentionPolicy = RetentionPolicy {
    keep_last: Some(1),
    max_age: None,
};

/// Each version and why "Delete older versions" keeps it; `None` goes.
fn review(db: &Database, id: cf_core::ContextId) -> Vec<(u32, Option<KeptBecause>)> {
    let all = db.retention_review(id, &DELETE_OLDER, Utc::now()).unwrap();
    all.into_iter().map(|(s, kept)| (s.version, kept)).collect()
}

fn auto_save(db: &mut Database, id: cf_core::ContextId, n: u32) {
    db.create_snapshot_as(
        id,
        payload(n),
        CaptureStatus::Complete,
        SnapshotOrigin::Auto,
    )
    .unwrap();
}

/// What the review says is what happens.
fn delete_older(db: &mut Database, id: cf_core::ContextId) -> Vec<u32> {
    let (goes, stays): (Vec<_>, Vec<_>) =
        (review(db, id).into_iter()).partition(|(_, kept)| kept.is_none());
    let goes: Vec<u32> = goes.into_iter().map(|(v, _)| v).collect();
    let stays: Vec<u32> = stays.into_iter().map(|(v, _)| v).collect();
    let gone = db
        .prune_within(id, &DELETE_OLDER, Utc::now(), Some(&goes))
        .unwrap();
    assert_eq!(gone, goes);
    assert_eq!(versions(db, id), stays);
    gone
}

#[test]
fn imported_auto_saves_keep_the_same_delete_preview() {
    for count in [0, 1, 4, 5, 6, 100] {
        let (mut db, id) = db_with_versions(2);
        for n in 0..count {
            auto_save(&mut db, id, n + 3);
        }
        let file = ExportFile::new(vec![db.export_context(id).unwrap()], "test");
        let mut json = serde_json::to_value(file).unwrap();
        let parsed: ExportFile = serde_json::from_value(json.clone()).unwrap();
        let copy = db
            .import_workspace(&parsed.workspaces[0], Some("Copy"))
            .unwrap();
        assert_eq!(
            db.auto_versions(copy.id).unwrap(),
            db.auto_versions(id).unwrap()
        );
        assert_eq!(review(&db, copy.id), review(&db, id));

        // Old exports cannot distinguish a deliberate save from an automatic one.
        for snapshot in json["workspaces"][0]["snapshots"].as_array_mut().unwrap() {
            snapshot.as_object_mut().unwrap().remove("automatic");
        }
        let legacy: ExportFile = serde_json::from_value(json).unwrap();
        let old = db
            .import_workspace(&legacy.workspaces[0], Some("Legacy"))
            .unwrap();
        assert!(db.auto_versions(old.id).unwrap().is_empty());
        db.prune(old.id, &RetentionPolicy::default(), Utc::now())
            .unwrap();
        assert_eq!(versions(&db, old.id), versions(&db, id));
    }
}

#[test]
fn delete_older_versions_says_what_stays_and_why() {
    use KeptBecause::*;
    // v1 to v3 by hand, v4 to v7 automatic: the reported case, and v2 pinned.
    let (mut db, id) = db_with_versions(3);
    for n in 4..=7 {
        auto_save(&mut db, id, n);
    }
    db.set_pinned_version(id, Some(2)).unwrap();
    let auto = Some(RecentAutoSave);
    assert_eq!(
        review(&db, id),
        vec![
            (7, Some(Newest)),
            (6, auto),
            (5, auto),
            (4, auto),
            (3, Some(Rules)),
            (2, Some(Pinned)),
            (1, None),
        ]
    );
    assert_eq!(delete_older(&mut db, id), vec![1]);
    // A second time there is nothing left to delete.
    assert!(delete_older(&mut db, id).is_empty());
}

#[test]
fn delete_older_versions_with_only_automatic_saves_or_none() {
    let mut db = Database::open_in_memory().unwrap();
    let id = db.create_context("W", None).unwrap().id;
    assert!(review(&db, id).is_empty(), "nothing saved yet");
    assert!(delete_older(&mut db, id).is_empty());
    for n in 1..=5 {
        auto_save(&mut db, id, n);
        assert!(delete_older(&mut db, id).is_empty());
    }
    // One more than is kept.
    auto_save(&mut db, id, 6);
    assert_eq!(delete_older(&mut db, id), vec![1]);
}

#[test]
fn delete_older_versions_keeps_each_display_setup() {
    let mut db = Database::open_in_memory().unwrap();
    let id = db.create_context("W", None).unwrap().id;
    for (n, screen) in (1..).zip(["TV", "TV", "DESK", "DESK"]) {
        db.create_snapshot(id, payload_on(screen, n), CaptureStatus::Complete)
            .unwrap();
    }
    assert_eq!(
        review(&db, id),
        vec![
            (4, Some(KeptBecause::Newest)),
            (3, None),
            (2, Some(KeptBecause::DisplaySetup)),
            (1, None),
        ]
    );
    assert_eq!(delete_older(&mut db, id), vec![3, 1]);
}

/// A version saved or pinned while the question was open isn't lost.
#[test]
fn only_the_versions_that_were_shown_are_deleted() {
    let (mut db, id) = db_with_versions(3);
    db.create_snapshot(id, payload(4), CaptureStatus::Complete)
        .unwrap();
    db.set_pinned_version(id, Some(1)).unwrap();
    // Shown when v3 was the newest: v2 and v1 go.
    let gone = db
        .prune_within(id, &DELETE_OLDER, Utc::now(), Some(&[2, 1]))
        .unwrap();
    assert_eq!(gone, vec![2]);
    assert_eq!(versions(&db, id), vec![4, 3, 1]);
}

#[test]
fn the_kept_versions_are_whole_after_the_database_is_opened_again() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("cf.db");
    let mut db = Database::open(&file).unwrap();
    let id = db.create_context("W", None).unwrap().id;
    for n in 1..=100 {
        db.create_snapshot(id, payload(n), CaptureStatus::Complete)
            .unwrap();
    }
    for n in 101..=103 {
        auto_save(&mut db, id, n);
    }
    let before: Vec<_> = (100..=103)
        .map(|v| db.get_snapshot(id, Some(v)).unwrap())
        .collect();
    assert_eq!(delete_older(&mut db, id).len(), 99);
    drop(db);

    let db = Database::open(&file).unwrap();
    assert_eq!(versions(&db, id), vec![103, 102, 101, 100]);
    for old in before {
        let now = db.get_snapshot(id, Some(old.version)).unwrap();
        assert_eq!((now.hash, now.payload), (old.hash, old.payload));
    }
}
