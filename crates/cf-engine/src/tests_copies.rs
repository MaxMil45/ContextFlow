//! A program that was open more than once (one process per window), saved and
//! brought back. Everything here is one program, `notes`, with a window at
//! [`LEFT`], [`RIGHT`] and sometimes [`BELOW`].

use std::cell::Cell;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use super::tests::*;
use super::*;
use cf_core::{DisplayState, Rect};

const fn at(x: i32, y: i32) -> Rect {
    Rect {
        x,
        y,
        width: 400,
        height: 300,
    }
}
const LEFT: Rect = at(0, 0);
const RIGHT: Rect = at(900, 100);
const BELOW: Rect = at(300, 600);

/// `notes` with these windows, each from the process of that number.
fn saved(windows: &[(&str, Rect, Option<u32>)]) -> SnapshotPayload {
    SnapshotPayload {
        applications: vec![app("notes")],
        windows: windows
            .iter()
            .map(|&(title, rect, process_group)| WindowState {
                process_group,
                ..saved_window("notes", title, rect, "M1")
            })
            .collect(),
        ..Default::default()
    }
}

fn window(hwnd: isize, title: &str, rect: Rect) -> DiscoveredWindow {
    DiscoveredWindow {
        rect,
        monitor_id: Some("M1".into()),
        ..open_window(hwnd, "notes", title)
    }
}

/// A desktop with `open` on it, where each start shows the next of `starts`.
fn desk(open: Vec<DiscoveredWindow>, starts: Vec<Vec<DiscoveredWindow>>) -> Fake {
    Fake {
        monitors: vec![monitor("M1", true, at(0, 0).with_size(1920, 1080))],
        open: open.into(),
        starts: Some(starts.into()),
        place_moves: true,
        ..Default::default()
    }
}

trait WithSize {
    fn with_size(self, width: i32, height: i32) -> Self;
}
impl WithSize for Rect {
    fn with_size(self, width: i32, height: i32) -> Self {
        Rect {
            width,
            height,
            ..self
        }
    }
}

fn starts(d: &Fake) -> usize {
    d.launched.borrow().len()
}

/// Where each window is now, by handle.
fn places(d: &Fake) -> Vec<(isize, Rect)> {
    let mut at: Vec<_> = (d.open.borrow().iter()).map(|w| (w.hwnd, w.rect)).collect();
    at.sort_unstable_by_key(|(h, _)| *h);
    at
}

fn only(run: &RestoreRun) -> &StepReport {
    assert_eq!(run.steps.len(), 1, "{run:#?}");
    &run.steps[0]
}

#[test]
fn both_closed_come_back_each_in_its_place() {
    let p = saved(&[("Fir", LEFT, Some(0)), ("Oak", RIGHT, Some(1))]);
    let d = desk(
        vec![],
        vec![
            vec![window(1, "Fir", at(50, 50))],
            vec![window(2, "Oak", at(60, 60))],
        ],
    );
    let run = run(&d, &p, &fast());
    assert_eq!(starts(&d), 2);
    assert_eq!(places(&d), [(1, LEFT), (2, RIGHT)]);
    assert_eq!(only(&run).status, RestoreStatus::Success, "{run:#?}");
}

#[test]
fn both_closed_with_the_same_title_come_back() {
    let p = saved(&[("Fir", LEFT, Some(0)), ("Fir", RIGHT, Some(1))]);
    // The second opens right on the first one's place.
    let d = desk(
        vec![],
        vec![vec![window(1, "Fir", LEFT)], vec![window(2, "Fir", LEFT)]],
    );
    let run = run(&d, &p, &fast());
    assert_eq!(starts(&d), 2);
    assert_eq!(places(&d), [(1, LEFT), (2, RIGHT)]);
    assert_eq!(only(&run).status, RestoreStatus::Success, "{run:#?}");
}

