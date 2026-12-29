//! Deleting, pruning, exporting, importing, backing up and verifying.

use std::path::{Path, PathBuf};

use anyhow::{bail, Result};
use chrono::Utc;

use cf_app::maintenance;
use cf_app::session::Paths;
use cf_config::Config;
use cf_core::Context;
use cf_storage::Database;

use super::util::{fmt_versions, policy_from, require_yes, short_hash};

pub(crate) fn delete_snapshot(
    db: &Database,
    workspace: &str,
    version: u32,
    yes: bool,
) -> Result<()> {
    let ctx = db.find_context(workspace)?;
    db.get_snapshot(ctx.id, Some(version))?; // fail early if it does not exist
    require_yes(yes, &format!("snapshot v{version} of '{}'", ctx.name))?;
    db.delete_snapshot(ctx.id, version)?;
    cf_app::pictures::tidy(db);
    println!("Deleted '{}' v{version}", ctx.name);
    Ok(())
}

pub(crate) fn prune(
    db: &mut Database,
    cfg: &Config,
    workspace: Option<String>,
    all: bool,
    keep_last: Option<u32>,
    max_age_days: Option<u32>,
    yes: bool,
) -> Result<()> {
    if keep_last == Some(0) || max_age_days == Some(0) {
        bail!("--keep-last and --max-age-days must be at least 1");
    }
    let policy = policy_from(cfg, keep_last, max_age_days);
    if policy.keep_last.is_none() && policy.max_age.is_none() {
        bail!(
            "no retention rules: set retention.keep_last / retention.max_age_days in the config, or pass --keep-last / --max-age-days"
        );
    }
    let targets: Vec<Context> = match (workspace, all) {
        (Some(w), _) => vec![db.find_context(&w)?],
        (None, true) => db.list_contexts(true)?,
        (None, false) => bail!("name a workspace, or use --all"),
    };

    let now = Utc::now();
    let mut total = 0;
    for ctx in &targets {
        let candidates = db.retention_candidates(ctx.id, &policy, now)?;
        if candidates.is_empty() {
            continue;
        }
        let versions: Vec<u32> = candidates.iter().map(|s| s.version).collect();
        total += versions.len();
        if yes {
            let deleted = db.prune(ctx.id, &policy, now)?;
            println!("{}: deleted {}", ctx.name, fmt_versions(&deleted));
        } else {
            println!("{}: would delete {}", ctx.name, fmt_versions(&versions));
        }
    }
    if yes {
        cf_app::pictures::tidy(db);
    }
    if total == 0 {
        println!("Nothing to prune.");
    } else if !yes {
        println!("\n{total} snapshot(s) would be deleted. Re-run with --yes to delete them.");
    }
    Ok(())
}

pub(crate) fn export(
    db: &Database,
    names: Vec<String>,
    all: bool,
    out: &Path,
    force: bool,
    encrypt: bool,
) -> Result<()> {
    let contexts: Vec<Context> = if all {
        db.list_contexts(true)?
    } else if names.is_empty() {
        bail!("name one or more workspaces to export, or use --all");
    } else {
        names
            .iter()
            .map(|n| db.find_context(n))
            .collect::<Result<_, _>>()?
    };
    let passphrase = passphrase_from_env(encrypt)?;
    let summary = maintenance::export_workspaces(db, &contexts, out, force, passphrase.as_deref())?;
    println!(
        "Exported {} workspace(s), {} snapshot(s) to {}",
        summary.workspaces,
        summary.snapshots,
        out.display()
    );
    println!("Note: the file contains window titles and repository paths. Store it accordingly.");
    Ok(())
}

pub(crate) fn import(db: &mut Database, file: &Path, rename: Option<&str>) -> Result<()> {
    let passphrase = std::env::var("CONTEXTFLOW_PASSPHRASE").ok();
    let imported =
        maintenance::import_file(db, file, rename, passphrase.as_deref()).map_err(|e| {
            if e.is::<cf_app::seal::PassphraseRequired>() {
                anyhow::anyhow!("{e}: set CONTEXTFLOW_PASSPHRASE and run the import again")
            } else if format!("{e:#}").contains("already exists") {
                anyhow::anyhow!("{e:#}. A file with one workspace can also be imported under another name with --as")
            } else {
                e
            }
        })?;
    for ws in imported {
        println!(
            "Imported '{}' with {} snapshot(s), all hashes verified",
            ws.name, ws.snapshots
        );
    }
    Ok(())
}

