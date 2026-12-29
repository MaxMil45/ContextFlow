//! Capture review (what a capture would save, to choose from) and comparing
//! two snapshots, or a snapshot with the screen right now.

use std::path::PathBuf;

use tauri::State;

use cf_app::{capture, put_away};
use cf_core::Rect;
#[cfg(test)]
use cf_core::SnapshotPayload;
use cf_diff::{FieldChange, ItemStatus};

use crate::commands::{blocking, latest, open};
use crate::dto::*;
use crate::error::{CmdResult, CommandError, ErrorCode};
use crate::state::AppState;

/// Run a capture without saving anything.
pub(crate) fn capture_now(
    cfg: &cf_config::Config,
    repos: &[PathBuf],
    notes: Vec<String>,
) -> capture::CaptureResult {
    capture::capture(capture::CaptureOptions::from_config(cfg, repos, notes))
}

/// What a capture would save right now: the programs, their windows, tabs and
/// folders, and the Git repositories from the last snapshot. Nothing is saved.
#[tauri::command]
pub async fn discover_capture(
    state: State<'_, AppState>,
    workspace: String,
) -> CmdResult<CaptureDiscovery> {
    let path = state.paths.db.clone();
    let cfg = state.config();
    blocking(move || {
        let db = open(&path)?;
        let ctx = db.find_context(&workspace)?;
        let previous = if db.is_trusted(ctx.id)? {
            latest(&db, &ctx)?
        } else {
            None
        };
        let repos: Vec<PathBuf> = previous
            .iter()
            .flat_map(|s| s.payload.git.iter())
            .map(|g| PathBuf::from(&g.repository_path))
            .collect();
        let mut r = capture_now(&cfg, &repos, Vec::new());
        // Nothing to review: with no programs found, saving from the review
        // would skip the windows and keep only repositories.
        if r.windows_failed {
            return Err(CommandError::new(
                ErrorCode::Conflict,
                "The open windows could not be listed. Try again in a moment.",
            ));
        }
        let others = put_away::leave_out_others(
            &db,
            ctx.id,
            &mut r,
            &put_away::open_now(),
            &put_away::OtherWindows::LeaveOut,
            None,
            &[],
        )
        .others;
        // A repository that can't be inspected now (its warning says why) is
        // still listed, ticked, with its last known state, so saving from the
        // review doesn't stop tracking it.
        capture::keep_uninspected_repos(&mut r, previous.as_ref().map(|s| &s.payload));
        let p = &r.payload;
        let apps = p
            .applications
            .iter()
            .map(|a| {
                let windows: Vec<DiscoveredWindow> = (p.windows.iter())
                    .zip(&r.window_ids)
                    .filter(|(w, _)| w.application_id == a.application_id)
                    .map(|(w, &(hwnd, pid))| DiscoveredWindow {
                        key: put_away::key(&(hwnd, pid, w.application_id.clone())),
                        title: w.title.clone(),
                    })
                    .collect();
                DiscoveredApp {
                    application_id: a.application_id.clone(),
                    window_count: windows.len() as u32,
                    windows,
                    tab_count: cf_browser::BrowserAppState::from_value(&a.adapter_state)
                        .map_or(0, |b| b.tab_count() as u32),
                    folder_count: cf_detect::saved(a.adapter_id.as_deref(), &a.adapter_state)
                        .map_or(0, |(_, s)| s.path_count() as u32),
                }
            })
            .collect();
        Ok(CaptureDiscovery {
            apps,
            other_windows: others
                .into_iter()
                .map(|o| OtherWindow {
                    key: put_away::key(&o.window),
                    application_id: o.window.2,
                    title: o.title,
                    workspace: o.workspace,
                })
                .collect(),
            repositories: p.git.iter().map(RepositoryEntry::from).collect(),
            monitor_count: p.monitors.len() as u32,
            warnings: r.warnings,
            excluded_windows: r.excluded_windows as u32,
            minimized_windows: r.minimized_windows as u32,
        })
    })
    .await
}

// ------------------------------------------------------------------ compare

fn status(s: ItemStatus) -> DiffStatus {
    match s {
        ItemStatus::Added => DiffStatus::Added,
        ItemStatus::Removed => DiffStatus::Removed,
        ItemStatus::Changed => DiffStatus::Changed,
    }
}

fn arrow<T: std::fmt::Display>(label: &str, c: &FieldChange<T>) -> String {
    format!("{label}: {} → {}", c.before, c.after)
}

fn opt(v: &Option<String>) -> String {
    v.clone().unwrap_or_else(|| "none".into())
}

