//! Finishing a restore early, while it waits only for windows that haven't
//! appeared. Nothing here touches the real desktop.

use std::cell::RefCell;
use std::sync::Arc;
use std::time::{Duration, Instant};

use cf_core::{Rect, RestoreStatus, SnapshotPayload, WindowState};
use cf_windows::DiscoveredWindow;

use super::tests::*;
use super::*;

const LEFT: Rect = at(0, 0);
const RIGHT: Rect = at(900, 100);

const fn at(x: i32, y: i32) -> Rect {
    Rect {
        x,
        y,
        width: 400,
        height: 300,
    }
}

/// `notes`, open once per window: "Fir" on the left, "Oak" on the right.
fn two_notes() -> SnapshotPayload {
    SnapshotPayload {
        applications: vec![app("notes")],
        windows: [("Fir", LEFT, 0), ("Oak", RIGHT, 1)]
            .into_iter()
            .map(|(title, rect, process)| WindowState {
                process_group: Some(process),
                ..saved_window("notes", title, rect, "M1")
            })
            .collect(),
        ..Default::default()
    }
}

fn window(hwnd: isize, title: &str) -> DiscoveredWindow {
    DiscoveredWindow {
        rect: at(50, 50),
        monitor_id: Some("M1".into()),
        ..open_window(hwnd, "notes", title)
    }
}

/// A desktop with `open` on it, where each start shows the next of `starts`.
fn desk(open: Vec<DiscoveredWindow>, starts: Vec<Vec<DiscoveredWindow>>) -> Fake {
    Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        open: open.into(),
        starts: Some(starts.into()),
        place_moves: true,
        ..Default::default()
    }
}

/// A restore that would wait 30 s, and what it said it was waiting for.
struct Session {
    finish: Arc<FinishEarly>,
    told: Arc<std::sync::Mutex<Vec<Vec<WaitingFor>>>>,
    opts: RestoreOptions,
}

fn session() -> Session {
    let told = Arc::new(std::sync::Mutex::new(Vec::new()));
    let heard = told.clone();
    let finish = Arc::new(FinishEarly::new(move |w: &[WaitingFor]| {
        heard.lock().unwrap().push(w.to_vec())
    }));
    let opts = RestoreOptions {
        timeout: Duration::from_secs(30),
        settle: Duration::from_millis(20),
        offer_finish_after: Duration::from_millis(60),
        finish_early: Some(finish.clone()),
        ..Default::default()
    };
    Session { finish, told, opts }
}

/// Restore, calling `then` once the restore says it is still waiting.
fn run_until_waiting(
    d: &Fake,
    p: &SnapshotPayload,
    s: &Session,
    mut then: impl FnMut(),
) -> RestoreRun {
    let began = Instant::now();
    let run = restore(d, p, &s.opts, &mut |m| {
        if m.starts_with("still waiting for") {
            then();
        }
    });
    assert!(began.elapsed() < Duration::from_secs(10), "did not finish");
    run
}

#[test]
fn an_ignored_second_start_can_be_finished_early() {
    let p = two_notes();
    let before = p.clone();
    let d = desk(vec![window(1, "Fir")], vec![vec![]]);
    let s = session();
    let run = run_until_waiting(&d, &p, &s, || s.finish.ask());

    assert_eq!(d.launched.borrow().len(), 1, "no further start");
    assert_eq!(d.open.borrow()[0].rect, LEFT, "what was placed stays");
    let step = &run.steps[0];
    assert_eq!(step.status, RestoreStatus::PartialSuccess, "{step:?}");
    assert_eq!(step.code, Some("FINISHED_EARLY"));
    assert_eq!(
        step.message,
        "arranged 1 of 2 saved window(s); you finished without “Oak”"
    );
    let told = s.told.lock().unwrap();
    assert_eq!(told[0][0].windows, "“Oak”");
    assert_eq!(told[0][0].application_id, "notes");
    assert_eq!(told.last().unwrap().len(), 0, "the offer is withdrawn");
    assert!(!s.finish.is_waiting());
    assert_eq!(p, before, "the saved snapshot is untouched");
}

#[test]
fn a_slow_program_that_still_arrives_is_waited_for() {
    let p = SnapshotPayload {
        applications: vec![app("notes")],
        windows: vec![saved_window("notes", "Fir", LEFT, "M1")],
        ..Default::default()
    };
    let d = Fake {
        on_launch: vec![("notes".into(), vec![window(1, "Fir")])],
        appear_after: Some(Duration::from_millis(400)),
        starts: None,
        ..desk(vec![], vec![])
    };
    let s = session();
    let run = run_until_waiting(&d, &p, &s, || {});

    assert_eq!(run.steps[0].status, RestoreStatus::Success, "{run:#?}");
    assert_eq!(d.open.borrow()[0].rect, LEFT);
    let told = s.told.lock().unwrap();
    assert_eq!(told.len(), 2, "offered, then withdrawn: {told:?}");
    assert!(told[1].is_empty());
}

#[test]
fn a_window_arriving_as_the_user_finishes_is_left_where_it_is() {
    let p = two_notes();
    let d = desk(vec![window(1, "Fir")], vec![vec![]]);
    let s = session();
    let run = run_until_waiting(&d, &p, &s, || {
        d.open.borrow_mut().push(window(2, "Oak"));
        // Twice over, as from a double click.
        s.finish.ask();
        s.finish.ask();
    });

    assert!(d.placed.borrow().iter().all(|(h, ..)| *h == 1), "not moved");
    assert_eq!(d.open.borrow()[1].rect, at(50, 50));
    assert_eq!(d.launched.borrow().len(), 1);
    assert_eq!(run.steps.len(), 1);
    assert!(run.steps[0].message.contains("finished without “Oak”"));
}

#[test]
fn a_started_program_that_showed_nothing_is_reported_missing() {
    let p = SnapshotPayload {
        applications: vec![app("notes"), app("code")],
        windows: vec![
            saved_window("notes", "Fir", LEFT, "M1"),
            saved_window("code", "main.rs", RIGHT, "M1"),
        ],
        ..Default::default()
    };
    let d = desk(vec![open_window(5, "code", "main.rs")], vec![vec![]]);
    let s = session();
    let run = run_until_waiting(&d, &p, &s, || s.finish.ask());

    let notes = step(&run, "notes");
    assert_eq!(notes.status, RestoreStatus::Failed);
    assert_eq!(notes.code, Some("FINISHED_EARLY"));
    assert!(
        notes.message.contains("finished without “Fir”"),
        "{notes:?}"
    );
    assert_eq!(step(&run, "code").status, RestoreStatus::Success);
    assert_eq!(run.overall, RestoreStatus::PartialSuccess);
}

#[test]
fn nothing_is_offered_when_nothing_is_missing() {
    let p = two_notes();
    let d = desk(vec![], vec![vec![window(1, "Fir")], vec![window(2, "Oak")]]);
    let s = session();
    let offered = RefCell::new(0);
    let run = run_until_waiting(&d, &p, &s, || *offered.borrow_mut() += 1);

    assert_eq!(run.overall, RestoreStatus::Success, "{run:#?}");
    assert_eq!(*offered.borrow(), 0);
    assert!(s.told.lock().unwrap().is_empty());
}
