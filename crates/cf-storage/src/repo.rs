use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, SubsecRound, Utc};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use uuid::Uuid;

use cf_core::{
    geometry, hash, validate, CaptureStatus, CleanupConfig, Context, ContextId, CoreError,
    MonitorInfo, Snapshot, SnapshotId, SnapshotPayload, SnapshotSummary,
};

use crate::{migrations, Result, StorageError};

/// Handle to the ContextFlow database.
pub struct Database {
    pub(crate) conn: Connection,
}

/// Where a snapshot came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapshotOrigin {
    /// Saved on purpose: Capture, quick capture, the CLI.
    Manual,
    /// Saved automatically when switching away from or leaving a workspace.
    Auto,
}

impl SnapshotOrigin {
    fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Auto => "auto",
        }
    }
}

/// What happens to a workspace when you switch away from it or leave it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SaveMode {
    /// Save its changes.
    #[default]
    Auto,
    /// Save its changes and tell the user.
    Notify,
    /// Never save automatically: it always restores exactly as captured.
    Fixed,
}

impl SaveMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Notify => "notify",
            Self::Fixed => "fixed",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "notify" => Self::Notify,
            "fixed" => Self::Fixed,
            _ => Self::Auto,
        }
    }
}

/// Auto-saves kept per workspace by retention, on top of the user's own rules.
pub const AUTO_SAVES_KEPT: usize = 5;

/// A workspace with everything a list needs, from [`Database::list_overview`].
#[derive(Debug, Clone)]
pub struct ContextOverview {
    pub context: Context,
    pub is_trusted: bool,
    pub pinned_version: Option<u32>,
    pub latest: Option<SnapshotSummary>,
    pub is_active: bool,
    pub save_mode: SaveMode,
    /// The key combination that opens it from anywhere, if one is set.
    pub hotkey: Option<String>,
}

/// Result of re-hashing a stored snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntegrityReport {
    pub version: u32,
    pub stored_hash: String,
    pub computed_hash: String,
    pub payload_parses: bool,
}

/// Which snapshots to keep. See [`Database::retention_candidates`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RetentionPolicy {
    /// Keep the newest `keep_last` snapshots.
    pub keep_last: Option<u32>,
    /// Keep snapshots younger than `max_age`.
    pub max_age: Option<chrono::TimeDelta>,
}

impl RetentionPolicy {
    /// Whether a rule keeps a version saved by hand: it goes only if it is
    /// outside every rule that is set. `rank` counts from the newest, 0.
    fn keeps(&self, rank: usize, created_at: DateTime<Utc>, now: DateTime<Utc>) -> bool {
        let recent = self.keep_last.map(|n| rank < n as usize);
        let young = self.max_age.map(|age| created_at >= now - age);
        match (recent, young) {
            (None, None) => true,
            (a, b) => a == Some(true) || b == Some(true),
        }
    }
}

/// Why [`Database::retention_review`] keeps a version. The first that applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeptBecause {
    /// The one a restore uses when none is pinned.
    Newest,
    Pinned,
    /// One of the newest [`AUTO_SAVES_KEPT`] automatic saves.
    RecentAutoSave,
    /// Saved by hand, and the policy keeps it.
    Rules,
    /// The newest one saved with that set of screens.
    DisplaySetup,
}

impl IntegrityReport {
    pub fn ok(&self) -> bool {
        self.payload_parses && self.stored_hash == self.computed_hash
    }
}

const CONTEXT_COLS: &str = "id, name, description, created_at, updated_at, is_archived";
const SNAPSHOT_COLS: &str =
    "id, context_id, version_number, created_at, snapshot_hash, capture_status, payload_json";

/// Whether a version was set aside ([`cf_core::SET_ASIDE`]). A damaged payload
/// was not: it is reported as damaged, as before.
const IS_SET_ASIDE: &str = "(CASE WHEN json_valid(payload_json)
    THEN json_extract(payload_json, '$.metadata.set_aside') IS 1 ELSE 0 END)";

pub(crate) fn now() -> DateTime<Utc> {
    // Stored with millisecond precision; truncate so in-memory values round-trip.
    Utc::now().trunc_subsecs(3)
}

pub(crate) fn ts(dt: &DateTime<Utc>) -> String {
    dt.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn conversion_err<E>(idx: usize, e: E) -> rusqlite::Error
where
    E: std::error::Error + Send + Sync + 'static,
{
    rusqlite::Error::FromSqlConversionFailure(idx, rusqlite::types::Type::Text, Box::new(e))
}

fn get_ts(row: &rusqlite::Row<'_>, idx: usize) -> rusqlite::Result<DateTime<Utc>> {
    let s: String = row.get(idx)?;
    DateTime::parse_from_rfc3339(&s)
        .map(|d| d.with_timezone(&Utc))
        .map_err(|e| conversion_err(idx, e))
}

fn get_uuid(row: &rusqlite::Row<'_>, idx: usize) -> rusqlite::Result<Uuid> {
    let s: String = row.get(idx)?;
    Uuid::parse_str(&s).map_err(|e| conversion_err(idx, e))
}

fn row_to_context(row: &rusqlite::Row<'_>) -> rusqlite::Result<Context> {
    Ok(Context {
        id: ContextId(get_uuid(row, 0)?),
        name: row.get(1)?,
        description: row.get(2)?,
        created_at: get_ts(row, 3)?,
        updated_at: get_ts(row, 4)?,
        is_archived: row.get::<_, i64>(5)? != 0,
    })
}

/// Snapshot row before the payload has been decoded.
struct RawSnapshot {
    id: SnapshotId,
    context_id: ContextId,
    version: u32,
    created_at: DateTime<Utc>,
    hash: String,
    capture_status: String,
    payload_json: String,
}

impl RawSnapshot {
    fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: SnapshotId(get_uuid(row, 0)?),
            context_id: ContextId(get_uuid(row, 1)?),
            version: row.get(2)?,
            created_at: get_ts(row, 3)?,
            hash: row.get(4)?,
            capture_status: row.get(5)?,
            payload_json: row.get(6)?,
        })
    }

    fn status(&self) -> Result<CaptureStatus> {
        self.capture_status
            .parse()
            .map_err(|e: String| StorageError::Integrity(e))
    }

    fn into_snapshot(self) -> Result<Snapshot> {
        let capture_status = self.status()?;
        let payload: SnapshotPayload = serde_json::from_str(&self.payload_json).map_err(|e| {
            StorageError::Integrity(format!(
                "snapshot v{} payload is unreadable: {e}",
                self.version
            ))
        })?;
        Ok(Snapshot {
            id: self.id,
            context_id: self.context_id,
            version: self.version,
            created_at: self.created_at,
            hash: self.hash,
            capture_status,
            payload,
        })
    }
}