#[test]
fn three_copies_come_back() {
    let p = saved(&[
        ("Fir", LEFT, Some(0)),
        ("Fir", RIGHT, Some(1)),
        ("Fir", BELOW, Some(2)),
    ]);
    let d = desk(
        vec![],
        (1..=4)
            .map(|h| vec![window(h, "Fir", at(50, 50))])
            .collect(),
    );
    let run = run(&d, &p, &fast());
    assert_eq!(starts(&d), 3, "never a fourth");
    let mut rects: Vec<_> = places(&d).into_iter().map(|(_, r)| (r.x, r.y)).collect();
    rects.sort_unstable();
    assert_eq!(rects, [(0, 0), (300, 600), (900, 100)]);
    assert_eq!(only(&run).status, RestoreStatus::Success, "{run:#?}");
}

#[test]
fn a_snapshot_cannot_ask_for_any_number_of_copies() {
    let many: Vec<_> = (0..60).map(|n| ("Fir", LEFT, Some(n))).collect();
    let d = desk(
        vec![],
        (1..=60).map(|h| vec![window(h, "Fir", LEFT)]).collect(),
    );
    let o = RestoreOptions {
        settle: Duration::from_millis(1),
        ..fast()
    };
    run(&d, &saved(&many), &o);
    assert_eq!(starts(&d), 20);
}

#[test]
fn an_open_copy_keeps_its_place_and_only_the_other_is_started() {
    for titles in [["Fir", "Oak"], ["Fir", "Fir"]] {
        let p = saved(&[(titles[0], LEFT, Some(0)), (titles[1], RIGHT, Some(1))]);
        // The right one is still open, moved a little since.
        let d = desk(
            vec![window(7, titles[1], at(880, 110))],
            vec![
                vec![window(8, titles[0], RIGHT)],
                vec![window(9, titles[0], LEFT)],
            ],
        );
        let run = run(&d, &p, &fast());
        assert_eq!(starts(&d), 1, "{titles:?}");
        assert_eq!(places(&d), [(7, RIGHT), (8, LEFT)], "{titles:?}");
        assert_eq!(only(&run).status, RestoreStatus::Success, "{run:#?}");
    }
}

#[test]
fn an_open_copy_is_not_swapped_for_a_new_one_with_its_old_title() {
    let p = saved(&[("Fir", LEFT, Some(0)), ("Oak", RIGHT, Some(1))]);
    // The open one is where "Oak" was, but shows something else now, and the
    // new one starts with the title the open one had.
    let d = desk(
        vec![window(7, "Elm", RIGHT)],
        vec![vec![window(8, "Oak", at(50, 50))]],
    );
    run(&d, &p, &fast());
    assert_eq!(places(&d), [(7, RIGHT), (8, LEFT)]);
    let moved: Vec<isize> = d.placed.borrow().iter().map(|(h, ..)| *h).collect();
    let far = d
        .placed
        .borrow()
        .iter()
        .any(|(h, r, _)| *h == 7 && *r == LEFT);
    assert!(!far, "never moved over, not even for a moment: {moved:?}");
}

#[test]
fn everything_open_starts_nothing() {
    let p = saved(&[("Fir", LEFT, Some(0)), ("Fir", RIGHT, Some(1))]);
    let d = desk(
        vec![window(1, "Fir", RIGHT), window(2, "Fir", LEFT)],
        vec![vec![window(3, "Fir", LEFT)]],
    );
    let run = run(&d, &p, &fast());
    assert_eq!(starts(&d), 0);
    assert_eq!(places(&d), [(1, RIGHT), (2, LEFT)]);
    assert_eq!(only(&run).status, RestoreStatus::Success);
}

#[test]
fn a_second_start_that_opens_a_window_in_the_first_process_counts() {
    // The engine sees windows, not processes: it only matters that one came.
    let p = saved(&[("Fir", LEFT, Some(0)), ("Fir", RIGHT, Some(1))]);
    let mut second = window(2, "Fir", at(50, 50));
    second.process_id = 1;
    let d = desk(
        vec![],
        vec![vec![window(1, "Fir", at(50, 50))], vec![second]],
    );
    let run = run(&d, &p, &fast());
    assert_eq!(starts(&d), 2);
    assert_eq!(only(&run).status, RestoreStatus::Success, "{run:#?}");
}