fn rect(r: &Rect) -> String {
    format!("{}×{} at {}, {}", r.width, r.height, r.x, r.y)
}

fn group(category: DiffCategory, label: &str, entries: Vec<DiffEntry>) -> Option<DiffGroup> {
    (!entries.is_empty()).then(|| DiffGroup {
        category,
        label: label.into(),
        entries,
    })
}

/// Turn `cf-diff`'s report into groups the UI can show: by category, in a fixed order.
pub(crate) fn to_groups(report: &cf_diff::DiffReport) -> Vec<DiffGroup> {
    let mut groups = Vec::new();

    let mut apps = Vec::new();
    for a in &report.applications.added {
        apps.push(DiffEntry {
            status: DiffStatus::Added,
            title: a.clone(),
            details: vec![],
        });
    }
    for a in &report.applications.removed {
        apps.push(DiffEntry {
            status: DiffStatus::Removed,
            title: a.clone(),
            details: vec![],
        });
    }
    for c in &report.applications.executable_changed {
        apps.push(DiffEntry {
            status: DiffStatus::Changed,
            title: c.application_id.clone(),
            details: vec![arrow("program", &c.change)],
        });
    }
    for c in &report.applications.settings_changed {
        apps.push(DiffEntry {
            status: DiffStatus::Changed,
            title: c.application_id.clone(),
            details: c.what.iter().map(|w| format!("{w} changed")).collect(),
        });
    }
    groups.extend(group(DiffCategory::Applications, "Applications", apps));

    let windows = report
        .windows
        .iter()
        .map(|w| {
            let mut details = Vec::new();
            if let Some(c) = &w.title_change {
                details.push(arrow("title", c));
            }
            if let Some(c) = &w.rect {
                details.push(format!(
                    "size and position: {} → {}",
                    rect(&c.before),
                    rect(&c.after)
                ));
            }
            if let Some(c) = &w.display_state {
                details.push(format!("state: {:?} → {:?}", c.before, c.after).to_lowercase());
            }
            if let Some(c) = &w.monitor {
                details.push(format!("monitor: {} → {}", opt(&c.before), opt(&c.after)));
            }
            DiffEntry {
                status: status(w.status),
                title: format!("{} · {}", w.application_id, w.title),
                details,
            }
        })
        .collect();
    groups.extend(group(DiffCategory::Windows, "Windows", windows));

    let mut monitors = Vec::new();
    for m in &report.monitors.added {
        monitors.push(DiffEntry {
            status: DiffStatus::Added,
            title: m.clone(),
            details: vec![],
        });
    }
    for m in &report.monitors.removed {
        monitors.push(DiffEntry {
            status: DiffStatus::Removed,
            title: m.clone(),
            details: vec![],
        });
    }
    groups.extend(group(DiffCategory::Monitors, "Monitors", monitors));

    let repos = report
        .git
        .iter()
        .map(|g| {
            let mut details = Vec::new();
            if let Some(c) = &g.branch {
                details.push(format!("branch: {} → {}", opt(&c.before), opt(&c.after)));
            }
            if let Some(c) = &g.head_commit {
                let short = |s: &Option<String>| {
                    s.as_deref()
                        .map_or_else(|| "none".into(), |s| s.chars().take(8).collect::<String>())
                };
                details.push(format!(
                    "commit: {} → {}",
                    short(&c.before),
                    short(&c.after)
                ));
            }
            for (label, c) in [
                ("staged", &g.staged),
                ("modified", &g.modified),
                ("untracked", &g.untracked),
                ("conflicted", &g.conflicted),
            ] {
                if let Some(c) = c {
                    details.push(arrow(label, c));
                }
            }
            for (label, c) in [("ahead", &g.ahead), ("behind", &g.behind)] {
                if let Some(c) = c {
                    // Unknown without a remote branch to compare with.
                    let n = |v: Option<u32>| v.map_or("unknown".into(), |n| n.to_string());
                    details.push(format!("{label}: {} → {}", n(c.before), n(c.after)));
                }
            }
            DiffEntry {
                status: status(g.status),
                title: g.repository_path.clone(),
                details,
            }
        })
        .collect();
    groups.extend(group(DiffCategory::Repositories, "Git repositories", repos));

    if let Some(n) = &report.notes {
        let last = |v: &Vec<String>| v.last().cloned().unwrap_or_else(|| "(none)".into());
        groups.extend(group(
            DiffCategory::Notes,
            "Progress note",
            vec![DiffEntry {
                status: DiffStatus::Changed,
                title: "Note".into(),
                details: vec![format!("“{}” → “{}”", last(&n.before), last(&n.after))],
            }],
        ));
    }
    groups
}

