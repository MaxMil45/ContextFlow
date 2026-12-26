use cf_core::{CaptureStatus, DisplayState, GitState, Rect, SnapshotPayload, WindowState};
use cf_storage::{Database, StorageError};

fn sample_payload(note: &str) -> SnapshotPayload {
    let mut p = SnapshotPayload::default();
    p.windows.push(WindowState {
        application_id: "code".into(),
        title: "main.rs - ContextFlow - Visual Studio Code".into(),
        window_class: Some("Chrome_WidgetWin_1".into()),
        monitor_id: Some(r"\\.\DISPLAY1".into()),
        rect: Rect {
            x: 0,
            y: 0,
            width: 1280,
            height: 1000,
        },
        display_state: DisplayState::Normal,
        process_group: None,
    });
    p.git.push(GitState {
        repository_path: r"C:\src\contextflow".into(),
        branch: Some("main".into()),
        head_commit: Some("a".repeat(40)),
        modified: 2,
        ..Default::default()
    });
    p.notes.push(note.into());
    p
}

#[test]
fn workspaces_are_unique_case_insensitively() {
    let db = Database::open_in_memory().unwrap();
    db.create_context("University Development", None).unwrap();
    let err = db
        .create_context("university development", None)
        .unwrap_err();
    assert!(matches!(err, StorageError::Conflict(_)));
    assert!(db.create_context("   ", None).is_err());
    assert_eq!(db.list_contexts(false).unwrap().len(), 1);
}

#[test]
fn snapshots_are_versioned_per_workspace() {
    let mut db = Database::open_in_memory().unwrap();
    let a = db.create_context("A", None).unwrap();
    let b = db.create_context("B", Some("second")).unwrap();

    let s1 = db
        .create_snapshot(a.id, sample_payload("one"), CaptureStatus::Complete)
        .unwrap();
    let s2 = db
        .create_snapshot(a.id, sample_payload("two"), CaptureStatus::Partial)
        .unwrap();
    let t1 = db
        .create_snapshot(b.id, sample_payload("one"), CaptureStatus::Complete)
        .unwrap();

    assert_eq!((s1.version, s2.version, t1.version), (1, 2, 1));
    // Identical payloads produce identical hashes, across workspaces.
    assert_eq!(s1.hash, t1.hash);
    assert_ne!(s1.hash, s2.hash);

    let listed = db.list_snapshots(a.id).unwrap();
    assert_eq!(
        listed.iter().map(|s| s.version).collect::<Vec<_>>(),
        vec![2, 1]
    );

    let latest = db.get_snapshot(a.id, None).unwrap();
    assert_eq!(latest.version, 2);
    assert_eq!(latest.payload.notes, vec!["two".to_string()]);
    assert_eq!(db.get_snapshot(a.id, Some(1)).unwrap(), s1);
}

#[test]
fn snapshots_cannot_be_updated() {
    let mut db = Database::open_in_memory().unwrap();
    let ctx = db.create_context("A", None).unwrap();
    db.create_snapshot(ctx.id, sample_payload("x"), CaptureStatus::Complete)
        .unwrap();

    let conn = db.raw_connection();
    let sql = "UPDATE context_snapshots SET payload_json = '{}'";
    let err = conn.execute(sql, []).unwrap_err();
    assert!(err.to_string().contains("immutable"), "{sql}: {err}");
    assert!(db.verify_snapshot(ctx.id, None).unwrap().ok());
}

#[test]
fn tampering_is_detected() {
    let mut db = Database::open_in_memory().unwrap();
    let ctx = db.create_context("A", None).unwrap();
    db.create_snapshot(ctx.id, sample_payload("x"), CaptureStatus::Complete)
        .unwrap();

    // Simulate out-of-band corruption by bypassing the immutability trigger.
    let conn = db.raw_connection();
    conn.execute_batch(
        "DROP TRIGGER trg_snapshots_immutable;
         UPDATE context_snapshots SET payload_json = replace(payload_json, 'main', 'evil');",
    )
    .unwrap();
    let report = db.verify_snapshot(ctx.id, Some(1)).unwrap();
    assert!(!report.ok());
    assert!(report.payload_parses);
}