#[test]
fn a_second_start_that_shows_nothing_ends_and_names_the_missing_window() {
    let p = saved(&[
        ("Fir", LEFT, Some(0)),
        ("Oak", RIGHT, Some(1)),
        ("Elm", BELOW, Some(2)),
    ]);
    let d = desk(
        vec![],
        vec![vec![window(1, "Fir", at(50, 50))], vec![], vec![]],
    );
    let began = Instant::now();
    let run = run(&d, &p, &fast());
    assert!(began.elapsed() < Duration::from_secs(3), "never for ever");
    assert_eq!(starts(&d), 2, "not tried a third time");
    let step = only(&run);
    assert_eq!(step.status, RestoreStatus::PartialSuccess);
    assert_eq!(step.code, Some("FEWER_WINDOWS"));
    let m = &step.message;
    assert!(m.contains("arranged 1 of 3"), "{m}");
    assert!(m.contains("“Oak”") && m.contains("“Elm”"), "{m}");
    assert!(!m.contains("“Fir”"), "{m}");
    assert!(m.contains("started again, but no new window"), "{m}");
}

#[test]
fn one_start_that_brings_everything_is_the_only_one() {
    let p = saved(&[("Fir", LEFT, Some(0)), ("Oak", RIGHT, Some(1))]);
    let both = vec![window(1, "Fir", at(50, 50)), window(2, "Oak", at(60, 60))];
    let d = desk(vec![], vec![both, vec![window(3, "Fir", LEFT)]]);
    run(&d, &p, &fast());
    assert_eq!(starts(&d), 1);
}

#[test]
fn one_process_with_several_windows_is_started_once() {
    let p = saved(&[("Fir", LEFT, None), ("Oak", RIGHT, None)]);
    let d = desk(
        vec![],
        vec![
            vec![window(1, "Fir", at(50, 50))],
            vec![window(2, "Oak", at(60, 60))],
        ],
    );
    let run = run(&d, &p, &fast());
    assert_eq!(starts(&d), 1);
    let m = &only(&run).message;
    assert!(m.contains("arranged 1 of 2") && m.contains("“Oak”"), "{m}");
}

#[test]
fn a_process_with_a_window_open_is_not_started_for_its_other_one() {
    // Process 0 had two windows, one of them is open; process 1 is closed.
    let p = saved(&[
        ("Fir", LEFT, Some(0)),
        ("Oak", RIGHT, Some(0)),
        ("Elm", BELOW, Some(1)),
    ]);
    let d = desk(
        vec![window(1, "Fir", LEFT)],
        vec![
            vec![window(2, "Elm", at(50, 50))],
            vec![window(3, "Oak", at(50, 50))],
        ],
    );
    let run = run(&d, &p, &fast());
    assert_eq!(starts(&d), 1);
    assert_eq!(places(&d), [(1, LEFT), (2, BELOW)]);
    assert!(only(&run).message.contains("“Oak”"), "{run:#?}");
}

#[test]
fn a_copy_on_another_virtual_desktop_is_not_started_again() {
    let p = saved(&[("Fir", LEFT, Some(0)), ("Oak", RIGHT, Some(1))]);
    let mut d = desk(
        vec![window(1, "Fir", LEFT)],
        vec![vec![window(3, "Oak", at(50, 50))]],
    );
    d.other_desktop = vec![window(2, "Oak", RIGHT)];
    let run = run(&d, &p, &fast());
    assert_eq!(starts(&d), 0);
    let m = &only(&run).message;
    assert!(
        m.contains("“Oak”") && m.contains("another virtual desktop"),
        "{m}"
    );
}

