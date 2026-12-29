//! Taking an app, a browser tab, a folder or a repository out of a workspace.
//!
//! A snapshot is never changed. Removing something saves a new version: a copy
//! of the version you start from without the removed items, marked as made by
//! hand and carrying a note ("Removed Chess"). Older versions stay, so the
//! History tab can go back. [`remove`] is the pure part (no database).

use std::collections::BTreeSet;

use anyhow::{anyhow, bail, Result};

use cf_browser::BrowserAppState;
use cf_core::{CaptureStatus, ContextId, SnapshotPayload};
use cf_storage::{Database, SnapshotOrigin};

/// One thing to take out of a workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Removal {
    /// An application and all its windows (`application_id`).
    App(String),
    /// One browser tab: `window` and `tab` are positions in the browser's
    /// saved state, as the workspace's contents list them.
    Tab {
        app: String,
        window: usize,
        tab: usize,
    },
    /// The folder (and extra tabs) of one editor, Explorer or terminal
    /// window. The window itself stays.
    Folder { app: String, window: usize },
    /// A tracked Git repository, by path.
    Repo(String),
}

/// What was done, in words for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removed {
    pub version: u32,
    pub from_version: u32,
    pub note: String,
    /// The workspace's pinned version, which the new version does not replace.
    pub pinned: Option<u32>,
}

/// A copy of `payload` without `what`. Unknown names and out-of-range numbers
/// are an error (never ignored), and so is removing nothing.
pub fn remove(payload: &SnapshotPayload, what: &[Removal]) -> Result<SnapshotPayload> {
    if what.is_empty() {
        bail!("nothing to remove");
    }
    let mut out = payload.clone();
    let mut notes = Vec::new();

    // Tabs and folders are addressed by position, so take them out from the
    // back first: removing one must not move the others.
    let mut tabs: Vec<_> = what
        .iter()
        .filter_map(|r| match r {
            Removal::Tab { app, window, tab } => Some((app.as_str(), *window, *tab)),
            _ => None,
        })
        .collect();
    tabs.sort_unstable_by(|a, b| b.cmp(a));
    tabs.dedup();
    for (app, window, tab) in tabs {
        let a = app_mut(&mut out, app)?;
        let mut state = BrowserAppState::from_value(&a.adapter_state)
            .ok_or_else(|| anyhow!("'{app}' has no saved browser tabs"))?;
        let w = state
            .windows
            .get_mut(window)
            .ok_or_else(|| anyhow!("'{app}' has no window {window}"))?;
        if tab >= w.tabs.len() {
            bail!("window {window} of '{app}' has no tab {tab}");
        }
        let gone = w.tabs.remove(tab);
        w.active_tab = match w.active_tab {
            Some(i) if i == tab => None,
            Some(i) if i > tab => Some(i - 1),
            other => other,
        };
        if w.tabs.is_empty() {
            state.windows.remove(window);
        }
        a.adapter_state = state.to_value();
        notes.push(format!(
            "Removed the tab '{}'",
            label(&gone.title, &gone.url)
        ));
    }

    let mut folders: Vec<_> = what
        .iter()
        .filter_map(|r| match r {
            Removal::Folder { app, window } => Some((app.as_str(), *window)),
            _ => None,
        })
        .collect();
    folders.sort_unstable();
    folders.dedup();
    for (app, window) in folders {
        let a = app_mut(&mut out, app)?;
        let (adapter, mut state) = cf_detect::saved(a.adapter_id.as_deref(), &a.adapter_state)
            .ok_or_else(|| anyhow!("'{app}' has no saved folders"))?;
        let what = if cf_detect::is_office(adapter.adapter_id) {
            "document"
        } else {
            "folder"
        };
        let w = state
            .windows
            .get_mut(window)
            .ok_or_else(|| anyhow!("'{app}' has no window {window}"))?;
        if w.path.is_none() && w.tabs.is_empty() {
            bail!("window {window} of '{app}' has no saved folder");
        }
        // The path, as "Choose what to keep…" shows it: a window's name can be
        // something else entirely (File Explorer's front tab "Home", say).
        let name = w
            .path
            .clone()
            .or_else(|| w.name.clone())
            .or_else(|| w.tabs.first().cloned())
            .unwrap_or_default();
        w.name = None;
        w.path = None;
        w.tabs.clear();
        // Preserve unrelated keys on `adapter_state` (such as `"aumid"` for
        // Microsoft Store apps like Windows Terminal) when updating `state`.
        let mut updated = state.to_value();
        if let (Some(old_map), Some(new_map)) =
            (a.adapter_state.as_object(), updated.as_object_mut())
        {
            for (k, v) in old_map {
                new_map.entry(k.clone()).or_insert_with(|| v.clone());
            }
        }
        a.adapter_state = updated;
        notes.push(format!("Removed the {what} '{name}' from {app}"));
    }

    let mut repos = BTreeSet::new();
    for r in what {
        if let Removal::Repo(path) = r {
            repos.insert(path.as_str());
        }
    }
    for path in repos {
        let before = out.git.len();
        out.git.retain(|g| g.repository_path != path);
        if out.git.len() == before {
            bail!("no tracked repository '{path}'");
        }
        notes.push(format!("Removed the repository {path}"));
    }

    let mut apps = BTreeSet::new();
    for r in what {
        if let Removal::App(id) = r {
            apps.insert(id.as_str());
        }
    }
    for id in apps {
        let known = out.applications.iter().any(|a| a.application_id == id)
            || out.windows.iter().any(|w| w.application_id == id);
        if !known {
            bail!("no application '{id}' in this version");
        }
        out.applications.retain(|a| a.application_id != id);
        out.windows.retain(|w| w.application_id != id);
        notes.push(format!("Removed {id}"));
    }

    out.add_edit_notes(notes);
    Ok(out)
}

