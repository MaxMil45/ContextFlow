use cf_config::Config;
use cf_core::{CaptureStatus, DisplayState, Rect, RestoreStatus};
use cf_engine::StepReport;

use super::*;
use crate::autosave::{save_active_with, save_checkpoint_with, AutoSave};
use crate::edit::remove_from_workspace;

/// (handle, program, title, folder or `None`).
type W<'a> = (isize, &'a str, &'a str, Option<&'a str>);

/// What is open, or saved: a payload with one entry per window for the
/// programs that have folders, as a capture writes it.
fn desk(windows: &[W<'_>]) -> CaptureResult {
    let mut payload = SnapshotPayload::default();
    for (i, (_, id, title, folder)) in windows.iter().enumerate() {
        payload.windows.push(WindowState {
            application_id: id.to_string(),
            title: title.to_string(),
            window_class: None,
            monitor_id: Some("M1".into()),
            rect: Rect {
                x: i as i32 * 100,
                y: 0,
                width: 800,
                height: 600,
            },
            display_state: DisplayState::Normal,
            process_group: None,
        });
        let at = (payload.applications.iter()).position(|a| a.application_id == *id);
        let at = at.unwrap_or_else(|| {
            payload.applications.push(ApplicationState {
                application_id: id.to_string(),
                executable_path: format!("C:\\{id}.exe"),
                launch_arguments: Vec::new(),
                working_directory: None,
                adapter_id: None,
                adapter_state: Value::Null,
            });
            payload.applications.len() - 1
        });
        if *id == "explorer" {
            let app = &mut payload.applications[at];
            if app.adapter_id.is_none() {
                app.adapter_id = Some("explorer".into());
                app.adapter_state = serde_json::json!({"schema_version": 1, "windows": []});
            }
            let entry = serde_json::json!({
                "window_title": title, "name": title, "path": folder, "tabs": []
            });
            (app.adapter_state["windows"].as_array_mut().unwrap()).push(entry);
        }
    }
    CaptureResult {
        payload,
        status: CaptureStatus::Complete,
        warnings: Vec::new(),
        browser_tabs: Vec::new(),
        excluded_windows: 0,
        excluded_apps: Vec::new(),
        minimized_windows: 0,
        window_ids: windows.iter().map(|w| (w.0, 100 + w.0 as u32)).collect(),
        windows_failed: false,
        failed_repos: Vec::new(),
        unread_browsers: Vec::new(),
        unread_profiles: Vec::new(),
        no_picture: Vec::new(),
    }
}

/// A workspace that was saved with some windows and restored.
struct Ws {
    db: Database,
    id: ContextId,
}

impl Ws {
    fn new(saved: &[W<'_>]) -> Self {
        let mut db = Database::open_in_memory().unwrap();
        let id = db.create_context("A", None).unwrap().id;
        db.create_snapshot(id, desk(saved).payload, CaptureStatus::Complete)
            .unwrap();
        db.set_active_context(Some(id)).unwrap();
        Self { db, id }
    }

    /// Restore the newest version: `back` are the windows that came back, as
    /// (number of the saved window, handle).
    fn restored(&self, back: &[(usize, isize)], only: &[String]) {
        let payload = self.newest();
        let run = RestoreRun {
            steps: Vec::new(),
            overall: RestoreStatus::PartialSuccess,
            phases: Vec::new(),
            first_window_ms: None,
            placed_windows: back.iter().map(|b| b.1).collect(),
            moved_windows: Vec::new(),
            missing_windows: (0..payload.windows.len())
                .filter(|i| !back.iter().any(|b| b.0 == *i))
                .collect(),
            observations: Vec::new(),
        };
        let now: Vec<OpenWindow> = (back.iter())
            .map(|&(i, h)| {
                let app = payload.windows[i].application_id.clone();
                (h, 100 + h as u32, app)
            })
            .collect();
        remember(&self.db, self.id, &payload, &run, only, &[], &now);
    }

    fn newest(&self) -> SnapshotPayload {
        self.db.get_snapshot(self.id, None).unwrap().payload
    }

    fn leave(&mut self, open: &[W<'_>]) -> AutoSave {
        let now = chrono::Utc::now();
        let cfg = Config::default();
        save_active_with(
            &mut self.db,
            &cfg,
            None,
            None,
            now,
            Some(desk(open)),
            &mut |_| {},
        )
    }

    fn checkpoint(&mut self, open: &[W<'_>]) -> AutoSave {
        let now = chrono::Utc::now();
        save_checkpoint_with(
            &mut self.db,
            &Config::default(),
            now,
            Some(desk(open)),
            &mut |_| {},
        )
    }

    fn titles(&self) -> Vec<String> {
        let p = self.newest();
        // Whatever happens, an entry for each window of a program with folders.
        for a in p.applications.iter().filter(|a| a.adapter_id.is_some()) {
            let of = |id: &str| p.windows.iter().filter(|w| w.application_id == id).count();
            assert_eq!(entries(a).len(), of(&a.application_id));
        }
        let mut t: Vec<String> = p.windows.iter().map(|w| w.title.clone()).collect();
        t.sort();
        t
    }

    fn folders(&self) -> Vec<String> {
        let p = self.newest();
        let mut f: Vec<String> = (p.applications.iter())
            .flat_map(entries)
            .filter_map(|e| Some(e["path"].as_str()?.to_string()))
            .collect();
        f.sort();
        f
    }
}

const EDITOR: W = (1, "editor", "Plan", None);
const PLAYER: W = (2, "player", "Song", None);
const WORK: W = (3, "explorer", "Work", Some(r"C:\Work"));
const DOCS: W = (4, "explorer", "Docs", Some(r"C:\Docs"));

#[test]
fn a_program_that_did_not_come_back_stays_in_the_workspace() {
    let mut ws = Ws::new(&[EDITOR, PLAYER]);
    ws.restored(&[(0, 1)], &[]);
    // Moved, so there is something to save.
    let out = ws.leave(&[WORK, EDITOR]);
    assert!(out.saved_version.is_some(), "{out:?}");
    assert_eq!(ws.titles(), ["Plan", "Song", "Work"]);
    // Missing again and again.
    for _ in 0..3 {
        let p = ws.newest();
        let back: Vec<(usize, isize)> = (p.windows.iter().enumerate())
            .filter(|(_, w)| w.title != "Song")
            .map(|(i, w)| (i, if w.title == "Plan" { 1 } else { 3 }))
            .collect();
        ws.restored(&back, &[]);
        ws.leave(&[EDITOR, WORK]);
        assert_eq!(ws.titles(), ["Plan", "Song", "Work"]);
    }
}

#[test]
fn a_missing_folder_stays_beside_the_one_that_came_back() {
    let mut ws = Ws::new(&[WORK, DOCS]);
    ws.restored(&[(1, 4)], &[]);
    ws.leave(&[DOCS, EDITOR]);
    assert_eq!(ws.folders(), [r"C:\Docs", r"C:\Work"]);
    assert_eq!(ws.titles(), ["Docs", "Plan", "Work"]);
    // The window keeps its place, and no real window is mistaken for it.
    let p = ws.newest();
    let work = p.windows.iter().find(|w| w.title == "Work").unwrap();
    assert_eq!(work.rect.x, 0);
}

/// Another Explorer window is not the missing folder, whatever it shows.
#[test]
fn another_folder_does_not_take_the_place_of_a_missing_one() {
    let mut ws = Ws::new(&[EDITOR, WORK]);
    ws.restored(&[(0, 1)], &[]);
    ws.leave(&[EDITOR, (9, "explorer", "Documents", Some(r"C:\Documents"))]);
    assert_eq!(ws.folders(), [r"C:\Documents", r"C:\Work"]);
}

#[test]
fn what_came_back_and_was_closed_is_dropped() {
    let mut ws = Ws::new(&[EDITOR, PLAYER, WORK]);
    ws.restored(&[(0, 1), (1, 2), (2, 3)], &[]);
    ws.leave(&[EDITOR]);
    assert_eq!(ws.titles(), ["Plan"]);
}

#[test]
fn what_came_back_late_is_not_doubled_and_can_be_closed() {
    for late in [
        (7, "player", "Another song", None),
        (7, "explorer", "Work", Some(r"c:\work")),
    ] {
        let missing = if late.1 == "player" { PLAYER } else { WORK };
        let mut ws = Ws::new(&[EDITOR, missing]);
        ws.restored(&[(0, 1)], &[]);
        ws.checkpoint(&[EDITOR, late, DOCS]);
        assert_eq!(ws.titles().len(), 3, "{late:?}");
        ws.leave(&[EDITOR]);
        assert_eq!(ws.titles(), ["Plan"], "{late:?}");
    }
}

/// Two windows with the same folder, of which one came back.
#[test]
fn a_twin_that_came_back_is_not_the_missing_one() {
    let twin = (5, "explorer", "Work", Some(r"C:\Work"));
    let mut ws = Ws::new(&[WORK, twin]);
    ws.restored(&[(0, 3)], &[]);
    ws.leave(&[WORK, EDITOR]);
    assert_eq!(ws.folders(), [r"C:\Work", r"C:\Work"]);
    ws.leave(&[WORK, twin, EDITOR, PLAYER]);
    assert_eq!(ws.folders(), [r"C:\Work", r"C:\Work"]);
    ws.leave(&[WORK, EDITOR]);
    assert_eq!(ws.folders(), [r"C:\Work"]);
}

#[test]
fn trying_again_updates_only_what_was_tried() {
    let mut ws = Ws::new(&[EDITOR, PLAYER, WORK]);
    ws.restored(&[(0, 1)], &[]);
    ws.restored(&[(1, 2)], &["player".to_string()]);
    ws.leave(&[EDITOR]);
    // The player came back this time and was closed.
    assert_eq!(ws.titles(), ["Plan", "Work"]);
}

#[test]
fn an_emptied_desk_still_keeps_the_last_save() {
    let mut ws = Ws::new(&[EDITOR, PLAYER]);
    ws.restored(&[(0, 1)], &[]);
    assert_eq!(ws.leave(&[WORK]).saved_version, None);
    assert_eq!(ws.titles(), ["Plan", "Song"]);
}

#[test]
fn nothing_else_changed_means_nothing_to_save() {
    let mut ws = Ws::new(&[EDITOR, PLAYER]);
    ws.restored(&[(0, 1)], &[]);
    assert_eq!(ws.leave(&[EDITOR]).saved_version, None);
    assert_eq!(ws.checkpoint(&[EDITOR]).saved_version, None);
}

#[test]
fn a_removed_program_and_a_reviewed_save_are_final() {
    let mut ws = Ws::new(&[EDITOR, PLAYER, WORK]);
    ws.restored(&[(0, 1)], &[]);
    let what = [Removal::App("player".into())];
    remove_from_workspace(&mut ws.db, ws.id, None, &what).unwrap();
    ws.leave(&[EDITOR, DOCS]);
    assert_eq!(ws.titles(), ["Docs", "Plan", "Work"]);
    forget(&ws.db, ws.id);
    ws.leave(&[EDITOR]);
    assert_eq!(ws.titles(), ["Plan"]);
}

#[test]
fn a_removed_folder_does_not_return_with_its_window() {
    let mut ws = Ws::new(&[EDITOR, WORK]);
    ws.restored(&[(0, 1)], &[]);
    let what = [Removal::Folder {
        app: "explorer".into(),
        window: 0,
    }];
    remove_from_workspace(&mut ws.db, ws.id, None, &what).unwrap();
    ws.leave(&[EDITOR, PLAYER]);
    assert!(ws.folders().is_empty());
}

#[test]
fn the_record_survives_a_restart_of_the_app() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cf.db");
    let mut ws = Ws::new(&[EDITOR]);
    ws.db = Database::open(&path).unwrap();
    ws.id = ws.db.create_context("B", None).unwrap().id;
    let saved = desk(&[EDITOR, PLAYER]).payload;
    ws.db
        .create_snapshot(ws.id, saved, CaptureStatus::Complete)
        .unwrap();
    ws.db.set_active_context(Some(ws.id)).unwrap();
    ws.restored(&[(0, 1)], &[]);
    ws.db = Database::open(&path).unwrap();
    ws.leave(&[EDITOR, DOCS]);
    assert_eq!(ws.titles(), ["Docs", "Plan", "Song"]);
    // An unreadable record costs only the record.
    ws.restored(&[(0, 1)], &[]);
    ws.db.set_state_value(KEY, Some("{oops")).unwrap();
    ws.leave(&[EDITOR]);
    assert_eq!(ws.titles(), ["Plan"]);
}

#[test]
fn a_program_the_user_excluded_since_is_not_kept() {
    let mut ws = Ws::new(&[EDITOR, PLAYER]);
    ws.restored(&[(0, 1)], &[]);
    let mut cfg = Config::default();
    cfg.capture.excluded_processes = vec!["player.exe".into()];
    let open = Some(desk(&[EDITOR, DOCS]));
    save_active_with(
        &mut ws.db,
        &cfg,
        None,
        None,
        chrono::Utc::now(),
        open,
        &mut |_| {},
    );
    assert_eq!(ws.titles(), ["Docs", "Plan"]);
}

fn browser(windows: &[(&str, &[&str])]) -> (ApplicationState, Vec<WindowState>) {
    let mut d = desk(
        &windows
            .iter()
            .map(|w| (1, "chrome", w.0, None))
            .collect::<Vec<_>>(),
    );
    let mut app = d.payload.applications.remove(0);
    app.adapter_id = Some(cf_browser::ADAPTER_ID.into());
    let windows: Vec<Value> = (windows.iter())
        .map(|(title, urls)| {
            let tabs: Vec<Value> = (urls.iter())
                .map(|u| serde_json::json!({"url": u, "title": "t"}))
                .collect();
            serde_json::json!({"window_title": title, "tabs": tabs})
        })
        .collect();
    app.adapter_state =
        serde_json::json!({"schema_version": 1, "browser": "chrome", "windows": windows});
    (app, d.payload.windows)
}

/// A browser window is known by its tabs, not by being a browser window.
#[test]
fn a_missing_browser_window_is_known_by_its_tabs() {
    let saved: [(&str, &[&str]); 2] = [
        ("Mail", &["https://mail.example.com/"]),
        (
            "Docs",
            &["https://a.example.com/", "https://b.example.com/"],
        ),
    ];
    let (app, windows) = browser(&saved);
    let payload = SnapshotPayload {
        applications: vec![app],
        windows,
        ..Default::default()
    };
    let run = RestoreRun {
        steps: Vec::<StepReport>::new(),
        overall: RestoreStatus::PartialSuccess,
        phases: Vec::new(),
        first_window_ms: None,
        placed_windows: vec![1],
        moved_windows: Vec::new(),
        missing_windows: vec![1],
        observations: Vec::new(),
    };
    let ws = Ws::new(&[EDITOR]);
    let now = [(1, 101, "chrome".to_string())];
    let check = |second: &[&str]| {
        remember(&ws.db, ws.id, &payload, &run, &[], &[], &now);
        let mut open = desk(&[]);
        let (app, windows) = browser(&[saved[0], ("New", second)]);
        open.payload.applications.push(app);
        open.payload.windows = windows;
        open.window_ids = vec![(1, 101), (2, 102)];
        let missing = still_missing(&ws.db, ws.id, &open.payload, &open.window_ids);
        missing.add_to(&mut open, &CaptureConfig::default());
        assert_eq!(open.window_ids.len(), open.payload.windows.len());
        let state =
            cf_browser::BrowserAppState::from_value(&open.payload.applications[0].adapter_state);
        (open.payload.windows.len(), state.unwrap().tab_count())
    };
    assert_eq!(check(&["https://b.example.com/"]), (2, 2));
    assert_eq!(check(&["https://news.example.com/"]), (3, 4));
}