pub(crate) fn backup(db: &Database, paths: &Paths, out: Option<PathBuf>) -> Result<()> {
    let dest = out.unwrap_or_else(|| {
        paths.backups.join(format!(
            "contextflow-{}.db",
            chrono::Local::now().format("%Y%m%d-%H%M%S")
        ))
    });
    maintenance::backup_verified(db, &dest)?;
    println!("Backup written and verified: {}", dest.display());
    println!(
        "To go back to it: contextflow restore-backup \"{}\" --yes",
        dest.display()
    );
    Ok(())
}

pub(crate) fn restore_backup(paths: &Paths, file: &Path, yes: bool) -> Result<()> {
    if !yes {
        println!(
            "This would replace everything in {}\nwith {}. A copy of what is there now is kept.",
            paths.db.display(),
            file.display()
        );
        bail!("nothing changed; re-run with --yes to go ahead");
    }
    let done =
        maintenance::restore_backup(file, &paths.db, &paths.backups, &mut |m| println!("{m}"))?;
    println!("Restored {} workspace(s).", done.workspaces);
    if let Some(previous) = done.previous {
        println!("Your data from before is in {}", previous.display());
    }
    if done.needs_approval {
        println!(
            "The backup is not from ContextFlow's own backups folder, so each workspace must be\n\
             approved before it can be restored: contextflow workspace trust \"<name>\""
        );
    }
    Ok(())
}

pub(crate) fn verify(db: &Database, workspace: Option<&str>, version: Option<u32>) -> Result<()> {
    let problems = db.integrity_check()?;
    if !problems.is_empty() {
        bail!("database integrity check failed:\n{}", problems.join("\n"));
    }
    println!("database: ok");
    let contexts = match workspace {
        Some(w) => vec![db.find_context(w)?],
        None => db.list_contexts(true)?,
    };
    let mut failures = 0;
    let mut checked = 0;
    for ctx in contexts {
        let versions: Vec<u32> = match version {
            Some(v) => vec![v],
            None => db
                .list_snapshots(ctx.id)?
                .into_iter()
                .map(|s| s.version)
                .collect(),
        };
        for v in versions {
            checked += 1;
            let r = db.verify_snapshot(ctx.id, Some(v))?;
            if !r.ok() {
                failures += 1;
                println!(
                    "{} v{v}: CORRUPT (stored {}, computed {}, payload readable: {})",
                    ctx.name,
                    short_hash(&r.stored_hash, 12),
                    short_hash(&r.computed_hash, 12),
                    r.payload_parses
                );
            }
        }
    }
    if failures > 0 {
        tracing::error!(failures, "snapshot verification failed");
        bail!("{failures} of {checked} snapshot(s) failed verification");
    }
    println!("{checked} snapshot(s): ok");
    Ok(())
}

pub(crate) fn info(db: &Database, paths: &Paths) -> Result<()> {
    let contexts = db.list_contexts(true)?;
    let snapshots: usize = contexts
        .iter()
        .map(|c| db.list_snapshots(c.id).map(|s| s.len()))
        .sum::<Result<usize, _>>()?;
    let size = std::fs::metadata(&paths.db).map(|m| m.len()).unwrap_or(0);
    println!("ContextFlow {}", env!("CARGO_PKG_VERSION"));
    println!(
        "database  {} ({} KB, schema v{})",
        paths.db.display(),
        size / 1024,
        db.schema_version()?
    );
    println!(
        "config    {}{}",
        paths.config.display(),
        if paths.config.exists() {
            ""
        } else {
            " (not created; using defaults)"
        }
    );
    println!("logs      {}", paths.logs.display());
    println!("backups   {}", paths.backups.display());
    println!(
        "contents  {} workspace(s), {snapshots} snapshot(s)",
        contexts.len()
    );
    Ok(())
}

/// With `--encrypt`, the passphrase comes from `CONTEXTFLOW_PASSPHRASE` (never a
/// command-line argument, which other programs and the shell history can see).
fn passphrase_from_env(encrypt: bool) -> anyhow::Result<Option<String>> {
    if !encrypt {
        return Ok(None);
    }
    match std::env::var("CONTEXTFLOW_PASSPHRASE") {
        Ok(p) if !p.is_empty() => Ok(Some(p)),
        _ => anyhow::bail!(
            "--encrypt needs the passphrase in the CONTEXTFLOW_PASSPHRASE environment variable"
        ),
    }
}
