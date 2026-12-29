//! Which open window is the very one that was saved.
//!
//! Two windows of one program with the same title can only be told apart by
//! where they are, and that fails once they were dragged across each other. So
//! with each saved version its windows' handles are remembered, each with its
//! process id and the time that process started. While such a window is still
//! open, a restore puts it back in its own place; everything else is matched by
//! title and position as before (`cf_engine`'s `pairing`).
//!
//! These numbers mean nothing once the programs were closed or the computer was
//! restarted, so they are not part of the saved version: they are one row of
//! `app_state`. Without them (an older version, an import, a damaged row)
//! nothing is lost but this one hint.

use std::collections::HashMap;

use cf_core::{Snapshot, SnapshotId, WindowState};
use cf_storage::Database;
use cf_windows::DiscoveredWindow;

const KEY: &str = "windows.saved_handles";
/// Most versions remembered; the ones saved longest ago go first.
const MOST_VERSIONS: usize = 100;
/// Most windows remembered, over all versions.
const MOST_WINDOWS: usize = 2_000;

/// A window: its handle, its process id, and when that process started. No
/// start time: it could not be read, and the window is not recognised later.
type Handle = (isize, u32, Option<u64>);

/// The id of a saved version, and its windows in their order.
type Saved = (String, Vec<Handle>);

fn read(db: &Database) -> Vec<Saved> {
    match db.state_value(KEY) {
        Ok(Some(json)) => serde_json::from_str(&json).unwrap_or_else(|e| {
            tracing::warn!("the remembered windows could not be read: {e}");
            Vec::new()
        }),
        Ok(None) => Vec::new(),
        Err(e) => {
            tracing::warn!("the remembered windows could not be read: {e}");
            Vec::new()
        }
    }
}

/// Remember the windows of a version just saved: `ids` are their handles and
/// process ids, in the order of its windows. Never fails the save.
pub fn remember(db: &Database, snapshot: SnapshotId, ids: &[(isize, u32)]) {
    remember_with(db, snapshot, ids, &cf_windows::process_started_at);
}

fn remember_with(
    db: &Database,
    snapshot: SnapshotId,
    ids: &[(isize, u32)],
    started_at: &dyn Fn(u32) -> Option<u64>,
) {
    let mut asked: HashMap<u32, Option<u64>> = HashMap::new();
    let mut started = |pid: u32| *asked.entry(pid).or_insert_with(|| started_at(pid));
    let snapshot = snapshot.to_string();
    let windows: Vec<Handle> = (ids.iter())
        .map(|&(hwnd, pid)| (hwnd, pid, started(pid)))
        .collect();
    let new: Saved = (snapshot, windows);
    let before = read(db);
    if before.contains(&new) || (ids.is_empty() && before.is_empty()) {
        return;
    }
    let mut total = 0;
    let keep: Vec<Saved> = std::iter::once(new.clone())
        .chain(before.into_iter().filter(|s| {
            // None of its programs still runs: it can never be recognised.
            s.0 != new.0 && (s.1.iter()).any(|&(_, pid, at)| at.is_some() && started(pid) == at)
        }))
        .take(MOST_VERSIONS)
        .take_while(|s| {
            total += s.1.len();
            total <= MOST_WINDOWS
        })
        .collect();
    let written = serde_json::to_string(&keep)
        .map_err(|e| e.to_string())
        .and_then(|json| {
            db.set_state_value(KEY, Some(&json))
                .map_err(|e| e.to_string())
        });
    if let Err(e) = written {
        tracing::warn!("the saved windows could not be remembered: {e}");
    }
}

/// The same desk was captured again, so no new version was saved: the windows
/// open now are the ones to put back in `snapshot`'s places (after a restart
/// they are new ones). `captured` are they, with their `ids`.
pub fn remember_again(
    db: &Database,
    snapshot: &Snapshot,
    captured: &[WindowState],
    ids: &[(isize, u32)],
) {
    if let Some(ids) = in_order_of(&snapshot.payload.windows, captured, ids) {
        remember(db, snapshot.id, &ids);
    }
}

/// `ids` of the windows `captured`, in the order of the `saved` ones. `None`
/// unless they are the same windows, in any order.
pub(crate) fn in_order_of(
    saved: &[WindowState],
    captured: &[WindowState],
    ids: &[(isize, u32)],
) -> Option<Vec<(isize, u32)>> {
    if saved.len() != captured.len() || ids.len() != captured.len() {
        return None;
    }
    // Processes are numbered in stacking order, which says nothing here.
    let plain = |w: &WindowState| WindowState {
        process_group: None,
        ..w.clone()
    };
    let mut left: Vec<(WindowState, (isize, u32))> = captured
        .iter()
        .map(plain)
        .zip(ids.iter().copied())
        .collect();
    saved
        .iter()
        .map(plain)
        .map(|s| {
            let at = left.iter().position(|(w, _)| *w == s)?;
            Some(left.remove(at).1)
        })
        .collect()
}