#[test]
fn layout_only_and_dry_run_start_nothing() {
    let p = saved(&[("Fir", LEFT, Some(0)), ("Oak", RIGHT, Some(1))]);
    let desk = || {
        desk(
            vec![window(1, "Fir", at(20, 20))],
            vec![vec![window(2, "Oak", at(50, 50))]],
        )
    };
    let d = desk();
    let o = RestoreOptions {
        layout_only: true,
        ..fast()
    };
    run(&d, &p, &o);
    assert_eq!((starts(&d), places(&d)), (0, vec![(1, LEFT)]));

    let d = desk();
    let o = RestoreOptions {
        dry_run: true,
        ..fast()
    };
    let r = run(&d, &p, &o);
    assert_eq!((starts(&d), places(&d)), (0, vec![(1, at(20, 20))]));
    let m = &only(&r).message;
    assert!(m.contains("started 1 more time"), "{m}");

    d.open.borrow_mut().clear();
    let r = run(&d, &p, &o);
    let m = &only(&r).message;
    assert!(m.contains("would be started 2 times"), "{m}");
}

#[test]
fn cancelling_starts_no_further_copy() {
    let p = saved(&[("Fir", LEFT, Some(0)), ("Oak", RIGHT, Some(1))]);
    let d = desk(vec![], vec![vec![window(1, "Fir", at(50, 50))], vec![]]);
    let cancel = Arc::new(AtomicBool::new(false));
    let o = RestoreOptions {
        cancel: Some(cancel.clone()),
        timeout: Duration::from_secs(60),
        ..fast()
    };
    // Cancelled while the second one is being waited for.
    let lines = Cell::new(0);
    let began = Instant::now();
    let r = restore(&d, &p, &o, &mut |l| {
        if l.starts_with("starting notes") {
            lines.set(lines.get() + 1);
            if lines.get() == 2 {
                cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        }
    });
    assert_eq!(lines.get(), 2);
    assert!(began.elapsed() < Duration::from_secs(5));
    assert_eq!(places(&d), [(1, LEFT)]);
    assert!(only(&r).message.contains("“Oak”"), "{r:#?}");
}

/// A restore of `p` cancelled while the windows of the one start, already put
/// in place, are given time to settle.
fn cancelled_while_settling(p: &SnapshotPayload, shown: Vec<DiscoveredWindow>) -> RestoreRun {
    let d = desk(vec![], vec![shown]);
    let cancel = Arc::new(AtomicBool::new(false));
    let o = RestoreOptions {
        cancel: Some(cancel.clone()),
        settle: Duration::from_secs(30),
        timeout: Duration::from_secs(60),
        ..fast()
    };
    let began = Instant::now();
    let stop = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(400));
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    });
    let r = run(&d, p, &o);
    stop.join().unwrap();
    assert!(began.elapsed() < Duration::from_secs(10));
    r
}

#[test]
fn cancelling_still_reports_the_windows_already_in_place() {
    let p = saved(&[("Fir", LEFT, None)]);
    let r = cancelled_while_settling(&p, vec![window(1, "Fir", at(50, 50))]);
    let step = only(&r);
    assert_eq!(step.status, RestoreStatus::Success, "{r:#?}");
    assert_eq!(step.message, "1 window(s) arranged");
    // The restore as a whole still did not run to its end.
    assert_eq!(r.overall, RestoreStatus::PartialSuccess);

    let p = saved(&[("Fir", LEFT, None), ("Oak", RIGHT, None)]);
    let r = cancelled_while_settling(&p, vec![window(1, "Fir", at(50, 50))]);
    let step = only(&r);
    assert_eq!(step.status, RestoreStatus::PartialSuccess, "{r:#?}");
    assert!(step.message.contains("arranged 1 of 2"), "{r:#?}");
    assert!(step.message.contains("“Oak”"), "{r:#?}");

    // Nothing had appeared: nothing to report but the cancel.
    let r = cancelled_while_settling(&p, vec![]);
    assert_eq!(only(&r).status, RestoreStatus::Skipped, "{r:#?}");
}

