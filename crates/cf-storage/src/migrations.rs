use rusqlite::{Connection, TransactionBehavior};

use crate::{Result, StorageError};

/// Ordered list of migrations. Never edit a migration that has shipped;
/// append a new one instead.
const MIGRATIONS: &[&str] = &[
    include_str!("../migrations/0001_initial.sql"),
    include_str!("../migrations/0002_version_counter.sql"),
    include_str!("../migrations/0003_trust.sql"),
    include_str!("../migrations/0004_pinned_version.sql"),
    include_str!("../migrations/0005_cleanup.sql"),
    include_str!("../migrations/0006_drop_unused_projections.sql"),
    include_str!("../migrations/0007_snapshot_origin.sql"),
    include_str!("../migrations/0008_save_mode.sql"),
    include_str!("../migrations/0009_timeline_and_commands.sql"),
    include_str!("../migrations/0010_workspace_env.sql"),
    #[cfg(windows)]
    "-- 0011: protect workspace environments with Windows DPAPI in this transaction",
    #[cfg(not(windows))]
    "-- 0011: nothing to do here; it keeps the numbers of later migrations the same",
    include_str!("../migrations/0012_workspace_hotkey.sql"),
];

pub fn run(conn: &mut Connection, initial: i64) -> Result<()> {
    let supported = MIGRATIONS.len() as i64;
    // Fast read-only check when the schema is already current.
    if initial < 0 {
        return Err(StorageError::Integrity(format!(
            "negative database schema version: {initial}"
        )));
    }
    check_supported(initial)?;
    if initial == supported {
        return Ok(());
    }

    // Re-read user_version inside an IMMEDIATE transaction so concurrent
    // openers serialize and never apply the same migration twice.
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let current: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if current < 0 {
        return Err(StorageError::Integrity(format!(
            "negative database schema version: {current}"
        )));
    }
    check_supported(current)?;
    for (index, sql) in MIGRATIONS.iter().enumerate().skip(current as usize) {
        let target = index as i64 + 1;
        tracing::info!(target, "applying database migration");
        tx.execute_batch(sql)?;
        #[cfg(windows)]
        if target == 11 {
            crate::secrets::migrate(&tx)?;
        }
        tx.pragma_update(None, "user_version", target)?;
    }
    tx.commit()?;
    Ok(())
}

/// Refuse a database a newer ContextFlow has written.
pub fn check_supported(version: i64) -> Result<()> {
    let supported = latest_version();
    if version > supported {
        return Err(StorageError::UnsupportedSchema {
            found: version,
            supported,
        });
    }
    Ok(())
}

pub fn latest_version() -> i64 {
    MIGRATIONS.len() as i64
}
