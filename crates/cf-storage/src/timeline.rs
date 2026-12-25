//! The timeline (`context_events`) and each workspace's start and stop commands.

use chrono::{DateTime, Utc};
use rusqlite::{params, OptionalExtension};

use cf_core::{ContextId, CoreError, WorkspaceCommands, WorkspaceEnv};

use crate::repo::{now, ts, with_immediate_tx};
use crate::{Database, Result, StorageError};

/// Entries kept in the timeline.
const MAX_EVENTS: i64 = 1000;

/// What happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventKind {
    /// Left one workspace for another.
    Switch,
    /// Restored a workspace without leaving another.
    Restore,
    /// Left a workspace without entering another.
    Leave,
    /// Put a workspace aside to come back to.
    Park,
    /// Came back to a parked workspace.
    Resume,
}

impl EventKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Switch => "switch",
            Self::Restore => "restore",
            Self::Leave => "leave",
            Self::Park => "park",
            Self::Resume => "resume",
        }
    }

    fn parse(s: &str) -> Self {
        match s {
            "switch" => Self::Switch,
            "leave" => Self::Leave,
            "park" => Self::Park,
            "resume" => Self::Resume,
            _ => Self::Restore,
        }
    }
}

/// One timeline entry, with the workspaces' names as they are now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventRecord {
    pub at: DateTime<Utc>,
    pub kind: EventKind,
    pub workspace_id: Option<ContextId>,
    pub workspace: Option<String>,
    pub from_id: Option<ContextId>,
    pub from: Option<String>,
    pub version: Option<u32>,
    pub note: Option<String>,
}

impl Database {
    /// Add a timeline entry (older ones beyond the limit are dropped).
    pub fn record_event(
        &self,
        kind: EventKind,
        workspace: Option<ContextId>,
        from: Option<ContextId>,
        version: Option<u32>,
        note: Option<&str>,
    ) -> Result<()> {
        with_immediate_tx(&self.conn, |conn| {
            conn.execute(
                "INSERT INTO context_events (at, kind, context_id, from_context_id, version, note)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    ts(&now()),
                    kind.as_str(),
                    workspace.map(|w| w.to_string()),
                    from.map(|f| f.to_string()),
                    version,
                    note
                ],
            )?;
            conn.execute(
                "DELETE FROM context_events WHERE id NOT IN
                   (SELECT id FROM context_events ORDER BY id DESC LIMIT ?1)",
                [MAX_EVENTS],
            )?;
            Ok(())
        })
    }

    /// The most recent timeline entries, newest first.
    pub fn recent_events(&self, limit: u32) -> Result<Vec<EventRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT e.at, e.kind, e.context_id, c.name, e.from_context_id, f.name, e.version, e.note
             FROM context_events e
             LEFT JOIN contexts c ON c.id = e.context_id
             LEFT JOIN contexts f ON f.id = e.from_context_id
             ORDER BY e.id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map([limit], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, Option<u32>>(6)?,
                r.get::<_, Option<String>>(7)?,
            ))
        })?;
        let id = |s: Option<String>| s.and_then(|s| s.parse::<ContextId>().ok());
        let mut out = Vec::new();
        for row in rows {
            let (at, kind, wid, wname, fid, fname, version, note) = row?;
            out.push(EventRecord {
                at: DateTime::parse_from_rfc3339(&at)
                    .map(|d| d.with_timezone(&Utc))
                    .map_err(|e| StorageError::Integrity(format!("timeline time: {e}")))?,
                kind: EventKind::parse(&kind),
                workspace_id: id(wid),
                workspace: wname,
                from_id: id(fid),
                from: fname,
                version,
                note,
            });
        }
        Ok(out)
    }

    /// The workspace's start and stop commands (empty when none were set).
    pub fn workspace_commands(&self, id: ContextId) -> Result<WorkspaceCommands> {
        let row: Option<Option<String>> = self
            .conn
            .query_row(
                "SELECT commands_json FROM contexts WHERE id = ?1",
                [id.to_string()],
                |r| r.get(0),
            )
            .optional()?;
        match row {
            None => Err(StorageError::NotFound(format!("no workspace with id {id}"))),
            Some(None) => Ok(WorkspaceCommands::default()),
            Some(Some(json)) => serde_json::from_str(&json)
                .map_err(|e| StorageError::Integrity(format!("commands of {id}: {e}"))),
        }
    }

    /// Save the workspace's start and stop commands (checked first).
    pub fn set_workspace_commands(
        &self,
        id: ContextId,
        commands: WorkspaceCommands,
    ) -> Result<WorkspaceCommands> {
        let commands = commands.normalized()?;
        let json = if commands.is_empty() {
            None
        } else {
            Some(serde_json::to_string(&commands).map_err(CoreError::from)?)
        };
        let n = self.conn.execute(
            "UPDATE contexts SET commands_json = ?1 WHERE id = ?2",
            params![json, id.to_string()],
        )?;
        if n == 0 {
            return Err(StorageError::NotFound(format!("no workspace with id {id}")));
        }
        Ok(commands)
    }

    /// The workspace's local environment variables (empty when none were set).
    pub fn workspace_env(&self, id: ContextId) -> Result<WorkspaceEnv> {
        read_workspace_env(&self.conn, id)
    }

    /// Replace the workspace's local environment variables (checked first).
    pub fn set_workspace_env(&self, id: ContextId, env: WorkspaceEnv) -> Result<WorkspaceEnv> {
        let env = env.normalized()?;
        with_immediate_tx(&self.conn, |conn| {
            write_workspace_env(conn, id, &env)?;
            Ok(env)
        })
    }

    /// Add or update a single environment variable atomically.
    pub fn upsert_workspace_env_var(
        &self,
        id: ContextId,
        name: &str,
        value: String,
    ) -> Result<WorkspaceEnv> {
        with_immediate_tx(&self.conn, |conn| {
            let current = read_workspace_env(conn, id)?;
            let next = current.upsert(name, value)?;
            write_workspace_env(conn, id, &next)?;
            Ok(next)
        })
    }

    /// Remove a single environment variable (matched case-insensitively) atomically.
    pub fn remove_workspace_env_var(&self, id: ContextId, name: &str) -> Result<WorkspaceEnv> {
        with_immediate_tx(&self.conn, |conn| {
            let current = read_workspace_env(conn, id)?;
            let next = current.remove(name);
            write_workspace_env(conn, id, &next)?;
            Ok(next)
        })
    }
}