/// The windows of `snapshot` that are still open: (index in its windows,
/// handle), for [`cf_engine::RestoreOptions::same_windows`].
pub fn still_open(db: &Database, snapshot: &Snapshot) -> Vec<(usize, isize)> {
    let open = cf_windows::enumerate_windows().unwrap_or_default();
    still_open_among(db, snapshot, &open, &cf_windows::process_started_at)
}

fn still_open_among(
    db: &Database,
    snapshot: &Snapshot,
    open: &[DiscoveredWindow],
    started_at: &dyn Fn(u32) -> Option<u64>,
) -> Vec<(usize, isize)> {
    let id = snapshot.id.to_string();
    let Some((_, handles)) = read(db).into_iter().find(|s| s.0 == id) else {
        return Vec::new();
    };
    let windows = &snapshot.payload.windows;
    if handles.len() != windows.len() {
        return Vec::new();
    }
    // Windows gives a handle or a process id of something closed to something
    // new. So the process must be the same one, started at the same moment, and
    // the window of the same program and kind.
    (handles.iter().zip(windows).enumerate())
        .filter(|(_, (&(hwnd, pid, at), w))| {
            at.is_some()
                && open.iter().any(|o| {
                    o.hwnd == hwnd
                        && o.process_id == pid
                        && (w.window_class.as_ref()).is_none_or(|c| *c == o.class_name)
                        && (o.executable_path.as_deref())
                            .is_some_and(|e| cf_engine::application_id(e) == w.application_id)
                })
                && started_at(pid) == at
        })
        .map(|(i, (&(hwnd, ..), _))| (i, hwnd))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cf_core::{CaptureStatus, DisplayState, Rect, SnapshotPayload};

    fn saved_window(x: i32) -> WindowState {
        WindowState {
            application_id: "notes".into(),
            title: "Fir".into(),
            window_class: Some("Pad".into()),
            monitor_id: None,
            rect: Rect {
                x,
                y: 0,
                width: 400,
                height: 300,
            },
            display_state: DisplayState::Normal,
            process_group: None,
        }
    }

    fn open(hwnd: isize, pid: u32) -> DiscoveredWindow {
        DiscoveredWindow {
            hwnd,
            process_id: pid,
            executable_path: Some(r"C:\Apps\notes.exe".into()),
            title: "Fir".into(),
            class_name: "Pad".into(),
            rect: saved_window(0).rect,
            display_state: DisplayState::Normal,
            monitor_id: None,
        }
    }

    /// Every process started at its number times ten.
    fn clock(pid: u32) -> Option<u64> {
        Some(u64::from(pid) * 10)
    }

    /// A version with `count` windows: handles 1, 2, ..., processes 101, 102, ...
    fn saved(db: &mut Database, count: i32) -> Snapshot {
        let ws = match db.find_context("Desk") {
            Ok(ws) => ws,
            Err(_) => db.create_context("Desk", None).unwrap(),
        };
        let payload = SnapshotPayload {
            windows: (0..count).map(|i| saved_window(i * 500)).collect(),
            ..Default::default()
        };
        let snapshot = db
            .create_snapshot(ws.id, payload, CaptureStatus::Complete)
            .unwrap();
        let ids: Vec<_> = (1..=count).map(|i| (i as isize, 100 + i as u32)).collect();
        remember_with(db, snapshot.id, &ids, &clock);
        snapshot
    }

    fn db() -> Database {
        Database::open_in_memory().unwrap()
    }

    #[test]
    fn windows_that_stayed_open_are_recognised() {
        let mut db = db();
        let s = saved(&mut db, 3);
        let now = [open(3, 103), open(1, 101), open(2, 102), open(9, 109)];
        let found = still_open_among(&db, &s, &now, &clock);
        assert_eq!(found, [(0, 1), (1, 2), (2, 3)]);
    }

    #[test]
    fn a_closed_window_is_not_and_the_others_are() {
        let mut db = db();
        let s = saved(&mut db, 3);
        let now = [open(3, 103), open(1, 101)];
        assert_eq!(still_open_among(&db, &s, &now, &clock), [(0, 1), (2, 3)]);
        assert!(still_open_among(&db, &s, &[], &clock).is_empty());
    }

    #[test]
    fn a_handle_used_again_by_something_else_is_not_recognised() {
        let mut db = db();
        let s = saved(&mut db, 1);
        let found = |w: DiscoveredWindow, at: &dyn Fn(u32) -> Option<u64>| {
            still_open_among(&db, &s, &[w], at).len()
        };
        assert_eq!(found(open(1, 101), &clock), 1);
        // Another process has it now.
        assert_eq!(found(open(1, 555), &clock), 0);
        // The process id was used again too (as after a restart).
        assert_eq!(found(open(1, 101), &|_| Some(77)), 0);
        // The start time can't be read any more.
        assert_eq!(found(open(1, 101), &|_| None), 0);
        // Another kind of window of the same process.
        let mut other = open(1, 101);
        other.class_name = "Dialog".into();
        assert_eq!(found(other, &clock), 0);
        // Another program, or one that can't be read.
        let mut other = open(1, 101);
        other.executable_path = Some(r"C:\Apps\paint.exe".into());
        assert_eq!(found(other, &clock), 0);
        let mut other = open(1, 101);
        other.executable_path = None;
        assert_eq!(found(other, &clock), 0);
    }

    #[test]
    fn without_a_start_time_nothing_is_recognised() {
        let mut db = db();
        let s = saved(&mut db, 1);
        remember_with(&db, s.id, &[(1, 101)], &|_| None);
        let now = [open(1, 101)];
        assert!(still_open_among(&db, &s, &now, &|_| None).is_empty());
        assert!(still_open_among(&db, &s, &now, &clock).is_empty());
    }

    #[test]
    fn an_old_version_or_a_list_that_does_not_fit_gives_nothing() {
        let mut db = db();
        let s = saved(&mut db, 2);
        let now = [open(1, 101), open(2, 102)];
        remember_with(&db, s.id, &[(1, 101)], &clock);
        assert!(still_open_among(&db, &s, &now, &clock).is_empty());
        db.set_state_value(KEY, None).unwrap();
        assert!(still_open_among(&db, &s, &now, &clock).is_empty());
    }

    #[test]
    fn a_damaged_row_is_ignored_and_replaced_by_the_next_save() {
        let mut db = db();
        for bad in ["", "{", "null", r#"[{"snapshot":1}]"#, r#"[["a"]]"#] {
            let s = saved(&mut db, 1);
            db.set_state_value(KEY, Some(bad)).unwrap();
            assert!(still_open_among(&db, &s, &[open(1, 101)], &clock).is_empty());
            let s = saved(&mut db, 1);
            assert_eq!(
                still_open_among(&db, &s, &[open(1, 101)], &clock).len(),
                1,
                "{bad}"
            );
        }
    }

    #[test]
    fn only_so_many_versions_and_windows_are_remembered() {
        let mut db = db();
        let first = saved(&mut db, 1);
        for _ in 0..MOST_VERSIONS {
            saved(&mut db, 1);
        }
        let kept = read(&db);
        assert_eq!(kept.len(), MOST_VERSIONS);
        assert!(!kept.iter().any(|s| s.0 == first.id.to_string()));

        let many: Vec<_> = (1..=1_500).map(|i| (i as isize, i as u32)).collect();
        let (a, b) = (SnapshotId::new(), SnapshotId::new());
        remember_with(&db, a, &many, &clock);
        remember_with(&db, b, &many, &clock);
        let kept = read(&db);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].0, b.to_string());
    }

    #[test]
    fn versions_whose_programs_are_all_gone_are_forgotten() {
        let mut db = db();
        let old = saved(&mut db, 2);
        // After a restart: the same process ids, started at another time.
        remember_with(&db, SnapshotId::new(), &[(1, 101)], &|_| Some(5));
        assert!(!read(&db).iter().any(|s| s.0 == old.id.to_string()));
    }

    #[test]
    fn the_same_desk_again_is_put_in_the_saved_order() {
        let (left, right) = (saved_window(0), saved_window(900));
        let saved = [left.clone(), right.clone()];
        let mut now = [right.clone(), left.clone()];
        now[0].process_group = Some(0);
        now[1].process_group = Some(1);
        assert_eq!(
            in_order_of(&saved, &now, &[(7, 1), (8, 2)]),
            Some(vec![(8, 2), (7, 1)])
        );
        assert_eq!(
            in_order_of(&saved, &[left.clone(), left], &[(7, 1), (8, 2)]),
            None
        );
        assert_eq!(in_order_of(&saved, &now, &[(7, 1)]), None);
        assert_eq!(in_order_of(&saved, &now[..1], &[(7, 1)]), None);
        assert_eq!(in_order_of(&[], &[], &[]), Some(vec![]));
    }

    #[test]
    fn the_saved_version_itself_does_not_change() {
        let mut db = db();
        let s = saved(&mut db, 2);
        let again = db.get_snapshot(s.context_id, Some(s.version)).unwrap();
        assert_eq!((again.hash, again.payload), (s.hash, s.payload));
    }
}