pub(crate) fn is_unique_violation(e: &rusqlite::Error) -> bool {
    matches!(
        e,
        rusqlite::Error::SqliteFailure(f, _)
            if f.extended_code.get() == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE
                || f.extended_code.get() == rusqlite::ffi::SQLITE_CONSTRAINT_PRIMARYKEY
    )
}

/// Run `f` inside a `BEGIN IMMEDIATE` transaction on a shared `&Connection`,
/// rolling back automatically on error or panic.
pub(crate) fn with_immediate_tx<T>(
    conn: &Connection,
    f: impl FnOnce(&Connection) -> Result<T>,
) -> Result<T> {
    struct RollbackOnDrop<'a>(&'a Connection, bool);
    impl Drop for RollbackOnDrop<'_> {
        fn drop(&mut self) {
            if self.1 {
                let _ = self.0.execute_batch("ROLLBACK");
            }
        }
    }
    conn.execute_batch("BEGIN IMMEDIATE")?;
    let mut guard = RollbackOnDrop(conn, true);
    let out = f(conn)?;
    conn.execute_batch("COMMIT")?;
    guard.1 = false;
    Ok(out)
}

/// Run a multi-query read inside a `SAVEPOINT` so all statements see a single
/// consistent snapshot (safe both standalone and nested inside a transaction).
pub(crate) fn with_read_tx<T>(
    conn: &Connection,
    f: impl FnOnce(&Connection) -> Result<T>,
) -> Result<T> {
    struct ReleaseOnDrop<'a>(&'a Connection, bool);
    impl Drop for ReleaseOnDrop<'_> {
        fn drop(&mut self) {
            if self.1 {
                let _ = self
                    .0
                    .execute_batch("ROLLBACK TO SAVEPOINT cf_read; RELEASE SAVEPOINT cf_read");
            }
        }
    }
    conn.execute_batch("SAVEPOINT cf_read")?;
    let mut guard = ReleaseOnDrop(conn, true);
    let out = f(conn)?;
    conn.execute_batch("RELEASE SAVEPOINT cf_read")?;
    guard.1 = false;
    Ok(out)
}

pub(crate) fn normalize_description(description: Option<&str>) -> Result<Option<String>> {
    let trimmed = description.map(str::trim).filter(|d| !d.is_empty());
    if trimmed.is_some_and(|d| d.chars().count() > 500) {
        return Err(StorageError::Conflict(
            "a description can be at most 500 characters".into(),
        ));
    }
    Ok(trimmed.map(String::from))
}

pub(crate) fn path_utf8(path: &Path) -> Result<&str> {
    path.to_str().ok_or_else(|| {
        StorageError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "database path must be valid UTF-8",
        ))
    })
}

/// Atomically publish `tmp` to `dest` without overwriting an existing `dest`.
/// Uses `hard_link` + unlink on filesystems that support it, falling back to
/// `rename` only if hard links are unsupported (e.g. FAT32/exFAT).
fn publish_no_overwrite(tmp: &Path, dest: &Path) -> std::io::Result<()> {
    match std::fs::hard_link(tmp, dest) {
        Ok(()) => {
            remove_sqlite_files(tmp);
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(e),
        Err(e)
            if e.kind() == std::io::ErrorKind::Unsupported
                || matches!(e.raw_os_error(), Some(1 | 50)) =>
        {
            if dest.exists() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    "destination already exists",
                ));
            }
            std::fs::rename(tmp, dest)
        }
        Err(e) => Err(e),
    }
}

/// Before a newer ContextFlow changes the schema of an existing database, keep
/// a consistent copy next to it (`contextflow.db.before-schema-8.bak`), so an
/// update can always be undone. A new, empty database needs none.
///
/// A file already there under that name may be damaged, or from before an
/// earlier update that was undone. Unless it is this very copy, it is left alone
/// and the new one gets a number (`contextflow.db.before-schema-8.2.bak`).
fn backup_before_migrating(conn: &Connection, path: &Path, current: i64) -> Result<()> {
    let latest = migrations::latest_version();
    if current <= 0 || current >= latest {
        return Ok(());
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "contextflow.db".into());
    // Write to a unique sibling temp file first so a crash or concurrent opener
    // can never leave a half-written `.bak` file in place.
    let tmp = path.with_file_name(format!(
        "{name}.before-schema-{latest}.{}.tmp",
        uuid::Uuid::new_v4()
    ));
    let work = private_work_dir()?;
    let staged = work.join("migration.db");
    let prepared = (|| -> Result<()> {
        conn.execute("VACUUM INTO ?1", [path_utf8(&staged)?])?;
        scrub_backup_secrets(&staged)?;
        std::fs::copy(&staged, &tmp)?;
        if !check_file(&tmp)?.is_empty() {
            return Err(StorageError::Integrity(
                "pre-migration copy failed integrity check".into(),
            ));
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&work);
    if let Err(e) = prepared {
        remove_sqlite_files(&tmp);
        return Err(e);
    }
    // Confirm another process didn't already migrate the live DB before our
    // VACUUM INTO snapshot was taken.
    let backed_up_version = Connection::open(&tmp)
        .and_then(|c| c.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)));
    match backed_up_version {
        Ok(v) if v > 0 && v < latest => {}
        Ok(_) => {
            remove_sqlite_files(&tmp);
            return Ok(());
        }
        Err(e) => {
            remove_sqlite_files(&tmp);
            return Err(e.into());
        }
    }
    for number in 1u32.. {
        let dest = path.with_file_name(match number {
            1 => format!("{name}.before-schema-{latest}.bak"),
            n => format!("{name}.before-schema-{latest}.{n}.bak"),
        });
        match publish_no_overwrite(&tmp, &dest) {
            Ok(()) => {
                tracing::info!(
                    from = current,
                    to = latest,
                    backup = %cf_core::redact::home(&dest.display().to_string()),
                    "database copied before updating its schema"
                );
                return Ok(());
            }
            Err(_) if dest.exists() => {
                // Made by another process just now, or by an update that was
                // cut short: the same data gives the same file.
                if same_contents(&tmp, &dest) {
                    remove_sqlite_files(&tmp);
                    return Ok(());
                }
            }
            Err(e) => {
                remove_sqlite_files(&tmp);
                return Err(e.into());
            }
        }
    }
    Ok(())
}