fn read_workspace_env(conn: &rusqlite::Connection, id: ContextId) -> Result<WorkspaceEnv> {
    let row: Option<Option<String>> = conn
        .query_row(
            "SELECT env_json FROM contexts WHERE id = ?1",
            [id.to_string()],
            |r| r.get(0),
        )
        .optional()?;
    match row {
        None => Err(StorageError::NotFound(format!("no workspace with id {id}"))),
        Some(None) => Ok(WorkspaceEnv::default()),
        // Never echo serde error messages here: they can quote secret values.
        Some(Some(json)) => {
            #[cfg(windows)]
            let json = crate::secrets::unprotect(&json)?;
            serde_json::from_str(&json).map_err(|_| {
                StorageError::Integrity(format!("stored environment of {id} could not be read"))
            })
        }
    }
}

fn write_workspace_env(
    conn: &rusqlite::Connection,
    id: ContextId,
    env: &WorkspaceEnv,
) -> Result<()> {
    let json = if env.is_empty() {
        None
    } else {
        let json = serde_json::to_string(env).map_err(CoreError::from)?;
        #[cfg(windows)]
        let json = crate::secrets::protect(&json)?;
        Some(json)
    };
    let n = conn.execute(
        "UPDATE contexts SET env_json = ?1 WHERE id = ?2",
        params![json, id.to_string()],
    )?;
    if n == 0 {
        return Err(StorageError::NotFound(format!("no workspace with id {id}")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cf_core::CommandSpec;

    #[cfg(windows)]
    #[test]
    fn old_environments_are_protected_on_upgrade_and_survive_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("upgrade.db");
        let db = Database::open(&path).unwrap();
        let ctx = db.create_context("Upgrade", None).unwrap();
        let env = db
            .upsert_workspace_env_var(ctx.id, "TOKEN", "test-only-value".into())
            .unwrap();
        db.raw_connection()
            .execute(
                "UPDATE contexts SET env_json=?1",
                [serde_json::to_string(&env).unwrap()],
            )
            .unwrap();
        db.raw_connection()
            .execute_batch("ALTER TABLE contexts DROP COLUMN hotkey; PRAGMA user_version = 10;")
            .unwrap();
        drop(db);
        for _ in 0..2 {
            let db = Database::open(&path).unwrap();
            let stored: String = db
                .raw_connection()
                .query_row("SELECT env_json FROM contexts", [], |r| r.get(0))
                .unwrap();
            assert!(stored.starts_with("dpapi:v1:"));
            assert!(!stored.contains("test-only-value"));
            assert_eq!(db.workspace_env(ctx.id).unwrap(), env);
        }
    }

    #[test]
    fn timeline_records_and_lists_events_newest_first() {
        let db = Database::open_in_memory().unwrap();
        let a = db.create_context("Alpha", None).unwrap();
        let b = db.create_context("Beta", None).unwrap();

        db.record_event(EventKind::Restore, Some(a.id), None, Some(1), None)
            .unwrap();
        db.record_event(
            EventKind::Switch,
            Some(b.id),
            Some(a.id),
            Some(2),
            Some("picking up PR review"),
        )
        .unwrap();
        db.record_event(EventKind::Park, Some(b.id), None, None, Some("lunch"))
            .unwrap();

        let all = db.recent_events(10).unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].kind, EventKind::Park);
        assert_eq!(all[0].workspace.as_deref(), Some("Beta"));
        assert_eq!(all[0].note.as_deref(), Some("lunch"));

        assert_eq!(all[1].kind, EventKind::Switch);
        assert_eq!(all[1].workspace.as_deref(), Some("Beta"));
        assert_eq!(all[1].from.as_deref(), Some("Alpha"));
        assert_eq!(all[1].version, Some(2));
        assert_eq!(all[1].note.as_deref(), Some("picking up PR review"));

        assert_eq!(all[2].kind, EventKind::Restore);
        assert_eq!(all[2].workspace.as_deref(), Some("Alpha"));
        assert_eq!(all[2].from, None);

        let top_one = db.recent_events(1).unwrap();
        assert_eq!(top_one.len(), 1);
        assert_eq!(top_one[0].kind, EventKind::Park);
    }

    #[test]
    fn workspace_commands_round_trip_and_clear() {
        let db = Database::open_in_memory().unwrap();
        let ctx = db.create_context("Dev", None).unwrap();
        assert!(db.workspace_commands(ctx.id).unwrap().is_empty());

        let cmds = WorkspaceCommands {
            on_enter: vec![CommandSpec {
                program: " npm ".into(),
                args: vec!["run".into(), "dev".into()],
                folder: Some(r"C:\work\app".into()),
                wait: false,
            }],
            on_leave: vec![CommandSpec {
                program: "docker".into(),
                args: vec!["compose".into(), "stop".into()],
                folder: None,
                wait: true,
            }],
        };
        let saved = db.set_workspace_commands(ctx.id, cmds).unwrap();
        assert_eq!(saved.on_enter[0].program, "npm");
        assert_eq!(db.workspace_commands(ctx.id).unwrap(), saved);

        db.set_workspace_commands(ctx.id, WorkspaceCommands::default())
            .unwrap();
        assert!(db.workspace_commands(ctx.id).unwrap().is_empty());

        assert!(matches!(
            db.workspace_commands(ContextId::new()),
            Err(StorageError::NotFound(_))
        ));
    }

    #[test]
    fn workspace_env_round_trips_and_never_leaks_to_exports_backups_or_errors() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("live.db");
        let backup_path = dir.path().join("backup.db");
        let mut db = Database::open(&db_path).unwrap();
        let ctx = db.create_context("Secrets", None).unwrap();

        assert!(db.workspace_env(ctx.id).unwrap().is_empty());

        let secret = "sk-very-secret-token-987654321";
        let env = db
            .upsert_workspace_env_var(ctx.id, "API_KEY", secret.into())
            .unwrap();
        assert_eq!(env.vars.len(), 1);
        assert_eq!(
            db.workspace_env(ctx.id)
                .unwrap()
                .get("api_key")
                .unwrap()
                .value,
            secret
        );

        // Exports must never include environment variables.
        let exported = db.export_context(ctx.id).unwrap();
        let exported_json = serde_json::to_string(&exported).unwrap();
        assert!(!exported_json.contains("API_KEY"));
        assert!(!exported_json.contains(secret));

        // Importing produces a workspace with empty env.
        let imported = db.import_workspace(&exported, Some("Imported")).unwrap();
        assert!(db.workspace_env(imported.id).unwrap().is_empty());

        // User backups must scrub env_json (and leave no secret bytes in the file).
        db.backup_to(&backup_path).unwrap();
        let backup_db = Database::open(&backup_path).unwrap();
        assert!(backup_db.workspace_env(ctx.id).unwrap().is_empty());
        drop(backup_db);
        let raw_bytes = std::fs::read(&backup_path).unwrap();
        assert!(
            !raw_bytes
                .windows(secret.len())
                .any(|w| w == secret.as_bytes()),
            "backup file must not contain raw secret bytes"
        );

        // Pre-migration backups also scrub env_json and leave no WAL sidecar.
        let premig_path = dir.path().join("premig.bak");
        db.raw_connection()
            .execute("VACUUM INTO ?1", [premig_path.to_string_lossy().as_ref()])
            .unwrap();
        crate::repo::scrub_backup_secrets(&premig_path).unwrap();
        let premig_bytes = std::fs::read(&premig_path).unwrap();
        assert!(
            !premig_bytes
                .windows(secret.len())
                .any(|w| w == secret.as_bytes()),
            "pre-migration backup must not contain raw secret bytes"
        );
        assert!(!dir.path().join("premig.bak-wal").exists());

        // Remove clears back to empty.
        let after = db.remove_workspace_env_var(ctx.id, "api_key").unwrap();
        assert!(after.is_empty());

        // Corrupt env_json produces a generic error without echoing values.
        db.raw_connection()
            .execute(
                "UPDATE contexts SET env_json = ?1 WHERE id = ?2",
                params![format!("{{\"vars\":\"{secret}\"}}"), ctx.id.to_string()],
            )
            .unwrap();
        let err = db.workspace_env(ctx.id).unwrap_err().to_string();
        assert!(!err.contains(secret));
        assert!(err.contains("could not be read"));
    }
}