fn app_mut<'a>(p: &'a mut SnapshotPayload, id: &str) -> Result<&'a mut cf_core::ApplicationState> {
    p.applications
        .iter_mut()
        .find(|a| a.application_id == id)
        .ok_or_else(|| anyhow!("no application '{id}' in this version"))
}

fn label<'a>(title: &'a str, url: &'a str) -> &'a str {
    if title.trim().is_empty() {
        url
    } else {
        title
    }
}

/// The layouts a restore would pick with other screens than `base` was saved
/// with (see [`crate::display`]) that still have one of `apps`, oldest first,
/// each without them.
///
/// Without these, an app taken out while docked came back on the laptop screen.
fn other_layouts_without(
    db: &Database,
    base: &cf_core::Snapshot,
    apps: &[Removal],
) -> Result<Vec<(cf_core::Snapshot, SnapshotPayload)>> {
    let mut out = Vec::new();
    // Only the newest layout of each setup is ever picked.
    let newest = db.newest_per_setup(base.context_id)?;
    let mut versions: Vec<u32> = newest.into_iter().collect();
    versions.sort_unstable();
    for version in versions {
        let s = db.get_snapshot(base.context_id, Some(version))?;
        if crate::display::same_setup(&s.payload.monitors, &base.payload.monitors) {
            continue;
        }
        let there: Vec<Removal> = apps
            .iter()
            .filter(|r| match r {
                Removal::App(id) => {
                    (s.payload.applications.iter()).any(|a| a.application_id == *id)
                        || (s.payload.windows.iter()).any(|w| w.application_id == *id)
                }
                _ => false,
            })
            .cloned()
            .collect();
        if !there.is_empty() {
            let without = remove(&s.payload, &there)?;
            out.push((s, without));
        }
    }
    Ok(out)
}