#[test]
fn invalid_payloads_are_rejected_without_side_effects() {
    let mut db = Database::open_in_memory().unwrap();
    let ctx = db.create_context("A", None).unwrap();
    let mut bad = sample_payload("x");
    bad.windows[0].rect.width = -1;
    assert!(matches!(
        db.create_snapshot(ctx.id, bad, CaptureStatus::Complete),
        Err(StorageError::Core(_))
    ));
    assert!(db.list_snapshots(ctx.id).unwrap().is_empty());
}

#[test]
fn archived_workspaces_reject_capture() {
    let mut db = Database::open_in_memory().unwrap();
    let ctx = db.create_context("A", None).unwrap();
    db.set_archived(ctx.id, true).unwrap();
    assert!(matches!(
        db.create_snapshot(ctx.id, sample_payload("x"), CaptureStatus::Complete),
        Err(StorageError::Conflict(_))
    ));
    assert!(db.list_contexts(false).unwrap().is_empty());
    assert_eq!(db.list_contexts(true).unwrap().len(), 1);
}

#[test]
fn data_survives_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nested").join("contextflow.db");
    let hash = {
        let mut db = Database::open(&path).unwrap();
        let ctx = db.create_context("Persistent", None).unwrap();
        db.create_snapshot(ctx.id, sample_payload("keep me"), CaptureStatus::Complete)
            .unwrap()
            .hash
    };
    let db = Database::open(&path).unwrap();
    assert_eq!(
        db.schema_version().unwrap(),
        Database::latest_schema_version()
    );
    let ctx = db.find_context("persistent").unwrap();
    let snap = db.get_snapshot(ctx.id, None).unwrap();
    assert_eq!(snap.hash, hash);
    assert_eq!(snap.payload.notes, vec!["keep me".to_string()]);
    assert!(db.integrity_check().unwrap().is_empty());
}

#[test]
fn newer_schema_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cf.db");
    {
        let db = Database::open(&path).unwrap();
        db.raw_connection()
            .pragma_update(None, "user_version", 999)
            .unwrap();
        // Not in WAL mode: a refused database must not be switched to it.
        db.raw_connection()
            .pragma_update(None, "journal_mode", "DELETE")
            .unwrap();
    }
    let before = std::fs::read(&path).unwrap();
    assert!(matches!(
        Database::open(&path),
        Err(StorageError::UnsupportedSchema { found: 999, .. })
    ));
    assert_eq!(std::fs::read(&path).unwrap(), before, "left as it was");
}

#[test]
fn open_existing_reuses_a_current_database_and_falls_back_otherwise() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sub").join("cf.db");
    // Missing: created and migrated, like `open`.
    {
        let db = Database::open_existing(&path).unwrap();
        db.create_context("Kept", None).unwrap();
    }
    // Current: opened as is, with the same behaviour as `open`.
    let db = Database::open_existing(&path).unwrap();
    assert_eq!(
        db.schema_version().unwrap(),
        Database::latest_schema_version()
    );
    assert_eq!(db.list_contexts(true).unwrap().len(), 1);
    let mode: String = db
        .raw_connection()
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mode.to_lowercase(), "wal", "stays in WAL mode");
    let fk: i64 = db
        .raw_connection()
        .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
        .unwrap();
    assert_eq!(fk, 1);
    db.create_context("Second", None).unwrap();
    drop(db);

    // Older: migrated through the full path.
    {
        let db = Database::open(&path).unwrap();
        db.raw_connection()
            .execute_batch(
                "ALTER TABLE contexts DROP COLUMN env_json;
                 ALTER TABLE contexts DROP COLUMN hotkey;",
            )
            .unwrap();
        db.raw_connection()
            .pragma_update(None, "user_version", 9)
            .unwrap();
    }
    let db = Database::open_existing(&path).unwrap();
    assert_eq!(
        db.schema_version().unwrap(),
        Database::latest_schema_version()
    );
    drop(db);

    // Newer: refused.
    {
        let db = Database::open(&path).unwrap();
        db.raw_connection()
            .pragma_update(None, "user_version", 999)
            .unwrap();
    }
    assert!(matches!(
        Database::open_existing(&path),
        Err(StorageError::UnsupportedSchema { found: 999, .. })
    ));
    assert!(matches!(
        Database::open_readonly(&path),
        Err(StorageError::UnsupportedSchema { found: 999, .. })
    ));
}

