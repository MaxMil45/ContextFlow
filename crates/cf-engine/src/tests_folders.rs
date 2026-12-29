//! Saved File Explorer folders that aren't there any more.

use std::cell::RefCell;

use cf_core::{DisplayState, RestoreStatus, SnapshotPayload};
use cf_detect::{State, Window};

use crate::tests::{app, monitor, open_window, r, run, saved_window, Fake};
use crate::{FolderState, RestoreOptions};

fn fast() -> RestoreOptions {
    RestoreOptions {
        timeout: std::time::Duration::from_millis(200),
        settle: std::time::Duration::from_millis(1),
        ..Default::default()
    }
}

/// Explorer windows side by side, one for each folder; `None` is a window
/// without one (This PC).
fn explorer(folders: &[(&str, Option<&str>)]) -> SnapshotPayload {
    let mut a = app("explorer");
    a.adapter_id = Some("explorer".into());
    a.adapter_state = State {
        schema_version: 1,
        windows: (folders.iter())
            .map(|(name, path)| Window {
                window_title: name.to_string(),
                name: Some(name.to_string()),
                path: path.map(String::from),
                tabs: Vec::new(),
            })
            .collect(),
    }
    .to_value();
    SnapshotPayload {
        applications: vec![a],
        windows: (folders.iter().enumerate())
            .map(|(i, (name, _))| {
                saved_window("explorer", name, r(i as i32 * 500, 0, 500, 700), "M1")
            })
            .collect(),
        ..Default::default()
    }
}

fn desk(missing: &[(&str, FolderState)]) -> Fake {
    Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        missing_folders: missing.iter().map(|(p, s)| (p.to_string(), *s)).collect(),
        ..Default::default()
    }
}

#[test]
fn a_folder_that_is_gone_is_named_and_not_opened() {
    let payload = explorer(&[("Work", Some(r"C:\Work")), ("Docs", Some(r"C:\Docs"))]);
    // What Windows does when it is asked for a folder that isn't there.
    let d = Fake {
        browser_windows: RefCell::new(vec![
            open_window(1, "explorer", "Docs"),
            open_window(2, "explorer", "Documents"),
        ]),
        ..desk(&[(r"C:\Work", FolderState::Gone)])
    };
    let run = run(&d, &payload, &fast());
    assert_eq!(*d.app_window_opens.borrow(), [[r"C:\Docs".to_string()]]);
    // The other folder goes to its own place.
    let placed = d.placed.borrow();
    assert!(!placed.is_empty() && placed.iter().all(|(w, at, _)| (*w, at.x) == (1, 500)));
    let step = &run.steps[0];
    assert_eq!(step.status, RestoreStatus::PartialSuccess);
    assert_eq!(step.code, Some("FOLDER_MISSING"));
    assert!(
        step.message.contains("“Work” was not opened"),
        "{}",
        step.message
    );
    assert!(
        step.message.contains("renamed, moved or deleted"),
        "{}",
        step.message
    );
    assert_eq!(run.missing_windows, [0]);
}

#[test]
fn explorer_is_not_started_when_every_folder_is_gone() {
    let payload = explorer(&[("Work", Some(r"C:\Work")), ("Usb", Some(r"E:\Usb"))]);
    let d = desk(&[
        (r"C:\Work", FolderState::Gone),
        (r"E:\Usb", FolderState::Unreachable),
    ]);
    let run = run(&d, &payload, &fast());
    assert!(d.app_window_opens.borrow().is_empty());
    assert!(d.launched.borrow().is_empty());
    let step = &run.steps[0];
    assert_eq!(step.status, RestoreStatus::Failed);
    assert_eq!(step.code, Some("FOLDER_MISSING"));
    assert!(
        step.message.contains("“Usb” was not opened: its drive"),
        "{}",
        step.message
    );
    assert_eq!(run.missing_windows, [0, 1]);
}

/// The place of a missing folder is not given to a folder the user has open.
#[test]
fn an_open_window_is_not_moved_to_the_place_of_a_missing_folder() {
    let payload = explorer(&[("Work", Some(r"C:\Work"))]);
    let d = Fake {
        open: RefCell::new(vec![open_window(7, "explorer", "Music")]),
        ..desk(&[(r"C:\Work", FolderState::Gone)])
    };
    let run = run(&d, &payload, &fast());
    assert!(d.placed.borrow().is_empty());
    assert_eq!(run.steps[0].status, RestoreStatus::Failed);
    assert_eq!(run.missing_windows, [0]);
}

/// A window that still shows the folder (the drive was pulled out while it
/// was open) is arranged as before, and one without a folder too.
#[test]
fn what_is_open_stays_in_use_though_its_drive_is_gone() {
    let payload = explorer(&[("Usb", Some(r"E:\Usb")), ("This PC", None)]);
    let d = Fake {
        open: RefCell::new(vec![
            open_window(7, "explorer", "This PC"),
            open_window(8, "explorer", "Usb"),
        ]),
        ..desk(&[(r"E:\Usb", FolderState::Unreachable)])
    };
    let run = run(&d, &payload, &fast());
    let placed = d.placed.borrow();
    assert!(placed.contains(&(8, r(0, 0, 500, 700), DisplayState::Normal)));
    assert!(placed.contains(&(7, r(500, 0, 500, 700), DisplayState::Normal)));
    assert_eq!(run.steps[0].status, RestoreStatus::Success);
    assert!(run.missing_windows.is_empty());
}

#[test]
fn a_program_that_shows_no_window_is_among_the_missing() {
    let payload = SnapshotPayload {
        applications: vec![app("good"), app("bad")],
        windows: vec![
            saved_window("bad", "Bad", r(0, 0, 500, 500), "M1"),
            saved_window("good", "Good", r(500, 0, 500, 500), "M1"),
        ],
        ..Default::default()
    };
    let d = Fake {
        on_launch: vec![("good".into(), vec![open_window(3, "good", "Good")])],
        ..desk(&[])
    };
    assert_eq!(run(&d, &payload, &fast()).missing_windows, [0]);
    let dry = RestoreOptions {
        dry_run: true,
        ..fast()
    };
    assert!(run(&d, &payload, &dry).missing_windows.is_empty());
}
