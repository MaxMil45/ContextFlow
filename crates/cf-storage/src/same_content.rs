//! Whether a backup still holds what the database holds.

use std::path::Path;

use rusqlite::types::Value;
use rusqlite::{Connection, OpenFlags};

use crate::{Database, Result};

/// Says only what ContextFlow is doing now (its session, the active workspace).
const NOT_SAVED_DATA: &str = "app_state";
/// Environment variables, which backups never hold.
const NOT_IN_BACKUPS: &str = "env_json";

impl Database {
    /// Whether the backup at `file` has the same workspaces, versions and history
    /// as this database, so that a new one would add nothing. The file is only read.
    ///
    /// Left out: environment variables, which backups never hold, and
    /// `app_state`, which only says what ContextFlow is doing now.
    pub fn same_content(&self, file: &Path) -> Result<bool> {
        let other = Connection::open_with_flags(
            file,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        // One moment of the live database, whatever is saved meanwhile.
        let live = self.conn.unchecked_transaction()?;
        let tables = tables(&live)?;
        if version(&live)? != version(&other)? || tables != self::tables(&other)? {
            return Ok(false);
        }
        for table in &tables {
            if !same_rows(&live, &other, table)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

fn version(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row("PRAGMA user_version", [], |r| r.get(0))?)
}

fn tables(conn: &Connection) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT name FROM sqlite_master
         WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name <> ?1 ORDER BY name",
    )?;
    let names = stmt
        .query_map([NOT_SAVED_DATA], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(names)
}

fn columns(conn: &Connection, table: &str) -> Result<Vec<String>> {
    let mut stmt =
        conn.prepare("SELECT name FROM pragma_table_info(?1) WHERE name <> ?2 ORDER BY name")?;
    let names = stmt
        .query_map([table, NOT_IN_BACKUPS], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(names)
}

fn same_rows(a: &Connection, b: &Connection, table: &str) -> Result<bool> {
    let columns = columns(a, table)?;
    if columns != self::columns(b, table)? {
        return Ok(false);
    }
    let quoted = |name: &str| format!("\"{}\"", name.replace('"', "\"\""));
    let list: Vec<String> = columns.iter().map(|c| quoted(c)).collect();
    // A backup keeps the order of the rows, though not always their rowids.
    let sql = format!(
        "SELECT {} FROM {} ORDER BY rowid",
        list.join(", "),
        quoted(table)
    );
    let (mut a, mut b) = (a.prepare(&sql)?, b.prepare(&sql)?);
    let (mut a, mut b) = (a.query([])?, b.query([])?);
    loop {
        match (a.next()?, b.next()?) {
            (None, None) => return Ok(true),
            (Some(a), Some(b)) => {
                for i in 0..columns.len() {
                    if a.get::<_, Value>(i)? != b.get::<_, Value>(i)? {
                        return Ok(false);
                    }
                }
            }
            _ => return Ok(false),
        }
    }
}