#[test]
fn a_read_only_database_reads_but_cannot_write() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cf.db");
    Database::open(&path)
        .unwrap()
        .create_context("Kept", None)
        .unwrap();
    let ro = Database::open_readonly(&path).unwrap();
    assert_eq!(ro.list_contexts(true).unwrap().len(), 1);
    assert!(ro.create_context("Nope", None).is_err());
}

#[test]
fn an_older_database_is_copied_before_its_schema_changes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cf.db");
    {
        let db = Database::open(&path).unwrap();
        db.create_context("Kept", None).unwrap();
        // Recreate the schema before 0010 introduced env_json.
        db.raw_connection()
            .execute_batch(
                "ALTER TABLE contexts DROP COLUMN env_json;
                 ALTER TABLE contexts DROP COLUMN hotkey; PRAGMA user_version = 9;",
            )
            .unwrap();
    }
    let db = Database::open(&path).unwrap();
    assert_eq!(
        db.schema_version().unwrap(),
        Database::latest_schema_version()
    );
    let backup = dir.path().join(format!(
        "cf.db.before-schema-{}.bak",
        Database::latest_schema_version()
    ));
    assert!(backup.is_file(), "the old database was kept");
    let old = Database::open(&backup).unwrap();
    assert!(old.find_context("Kept").is_ok(), "and it has the data");
}

/// Take the database back to the schema before 0010 introduced env_json, as
/// after undoing an update, with one more workspace made since.
fn work_on_the_older_schema(path: &std::path::Path, workspace: &str) {
    let db = Database::open(path).unwrap();
    db.create_context(workspace, None).unwrap();
    db.raw_connection()
        .execute_batch(
            "ALTER TABLE contexts DROP COLUMN env_json;
             ALTER TABLE contexts DROP COLUMN hotkey; PRAGMA user_version = 9;
             PRAGMA wal_checkpoint(TRUNCATE);",
        )
        .unwrap();
}

/// The copies made before an update, by name.
fn copies(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut found: Vec<_> = (std::fs::read_dir(dir).unwrap().flatten())
        .map(|e| e.path())
        .filter(|p| p.to_string_lossy().ends_with(".bak"))
        .collect();
    found.sort();
    found
}

fn has_workspace(copy: &std::path::Path, name: &str) -> bool {
    // Opened through a copy: opening it here would update it.
    let dir = tempfile::tempdir().unwrap();
    let opened = dir.path().join("opened.db");
    std::fs::copy(copy, &opened).unwrap();
    Database::open(&opened).is_ok_and(|db| db.find_context(name).is_ok())
}

/// An empty or half-written file with the copy's name used to count as the
/// copy, so the update went ahead without one.
#[test]
fn a_damaged_copy_does_not_take_the_place_of_a_good_one() {
    for left_behind in [&b""[..], &b"SQLite format 3\0 cut short"[..]] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cf.db");
        work_on_the_older_schema(&path, "Kept");
        let latest = Database::latest_schema_version();
        let first = dir.path().join(format!("cf.db.before-schema-{latest}.bak"));
        std::fs::write(&first, left_behind).unwrap();

        Database::open(&path).unwrap();
        let found = copies(dir.path());
        assert!(found.iter().any(|c| has_workspace(c, "Kept")), "{found:?}");
        assert_eq!(std::fs::read(&first).unwrap(), left_behind, "left alone");
    }
}

/// Undo an update, work on, update again: the first copy lacks that work.
#[test]
fn each_update_gets_a_copy_of_what_it_changes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cf.db");
    work_on_the_older_schema(&path, "Before");
    let old = std::fs::read(&path).unwrap();
    Database::open(&path).unwrap();
    let [first] = &copies(dir.path())[..] else {
        panic!("one copy");
    };
    let first_bytes = std::fs::read(first).unwrap();

    // The same data again (an update that was cut short): no second copy.
    std::fs::write(&path, &old).unwrap();
    Database::open(&path).unwrap();
    assert_eq!(copies(dir.path()).len(), 1);

    work_on_the_older_schema(&path, "Since");
    Database::open(&path).unwrap();
    let found = copies(dir.path());
    assert!(found.iter().any(|c| has_workspace(c, "Since")), "{found:?}");
    assert_eq!(found.len(), 2);
    assert_eq!(std::fs::read(first).unwrap(), first_bytes, "left alone");
}