#[test]
fn missing_windows_are_told_apart() {
    let p = saved(&[
        ("Fir", LEFT, None),
        ("Fir", RIGHT, None),
        ("Fir", BELOW, None),
        ("(hidden)", at(10, 700), None),
    ]);
    let d = desk(vec![], vec![vec![window(1, "Fir", LEFT)]]);
    let run = run(&d, &p, &fast());
    let m = &only(&run).message;
    assert!(m.contains("“Fir” (at 900, 100)"), "{m}");
    assert!(m.contains("“Fir” (at 300, 600)"), "{m}");
    assert!(m.contains("a window with a hidden title"), "{m}");
    assert_eq!(DisplayState::Normal, p.windows[0].display_state);
}

#[test]
fn only_known_browsers_get_new_window_for_extra_starts() {
    for id in ["chrome", "msedge"] {
        let a = app(id);
        assert!(copies::launch_args(&a, false).is_empty(), "{id}");
        assert_eq!(copies::launch_args(&a, true), ["--new-window"], "{id}");

        let mut with_arg = app(id);
        with_arg.launch_arguments = vec!["--new-window".into()];
        assert_eq!(
            copies::launch_args(&with_arg, true),
            ["--new-window"],
            "{id} should not duplicate --new-window"
        );

        let mut with_other = app(id);
        with_other.launch_arguments = vec!["--lang=en".into()];
        assert_eq!(
            copies::launch_args(&with_other, true),
            ["--lang=en", "--new-window"],
            "{id}"
        );
    }

    for id in ["notepad", "mspaint", "code", "explorer", "firefox"] {
        let mut a = app(id);
        assert!(copies::launch_args(&a, false).is_empty(), "{id}");
        assert!(copies::launch_args(&a, true).is_empty(), "{id}");
        a.launch_arguments = vec!["--flag".into()];
        assert_eq!(copies::launch_args(&a, true), ["--flag"], "{id}");
    }
}

fn browser_no_ext(id: &str, windows: &[(&str, Rect)]) -> SnapshotPayload {
    SnapshotPayload {
        applications: vec![app(id)],
        windows: windows
            .iter()
            .map(|&(title, rect)| saved_window(id, title, rect, "M1"))
            .collect(),
        ..Default::default()
    }
}

fn browser_window(id: &str, hwnd: isize, title: &str, rect: Rect) -> DiscoveredWindow {
    DiscoveredWindow {
        process_id: 100, // all ordinary windows of one browser share one process
        rect,
        monitor_id: Some("M1".into()),
        ..open_window(hwnd, id, title)
    }
}

#[test]
fn browser_without_extension_reopens_both_windows_with_new_window_flag() {
    for id in ["msedge", "chrome"] {
        let p = browser_no_ext(id, &[("about:blank", LEFT), ("about:blank", RIGHT)]);
        let d = desk(
            vec![],
            vec![
                vec![browser_window(id, 1, "about:blank", at(50, 50))],
                vec![browser_window(id, 2, "about:blank", at(60, 60))],
            ],
        );
        let run = run(&d, &p, &fast());
        assert_eq!(starts(&d), 2, "{id}");
        assert_eq!(
            *d.launched_args.borrow(),
            vec![Vec::<String>::new(), vec!["--new-window".to_string()]],
            "{id}"
        );
        assert_eq!(places(&d), [(1, LEFT), (2, RIGHT)], "{id}");
        let step = only(&run);
        assert_eq!(step.status, RestoreStatus::Success, "{id}: {run:#?}");
        assert!(
            step.message.contains("tabs were not saved"),
            "{id}: {}",
            step.message
        );
    }
}