/// Whether two files hold the same bytes. `false` when one can't be read.
fn same_contents(a: &Path, b: &Path) -> bool {
    let size = |p: &Path| std::fs::metadata(p).map(|m| m.len()).ok();
    size(a).is_some()
        && size(a) == size(b)
        && matches!((std::fs::read(a), std::fs::read(b)), (Ok(a), Ok(b)) if a == b)
}

/// The [`Database::state_value`] key of the note left for coming back to a
/// workspace. It is deleted with the workspace.
pub fn return_note_key(id: ContextId) -> String {
    format!("return_note.{id}")
}

impl Database {
    /// Open (creating if necessary) the database at `path` and apply migrations.
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let conn = Connection::open(path)?;
        // Set busy_timeout before backup_before_migrating so VACUUM INTO waits
        // on concurrent openers instead of failing immediately with SQLITE_BUSY.
        conn.busy_timeout(Duration::from_secs(5))?;
        // Read once and shared by the backup and migration steps below.
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        // Before anything is changed in it, the journal mode included.
        migrations::check_supported(version)?;
        backup_before_migrating(&conn, path, version)?;
        Self::init(conn, version)
    }

    /// Open a database that this process (or another copy of the app) has
    /// already opened with [`Database::open`], for the many short-lived
    /// connections a running app makes.
    ///
    /// It skips what only the first open needs: creating the folder, switching
    /// to WAL mode (kept in the file itself) and the migration step, leaving
    /// the per-connection settings and one `user_version` read. A database that
    /// is missing or needs migrating takes the full [`Database::open`] path, and
    /// one written by a newer version is refused, exactly as with `open`.
    pub fn open_existing(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Self::open(path);
        }
        let conn = Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(Duration::from_secs(5))?;
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        migrations::check_supported(version)?;
        let latest = migrations::latest_version();
        if version != latest {
            drop(conn);
            return Self::open(path);
        }
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "secure_delete", "ON")?;
        Ok(Self { conn })
    }

    /// Open the database for reading only (no write, no migration, no WAL
    /// switch): for checks and diagnostics that must not change the file. A
    /// database that is not at this version's schema is refused.
    pub fn open_readonly(path: &Path) -> Result<Self> {
        let conn = Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(Duration::from_secs(5))?;
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        migrations::check_supported(version)?;
        let latest = migrations::latest_version();
        if version != latest {
            return Err(StorageError::Conflict(format!(
                "the database is at schema {version}, and opening it read-only cannot update it to {latest}"
            )));
        }
        Ok(Self { conn })
    }

    /// Private in-memory database, for tests and dry runs.
    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?, 0)
    }

    fn init(mut conn: Connection, version: i64) -> Result<Self> {
        conn.busy_timeout(Duration::from_secs(5))?;
        // Switching a brand-new database into WAL mode requires an exclusive
        // lock and SQLite can return SQLITE_BUSY immediately if two processes
        // open it at the exact same instant; retry briefly on busy/locked.
        let mut attempts = 0;
        loop {
            match conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get::<_, String>(0)) {
                Ok(_) => break,
                Err(rusqlite::Error::SqliteFailure(f, _))
                    if matches!(
                        f.code,
                        rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
                    ) && attempts < 20 =>
                {
                    attempts += 1;
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(e) => return Err(e.into()),
            }
        }
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "secure_delete", "ON")?;
        migrations::run(&mut conn, version)?;
        Ok(Self { conn })
    }

    pub fn schema_version(&self) -> Result<i64> {
        Ok(self
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))?)
    }

    pub fn latest_schema_version() -> i64 {
        migrations::latest_version()
    }

    /// The file this database is in; `None` for one in memory.
    pub fn file(&self) -> Option<std::path::PathBuf> {
        let path = self.conn.path().filter(|p| !p.is_empty())?;
        Some(path.into())
    }

    /// Low-level access for diagnostics and tests. Do not use for writes.
    #[doc(hidden)]
    pub fn raw_connection(&self) -> &Connection {
        &self.conn
    }

    /// Run SQLite's own consistency check. Returns an empty list when healthy.
    pub fn integrity_check(&self) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare("PRAGMA integrity_check")?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows.into_iter().filter(|r| r != "ok").collect())
    }

    // ----------------------------------------------------------------- contexts

    pub fn create_context(&self, name: &str, description: Option<&str>) -> Result<Context> {
        let name = validate::context_name(name)?;
        let description = normalize_description(description)?;
        let now = now();
        let ctx = Context {
            id: ContextId::new(),
            name,
            description,
            created_at: now,
            updated_at: now,
            is_archived: false,
        };
        let res = self.conn.execute(
            &format!("INSERT INTO contexts ({CONTEXT_COLS}) VALUES (?1, ?2, ?3, ?4, ?5, 0)"),
            params![
                ctx.id.to_string(),
                ctx.name,
                ctx.description,
                ts(&now),
                ts(&now)
            ],
        );
        match res {
            Ok(_) => Ok(ctx),
            Err(e) if is_unique_violation(&e) => Err(StorageError::Conflict(format!(
                "a workspace named '{}' already exists",
                ctx.name
            ))),
            Err(e) => Err(e.into()),
        }
    }

    /// Every workspace with its approval, pinned version, newest snapshot and
    /// whether it is the active one, in a single query (newest activity first).
    pub fn list_overview(&self, include_archived: bool) -> Result<Vec<ContextOverview>> {
        let sql = format!(
            "SELECT c.id, c.name, c.description, c.created_at, c.updated_at, c.is_archived,
                          c.is_trusted, c.pinned_version,
                          s.id, s.version_number, s.created_at, s.snapshot_hash, s.capture_status,
                          (c.id = (SELECT value FROM app_state WHERE key = 'active_context')),
                          c.save_mode, c.hotkey
                   FROM contexts c
                   LEFT JOIN context_snapshots s
                     ON s.context_id = c.id
                    AND s.version_number = (SELECT version_number
                                            FROM context_snapshots WHERE context_id = c.id
                                            ORDER BY {IS_SET_ASIDE}, version_number DESC LIMIT 1)
                   WHERE (?1 OR c.is_archived = 0)
                   ORDER BY c.updated_at DESC, c.name"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([include_archived], |row| {
            let context = row_to_context(row)?;
            let is_trusted = row.get::<_, i64>(6)? != 0;
            let pinned_version: Option<u32> = row.get(7)?;
            let latest = match row.get::<_, Option<String>>(8)? {
                None => None,
                Some(_) => Some((
                    SnapshotId(get_uuid(row, 8)?),
                    row.get::<_, u32>(9)?,
                    get_ts(row, 10)?,
                    row.get::<_, String>(11)?,
                    row.get::<_, String>(12)?,
                )),
            };
            let is_active = row.get::<_, Option<bool>>(13)?.unwrap_or(false);
            let save_mode = SaveMode::parse(&row.get::<_, String>(14)?);
            let hotkey: Option<String> = row.get(15)?;
            Ok((
                context,
                is_trusted,
                pinned_version,
                latest,
                is_active,
                save_mode,
                hotkey,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (context, is_trusted, pinned_version, latest, is_active, save_mode, hotkey) = row?;
            let latest = match latest {
                None => None,
                Some((id, version, created_at, hash, status)) => Some(SnapshotSummary {
                    id,
                    version,
                    created_at,
                    hash,
                    capture_status: status.parse().map_err(StorageError::Integrity)?,
                }),
            };
            out.push(ContextOverview {
                context,
                is_trusted,
                pinned_version,
                latest,
                is_active,
                save_mode,
                hotkey,
            });
        }
        Ok(out)
    }

    pub fn list_contexts(&self, include_archived: bool) -> Result<Vec<Context>> {
        let sql = format!(
            "SELECT {CONTEXT_COLS} FROM contexts {} ORDER BY updated_at DESC, name",
            if include_archived {
                ""
            } else {
                "WHERE is_archived = 0"
            }
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], row_to_context)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Look a workspace up by id or (case-insensitive) name.
    pub fn find_context(&self, key: &str) -> Result<Context> {
        let key = key.trim();
        let by_id = if let Ok(id) = Uuid::parse_str(key) {
            self.conn
                .query_row(
                    &format!("SELECT {CONTEXT_COLS} FROM contexts WHERE id = ?1"),
                    [id.to_string()],
                    row_to_context,
                )
                .optional()?
        } else {
            None
        };
        let found = match by_id {
            Some(ctx) => Some(ctx),
            None => self
                .conn
                .query_row(
                    &format!("SELECT {CONTEXT_COLS} FROM contexts WHERE name = ?1"),
                    [key],
                    row_to_context,
                )
                .optional()?,
        };
        found.ok_or_else(|| StorageError::NotFound(format!("no workspace named '{key}'")))
    }

    /// Rename a workspace. Names are unique ignoring case; changing only the
    /// capitalisation of a workspace's own name is allowed. Snapshots, the
    /// pinned version and the approval stay as they are (they follow the id).
    pub fn rename_context(&self, id: ContextId, new_name: &str) -> Result<Context> {
        let name = validate::context_name(new_name)?;
        let res = self.conn.execute(
            "UPDATE contexts SET name = ?1, updated_at = ?2 WHERE id = ?3",
            params![name, ts(&now()), id.to_string()],
        );
        match res {
            Ok(0) => Err(StorageError::NotFound(format!("no workspace with id {id}"))),
            Ok(_) => self.find_context(&id.to_string()),
            Err(e) if is_unique_violation(&e) => Err(StorageError::Conflict(format!(
                "a workspace named '{name}' already exists"
            ))),
            Err(e) => Err(e.into()),
        }
    }

    /// The key combination that opens this workspace from anywhere, if one is set.
    pub fn hotkey(&self, id: ContextId) -> Result<Option<String>> {
        self.conn
            .query_row(
                "SELECT hotkey FROM contexts WHERE id = ?1",
                [id.to_string()],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| StorageError::NotFound(format!("no workspace with id {id}")))
    }

    /// Set the key combination that opens this workspace; `None` or blank clears it.
    /// Whether it is a usable combination is for the caller to check.
    pub fn set_hotkey(&self, id: ContextId, hotkey: Option<&str>) -> Result<()> {
        let hotkey = hotkey.map(str::trim).filter(|h| !h.is_empty());
        let n = self.conn.execute(
            "UPDATE contexts SET hotkey = ?1 WHERE id = ?2",
            params![hotkey, id.to_string()],
        )?;
        if n == 0 {
            return Err(StorageError::NotFound(format!("no workspace with id {id}")));
        }
        Ok(())
    }

    /// What happens to the workspace when you switch away from it or leave it.
    pub fn save_mode(&self, id: ContextId) -> Result<SaveMode> {
        let mode: Option<String> = self
            .conn
            .query_row(
                "SELECT save_mode FROM contexts WHERE id = ?1",
                [id.to_string()],
                |r| r.get(0),
            )
            .optional()?;
        mode.map(|m| SaveMode::parse(&m))
            .ok_or_else(|| StorageError::NotFound(format!("no workspace with id {id}")))
    }

    pub fn set_save_mode(&self, id: ContextId, mode: SaveMode) -> Result<()> {
        let n = self.conn.execute(
            "UPDATE contexts SET save_mode = ?1 WHERE id = ?2",
            params![mode.as_str(), id.to_string()],
        )?;
        if n == 0 {
            return Err(StorageError::NotFound(format!("no workspace with id {id}")));
        }
        Ok(())
    }

    /// Set or clear a workspace's description (blank clears it).
    pub fn set_description(&self, id: ContextId, description: Option<&str>) -> Result<Context> {
        let description = normalize_description(description)?;
        let n = self.conn.execute(
            "UPDATE contexts SET description = ?1, updated_at = ?2 WHERE id = ?3",
            params![description, ts(&now()), id.to_string()],
        )?;
        if n == 0 {
            return Err(StorageError::NotFound(format!("no workspace with id {id}")));
        }
        self.find_context(&id.to_string())
    }

    pub fn set_archived(&self, id: ContextId, archived: bool) -> Result<()> {
        let n = self.conn.execute(
            "UPDATE contexts SET is_archived = ?1, updated_at = ?2 WHERE id = ?3",
            params![archived as i64, ts(&now()), id.to_string()],
        )?;
        if n == 0 {
            return Err(StorageError::NotFound(format!("no workspace with id {id}")));
        }
        Ok(())
    }

    /// Whether the user has approved this workspace for restoring. Workspaces
    /// created here are trusted; imported ones are not until approved.
    pub fn is_trusted(&self, id: ContextId) -> Result<bool> {
        let trusted: Option<i64> = self
            .conn
            .query_row(
                "SELECT is_trusted FROM contexts WHERE id = ?1",
                [id.to_string()],
                |r| r.get(0),
            )
            .optional()?;
        trusted
            .map(|t| t != 0)
            .ok_or_else(|| StorageError::NotFound(format!("no workspace with id {id}")))
    }

    pub fn set_trusted(&self, id: ContextId, trusted: bool) -> Result<()> {
        let n = self.conn.execute(
            "UPDATE contexts SET is_trusted = ?1 WHERE id = ?2",
            params![trusted as i64, id.to_string()],
        )?;
        if n == 0 {
            return Err(StorageError::NotFound(format!("no workspace with id {id}")));
        }
        Ok(())
    }

    /// The workspace's cleanup rules (empty when none were set).
    pub fn cleanup_config(&self, id: ContextId) -> Result<CleanupConfig> {
        let row: Option<Option<String>> = self
            .conn
            .query_row(
                "SELECT cleanup_json FROM contexts WHERE id = ?1",
                [id.to_string()],
                |r| r.get(0),
            )
            .optional()?;
        match row {
            None => Err(StorageError::NotFound(format!("no workspace with id {id}"))),
            Some(None) => Ok(CleanupConfig::default()),
            Some(Some(json)) => serde_json::from_str(&json)
                .map_err(|e| StorageError::Integrity(format!("cleanup rules of {id}: {e}"))),
        }
    }

    /// Save the workspace's cleanup rules (validated and normalised) and
    /// return what was saved.
    pub fn set_cleanup_config(
        &self,
        id: ContextId,
        config: CleanupConfig,
    ) -> Result<CleanupConfig> {
        let config = config.normalized()?;
        let json = if config.is_empty() {
            None
        } else {
            Some(serde_json::to_string(&config).map_err(CoreError::from)?)
        };
        let n = self.conn.execute(
            "UPDATE contexts SET cleanup_json = ?1 WHERE id = ?2",
            params![json, id.to_string()],
        )?;
        if n == 0 {
            return Err(StorageError::NotFound(format!("no workspace with id {id}")));
        }
        Ok(config)
    }

    /// The workspace the user is currently in (the one last restored), if it
    /// still exists.
    pub fn active_context(&self) -> Result<Option<ContextId>> {
        let id: Option<String> = self
            .conn
            .query_row(
                "SELECT c.id FROM app_state s JOIN contexts c ON c.id = s.value
                 WHERE s.key = 'active_context'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        Ok(id.and_then(|s| s.parse::<ContextId>().ok()))
    }

    /// A small piece of app state (`app_state` table), if set.
    pub fn state_value(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT value FROM app_state WHERE key = ?1", [key], |r| {
                r.get(0)
            })
            .optional()?)
    }

    /// Set (`Some`) or clear (`None`) a piece of app state.
    pub fn set_state_value(&self, key: &str, value: Option<&str>) -> Result<()> {
        match value {
            Some(v) => self.conn.execute(
                "INSERT INTO app_state (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, v],
            )?,
            None => self
                .conn
                .execute("DELETE FROM app_state WHERE key = ?1", [key])?,
        };
        Ok(())
    }

    /// Record which workspace is active, or none.
    pub fn set_active_context(&self, id: Option<ContextId>) -> Result<()> {
        match id {
            Some(id) => self.conn.execute(
                "INSERT INTO app_state (key, value) VALUES ('active_context', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [id.to_string()],
            )?,
            None => self
                .conn
                .execute("DELETE FROM app_state WHERE key = 'active_context'", [])?,
        };
        Ok(())
    }

    /// The snapshot version restore uses for this workspace; `None` means the
    /// latest one.
    pub fn pinned_version(&self, id: ContextId) -> Result<Option<u32>> {
        let row: Option<Option<u32>> = self
            .conn
            .query_row(
                "SELECT pinned_version FROM contexts WHERE id = ?1",
                [id.to_string()],
                |r| r.get(0),
            )
            .optional()?;
        row.ok_or_else(|| StorageError::NotFound(format!("no workspace with id {id}")))
    }

    /// Pin restore to `version`, or go back to "latest" with `None`.
    pub fn set_pinned_version(&self, id: ContextId, version: Option<u32>) -> Result<()> {
        with_immediate_tx(&self.conn, |conn| {
            if let Some(v) = version {
                let exists: Option<i64> = conn
                    .query_row(
                        "SELECT 1 FROM context_snapshots WHERE context_id = ?1 AND version_number = ?2",
                        params![id.to_string(), v],
                        |r| r.get(0),
                    )
                    .optional()?;
                if exists.is_none() {
                    return Err(StorageError::NotFound(format!(
                        "snapshot version {v} does not exist"
                    )));
                }
            }
            let n = conn.execute(
                "UPDATE contexts SET pinned_version = ?1 WHERE id = ?2",
                params![version, id.to_string()],
            )?;
            if n == 0 {
                return Err(StorageError::NotFound(format!("no workspace with id {id}")));
            }
            Ok(())
        })
    }

    // ---------------------------------------------------------------- snapshots

    /// Validate, hash and store a new snapshot as the next version of `context_id`.
    ///
    /// Versions are allocated inside an IMMEDIATE transaction, so concurrent
    /// writers cannot allocate the same version number.
    pub fn create_snapshot(
        &mut self,
        context_id: ContextId,
        payload: SnapshotPayload,
        capture_status: CaptureStatus,
    ) -> Result<Snapshot> {
        self.create_snapshot_as(context_id, payload, capture_status, SnapshotOrigin::Manual)
    }

    /// Versions of this workspace that were saved automatically.
    pub fn auto_versions(&self, context_id: ContextId) -> Result<HashSet<u32>> {
        let mut stmt = self.conn.prepare(
            "SELECT version_number FROM context_snapshots WHERE context_id = ?1 AND origin = 'auto'",
        )?;
        let rows = stmt.query_map([context_id.to_string()], |r| r.get::<_, u32>(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Versions of this workspace kept in the history but not used as its newest
    /// (see [`cf_core::SET_ASIDE`]).
    pub fn set_aside_versions(&self, context_id: ContextId) -> Result<HashSet<u32>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT version_number FROM context_snapshots
             WHERE context_id = ?1 AND {IS_SET_ASIDE}"
        ))?;
        let rows = stmt.query_map([context_id.to_string()], |r| r.get::<_, u32>(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The version [`Self::get_snapshot`] gives when none is asked for: the
    /// newest one that was not set aside, or the newest if all of them were.
    pub fn newest_version(&self, context_id: ContextId) -> Result<Option<u32>> {
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT version_number FROM context_snapshots
                     WHERE context_id = ?1 ORDER BY {IS_SET_ASIDE}, version_number DESC LIMIT 1"
                ),
                [context_id.to_string()],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// [`Self::create_snapshot`], recording where the snapshot came from.
    pub fn create_snapshot_as(
        &mut self,
        context_id: ContextId,
        payload: SnapshotPayload,
        capture_status: CaptureStatus,
        origin: SnapshotOrigin,
    ) -> Result<Snapshot> {
        validate::payload(&payload)?;
        let payload_json = hash::canonical_json(&payload)?;
        let snapshot_hash = hash::sha256_hex(payload_json.as_bytes());
        let created_at = now();
        let id = SnapshotId::new();

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;

        let row: Option<(i64, u32)> = tx
            .query_row(
                "SELECT is_archived, last_version FROM contexts WHERE id = ?1",
                [context_id.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let last_version = match row {
            None => {
                return Err(StorageError::NotFound(format!(
                    "no workspace with id {context_id}"
                )))
            }
            Some((1, _)) => {
                return Err(StorageError::Conflict(
                    "workspace is archived; unarchive it before capturing".into(),
                ))
            }
            Some((_, v)) => v,
        };
        let version = last_version
            .checked_add(1)
            .ok_or_else(|| StorageError::Conflict("snapshot version limit reached".into()))?;

        insert_snapshot_row(
            &tx,
            id,
            context_id,
            version,
            &created_at,
            &snapshot_hash,
            capture_status,
            &payload_json,
            origin.as_str(),
        )?;
        tx.execute(
            "UPDATE contexts SET updated_at = ?1, last_version = ?2 WHERE id = ?3",
            params![ts(&created_at), version, context_id.to_string()],
        )?;
        tx.commit()?;

        tracing::debug!(%context_id, version, hash = %snapshot_hash, "snapshot created");
        Ok(Snapshot {
            id,
            context_id,
            version,
            created_at,
            hash: snapshot_hash,
            capture_status,
            payload,
        })
    }

    pub fn list_snapshots(&self, context_id: ContextId) -> Result<Vec<SnapshotSummary>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, version_number, created_at, snapshot_hash, capture_status
             FROM context_snapshots WHERE context_id = ?1 ORDER BY version_number DESC",
        )?;
        let rows = stmt.query_map([context_id.to_string()], |row| {
            Ok((
                SnapshotId(get_uuid(row, 0)?),
                row.get::<_, u32>(1)?,
                get_ts(row, 2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, version, created_at, hash, status) = row?;
            out.push(SnapshotSummary {
                id,
                version,
                created_at,
                hash,
                capture_status: status.parse().map_err(StorageError::Integrity)?,
            });
        }
        Ok(out)
    }

    /// The newest `most` versions of every workspace, and the pinned ones.
    pub fn newest_versions(&self, most: u32) -> Result<HashSet<SnapshotId>> {
        let mut stmt = self.conn.prepare(
            "SELECT s.id FROM (
                 SELECT id, context_id, version_number, ROW_NUMBER() OVER
                     (PARTITION BY context_id ORDER BY version_number DESC) AS place
                 FROM context_snapshots
             ) s JOIN contexts c ON c.id = s.context_id
             WHERE s.place <= ?1 OR s.version_number = c.pinned_version",
        )?;
        let ids = stmt.query_map([most], |row| Ok(SnapshotId(get_uuid(row, 0)?)))?;
        Ok(ids.collect::<rusqlite::Result<_>>()?)
    }

    fn raw_snapshot(&self, context_id: ContextId, version: Option<u32>) -> Result<RawSnapshot> {
        let raw = match version {
            Some(v) => self
                .conn
                .query_row(
                    &format!(
                        "SELECT {SNAPSHOT_COLS} FROM context_snapshots
                         WHERE context_id = ?1 AND version_number = ?2"
                    ),
                    params![context_id.to_string(), v],
                    RawSnapshot::from_row,
                )
                .optional()?,
            None => self
                .conn
                .query_row(
                    &format!(
                        "SELECT {SNAPSHOT_COLS} FROM context_snapshots
                         WHERE context_id = ?1 ORDER BY {IS_SET_ASIDE}, version_number DESC LIMIT 1"
                    ),
                    [context_id.to_string()],
                    RawSnapshot::from_row,
                )
                .optional()?,
        };
        raw.ok_or_else(|| {
            StorageError::NotFound(match version {
                Some(v) => format!("snapshot version {v} does not exist"),
                None => "this workspace has no snapshots yet".into(),
            })
        })
    }

    /// Fetch a snapshot by version, or the latest when `version` is `None`
    /// (see [`Self::newest_version`]).
    pub fn get_snapshot(&self, context_id: ContextId, version: Option<u32>) -> Result<Snapshot> {
        self.raw_snapshot(context_id, version)?.into_snapshot()
    }

    /// Stream the latest snapshots for search without retaining all payloads.
    pub fn visit_latest_snapshots(&self, mut visit: impl FnMut(String, Snapshot)) -> Result<()> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT s.id, s.context_id, s.version_number, s.created_at, s.snapshot_hash,
                    s.capture_status, s.payload_json, c.name
             FROM contexts c JOIN context_snapshots s ON s.id = (
                SELECT id FROM context_snapshots WHERE context_id = c.id
                ORDER BY {IS_SET_ASIDE}, version_number DESC LIMIT 1
             )
             WHERE c.is_archived = 0 ORDER BY c.updated_at DESC, c.name"
        ))?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let raw = RawSnapshot::from_row(row)?;
            match raw.into_snapshot() {
                Ok(snap) => visit(row.get(7)?, snap),
                Err(_) => tracing::warn!("skipping unreadable snapshot in search"),
            }
        }
        Ok(())
    }

    // ------------------------------------------------------ deletion / retention

    /// Permanently delete one snapshot and its restore history. Version numbers
    /// are never reused afterwards.
    pub fn delete_snapshot(&self, context_id: ContextId, version: u32) -> Result<()> {
        with_immediate_tx(&self.conn, |conn| {
            let pinned: Option<Option<u32>> = conn
                .query_row(
                    "SELECT pinned_version FROM contexts WHERE id = ?1",
                    [context_id.to_string()],
                    |r| r.get(0),
                )
                .optional()?;
            if pinned.flatten() == Some(version) {
                return Err(StorageError::Conflict(format!(
                    "v{version} is pinned; unpin it first"
                )));
            }
            let n = conn.execute(
                "DELETE FROM context_snapshots WHERE context_id = ?1 AND version_number = ?2",
                params![context_id.to_string(), version],
            )?;
            if n == 0 {
                return Err(StorageError::NotFound(format!(
                    "snapshot version {version} does not exist"
                )));
            }
            Ok(())
        })?;
        tracing::info!(%context_id, version, "snapshot deleted");
        Ok(())
    }

    /// Permanently delete a workspace and all of its snapshots.
    pub fn delete_context(&self, id: ContextId) -> Result<()> {
        let n = self
            .conn
            .execute("DELETE FROM contexts WHERE id = ?1", [id.to_string()])?;
        if n == 0 {
            return Err(StorageError::NotFound(format!("no workspace with id {id}")));
        }
        self.set_state_value(&return_note_key(id), None)?;
        tracing::info!(context_id = %id, "workspace deleted");
        Ok(())
    }

    /// The newest version saved with each display setup. Restore picks the one
    /// for the screens connected now, so it is as good as the latest snapshot
    /// to someone who will dock again next week.
    pub fn newest_per_setup(&self, context_id: ContextId) -> Result<HashSet<u32>> {
        let mut setups: Vec<Vec<MonitorInfo>> = Vec::new();
        let mut newest = HashSet::new();
        self.visit_layouts(context_id, |version, monitors, readable| {
            let known = setups.iter().any(|m| geometry::same_setup(m, &monitors));
            if !monitors.is_empty() && !known && readable() {
                setups.push(monitors);
                newest.insert(version);
            }
            true
        })?;
        Ok(newest)
    }

    /// The newest version saved with the screens `current`, however old it is.
    /// `None` when there is none (or `current` is empty).
    pub fn newest_with_setup(
        &self,
        context_id: ContextId,
        current: &[MonitorInfo],
    ) -> Result<Option<u32>> {
        let mut found = None;
        self.visit_layouts(context_id, |version, monitors, readable| {
            if geometry::same_setup(&monitors, current) && readable() {
                found = Some(version);
            }
            found.is_none()
        })?;
        Ok(found)
    }

    /// Go through the versions, newest first, with the screens each was saved
    /// with, until `visit` returns `false`. Versions set aside are passed over.
    /// Only the screens are read, so many versions can be looked through. The
    /// last argument tells whether the whole version can be read: one that can't
    /// is never restored.
    fn visit_layouts(
        &self,
        context_id: ContextId,
        mut visit: impl FnMut(u32, Vec<MonitorInfo>, &dyn Fn() -> bool) -> bool,
    ) -> Result<()> {
        #[derive(serde::Deserialize)]
        struct Screens {
            #[serde(default)]
            monitors: Vec<MonitorInfo>,
        }
        let mut stmt = self.conn.prepare(&format!(
            "SELECT version_number, payload_json FROM context_snapshots
             WHERE context_id = ?1 AND NOT {IS_SET_ASIDE} ORDER BY version_number DESC"
        ))?;
        let mut rows = stmt.query([context_id.to_string()])?;
        while let Some(row) = rows.next()? {
            let Ok(json) = row.get_ref(1)?.as_str() else {
                continue;
            };
            let Ok(Screens { monitors }) = serde_json::from_str(json) else {
                continue;
            };
            let readable = || serde_json::from_str::<SnapshotPayload>(json).is_ok();
            if !visit(row.get(0)?, monitors, &readable) {
                break;
            }
        }
        Ok(())
    }

    /// Snapshots that `policy` would prune, newest first. Never includes the
    /// latest snapshot, the pinned one or the newest of a display setup. A snapshot qualifies only if it breaks every rule set.
    pub fn retention_candidates(
        &self,
        context_id: ContextId,
        policy: &RetentionPolicy,
        now: DateTime<Utc>,
    ) -> Result<Vec<SnapshotSummary>> {
        let all = self.retention_review(context_id, policy, now)?;
        Ok(all
            .into_iter()
            .filter(|(_, kept)| kept.is_none())
            .map(|(s, _)| s)
            .collect())
    }

    /// Every snapshot, newest first, with the reason `policy` keeps it, or
    /// `None` if it would be pruned.
    pub fn retention_review(
        &self,
        context_id: ContextId,
        policy: &RetentionPolicy,
        now: DateTime<Utc>,
    ) -> Result<Vec<(SnapshotSummary, Option<KeptBecause>)>> {
        let (pinned, newest, autos, layouts, all) = with_read_tx(&self.conn, |_| {
            let pinned = self.pinned_version(context_id)?;
            let newest = self.newest_version(context_id)?;
            let autos = self.auto_versions(context_id)?;
            let layouts = self.newest_per_setup(context_id)?;
            let all = self.list_snapshots(context_id)?;
            Ok((pinned, newest, autos, layouts, all))
        })?;
        // Saves made on purpose and automatic saves are counted separately, so a
        // day of switching never pushes out the versions you chose to keep. The
        // newest AUTO_SAVES_KEPT auto-saves are kept whatever the rules say.
        let (mut manual_rank, mut auto_rank) = (0usize, 0usize);
        let mut out = Vec::new();
        for s in all {
            let is_auto = autos.contains(&s.version);
            let rank = if is_auto {
                &mut auto_rank
            } else {
                &mut manual_rank
            };
            let this_rank = *rank;
            *rank += 1;
            // Always kept: the latest snapshot, the pinned one and the newest
            // layout for each display setup.
            //
            // Auto-saves are capped strictly by count: the newest
            // AUTO_SAVES_KEPT auto-saves survive regardless of `max_age`, and
            // older auto-saves beyond the cap are pruned even without rules.
            // (Latest and pinned auto-saves still occupy their rank slot.)
            let version = Some(s.version);
            let kept = if version == newest {
                Some(KeptBecause::Newest)
            } else if version == pinned {
                Some(KeptBecause::Pinned)
            } else if is_auto && this_rank < AUTO_SAVES_KEPT {
                Some(KeptBecause::RecentAutoSave)
            } else if !is_auto && policy.keeps(this_rank, s.created_at, now) {
                Some(KeptBecause::Rules)
            } else if layouts.contains(&s.version) {
                Some(KeptBecause::DisplaySetup)
            } else {
                None
            };
            out.push((s, kept));
        }
        Ok(out)
    }

    /// Delete the snapshots selected by [`Self::retention_candidates`] in one
    /// transaction. Returns the deleted versions.
    pub fn prune(
        &mut self,
        context_id: ContextId,
        policy: &RetentionPolicy,
        now: DateTime<Utc>,
    ) -> Result<Vec<u32>> {
        self.prune_within(context_id, policy, now, None)
    }

    /// [`Self::prune`], but only deleting versions in `allowed` (when given):
    /// the ones the person reviewed. A version that has since stopped being a
    /// candidate is kept, and so is one that became a candidate after review.
    pub fn prune_within(
        &mut self,
        context_id: ContextId,
        policy: &RetentionPolicy,
        now: DateTime<Utc>,
        allowed: Option<&[u32]>,
    ) -> Result<Vec<u32>> {
        let versions = with_immediate_tx(&self.conn, |conn| {
            let versions: Vec<u32> = self
                .retention_candidates(context_id, policy, now)?
                .into_iter()
                .map(|s| s.version)
                .filter(|v| allowed.is_none_or(|a| a.contains(v)))
                .collect();
            for v in &versions {
                conn.execute(
                    "DELETE FROM context_snapshots WHERE context_id = ?1 AND version_number = ?2",
                    params![context_id.to_string(), v],
                )?;
            }
            Ok(versions)
        })?;
        if !versions.is_empty() {
            tracing::info!(%context_id, ?versions, "pruned snapshots");
        }
        Ok(versions)
    }

    // ------------------------------------------------------------------ backup

    /// Write a consistent, compacted copy of the whole database to `dest`,
    /// scrubbing per-workspace environment variables (which may hold secrets).
    /// Refuses to overwrite an existing file.
    pub fn backup_to(&self, dest: &Path) -> Result<()> {
        let _ = path_utf8(dest)?;
        if dest.exists() {
            return Err(StorageError::Conflict(format!(
                "{} already exists; choose another file",
                dest.display()
            )));
        }
        if let Some(parent) = dest.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        // The copy is made and scrubbed in a private folder on this computer,
        // never in `dest`'s folder, which may be synced to the cloud: the
        // plaintext secrets (`env_json`) must never be written where a sync
        // client can pick them up, even briefly or after a crash. Only the
        // scrubbed, checked file is then copied next to `dest` and published.
        let work = private_work_dir()?;
        let staged = work.join("backup.db");
        let name = dest
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("contextflow.db");
        let tmp = dest.with_file_name(format!(".{name}.{}.tmp", Uuid::new_v4()));
        let prepared = (|| -> Result<()> {
            self.conn.execute("VACUUM INTO ?1", [path_utf8(&staged)?])?;
            scrub_backup_secrets(&staged)?;
            // Checked read-only, so the file stays the single-file copy it
            // was written as (opening it normally would switch it to WAL
            // mode), and a damaged copy is never put at `dest`.
            let problems = check_file(&staged)?;
            if !problems.is_empty() {
                return Err(StorageError::Integrity(format!(
                    "the backup failed its integrity check: {}",
                    problems.join("; ")
                )));
            }
            std::fs::copy(&staged, &tmp)?;
            // And again where it will be published, so a bad copy (full disk,
            // flaky share) is caught before it counts as a backup.
            let problems = check_file(&tmp)?;
            if !problems.is_empty() {
                return Err(StorageError::Integrity(format!(
                    "the backup copy failed its integrity check: {}",
                    problems.join("; ")
                )));
            }
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&work);
        if let Err(e) = prepared {
            remove_sqlite_files(&tmp);
            return Err(e);
        }
        match publish_no_overwrite(&tmp, dest) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                remove_sqlite_files(&tmp);
                return Err(StorageError::Conflict(format!(
                    "{} already exists; choose another file",
                    dest.display()
                )));
            }
            Err(e) => {
                remove_sqlite_files(&tmp);
                return Err(e.into());
            }
        }
        tracing::info!(
            dest = %cf_core::redact::home(&dest.display().to_string()),
            "database backup written"
        );
        Ok(())
    }

    /// Re-hash the stored canonical payload and compare with the stored hash.
    pub fn verify_snapshot(
        &self,
        context_id: ContextId,
        version: Option<u32>,
    ) -> Result<IntegrityReport> {
        let raw = self.raw_snapshot(context_id, version)?;
        let computed_hash = hash::sha256_hex(raw.payload_json.as_bytes());
        let payload_parses = serde_json::from_str::<SnapshotPayload>(&raw.payload_json).is_ok();
        Ok(IntegrityReport {
            version: raw.version,
            stored_hash: raw.hash,
            computed_hash,
            payload_parses,
        })
    }
}

