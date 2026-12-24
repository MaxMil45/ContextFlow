//! `contextflow workspace ...`

use anyhow::{bail, Result};
use cf_app::session::Paths;
use cf_storage::Database;

use super::util::{fmt_versions, require_yes};
use crate::WorkspaceCmd;

pub(crate) fn workspace(db: &mut Database, paths: &Paths, cmd: WorkspaceCmd) -> Result<()> {
    match cmd {
        WorkspaceCmd::Create { name, description } => {
            let ctx = db.create_context(&name, description.as_deref())?;
            tracing::info!(workspace = %ctx.name, "workspace created");
            println!("Created workspace '{}' ({})", ctx.name, ctx.id);
        }
        WorkspaceCmd::List { all } => {
            let overview = db.list_overview(all)?;
            if overview.is_empty() {
                println!("No workspaces yet. Create one with: contextflow workspace create <name>");
            }
            for o in overview {
                let c = &o.context;
                let snaps = db.list_snapshots(c.id)?;
                println!(
                    "{:<32} {:<6} {:>3} snapshot(s)  {}{}{}",
                    c.name,
                    o.latest
                        .as_ref()
                        .map(|s| format!("v{}", s.version))
                        .unwrap_or_else(|| "-".into()),
                    snaps.len(),
                    c.updated_at.format("%Y-%m-%d %H:%M"),
                    if c.is_archived { "  [archived]" } else { "" },
                    if o.is_trusted {
                        ""
                    } else {
                        "  [needs approval]"
                    }
                );
            }
        }
        WorkspaceCmd::Remove {
            name,
            apps,
            tabs,
            folders,
            repos,
            version,
            dry_run,
        } => remove(db, &name, apps, &tabs, &folders, repos, version, dry_run)?,
        WorkspaceCmd::Rename { name, new_name } => {
            let out = cf_app::workspace::rename_workspace(db, &name, &new_name, None)?;
            println!(
                "Renamed '{}' to '{}'",
                out.previous_name, out.workspace.name
            );
            if let Some(err) = out.icon_error {
                eprintln!("warning: renamed, but its desktop icon kept its old name: {err}");
            }
        }
        WorkspaceCmd::Archive { name } => {
            let ctx = db.find_context(&name)?;
            db.set_archived(ctx.id, true)?;
            println!("Archived '{}'", ctx.name);
        }
        WorkspaceCmd::Unarchive { name } => {
            let ctx = db.find_context(&name)?;
            db.set_archived(ctx.id, false)?;
            println!("Unarchived '{}'", ctx.name);
        }
        WorkspaceCmd::Delete {
            name,
            yes,
            keep_shortcuts,
        } => {
            let ctx = db.find_context(&name)?;
            let n = db.list_snapshots(ctx.id)?.len();
            require_yes(
                yes,
                &format!("workspace '{}' and its {n} snapshot(s)", ctx.name),
            )?;
            let out = cf_app::workspace::delete_workspace(db, &paths.db, &name, !keep_shortcuts)?;
            println!(
                "Deleted workspace '{}' and {} snapshot(s)",
                out.workspace_name, out.snapshot_count
            );
            if let Some(err) = out.shortcut_error {
                eprintln!("warning: the workspace is deleted, but its icon was not removed: {err}");
            } else {
                for s in &out.shortcuts_removed {
                    println!("Moved the desktop icon to the Recycle Bin: {}", s.display());
                }
            }
        }
        WorkspaceCmd::Trust {
            name,
            yes,
            allow_network,
        } => trust(db, &name, yes, allow_network)?,
        WorkspaceCmd::SaveMode { name, mode } => {
            let ctx = db.find_context(&name)?;
            if let Some(mode) = mode {
                db.set_save_mode(ctx.id, cf_storage::SaveMode::parse(&mode))?;
            }
            let explain = match db.save_mode(ctx.id)? {
                cf_storage::SaveMode::Auto => "saves its changes when you switch away",
                cf_storage::SaveMode::Notify => {
                    "saves its changes when you switch away, and says so"
                }
                cf_storage::SaveMode::Fixed => {
                    "is never saved automatically: it always restores as captured"
                }
            };
            println!("'{}' {explain}.", ctx.name);
        }
    }
    Ok(())
}