#[test]
fn browser_without_extension_reuses_open_window_and_adds_only_missing_one() {
    for id in ["msedge", "chrome"] {
        let p = browser_no_ext(id, &[("about:blank", LEFT), ("about:blank", RIGHT)]);
        let d = desk(
            vec![browser_window(id, 7, "about:blank", at(880, 110))],
            vec![
                vec![browser_window(id, 8, "about:blank", RIGHT)],
                vec![browser_window(id, 9, "about:blank", LEFT)],
            ],
        );
        let run = run(&d, &p, &fast());
        assert_eq!(starts(&d), 1, "{id}");
        assert_eq!(
            *d.launched_args.borrow(),
            vec![vec!["--new-window".to_string()]],
            "{id}"
        );
        assert_eq!(places(&d), [(7, RIGHT), (8, LEFT)], "{id}");
        let step = only(&run);
        assert_eq!(step.status, RestoreStatus::Success, "{id}: {run:#?}");
        assert!(
            step.message.contains("already running"),
            "{id}: {}",
            step.message
        );
        assert!(
            step.message.contains("tabs were not saved"),
            "{id}: {}",
            step.message
        );
    }
}

#[test]
fn browser_without_extension_starts_nothing_when_all_windows_are_open_or_on_other_desktop() {
    let p = browser_no_ext("chrome", &[("about:blank", LEFT), ("about:blank", RIGHT)]);
    let both_open = desk(
        vec![
            browser_window("chrome", 1, "about:blank", RIGHT),
            browser_window("chrome", 2, "about:blank", LEFT),
        ],
        vec![vec![browser_window("chrome", 3, "about:blank", LEFT)]],
    );
    let r = run(&both_open, &p, &fast());
    assert_eq!(starts(&both_open), 0);
    assert_eq!(only(&r).status, RestoreStatus::Success);

    let mut other_desktop = desk(
        vec![browser_window("chrome", 1, "about:blank", LEFT)],
        vec![vec![browser_window("chrome", 3, "about:blank", RIGHT)]],
    );
    other_desktop.other_desktop = vec![browser_window("chrome", 2, "about:blank", RIGHT)];
    let r = run(&other_desktop, &p, &fast());
    assert_eq!(starts(&other_desktop), 0);
    assert!(
        only(&r).message.contains("another virtual desktop"),
        "{}",
        only(&r).message
    );
}

#[test]
fn browser_without_extension_cold_start_that_opens_both_never_opens_a_third() {
    let p = browser_no_ext("msedge", &[("about:blank", LEFT), ("about:blank", RIGHT)]);
    let d = desk(
        vec![],
        vec![
            vec![
                browser_window("msedge", 1, "about:blank", at(50, 50)),
                browser_window("msedge", 2, "about:blank", at(60, 60)),
            ],
            vec![browser_window("msedge", 3, "about:blank", LEFT)],
        ],
    );
    let r = run(&d, &p, &fast());
    assert_eq!(starts(&d), 1);
    assert_eq!(only(&r).status, RestoreStatus::Success, "{r:#?}");
}

#[test]
fn non_browser_with_shared_process_is_unchanged() {
    let p = saved(&[("Fir", LEFT, None), ("Oak", RIGHT, None)]);
    let d = desk(
        vec![],
        vec![
            vec![window(1, "Fir", at(50, 50))],
            vec![window(2, "Oak", at(60, 60))],
        ],
    );
    let r = run(&d, &p, &fast());
    assert_eq!(starts(&d), 1);
    assert_eq!(*d.launched_args.borrow(), vec![Vec::<String>::new()]);
    assert!(!only(&r).message.contains("tabs were not saved"));
}

/// [`fast`], with these windows known to be the saved ones.
fn knowing(same_windows: &[(usize, isize)]) -> RestoreOptions {
    RestoreOptions {
        same_windows: same_windows.to_vec(),
        ..fast()
    }
}

