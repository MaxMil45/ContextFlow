//! `snapshots`, `show` and `diff`: reading a workspace's history.

use anyhow::Result;

use cf_config::Config;
use cf_storage::Database;

use super::util::{latest, short_hash};

pub(crate) fn snapshots(db: &Database, workspace: &str) -> Result<()> {
    let ctx = db.find_context(workspace)?;
    let list = db.list_snapshots(ctx.id)?;
    if list.is_empty() {
        println!("'{}' has no snapshots yet.", ctx.name);
    }
    let pinned = db.pinned_version(ctx.id)?;
    let set_aside = db.set_aside_versions(ctx.id)?;
    for s in list {
        println!(
            "v{:<5} {}  {:<9} {}{}{}",
            s.version,
            s.created_at.format("%Y-%m-%d %H:%M:%S"),
            s.capture_status.as_str(),
            short_hash(&s.hash, 12),
            if pinned == Some(s.version) {
                "  (pinned)"
            } else {
                ""
            },
            if set_aside.contains(&s.version) {
                "  (set aside)"
            } else {
                ""
            }
        );
    }
    Ok(())
}

pub(crate) fn pin(db: &Database, workspace: &str, version: Option<u32>) -> Result<()> {
    let ctx = db.find_context(workspace)?;
    let version = match version {
        Some(v) => v,
        None => latest(db, &ctx)?
            .map(|s| s.version)
            .ok_or_else(|| anyhow::anyhow!("'{}' has no snapshots to pin yet", ctx.name))?,
    };
    db.set_pinned_version(ctx.id, Some(version))?;
    println!("'{}' is pinned to v{version}.", ctx.name);
    Ok(())
}

pub(crate) fn unpin(db: &Database, workspace: &str) -> Result<()> {
    let ctx = db.find_context(workspace)?;
    db.set_pinned_version(ctx.id, None)?;
    println!("'{}' restores the latest snapshot again.", ctx.name);
    Ok(())
}

pub(crate) fn show(db: &Database, workspace: &str, version: Option<u32>, json: bool) -> Result<()> {
    let ctx = db.find_context(workspace)?;
    let s = db.get_snapshot(ctx.id, version)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&s)?);
        return Ok(());
    }
    let p = &s.payload;
    println!(
        "{} v{}: {} ({})",
        ctx.name,
        s.version,
        s.created_at.format("%Y-%m-%d %H:%M:%S"),
        s.capture_status.as_str()
    );
    println!("hash {}", s.hash);
    if !p.notes.is_empty() {
        println!("\nNotes:");
        for n in &p.notes {
            println!("  {n}");
        }
    }
    println!("\nApplications:");
    for a in &p.applications {
        println!("  {:<24} {}", a.application_id, a.executable_path);
    }
    for a in &p.applications {
        if let Some((adapter, state)) = cf_detect::saved(a.adapter_id.as_deref(), &a.adapter_state)
        {
            let heading = if cf_detect::is_office(adapter.adapter_id) {
                "Documents"
            } else {
                "Folders"
            };
            println!("\n{heading} in {}:", a.application_id);
            // A terminal window has one for each tab.
            for path in (state.windows.iter()).flat_map(|w| w.path.iter().chain(&w.tabs)) {
                println!("  {path}");
            }
        }
        if let Some(state) = cf_browser::BrowserAppState::from_value(&a.adapter_state) {
            println!("\nTabs in {}:", a.application_id);
            for (n, w) in state.windows.iter().enumerate() {
                println!("  window {} ({} tab(s))", n + 1, w.tabs.len());
                for (i, t) in w.tabs.iter().enumerate() {
                    println!(
                        "    {}{} {}",
                        if w.active_tab == Some(i) { "*" } else { " " },
                        if t.pinned { "[pinned]" } else { "" },
                        t.url
                    );
                }
            }
        }
    }
    println!("\nWindows:");
    for w in &p.windows {
        println!(
            "  [{}] {} @ {},{} {}x{} {} {}",
            w.application_id,
            w.title,
            w.rect.x,
            w.rect.y,
            w.rect.width,
            w.rect.height,
            w.display_state.as_str(),
            w.monitor_id.as_deref().unwrap_or("")
        );
    }
    if !p.monitors.is_empty() {
        println!("\nMonitors:");
        for m in &p.monitors {
            println!(
                "  {} {}x{} at {},{}{}{}",
                m.id,
                m.rect.width,
                m.rect.height,
                m.rect.x,
                m.rect.y,
                m.dpi.map(|d| format!(", {d} dpi")).unwrap_or_default(),
                if m.primary { ", primary" } else { "" }
            );
        }
    }
    if !p.git.is_empty() {
        println!("\nRepositories:");
        for g in &p.git {
            println!(
                "  {} [{}] {}: {} staged, {} modified, {} untracked",
                g.repository_path,
                g.branch.as_deref().unwrap_or("detached"),
                g.head_commit
                    .as_deref()
                    .map(|h| short_hash(h, 10))
                    .unwrap_or("(no commits)"),
                g.staged,
                g.modified,
                g.untracked
            );
        }
    }
    Ok(())
}

pub(crate) fn diff(
    db: &Database,
    cfg: &Config,
    workspace: &str,
    from: u32,
    to: Option<u32>,
    live: bool,
    json: bool,
) -> Result<()> {
    let target = if live {
        cf_app::workspace::CompareTarget::Live
    } else {
        cf_app::workspace::CompareTarget::Snapshot(to)
    };
    let out = cf_app::workspace::compare_snapshots(db, cfg, workspace, from, target)?;
    let label = out
        .to_version
        .map_or_else(|| "live environment".to_string(), |v| format!("v{v}"));

    if json {
        println!("{}", serde_json::to_string_pretty(&out.report)?);
        return Ok(());
    }
    println!("{}: v{} -> {}", out.workspace.name, out.from_version, label);
    if out.report.is_empty() {
        println!("No differences.");
        return Ok(());
    }
    for line in out.report.summary_lines() {
        println!("  {line}");
    }
    if !out.report.notices.is_empty() {
        println!("\nBefore restoring:");
        for n in &out.report.notices {
            println!("  • {n}");
        }
    }
    Ok(())
}