/// Show every program, working directory, package id, folder, web address and
/// repository a workspace could start or open, then (with `--yes`) approve it.
///
/// Approval covers the whole workspace, and `restore --version N` can pick any
/// snapshot, so the review lists the items of **all** versions, not just
/// the latest. The desktop app's approval dialog shows the same review.
fn trust(db: &Database, name: &str, yes: bool, allow_network: bool) -> Result<()> {
    let ctx = db.find_context(name)?;
    if db.is_trusted(ctx.id)? {
        println!("'{}' is already approved.", ctx.name);
        return Ok(());
    }
    use cf_app::trust::shown;
    let review = cf_app::trust::review(db, name)?;

    println!(
        "'{}' would be allowed to start these programs:",
        review.workspace
    );
    if review.programs.is_empty() {
        println!("  (none)");
    }
    for p in &review.programs {
        println!(
            "  {:<20} {}",
            shown(&p.application_id),
            shown(&p.executable_path)
        );
        if let Some(aumid) = &p.aumid {
            println!("  {:<20} store package (AUMID): {}", "", shown(aumid));
        }
        if let Some(instead) = &p.starts_instead {
            println!("  {:<20} started through: {}", "", shown(instead));
        }
        if !p.arguments.is_empty() {
            println!("  {:<20} arguments: {}", "", shown(&p.arguments));
        }
        if let Some(wd) = &p.working_directory {
            println!("  {:<20} working directory: {}", "", shown(wd));
        }
        println!("  {:<20} in {}", "", fmt_versions(&p.versions));
    }
    for (on_leave, title) in [
        (false, "Commands it would run when you enter it:"),
        (true, "Commands it would run when you leave it:"),
    ] {
        let mut commands = review
            .commands
            .iter()
            .filter(|c| c.on_leave == on_leave)
            .peekable();
        if commands.peek().is_some() {
            println!("\n{title}");
        }
        for c in commands {
            println!("  {} {}", shown(&c.program), shown(&c.arguments));
            if let Some(folder) = &c.folder {
                println!("    in folder: {}", shown(folder));
            }
        }
    }
    for (on_leave, title) in [
        (
            false,
            "Focus rules when you enter it (programs it would close):",
        ),
        (
            true,
            "Focus rules when you leave it (programs it would close):",
        ),
    ] {
        let mut rules = review
            .cleanup
            .iter()
            .filter(|r| r.on_leave == on_leave)
            .peekable();
        if rules.peek().is_some() {
            println!("\n{title}");
        }
        for r in rules {
            let mode = if r.force {
                "force close [unsaved work can be lost]"
            } else {
                "close nicely"
            };
            println!("  {:<20} {mode}", shown(&r.process));
        }
    }
    if !review.opened.is_empty() {
        println!("\nFolders / projects / files it would open:");
        for o in &review.opened {
            let tag = if o.network { " [NETWORK UNC]" } else { "" };
            println!(
                "  {:<20} {}{tag} ({})",
                shown(&o.application_id),
                shown(&o.path),
                fmt_versions(&o.versions)
            );
        }
    }
    if !review.addresses.is_empty() {
        println!("\nBrowser URLs it would open:");
        for a in &review.addresses {
            println!(
                "  {:<20} {} ({})",
                shown(&a.application_id),
                shown(&a.url),
                fmt_versions(&a.versions)
            );
        }
    }
    if !review.repos.is_empty() {
        println!("\nGit repositories it would inspect:");
        for r in &review.repos {
            let tag = if r.network { " [NETWORK UNC]" } else { "" };
            println!("  {}{tag} ({})", shown(&r.path), fmt_versions(&r.versions));
        }
    }
    if review.cleanup.iter().any(|r| r.force) {
        println!(
            "\nWARNING: this workspace has Focus rules that force-close programs.\n  \
             Force close ends a program if it doesn't close when asked, and unsaved\n  \
             work in it can be lost."
        );
    }
    if !review.network_paths.is_empty() {
        println!("\nWARNING: this workspace references network (UNC) paths:");
        for w in &review.network_paths {
            println!("  ! {}", shown(w));
        }
        println!(
            "  A network path can run a program that lives on another computer, and opening\n  \
             one can send this computer's sign-in details to it. Approve only if you trust\n  \
             where this workspace came from. Approving it needs --allow-network as well."
        );
    }

    if !yes {
        println!("Nothing approved. Re-run with --yes if you trust every item listed.");
        bail!("nothing approved");
    }
    cf_app::trust::approve(db, name, allow_network)?;
    println!("Approved '{}'.", ctx.name);
    Ok(())
}

/// Parse `APP:WINDOW[:TAB]` (the app id may itself not contain a colon).
fn parse_place(text: &str, parts: usize) -> Result<(String, Vec<usize>)> {
    let pieces: Vec<&str> = text.split(':').collect();
    if pieces.len() != parts + 1 {
        bail!(
            "'{text}' should look like APP:WINDOW{}",
            if parts == 2 { ":TAB" } else { "" }
        );
    }
    let numbers = pieces[1..]
        .iter()
        .map(|n| {
            n.parse::<usize>()
                .map_err(|_| anyhow::anyhow!("'{n}' in '{text}' is not a number"))
        })
        .collect::<Result<_>>()?;
    Ok((pieces[0].to_string(), numbers))
}

#[allow(clippy::too_many_arguments)]
fn remove(
    db: &mut Database,
    name: &str,
    apps: Vec<String>,
    tabs: &[String],
    folders: &[String],
    repos: Vec<String>,
    version: Option<u32>,
    dry_run: bool,
) -> Result<()> {
    use cf_app::edit::{self, Removal};
    let mut what: Vec<Removal> = apps.into_iter().map(Removal::App).collect();
    for t in tabs {
        let (app, n) = parse_place(t, 2)?;
        what.push(Removal::Tab {
            app,
            window: n[0],
            tab: n[1],
        });
    }
    for f in folders {
        let (app, n) = parse_place(f, 1)?;
        what.push(Removal::Folder { app, window: n[0] });
    }
    what.extend(repos.into_iter().map(Removal::Repo));

    let ctx = db.find_context(name)?;
    if dry_run {
        let base = db.get_snapshot(ctx.id, version)?;
        let after = edit::remove(&base.payload, &what)?;
        println!(
            "Would save a new version of '{}' from version {}:",
            ctx.name, base.version
        );
        for note in &after.notes[base.payload.notes.len()..] {
            println!("  {note}");
        }
        return Ok(());
    }
    let done = edit::remove_from_workspace(db, ctx.id, version, &what)?;
    println!(
        "Saved version {} of '{}' from version {} ({}). Version {} is kept.",
        done.version, ctx.name, done.from_version, done.note, done.from_version
    );
    if let Some(p) = done.pinned {
        println!("Version {p} is still the pinned one; the new version is not.");
    }
    Ok(())
}
