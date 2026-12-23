//! Putting a backup back in place of the live database.
//!
//! Copying a backup file over the live one is not safe: the changes SQLite still
//! keeps next to it (`-wal`) belong to the old file and would be mixed into the
//! new one, and other parts of ContextFlow may have it open. Instead the backup
//! is checked and brought up to date in a private folder, and SQLite then
//! replaces the live contents with it in one transaction: all of it or nothing,
//! also for whoever has the database open.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rusqlite::backup::{Backup, StepResult};
use rusqlite::{Connection, OpenFlags};

use crate::repo::{check_file, path_utf8, private_work_dir, remove_sqlite_files, sidecar};
use crate::{migrations, Database, Result, StorageError};

/// How long to wait for others to finish reading or writing the live database.
const IN_USE_WAIT: Duration = Duration::from_secs(10);

/// Says whether this computer is in a session (the desktop app's), so it is
/// about now and never taken from a backup.
const SESSION_KEY: &str = "session_open";

/// Deletes the private folder a backup was prepared in.
struct WorkDir(PathBuf);

impl Drop for WorkDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A checked copy of a backup, ready to be put in place.
pub struct PreparedBackup {
    db: Database,
    // After `db`, so the file is closed before its folder is deleted.
    _dir: WorkDir,
}

/// The triggers and views of a database, with the text that made them.
fn active_schema(conn: &Connection) -> Result<Vec<(String, Option<String>)>> {
    let mut stmt = conn.prepare(
        "SELECT name, sql FROM sqlite_master WHERE type IN ('trigger', 'view') ORDER BY name",
    )?;
    let rows = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

impl PreparedBackup {
    /// Check the backup at `file` and copy it, updated to this version's
    /// schema. The file itself is only read.
    ///
    /// Nobody is in a workspace afterwards: the desk is not the one the backup
    /// remembers, and the next automatic save would store it as that workspace.
    pub fn read(file: &Path) -> Result<Self> {
        let not_a_backup =
            || StorageError::Conflict(format!("{} is not a ContextFlow backup", file.display()));
        if !file.is_file() {
            return Err(StorageError::NotFound(format!(
                "{} was not found",
                file.display()
            )));
        }
        let problems = match check_file(file) {
            Ok(p) => p,
            Err(e) if e.is_damaged() => return Err(not_a_backup()),
            Err(e) => return Err(e),
        };
        if !problems.is_empty() {
            return Err(StorageError::Integrity(format!(
                "the backup is damaged: {}",
                problems.join("; ")
            )));
        }

        let source = Connection::open_with_flags(
            file,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        let version: i64 = source.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        let tables: i64 = source.query_row(
            "SELECT COUNT(*) FROM sqlite_master
             WHERE type = 'table' AND name IN ('contexts', 'context_snapshots')",
            [],
            |r| r.get(0),
        )?;
        if version < 1 || tables != 2 {
            return Err(not_a_backup());
        }
        migrations::check_supported(version)?;

        let dir = WorkDir(private_work_dir()?);
        let staged = dir.0.join("restore.db");
        source.execute("VACUUM INTO ?1", [path_utf8(&staged)?])?;
        drop(source);

        let db = Database::open(&staged)?;
        // Triggers run on their own, so a file made to look like a backup must
        // not bring any but ContextFlow's.
        if active_schema(&db.conn)? != active_schema(&Database::open_in_memory()?.conn)? {
            return Err(not_a_backup());
        }
        db.conn.execute(
            "UPDATE contexts SET env_json = NULL WHERE env_json IS NOT NULL",
            [],
        )?;
        db.set_active_context(None)?;
        db.set_state_value(SESSION_KEY, None)?;
        Ok(Self { db, _dir: dir })
    }

    /// Require every workspace to be approved again, as after an import.
    pub fn distrust(&self) -> Result<()> {
        self.db
            .conn
            .execute("UPDATE contexts SET is_trusted = 0", [])?;
        Ok(())
    }

    /// Number of workspaces, archived ones included.
    pub fn workspaces(&self) -> Result<usize> {
        Ok(self.db.list_contexts(true)?.len())
    }

    /// Take over what backups leave out, or what is about now, from the
    /// database about to be replaced: the environment variables of the
    /// workspaces that are in both, and whether the app is running.
    pub fn keep_local_data(&self, live: &Database) -> Result<()> {
        let mut stmt = live
            .conn
            .prepare("SELECT id, env_json FROM contexts WHERE env_json IS NOT NULL")?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (id, env) in rows {
            self.db
                .conn
                .execute("UPDATE contexts SET env_json = ?2 WHERE id = ?1", [id, env])?;
        }
        let session = live.state_value(SESSION_KEY)?;
        self.db.set_state_value(SESSION_KEY, session.as_deref())
    }

    /// Replace the contents of the database at `live` (created if missing).
    pub fn replace(&self, live: &Path) -> Result<()> {
        let is_new = !live.exists();
        let done = self.write_to(live);
        if done.is_err() && is_new {
            // Don't leave the beginnings of one behind.
            remove_sqlite_files(live);
        }
        done
    }

    fn write_to(&self, live: &Path) -> Result<()> {
        if let Some(parent) = live.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let mut target = Connection::open(live)?;
        target.busy_timeout(Duration::from_secs(1))?;
        {
            let copy = Backup::new(&self.db.conn, &mut target)?;
            let until = Instant::now() + IN_USE_WAIT;
            loop {
                // Every page in one step: a change in between would start over.
                match copy.step(-1)? {
                    StepResult::Done => break,
                    _ if Instant::now() < until => std::thread::sleep(Duration::from_millis(50)),
                    _ => {
                        return Err(StorageError::Conflict(
                            "ContextFlow's data is in use right now; nothing was changed. Try again in a moment."
                                .into(),
                        ))
                    }
                }
            }
        }
        drop(target);
        let problems = Database::open(live)?.integrity_check()?;
        if !problems.is_empty() {
            return Err(StorageError::Integrity(problems.join("; ")));
        }
        Ok(())
    }
}

/// Rename a database nobody has open, with the files SQLite keeps next to it.
/// Nothing is replaced, and all of it moves or none does.
pub fn move_database(from: &Path, to: &Path) -> Result<()> {
    let files = ["", "-wal", "-shm"].map(|s| (sidecar(from, s), sidecar(to, s)));
    if files.iter().any(|(_, to)| to.exists()) {
        return Err(StorageError::Conflict(format!(
            "{} already exists",
            to.display()
        )));
    }
    let mut moved: Vec<&(PathBuf, PathBuf)> = Vec::new();
    for pair in files.iter().filter(|(from, _)| from.exists()) {
        if let Err(e) = std::fs::rename(&pair.0, &pair.1) {
            for (from, to) in moved {
                let _ = std::fs::rename(to, from);
            }
            return Err(StorageError::Conflict(format!(
                "{} could not be moved out of the way ({e}). Quit ContextFlow and try again.",
                pair.0.display()
            )));
        }
        moved.push(pair);
    }
    Ok(())
}