/// A new, empty folder under the system's temporary folder, for work that must
/// not happen next to a file that may be synced elsewhere.
pub(crate) fn private_work_dir() -> Result<PathBuf> {
    let dir = std::env::temp_dir().join(format!("contextflow-backup-{}", Uuid::new_v4()));
    std::fs::create_dir(&dir)?;
    Ok(dir)
}

/// Run SQLite's integrity check on the database file at `path` without
/// changing it (opened read-only, so no journal mode switch, no sidecar files).
/// Empty when healthy.
pub fn check_file(path: &Path) -> Result<Vec<String>> {
    let conn = rusqlite::Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(Duration::from_secs(5))?;
    let mut stmt = conn.prepare("PRAGMA integrity_check")?;
    let rows = stmt
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows.into_iter().filter(|r| r != "ok").collect())
}

/// Best-effort cleanup of a SQLite database file and any `-wal`/`-shm` sidecars.
pub(crate) fn remove_sqlite_files(path: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(sidecar(path, suffix));
    }
}

/// `path` with `suffix` after its whole name, as SQLite names the files it
/// keeps next to a database.
pub(crate) fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    name.into()
}

/// Remove local-only secret columns (`env_json`) from a freshly written
/// backup file and compact it so freed pages do not retain secret bytes.
/// Safe on pre-0010 databases that do not have `env_json` yet.
pub(crate) fn scrub_backup_secrets(dest: &Path) -> Result<()> {
    let conn = rusqlite::Connection::open(dest)?;
    conn.execute_batch("PRAGMA journal_mode = DELETE; PRAGMA secure_delete = ON;")?;
    let has_env: i64 = conn.query_row(
        "SELECT COUNT(*) FROM pragma_table_info('contexts') WHERE name = 'env_json'",
        [],
        |r| r.get(0),
    )?;
    if has_env > 0 {
        let cleared = conn.execute(
            "UPDATE contexts SET env_json = NULL WHERE env_json IS NOT NULL",
            [],
        )?;
        if cleared > 0 {
            conn.execute_batch("VACUUM;")?;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn insert_snapshot_row(
    tx: &Transaction<'_>,
    id: SnapshotId,
    context_id: ContextId,
    version: u32,
    created_at: &DateTime<Utc>,
    hash: &str,
    status: CaptureStatus,
    payload_json: &str,
    origin: &str,
) -> Result<()> {
    tx.execute(
        &format!(
            "INSERT INTO context_snapshots ({SNAPSHOT_COLS}, origin) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)"
        ),
        params![
            id.to_string(),
            context_id.to_string(),
            version,
            ts(created_at),
            hash,
            status.as_str(),
            payload_json,
            origin
        ],
    )?;
    Ok(())
}