#[test]
fn twins_dragged_across_each_other_go_back_to_their_own_sides() {
    let p = saved(&[("Fir", LEFT, None), ("Fir", RIGHT, None)]);
    let swapped = || {
        desk(
            vec![window(1, "Fir", RIGHT), window(2, "Fir", LEFT)],
            vec![],
        )
    };
    let d = swapped();
    let report = run(&d, &p, &knowing(&[(0, 1), (1, 2)]));
    assert_eq!(places(&d), [(1, LEFT), (2, RIGHT)]);
    assert_eq!(only(&report).status, RestoreStatus::Success);
    // One of them known is enough.
    let d = swapped();
    run(&d, &p, &knowing(&[(1, 2)]));
    assert_eq!(places(&d), [(1, LEFT), (2, RIGHT)]);
    // Putting only the layout back does the same.
    let d = swapped();
    let layout = RestoreOptions {
        layout_only: true,
        ..knowing(&[(0, 1), (1, 2)])
    };
    run(&d, &p, &layout);
    assert_eq!(places(&d), [(1, LEFT), (2, RIGHT)]);
    // Nothing known (an old save, or after a restart): the nearest, as ever.
    let d = swapped();
    run(&d, &p, &fast());
    assert_eq!(places(&d), [(1, RIGHT), (2, LEFT)]);
}

#[test]
fn three_twins_moved_round_go_back() {
    let p = saved(&[
        ("Fir", LEFT, None),
        ("Fir", RIGHT, None),
        ("Fir", BELOW, None),
    ]);
    let d = desk(
        vec![
            window(1, "Fir", RIGHT),
            window(2, "Fir", BELOW),
            window(3, "Fir", LEFT),
        ],
        vec![],
    );
    run(&d, &p, &knowing(&[(0, 1), (1, 2), (2, 3)]));
    assert_eq!(places(&d), [(1, LEFT), (2, RIGHT), (3, BELOW)]);
}

#[test]
fn the_twin_that_stayed_open_keeps_its_place_and_the_closed_one_is_started() {
    let p = saved(&[("Fir", LEFT, Some(0)), ("Fir", RIGHT, Some(1))]);
    // The right one was closed, and the left one stands where it was.
    let d = desk(
        vec![window(1, "Fir", RIGHT)],
        vec![vec![window(3, "Fir", BELOW)]],
    );
    let report = run(&d, &p, &knowing(&[(0, 1), (1, 2)]));
    assert_eq!(starts(&d), 1);
    assert_eq!(places(&d), [(1, LEFT), (3, RIGHT)], "{report:#?}");
}

#[test]
fn windows_named_twice_or_that_are_not_there_do_no_harm() {
    let p = saved(&[("Fir", LEFT, None), ("Fir", RIGHT, None)]);
    let d = desk(
        vec![window(1, "Fir", LEFT), window(2, "Fir", RIGHT)],
        vec![],
    );
    let odd = [(0, 77), (1, 2), (1, 1), (0, 2), (9, 1), (usize::MAX, 2)];
    run(&d, &p, &knowing(&odd));
    assert_eq!(places(&d), [(1, LEFT), (2, RIGHT)]);
}

#[test]
fn a_known_window_of_another_program_is_not_taken() {
    let p = saved(&[("Fir", LEFT, None)]);
    let other = DiscoveredWindow {
        rect: RIGHT,
        ..open_window(1, "paint", "Fir")
    };
    let d = desk(vec![other, window(2, "Fir", BELOW)], vec![]);
    run(&d, &p, &knowing(&[(0, 1)]));
    assert_eq!(places(&d), [(1, RIGHT), (2, LEFT)]);
}

#[test]
fn a_known_window_goes_back_though_its_title_changed() {
    let p = saved(&[("Fir", LEFT, None), ("Oak", RIGHT, None)]);
    let d = desk(
        vec![window(1, "*Fir", RIGHT), window(2, "*Oak", LEFT)],
        vec![],
    );
    run(&d, &p, &knowing(&[(0, 1), (1, 2)]));
    assert_eq!(places(&d), [(1, LEFT), (2, RIGHT)]);
}
