//! `contextflow capture`

use std::path::PathBuf;

use anyhow::{bail, Result};

use cf_app::put_away::OtherWindows;
use cf_app::workspace::{capture_and_save, CaptureSaveRequest, EmptyCapture};
use cf_config::Config;
use cf_storage::Database;

use super::util::{fmt_versions, short_hash};

#[allow(clippy::too_many_arguments)]
pub(crate) fn capture_cmd(
    db: &mut Database,
    cfg: &Config,
    workspace: &str,
    only: Vec<String>,
    repos: Vec<PathBuf>,
    note: Option<String>,
    no_windows: bool,
    unminimize: bool,
    dry_run: bool,
    allow_empty: bool,
    include_other_workspaces: bool,
) -> Result<()> {
    let only = if no_windows {
        Some(Vec::new())
    } else if only.is_empty() {
        None
    } else {
        Some(only)
    };
    let repos = if repos.is_empty() { None } else { Some(repos) };

    let out = match capture_and_save(
        db,
        cfg,
        CaptureSaveRequest {
            workspace: workspace.to_string(),
            only,
            repos,
            note,
            unminimize,
            dry_run,
            allow_empty,
            other_windows: if include_other_workspaces {
                OtherWindows::IncludeAll
            } else {
                OtherWindows::LeaveOut
            },
        },
    ) {
        Ok(out) => out,
        Err(e) => {
            if let Some(empty) = e.downcast_ref::<EmptyCapture>() {
                if !empty.missing_only.is_empty() {
                    eprintln!(
                        "  warning: not open: {} (`contextflow windows` lists the names of what is open)",
                        empty.missing_only.join(", ")
                    );
                }
                bail!(
                    "nothing to save: {}. Nothing was saved. To save an empty workspace on purpose, add --allow-empty.",
                    empty.cli_reason
                );
            }
            return Err(e);
        }
    };

    let p = out.payload();
    println!(
        "Discovered {} application(s), {} window(s), {} monitor(s), {} repositor{}",
        p.applications.len(),
        p.windows.len(),
        p.monitors.len(),
        p.git.len(),
        if p.git.len() == 1 { "y" } else { "ies" }
    );
    for a in &p.applications {
        let n = p
            .windows
            .iter()
            .filter(|w| w.application_id == a.application_id)
            .count();
        let tabs = cf_browser::BrowserAppState::from_value(&a.adapter_state)
            .map(|s| format!(", {} tab(s) saved", s.tab_count()))
            .unwrap_or_default();
        let folders = cf_detect::saved(a.adapter_id.as_deref(), &a.adapter_state)
            .map(|(adapter, s)| {
                // Every tab's folder counts, not just each window's first one.
                let n: usize = s
                    .windows
                    .iter()
                    .filter(|w| w.path.is_some())
                    .map(|w| 1 + w.tabs.len())
                    .sum();
                let noun = if cf_detect::is_office(adapter.adapter_id) {
                    "document(s)"
                } else {
                    "folder(s)"
                };
                format!(", {n} {noun} saved")
            })
            .unwrap_or_default();
        println!("  {:<24} {} window(s){tabs}{folders}", a.application_id, n);
    }
    for g in &p.git {
        println!(
            "  git {} [{}] {} staged, {} modified, {} untracked",
            g.repository_path,
            g.branch.as_deref().unwrap_or("detached"),
            g.staged,
            g.modified,
            g.untracked
        );
    }
    if out.excluded_windows > 0 {
        println!(
            "  ({} window(s) skipped by your exclusion rules)",
            out.excluded_windows
        );
    }
    if out.left_out_windows > 0 {
        println!(
            "  ({} window(s) left out: they belong to other workspaces. Use --include-other-workspaces to save them too)",
            out.left_out_windows
        );
    }
    for w in &out.warnings {
        eprintln!("  warning: {w}");
    }
    if out.minimized_windows > 0 {
        eprintln!(
            "  warning: {} window(s) are minimized and will reopen minimized. Use --unminimize to save them as normal windows.",
            out.minimized_windows
        );
    }

    // A name in --only that matched nothing open is most likely a typo.
    let missing: Vec<&str> = out
        .normalized_only
        .iter()
        .filter(|o| !p.applications.iter().any(|a| &a.application_id == *o))
        .map(String::as_str)
        .collect();
    if !missing.is_empty() {
        eprintln!(
            "  warning: not open: {} (`contextflow windows` lists the names of what is open)",
            missing.join(", ")
        );
    }

    let Some(snap) = &out.snapshot else {
        println!("Dry run: nothing saved.");
        return Ok(());
    };

    tracing::info!(
        workspace = %out.context.name,
        version = snap.version,
        hash = %short_hash(&snap.hash, 12),
        status = snap.capture_status.as_str(),
        "snapshot saved"
    );
    println!(
        "Saved '{}' v{} ({}, {}){}",
        out.context.name,
        snap.version,
        snap.capture_status.as_str(),
        short_hash(&snap.hash, 12),
        if out.identical_to_previous {
            " (identical to the previous version)"
        } else {
            ""
        }
    );

    if let Some(entered) = &out.entered {
        println!("{entered}");
    }

    if let Some(pinned) = out.pinned_version {
        println!(
            "Note: restore and the desktop icon still use v{pinned} (pinned). To switch: contextflow pin \"{}\"",
            out.context.name
        );
    }

    if !out.auto_pruned.is_empty() {
        println!(
            "Auto-pruned {} old snapshot(s): {}",
            out.auto_pruned.len(),
            fmt_versions(&out.auto_pruned)
        );
    }
    Ok(())
}