/// Save `what` taken out of `version` (default: the newest) of a workspace as a
/// new version. Refuses an archived or untrusted workspace.
///
/// An app is also taken out of the layouts saved with other screens, each as a
/// new version of its own. The one edited is saved last, so it is the newest.
pub fn remove_from_workspace(
    db: &mut Database,
    context: ContextId,
    version: Option<u32>,
    what: &[Removal],
) -> Result<Removed> {
    if !db.is_trusted(context)? {
        bail!("this workspace came from an import and is not trusted; trust it first");
    }
    let base = db.get_snapshot(context, version)?;
    let payload = remove(&base.payload, what)?;
    let note = payload
        .notes
        .get(base.payload.notes.len()..)
        .unwrap_or_default()
        .join("; ");
    for (from, layout) in other_layouts_without(db, &base, what)? {
        let saved = db.create_snapshot_as(
            context,
            layout,
            CaptureStatus::Complete,
            SnapshotOrigin::Manual,
        )?;
        crate::pictures::carry_over(db, &from, &saved);
    }
    let saved = db.create_snapshot_as(
        context,
        payload,
        CaptureStatus::Complete,
        SnapshotOrigin::Manual,
    )?;
    crate::pictures::carry_over(db, &base, &saved);
    crate::pictures::tidy(db);
    crate::missing::removed(db, context, &base.payload, what);
    Ok(Removed {
        version: saved.version,
        from_version: base.version,
        note,
        pinned: db.pinned_version(context)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cf_browser::{SavedTab, SavedWindow, ADAPTER_ID};
    use cf_core::{ApplicationState, DisplayState, GitState, Rect, WindowState};

    fn app(id: &str) -> ApplicationState {
        ApplicationState {
            application_id: id.into(),
            executable_path: format!("C:\\Apps\\{id}.exe"),
            launch_arguments: vec![],
            working_directory: None,
            adapter_id: None,
            adapter_state: serde_json::Value::Null,
        }
    }

    fn window(id: &str) -> WindowState {
        WindowState {
            application_id: id.into(),
            title: id.into(),
            window_class: None,
            monitor_id: None,
            rect: Rect {
                x: 0,
                y: 0,
                width: 800,
                height: 600,
            },
            display_state: DisplayState::Normal,
            process_group: None,
        }
    }

    fn tab(url: &str) -> SavedTab {
        SavedTab {
            url: url.into(),
            title: url.into(),
            pinned: false,
            group: None,
        }
    }

    fn browser(tabs: &[&str], active: Option<usize>) -> ApplicationState {
        let mut a = app("chrome");
        a.adapter_id = Some(ADAPTER_ID.into());
        a.adapter_state = BrowserAppState {
            schema_version: 1,
            browser: "chrome".into(),
            windows: vec![SavedWindow {
                window_title: "Chrome".into(),
                tabs: tabs.iter().map(|u| tab(u)).collect(),
                active_tab: active,
                profile: None,
            }],
        }
        .to_value();
        a
    }

    fn editor() -> ApplicationState {
        let mut a = app("code");
        a.adapter_id = Some(cf_detect::VSCODE.into());
        a.adapter_state = serde_json::to_value(cf_detect::State {
            schema_version: cf_detect::STATE_SCHEMA,
            windows: vec![cf_detect::Window {
                window_title: "x - proj".into(),
                name: Some("proj".into()),
                path: Some("C:\\proj".into()),
                tabs: vec![],
            }],
        })
        .unwrap();
        a
    }

    fn payload() -> SnapshotPayload {
        SnapshotPayload {
            applications: vec![
                app("chess"),
                browser(&["https://a", "https://b", "https://c"], Some(2)),
                editor(),
            ],
            windows: vec![window("chess"), window("chrome"), window("code")],
            git: vec![GitState {
                repository_path: "C:\\proj".into(),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    fn tabs_of(p: &SnapshotPayload) -> (Vec<String>, Option<usize>) {
        let s = BrowserAppState::from_value(&p.applications[1].adapter_state).unwrap();
        (
            s.windows[0].tabs.iter().map(|t| t.url.clone()).collect(),
            s.windows[0].active_tab,
        )
    }

    #[test]
    fn app_goes_with_all_its_windows() {
        let mut p = payload();
        p.windows.push(window("chess"));
        let out = remove(&p, &[Removal::App("chess".into())]).unwrap();
        assert!(out.applications.iter().all(|a| a.application_id != "chess"));
        assert!(out.windows.iter().all(|w| w.application_id != "chess"));
        assert_eq!(out.applications.len(), 2);
        assert_eq!(out.notes, vec!["Removed chess"]);
        assert_eq!(p.applications.len(), 3, "the original is untouched");
    }

    #[test]
    fn tab_keeps_the_active_tab_pointing_at_the_same_tab() {
        let out = remove(
            &payload(),
            &[Removal::Tab {
                app: "chrome".into(),
                window: 0,
                tab: 0,
            }],
        )
        .unwrap();
        assert_eq!(
            tabs_of(&out),
            (vec!["https://b".into(), "https://c".into()], Some(1))
        );
    }

    #[test]
    fn removing_the_active_tab_leaves_none_active() {
        let out = remove(
            &payload(),
            &[Removal::Tab {
                app: "chrome".into(),
                window: 0,
                tab: 2,
            }],
        )
        .unwrap();
        assert_eq!(
            tabs_of(&out),
            (vec!["https://a".into(), "https://b".into()], None)
        );
    }

    #[test]
    fn several_tabs_are_removed_by_their_original_positions() {
        let t = |tab| Removal::Tab {
            app: "chrome".into(),
            window: 0,
            tab,
        };
        let out = remove(&payload(), &[t(0), t(1)]).unwrap();
        assert_eq!(tabs_of(&out).0, vec!["https://c".to_string()]);
    }

    #[test]
    fn a_browser_window_left_empty_is_dropped_from_the_saved_state() {
        let t = |tab| Removal::Tab {
            app: "chrome".into(),
            window: 0,
            tab,
        };
        let out = remove(&payload(), &[t(0), t(1), t(2)]).unwrap();
        let s = BrowserAppState::from_value(&out.applications[1].adapter_state).unwrap();
        assert!(s.windows.is_empty());
        assert!(
            out.windows.iter().any(|w| w.application_id == "chrome"),
            "the desktop window is still saved"
        );
    }

    #[test]
    fn folder_is_cleared_but_the_window_stays() {
        let out = remove(
            &payload(),
            &[Removal::Folder {
                app: "code".into(),
                window: 0,
            }],
        )
        .unwrap();
        let a = &out.applications[2];
        let (_, s) = cf_detect::saved(a.adapter_id.as_deref(), &a.adapter_state).unwrap();
        assert_eq!(s.windows.len(), 1);
        assert_eq!(s.windows[0].path, None);
        assert_eq!(s.windows[0].name, None);
        assert!(out.windows.iter().any(|w| w.application_id == "code"));
        assert_eq!(out.notes, vec!["Removed the folder 'C:\\proj' from code"]);
    }

    #[test]
    fn repository_is_removed() {
        let out = remove(&payload(), &[Removal::Repo("C:\\proj".into())]).unwrap();
        assert!(out.git.is_empty());
    }

    /// "Where you left off" shows what you wrote, not what was taken out.
    #[test]
    fn the_users_note_survives_removing_things() {
        let mut p = payload();
        p.notes = vec!["finish the migration test".into()];
        let once = remove(&p, &[Removal::App("chess".into())]).unwrap();
        let twice = remove(&once, &[Removal::App("code".into())]).unwrap();
        assert_eq!(
            twice.notes,
            vec!["finish the migration test", "Removed chess", "Removed code"]
        );
        assert_eq!(twice.own_note(), Some("finish the migration test"));

        // Without a note there is none to show.
        let out = remove(&payload(), &[Removal::App("chess".into())]).unwrap();
        assert_eq!(out.own_note(), None);
    }

    #[test]
    fn unknown_things_are_errors() {
        let p = payload();
        let bad = [
            Removal::App("nope".into()),
            Removal::Repo("C:\\other".into()),
            Removal::Tab {
                app: "chrome".into(),
                window: 0,
                tab: 9,
            },
            Removal::Tab {
                app: "chrome".into(),
                window: 3,
                tab: 0,
            },
            Removal::Tab {
                app: "chess".into(),
                window: 0,
                tab: 0,
            },
            Removal::Folder {
                app: "code".into(),
                window: 5,
            },
            Removal::Folder {
                app: "chess".into(),
                window: 0,
            },
        ];
        for r in bad {
            assert!(
                remove(&p, std::slice::from_ref(&r)).is_err(),
                "{r:?} should fail"
            );
        }
    }

    #[test]
    fn removing_nothing_is_an_error() {
        assert!(remove(&payload(), &[]).is_err());
    }

    #[test]
    fn saving_makes_the_next_version_and_leaves_the_old_one() {
        let mut db = Database::open_in_memory().unwrap();
        let ctx = db.create_context("Chess", None).unwrap();
        db.create_snapshot(ctx.id, payload(), CaptureStatus::Complete)
            .unwrap();
        let old = db.get_snapshot(ctx.id, Some(1)).unwrap();

        let done =
            remove_from_workspace(&mut db, ctx.id, None, &[Removal::App("chess".into())]).unwrap();
        assert_eq!((done.version, done.from_version), (2, 1));
        assert_eq!(done.note, "Removed chess");

        assert_eq!(db.get_snapshot(ctx.id, Some(1)).unwrap(), old);
        let new = db.get_snapshot(ctx.id, Some(2)).unwrap();
        assert_eq!(new.payload.applications.len(), 2);
        assert!(db.auto_versions(ctx.id).unwrap().is_empty(), "made by hand");
    }

    /// Taken out while docked, it used to come back with the laptop's screen.
    #[test]
    fn an_app_is_taken_out_of_the_layouts_of_other_screens_too() {
        let many = 30;
        let screen = |id: &str| cf_core::MonitorInfo {
            id: id.into(),
            primary: true,
            rect: window("x").rect,
            work_area: window("x").rect,
            dpi: None,
        };
        let on = |id: &str, note: &str| SnapshotPayload {
            monitors: vec![screen(id)],
            notes: vec![note.into()],
            ..payload()
        };
        let mut db = Database::open_in_memory().unwrap();
        let ctx = db.create_context("Chess", None).unwrap();
        let mut save = |p| {
            db.create_snapshot(ctx.id, p, CaptureStatus::Complete)
                .unwrap()
        };
        save(on("LAPTOP", "old laptop"));
        save(on("LAPTOP", "laptop"));
        // However long ago the others were saved: restore finds them too.
        for _ in 0..many {
            save(on("DOCK", "docked before"));
        }
        // A setup that doesn't have the app stays as it is.
        save(remove(&on("TV", "tv"), &[Removal::App("chess".into())]).unwrap());
        save(on("DOCK", "docked"));

        let what = [
            Removal::App("chess".into()),
            Removal::Repo("C:\\proj".into()),
        ];
        let done = remove_from_workspace(&mut db, ctx.id, None, &what).unwrap();
        assert_eq!((done.version, done.from_version), (many + 6, many + 4));
        let get = |v| db.get_snapshot(ctx.id, Some(v)).unwrap().payload;
        let (laptop, docked) = (get(many + 5), get(many + 6));
        assert_eq!(laptop.own_note(), Some("laptop"), "the newest of its setup");
        assert_eq!(laptop.monitors[0].id, "LAPTOP");
        assert_eq!(docked.monitors[0].id, "DOCK");
        for p in [&laptop, &docked] {
            assert!(p.applications.iter().all(|a| a.application_id != "chess"));
        }
        assert_eq!(laptop.git.len(), 1, "only apps go from the others");

        // Nothing left to take out elsewhere: just the one new version.
        let done =
            remove_from_workspace(&mut db, ctx.id, None, &[Removal::App("code".into())]).unwrap();
        assert_eq!(
            done.version,
            many + 9,
            "the laptop's and the TV's still had it"
        );
        let done = remove_from_workspace(
            &mut db,
            ctx.id,
            Some(many + 4),
            &[Removal::App("code".into())],
        )
        .unwrap();
        assert_eq!(done.version, many + 10);
    }

    #[test]
    fn removing_the_last_app_leaves_nothing_tracked() {
        let mut db = Database::open_in_memory().unwrap();
        let ctx = db.create_context("Chess", None).unwrap();
        let mut p = SnapshotPayload::default();
        p.applications.push(app("chess"));
        p.windows.push(window("chess"));
        db.create_snapshot(ctx.id, p, CaptureStatus::Complete)
            .unwrap();
        remove_from_workspace(&mut db, ctx.id, None, &[Removal::App("chess".into())]).unwrap();
        let newest = db.get_snapshot(ctx.id, None).unwrap();
        assert!(newest.payload.applications.is_empty());
        let open = SnapshotPayload {
            applications: vec![app("notepad")],
            windows: vec![window("notepad")],
            ..Default::default()
        };
        assert_eq!(
            crate::autosave::decide(Some(&newest.payload), &open),
            crate::autosave::Decision::NothingTracked
        );
    }

    #[test]
    fn archived_and_untrusted_workspaces_are_refused() {
        let mut db = Database::open_in_memory().unwrap();
        let ctx = db.create_context("A", None).unwrap();
        db.create_snapshot(ctx.id, payload(), CaptureStatus::Complete)
            .unwrap();
        let r = [Removal::App("chess".into())];
        db.set_archived(ctx.id, true).unwrap();
        assert!(remove_from_workspace(&mut db, ctx.id, None, &r).is_err());
        db.set_archived(ctx.id, false).unwrap();
        db.set_trusted(ctx.id, false).unwrap();
        assert!(remove_from_workspace(&mut db, ctx.id, None, &r).is_err());
        assert_eq!(db.list_snapshots(ctx.id).unwrap().len(), 1);
    }

    #[test]
    fn removing_a_folder_preserves_aumid_on_store_apps() {
        let mut p = payload();
        let code = p
            .applications
            .iter_mut()
            .find(|a| a.application_id == "code")
            .unwrap();
        code.adapter_state["aumid"] =
            serde_json::json!("Microsoft.WindowsTerminal_8wekyb3d8bbwe!App");
        let out = remove(
            &p,
            &[Removal::Folder {
                app: "code".into(),
                window: 0,
            }],
        )
        .unwrap();
        let code = out
            .applications
            .iter()
            .find(|a| a.application_id == "code")
            .unwrap();
        assert_eq!(
            code.adapter_state.get("aumid").and_then(|v| v.as_str()),
            Some("Microsoft.WindowsTerminal_8wekyb3d8bbwe!App")
        );
    }
}