#[cfg(test)]
fn compare_payloads(
    workspace: &str,
    from_label: String,
    to_label: String,
    before: &SnapshotPayload,
    after: &SnapshotPayload,
) -> CompareResult {
    let report = cf_diff::diff(before, after);
    CompareResult {
        workspace: workspace.to_string(),
        from: from_label,
        to: to_label,
        is_empty: report.is_empty(),
        recommendations: report.notices.clone(),
        groups: to_groups(&report),
    }
}

/// Compare snapshot `from` with `to`, or with the screen right now when `to`
/// is `None` ("what has changed since I saved this?").
#[tauri::command]
pub async fn compare_snapshots(
    state: State<'_, AppState>,
    workspace: String,
    from: u32,
    to: Option<u32>,
) -> CmdResult<CompareResult> {
    let path = state.paths.db.clone();
    let cfg = state.config();
    blocking(move || {
        let db = open(&path)?;
        let target = match to {
            Some(v) => cf_app::workspace::CompareTarget::Snapshot(Some(v)),
            None => cf_app::workspace::CompareTarget::Live,
        };
        let out = cf_app::workspace::compare_snapshots(&db, &cfg, &workspace, from, target)?;
        Ok(CompareResult {
            workspace: out.workspace.name,
            from: format!("v{}", out.from_version),
            to: out
                .to_version
                .map_or_else(|| "your screen right now".into(), |v| format!("v{v}")),
            is_empty: out.report.is_empty(),
            recommendations: out.report.notices.clone(),
            groups: to_groups(&out.report),
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use cf_core::{DisplayState, WindowState};

    fn window(app: &str, title: &str, x: i32) -> WindowState {
        WindowState {
            application_id: app.into(),
            title: title.into(),
            window_class: None,
            monitor_id: Some("M1".into()),
            rect: Rect {
                x,
                y: 0,
                width: 800,
                height: 600,
            },
            display_state: DisplayState::Normal,
            process_group: None,
        }
    }

    #[test]
    fn a_comparison_is_grouped_by_category_with_readable_details() {
        let mut a = SnapshotPayload::default();
        a.windows.push(window("code", "main.rs", 0));
        a.notes.push("before".into());
        let mut b = SnapshotPayload::default();
        b.windows.push(window("code", "main.rs", 100));
        b.windows.push(window("chrome", "Docs", 0));
        b.notes.push("after".into());

        let r = compare_payloads("W", "v1".into(), "v2".into(), &a, &b);
        assert!(!r.is_empty);
        let cats: Vec<_> = r.groups.iter().map(|g| g.category).collect();
        assert_eq!(
            cats,
            vec![DiffCategory::Windows, DiffCategory::Notes],
            "fixed order, empty groups left out"
        );
        let windows = &r.groups[0].entries;
        assert!(windows
            .iter()
            .any(|e| e.status == DiffStatus::Added && e.title.contains("chrome")));
        let moved = windows
            .iter()
            .find(|e| e.status == DiffStatus::Changed)
            .unwrap();
        assert!(
            moved.details[0].contains("800×600 at 0, 0 → 800×600 at 100, 0"),
            "{:?}",
            moved.details
        );
        assert!(r.groups[1].entries[0].details[0].contains("“before” → “after”"));
    }

    /// These changes counted as a difference but were shown without details.
    #[test]
    fn every_kind_of_repository_change_is_spelled_out() {
        let repo = |conflicted, ahead, behind| SnapshotPayload {
            git: vec![cf_core::GitState {
                repository_path: r"C:\work\app".into(),
                conflicted,
                ahead,
                behind,
                ..Default::default()
            }],
            ..Default::default()
        };
        let r = compare_payloads(
            "W",
            "v1".into(),
            "v2".into(),
            &repo(0, None, Some(1)),
            &repo(2, Some(3), Some(0)),
        );
        assert_eq!(
            r.groups[0].entries[0].details,
            ["conflicted: 0 → 2", "ahead: unknown → 3", "behind: 1 → 0"]
        );
    }

    #[test]
    fn identical_snapshots_compare_as_empty() {
        let a = SnapshotPayload::default();
        let r = compare_payloads("W", "v1".into(), "v2".into(), &a, &a);
        assert!(r.is_empty && r.groups.is_empty() && r.recommendations.is_empty());
    }
}
