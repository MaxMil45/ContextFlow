//! Mapping domain models (`cf-core` / `cf-storage`) to Tauri DTOs.

use cf_core::{Context, Snapshot, SnapshotSummary};
use cf_storage::Database;

use crate::dto::*;
use crate::error::CmdResult;

pub(crate) fn short_hash(hash: &str) -> String {
    hash.chars().take(12).collect()
}

pub(crate) fn entry_from_summary(s: &SnapshotSummary) -> SnapshotEntry {
    SnapshotEntry {
        auto: false,
        set_aside: false,
        version: s.version,
        created_at: s.created_at.to_rfc3339(),
        short_hash: short_hash(&s.hash),
        capture_status: s.capture_status.into(),
    }
}

pub(crate) fn detail(s: &Snapshot) -> SnapshotDetail {
    let p = &s.payload;
    let applications = p
        .applications
        .iter()
        .map(|a| {
            let browser = cf_browser::BrowserAppState::from_value(&a.adapter_state);
            let tab_count = browser.as_ref().map_or(0, |b| b.tab_count() as u32);
            let tabs = browser
                .iter()
                .flat_map(|b| b.windows.iter().enumerate())
                .flat_map(|(w, win)| {
                    win.tabs.iter().enumerate().map(move |(t, tab)| TabEntry {
                        window: w as u32,
                        tab: t as u32,
                        title: tab.title.clone(),
                        url: tab.url.clone(),
                    })
                })
                .collect();
            let detected = cf_detect::saved(a.adapter_id.as_deref(), &a.adapter_state);
            let folder_count = detected.as_ref().map_or(0, |(_, s)| s.path_count() as u32);
            let folders = detected
                .into_iter()
                .flat_map(|(_, s)| s.windows.into_iter().enumerate())
                .filter(|(_, w)| w.path.is_some() || !w.tabs.is_empty())
                .map(|(i, w)| FolderEntry {
                    window: i as u32,
                    name: (w.name.filter(|n| !n.trim().is_empty()))
                        .or_else(|| w.path.clone())
                        .or_else(|| w.tabs.first().cloned())
                        .unwrap_or_else(|| format!("window {}", i + 1)),
                    path: w.path,
                    more: w.tabs,
                })
                .collect();
            ApplicationEntry {
                application_id: a.application_id.clone(),
                window_count: p
                    .windows
                    .iter()
                    .filter(|w| w.application_id == a.application_id)
                    .count() as u32,
                tab_count,
                folder_count,
                tabs,
                folders,
            }
        })
        .collect();
    SnapshotDetail {
        entry: SnapshotEntry {
            auto: false,
            set_aside: p.is_set_aside(),
            version: s.version,
            created_at: s.created_at.to_rfc3339(),
            short_hash: short_hash(&s.hash),
            capture_status: s.capture_status.into(),
        },
        notes: p.notes.clone(),
        own_note: p.own_note().map(str::to_owned),
        applications,
        monitor_count: p.monitors.len() as u32,
        repositories: p.git.iter().map(RepositoryEntry::from).collect(),
    }
}

pub(crate) fn summarize(db: &Database, ctx: &Context) -> CmdResult<WorkspaceSummary> {
    let newest = db.newest_version(ctx.id)?;
    let all = db.list_snapshots(ctx.id)?;
    let latest = all.iter().find(|s| Some(s.version) == newest);
    Ok(WorkspaceSummary {
        id: ctx.id.to_string(),
        name: ctx.name.clone(),
        description: ctx.description.clone(),
        updated_at: ctx.updated_at.to_rfc3339(),
        is_archived: ctx.is_archived,
        is_trusted: db.is_trusted(ctx.id)?,
        pinned_version: db.pinned_version(ctx.id)?,
        latest: latest.map(entry_from_summary),
        is_active: db.active_context()? == Some(ctx.id),
        save_mode: db.save_mode(ctx.id)?.into(),
        hotkey: db.hotkey(ctx.id)?,
    })
}

pub(crate) fn summary_from_overview(o: &cf_storage::ContextOverview) -> WorkspaceSummary {
    WorkspaceSummary {
        id: o.context.id.to_string(),
        name: o.context.name.clone(),
        description: o.context.description.clone(),
        updated_at: o.context.updated_at.to_rfc3339(),
        is_archived: o.context.is_archived,
        is_trusted: o.is_trusted,
        pinned_version: o.pinned_version,
        latest: o.latest.as_ref().map(entry_from_summary),
        is_active: o.is_active,
        save_mode: o.save_mode.into(),
        hotkey: o.hotkey.clone(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn workspace_summary_reports_the_newest_snapshot_as_latest() {
        let mut db = cf_storage::Database::open_in_memory().unwrap();
        let ctx = db.create_context("W", None).unwrap();
        for n in 1..=3 {
            let mut payload = cf_core::SnapshotPayload::default();
            payload.notes.push(format!("note {n}"));
            db.create_snapshot(ctx.id, payload, cf_core::CaptureStatus::Complete)
                .unwrap();
        }
        let summary = super::summarize(&db, &ctx).unwrap();
        assert_eq!(summary.latest.unwrap().version, 3);
    }
}
